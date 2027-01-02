mod cli;
mod norm;
mod rename;

use clap::Parser;
use cli::Args;
use norm::Form;
use rename::{check_op, collect_ops, execute_op};

fn run(
    paths: &[std::path::PathBuf],
    form: Form,
    notest: bool,
    recursive: bool,
) -> anyhow::Result<()> {
    let (ops, walk_errors) = collect_ops(paths, form, recursive);

    let mut error_count = 0usize;
    let mut report = |e: &anyhow::Error| {
        eprintln!("Error: {e:#}");
        error_count += 1;
    };

    for e in &walk_errors {
        report(e);
    }

    for op in &ops {
        println!("{} -> {}", op.from.display(), op.to.display());
        // execute_op reports the conflict itself.
        if !notest && let Err(e) = check_op(op) {
            report(&e);
        }
    }

    if ops.is_empty() {
        println!("No files to rename.");
    } else if notest {
        for op in &ops {
            if let Err(e) = execute_op(op) {
                report(&e);
            }
        }
    } else {
        println!("No files renamed. Use --notest to rename files.");
    }

    anyhow::ensure!(error_count == 0, "{error_count} error(s) occurred");
    Ok(())
}

fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    let form = if args.nfc { Form::Nfc } else { Form::Nfd };
    run(&args.paths, form, args.notest, args.recursive)
}

#[cfg(test)]
#[expect(
    clippy::unwrap_used,
    reason = "Test setup and assertions should fail immediately on errors."
)]
mod tests {
    use super::*;
    use std::fs;

    // NFD: U+304B + U+3099 (decomposed form of が)
    const GA_NFD: &str = "\u{304B}\u{3099}";
    // NFC: U+304C (precomposed form of が)
    const GA_NFC: &str = "\u{304C}";

