use std::fs::Metadata;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use walkdir::WalkDir;

use crate::norm::{Form, convert};

pub struct RenameOp {
    pub from: PathBuf,
    pub to: PathBuf,
}

pub fn collect_ops(paths: &[PathBuf], form: Form, recursive: bool) -> Vec<RenameOp> {
    let max_depth = if recursive { usize::MAX } else { 1 };
    let mut ops = Vec::new();

    for path in paths {
        for entry in WalkDir::new(path)
            .min_depth(1)
            .max_depth(max_depth)
            .contents_first(true)
        {
            let Ok(entry) = entry else { continue };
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

    ops
}

fn same_inode(a: &Metadata, b: &Metadata) -> bool {
    a.dev() == b.dev() && a.ino() == b.ino()
}

/// Returns whether the destination name already resolves to the source file itself.
pub fn check_op(op: &RenameOp) -> anyhow::Result<bool> {
    // Inspect the entries themselves: following symlinks would miss a dangling link at the
    // destination and treat two links to the same target as one entry.
    let Ok(to) = op.to.symlink_metadata() else {
        return Ok(false);
    };
    if !same_inode(&op.from.symlink_metadata()?, &to) {
        anyhow::bail!("destination already exists: {}", op.to.display());
    }
    Ok(true)
}

pub fn execute_op(op: &RenameOp) -> anyhow::Result<()> {
    // On APFS, NFC and NFD names resolve to the same inode, so rename(nfd, nfc) is a no-op.
    // Use a temporary file as an intermediate step, following the same approach as convmv.
    if check_op(op)? {
        let tmp = (1u32..)
            .map(|i| op.from.with_file_name(format!("ucmvtmp{i}")))
            .find(|p| p.symlink_metadata().is_err())
            .expect("the ucmvtmpN candidate range is unbounded");
        std::fs::rename(&op.from, &tmp)?;
        std::fs::rename(&tmp, &op.to)?;
    } else {
        std::fs::rename(&op.from, &op.to)?;
    }

    Ok(())
}
