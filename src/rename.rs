#[cfg(target_os = "macos")]
use anyhow::Context;
use std::fs::Metadata;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use walkdir::WalkDir;

use crate::norm::{Form, convert};

pub struct RenameOp {
    pub from: PathBuf,
    pub to: PathBuf,
}

pub fn collect_ops(
    paths: &[PathBuf],
    form: Form,
    recursive: bool,
) -> (Vec<RenameOp>, Vec<anyhow::Error>) {
    let max_depth = if recursive { usize::MAX } else { 1 };
    let mut ops = Vec::new();
    let mut errors = Vec::new();

    for path in paths {
        for entry in WalkDir::new(path)
            .min_depth(1)
            .max_depth(max_depth)
            .contents_first(true)
        {
            let entry = match entry {
                Ok(entry) => entry,
                Err(e) => {
                    errors.push(e.into());
                    continue;
                }
            };
            let Some(converted) = entry
                .file_name()
                .to_str()
                .and_then(|name| convert(name, form))
            else {
                continue;
            };
            let from = entry.into_path();
            let to = from.with_file_name(converted);
            ops.push(RenameOp { from, to });
        }
    }

    (ops, errors)
}

fn same_inode(a: &Metadata, b: &Metadata) -> bool {
    a.dev() == b.dev() && a.ino() == b.ino()
}

fn already_exists(op: &RenameOp) -> anyhow::Error {
    anyhow::anyhow!("destination already exists: {}", op.to.display())
}

/// Returns whether the destination name already resolves to the source file itself.
pub fn check_op(op: &RenameOp) -> anyhow::Result<bool> {
    // macOS lists FAT and exFAT names in decomposed form even after an NFC rename.
    // Renaming AppleDouble entries there can also create nested ._._ files.
    #[cfg(target_os = "macos")]
    {
        let parent = op.from.parent().context("missing source directory")?;
        let volume = nix::sys::statfs::statfs(parent)
            .with_context(|| format!("cannot identify filesystem for {}", parent.display()))?;
        let filesystem = match volume.filesystem_type_name() {
            "exfat" => Some("exFAT"),
            "msdos" => Some("FAT"),
            _ => None,
        };
        if let Some(name) = filesystem {
            anyhow::bail!(
                "cannot safely rename files on macOS {name}: {}",
                op.from.display()
            );
        }
    }

    // Inspect the entries themselves: following symlinks would miss a dangling link at the
    // destination and treat two links to the same target as one entry.
    let Ok(to) = op.to.symlink_metadata() else {
        return Ok(false);
    };
    if !same_inode(&op.from.symlink_metadata()?, &to) {
        return Err(already_exists(op));
    }
    Ok(true)
}

pub fn execute_op(op: &RenameOp) -> anyhow::Result<()> {
    // On APFS, NFC and NFD names resolve to the same inode, so rename(nfd, nfc) is a no-op.
    // Use a temporary file as an intermediate step, following the same approach as convmv.
    if check_op(op)? {
        rename_via_tmp(op)?;
    } else {
        std::fs::rename(&op.from, &op.to)?;
    }

    Ok(())
}

pub fn rename_via_tmp(op: &RenameOp) -> anyhow::Result<()> {
    let tmp = (1u32..)
        .map(|i| op.from.with_file_name(format!("ucmvtmp{i}")))
        .find(|p| p.symlink_metadata().is_err())
        .expect("the ucmvtmpN candidate range is unbounded");
    std::fs::rename(&op.from, &tmp)?;

    // If the destination is still there, it is a separate hard link to the same file, and
    // rename(tmp, to) would succeed without removing tmp.
    let result = if op.to.symlink_metadata().is_ok() {
        Err(already_exists(op))
    } else {
        std::fs::rename(&tmp, &op.to).map_err(Into::into)
    };

    result.map_err(|e| match std::fs::rename(&tmp, &op.from) {
        Ok(()) => e,
        Err(restore) => anyhow::anyhow!(
            "{e}; failed to restore {} from {}: {restore}",
            op.from.display(),
            tmp.display()
        ),
    })
}