    fn tempdir() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    fn ls(dir: &std::path::Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    fn assert_normalized(name: &str, form: Form) {
        let normalized = match form {
            Form::Nfc => unicode_normalization::is_nfc(name),
            Form::Nfd => unicode_normalization::is_nfd(name),
        };
        assert!(normalized, "expected {form:?} name, got: {name:?}");
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "run with mise run test-filesystems on exFAT"]
    fn exfat_rejects_renames() {
        assert_renames_rejected("exfat", "exFAT");
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "run with mise run test-filesystems on FAT32"]
    fn fat32_rejects_renames() {
        assert_renames_rejected("msdos", "FAT");
    }

    #[cfg(target_os = "macos")]
    fn assert_renames_rejected(filesystem: &str, label: &str) {
        use std::process::Command;

        let dir = tempdir();
        let root = dir.path();
        let volume = nix::sys::statfs::statfs(root).unwrap();
        assert_eq!(volume.filesystem_type_name(), filesystem);
        let file = root.join(GA_NFD);
        fs::write(&file, "original").unwrap();
        let status = Command::new("/usr/bin/xattr")
            .args(["-w", "com.ucmv.test", "metadata"])
            .arg(&file)
            .status()
            .unwrap();
        assert!(status.success());
        let before = ls(root);
        assert!(before.contains(&GA_NFD.to_owned()));
        assert!(before.contains(&format!("._{GA_NFD}")));

        let paths = [root.to_path_buf()];
        let (ops, errors) = collect_ops(&paths, Form::Nfc, false);
        assert!(errors.is_empty());
        assert!(ops.iter().any(|op| op.from == file));
        for op in &ops {
            let error = check_op(op).unwrap_err();
            assert!(
                error.to_string().contains(&format!("macOS {label}:")),
                "{error}"
            );
        }
        for execute in [false, true] {
            assert!(run(&paths, Form::Nfc, execute, false).is_err());
            run(&paths, Form::Nfd, execute, false).unwrap();
            assert_eq!(ls(root), before);
            assert_eq!(fs::read_to_string(&file).unwrap(), "original");
            let attr = Command::new("/usr/bin/xattr")
                .args(["-p", "com.ucmv.test"])
                .arg(&file)
                .output()
                .unwrap();
            assert!(attr.status.success());
            assert_eq!(attr.stdout, b"metadata\n");
        }
    }

    // dry-run: files must not be renamed
    #[test]
    fn dry_run_does_not_rename() {
        let dir = tempdir();
        fs::write(dir.path().join(format!("{GA_NFD}.txt")), "").unwrap();

        run(&[dir.path().to_path_buf()], Form::Nfc, false, false).unwrap();

        let names = ls(dir.path());
        assert_eq!(names.len(), 1);
        assert!(!names[0].contains(GA_NFC));
    }

    // dry-run: a conflict must be reported as a failure
    #[test]
    fn dry_run_reports_conflict() {
        let dir = tempdir();
        fs::write(dir.path().join(format!("{GA_NFD}.txt")), "nfd").unwrap();
        // On macOS this overwrites the same file, so there is no conflict to report.
        fs::write(dir.path().join(format!("{GA_NFC}.txt")), "nfc").unwrap();

        let result = run(&[dir.path().to_path_buf()], Form::Nfc, false, false);
        assert_eq!(result.is_err(), cfg!(not(target_os = "macos")));
    }

    // When an NFC file with a different inode already exists, execute_op must return an error
    // and leave both files intact.
    #[test]
    fn execute_does_not_overwrite_existing_file() {
        let dir = tempdir();
        let nfd_path = dir.path().join(format!("{GA_NFD}.txt"));
        let nfc_path = dir.path().join(format!("{GA_NFC}.txt"));

        fs::write(&nfd_path, "nfd content").unwrap();
        fs::write(&nfc_path, "nfc content").unwrap();

        // On macOS, NFC and NFD resolve to the same inode, so there is no conflict to test.
        let op = rename::RenameOp {
            from: nfd_path.clone(),
            to: nfc_path.clone(),
        };
        #[cfg(not(target_os = "macos"))]
        {
            let result = execute_op(&op);
            assert!(result.is_err(), "expected error on conflict");
            assert_eq!(fs::read_to_string(&nfc_path).unwrap(), "nfc content");
            assert_eq!(fs::read_to_string(&nfd_path).unwrap(), "nfd content");
        }
        #[cfg(target_os = "macos")]
        {
            // On macOS, NFC and NFD share the same inode, so the rename succeeds without conflict.
            let result = execute_op(&op);
            assert!(result.is_ok());
        }
    }

    // --notest: NFD filename must be renamed to NFC
    #[test]
    fn execute_renames_nfd_to_nfc() {
        let dir = tempdir();
        fs::write(dir.path().join(format!("{GA_NFD}.txt")), "").unwrap();

        run(&[dir.path().to_path_buf()], Form::Nfc, true, false).unwrap();

        let names = ls(dir.path());
        assert_eq!(names.len(), 1);
        assert_normalized(&names[0], Form::Nfc);
    }

    // --notest: NFC filename must be renamed to NFD
    #[test]
    fn execute_renames_nfc_to_nfd() {
        let dir = tempdir();
        fs::write(dir.path().join(format!("{GA_NFC}.txt")), "").unwrap();

        run(&[dir.path().to_path_buf()], Form::Nfd, true, false).unwrap();

        let names = ls(dir.path());
        assert_eq!(names.len(), 1);
        assert_normalized(&names[0], Form::Nfd);
    }

    // --notest: the link itself must be renamed even when its target does not exist
    #[test]
    fn execute_renames_dangling_symlink() {
        let dir = tempdir();
        std::os::unix::fs::symlink("missing", dir.path().join(GA_NFD)).unwrap();

        run(&[dir.path().to_path_buf()], Form::Nfc, true, false).unwrap();

        assert_eq!(ls(dir.path()), vec![GA_NFC]);
    }

    // A symlink at the destination must not be overwritten, whether it is dangling or shares its
    // target with the source. ASCII names keep the two entries distinct on macOS as well.
    #[test]
    fn execute_does_not_overwrite_symlink() {
        let dir = tempdir();
        fs::write(dir.path().join("target"), "").unwrap();

        for target in ["missing", "target"] {
            let from = dir.path().join(format!("{target}-from"));
            let to = dir.path().join(format!("{target}-to"));
            std::os::unix::fs::symlink("target", &from).unwrap();
            std::os::unix::fs::symlink(target, &to).unwrap();

            let op = rename::RenameOp {
                from: from.clone(),
                to: to.clone(),
            };

            assert!(execute_op(&op).is_err());
            assert!(from.is_symlink());
            assert_eq!(fs::read_link(&to).unwrap(), std::path::Path::new(target));
        }
    }

    // A separate hard link at the destination is a conflict, and no temporary file may remain.
    #[test]
    fn execute_does_not_overwrite_hard_link() {
        let dir = tempdir();
        let from = dir.path().join("from");
        let to = dir.path().join("to");
        fs::write(&from, "").unwrap();
        fs::hard_link(&from, &to).unwrap();

        assert!(execute_op(&rename::RenameOp { from, to }).is_err());

        assert_eq!(ls(dir.path()), vec!["from", "to"]);
    }

    // When the second rename fails, the original name must be restored.
    #[test]
    fn rename_via_tmp_restores_name_on_failure() {
        let dir = tempdir();
        let from = dir.path().join("from");
        let to = dir.path().join("missing").join("to");
        fs::write(&from, "").unwrap();

        assert!(rename::rename_via_tmp(&rename::RenameOp { from, to }).is_err());

        assert_eq!(ls(dir.path()), vec!["from"]);
    }

    // A path that cannot be read must fail the run without stopping the remaining renames.
    #[test]
    fn missing_path_fails_after_processing_the_rest() {
        let dir = tempdir();
        fs::write(dir.path().join(GA_NFD), "").unwrap();

        let paths = [dir.path().join("missing"), dir.path().to_path_buf()];
        assert!(run(&paths, Form::Nfc, true, false).is_err());

        assert_eq!(ls(dir.path()), vec![GA_NFC]);
    }

    // --notest: already-normalized files must be left unchanged
    #[test]
    fn execute_skips_already_normalized() {
        let dir = tempdir();
        fs::write(dir.path().join("ascii.txt"), "").unwrap();

        run(&[dir.path().to_path_buf()], Form::Nfc, true, false).unwrap();

        assert_eq!(ls(dir.path()), vec!["ascii.txt"]);
    }

    // -r: files in subdirectories must also be renamed
    #[test]
    fn recursive_renames_subdirectory() {
        let dir = tempdir();
        let sub = dir.path().join("sub");
        fs::create_dir(&sub).unwrap();
        fs::write(sub.join(format!("{GA_NFD}.txt")), "").unwrap();

        run(&[dir.path().to_path_buf()], Form::Nfc, true, true).unwrap();

        let names = ls(&sub);
        assert_eq!(names.len(), 1);
        assert_normalized(&names[0], Form::Nfc);
    }

    // without -r: files in subdirectories must not be renamed
    #[test]
    fn non_recursive_skips_subdirectory() {
        let dir = tempdir();
        let sub = dir.path().join("sub");
        fs::create_dir(&sub).unwrap();
        fs::write(sub.join(format!("{GA_NFD}.txt")), "").unwrap();

        run(&[dir.path().to_path_buf()], Form::Nfc, true, false).unwrap();

        let names = ls(&sub);
        assert_eq!(names.len(), 1);
        assert!(!names[0].contains(GA_NFC));
    }

    // -r: NFD subdirectory name must be renamed to NFC
    #[test]
    fn recursive_renames_nfd_subdirectory() {
        let dir = tempdir();
        let sub = dir.path().join(format!("{GA_NFD}dir"));
        fs::create_dir(&sub).unwrap();
        fs::write(sub.join("file.txt"), "").unwrap();

        run(&[dir.path().to_path_buf()], Form::Nfc, true, true).unwrap();

        let top_names = ls(dir.path());
        assert_eq!(top_names.len(), 1);
        let dir_name = &top_names[0];
        assert_normalized(dir_name, Form::Nfc);
        // The file inside must still exist.
        let new_sub = dir.path().join(dir_name);
        let file_names = ls(&new_sub);
        assert_eq!(file_names, vec!["file.txt"]);
    }

    // -r: NFD subdirectory and NFD file inside must both be renamed to NFC
    #[test]
    fn recursive_renames_nfd_subdirectory_and_file() {
        let dir = tempdir();
        let sub = dir.path().join(format!("{GA_NFD}dir"));
        fs::create_dir(&sub).unwrap();
        fs::write(sub.join(format!("{GA_NFD}.txt")), "").unwrap();

        run(&[dir.path().to_path_buf()], Form::Nfc, true, true).unwrap();

        let top_names = ls(dir.path());
        assert_eq!(top_names.len(), 1);
        let dir_name = &top_names[0];
        assert_normalized(dir_name, Form::Nfc);
        let new_sub = dir.path().join(dir_name);
        let file_names = ls(&new_sub);
        assert_eq!(file_names.len(), 1);
        assert_normalized(&file_names[0], Form::Nfc);
    }
}
