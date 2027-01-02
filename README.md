# ucmv

Rename files by converting Unicode normalization form (NFC/NFD).

On macOS, the Foundation framework normalizes filenames to NFD when creating files through Cocoa APIs, which can cause issues when exchanging files with Linux or Windows systems that expect NFC. APFS itself stores filenames as-is without normalization, but filenames created via the Foundation framework end up in NFD. `ucmv` converts filenames between NFC and NFD.

## Usage

```
ucmv [OPTIONS] <--nfc|--nfd> [PATHS]...

Options:
      --nfc        Convert NFD filenames to NFC
      --nfd        Convert NFC filenames to NFD
      --notest     Actually rename files (default: dry-run)
  -r, --recursive  Process directories recursively
  -h, --help       Print help
  -V, --version    Print version
```

By default, `ucmv` runs in dry-run mode and only prints what would be renamed. Pass `--notest` to apply the changes.

If a path cannot be read or a file cannot be renamed, `ucmv` reports the error, continues with the rest, and exits with status 1. A dry run does the same for conflicts it finds.

On macOS, ucmv reports an error for each proposed rename on FAT or exFAT, including
during a dry run. macOS lists these filenames in decomposed form even after
an NFC rename. Renaming the accompanying AppleDouble files can also create
extra files with a `._._` prefix. Entries that need no change are skipped.

## Examples

Preview which files would be renamed:

```sh
ucmv --nfc ./photos
```

Rename files recursively:

```sh
ucmv --nfc --notest -r ./photos
```

## Development

Install the tools and Git hook with `mise install` and `hk install`. Run
`hk check --all` to check the repository, or `hk fix` to format changed files.
Run `cargo clippy --all-targets --all-features -- -D warnings` separately.

On macOS, run `mise run test-filesystems` to test on temporary 128 MiB RAM
disks. The task runs the regular tests on APFS and case-sensitive APFS, then
checks that ucmv rejects exFAT and FAT32 renames without changing filenames or contents.
It creates and detaches one disk at a time.

## Releasing

Run the **Release** workflow manually on `main` after its push CI run succeeds.
Its `push` job updates `Cargo.toml` and `Cargo.lock` to
`0.YYYYMMDD.<run_number>` with `sed` and `awk`, using the initial workflow run
date in Asia/Tokyo. It uses the GitHub App to create a signed commit through
the GitHub REST API, checks the signature verification result, and pushes
the commit to `main` and the tag in one atomic operation.
The job runs in the `release` environment, which holds the
`RELEASE_APP_CLIENT_ID` variable and the `RELEASE_APP_PRIVATE_KEY` secret of a
GitHub App installed on this repository, and runs no third-party tool after
creating the App token. The App needs Contents write permission and must be
allowed to push to `main` under the repository's branch rules.

The reusable build workflow checks out the tag and builds binaries for Linux
x86_64 and macOS x86_64/ARM64 without write access to the repository. A separate
job verifies checksums, uploads the binaries to a draft release, and publishes
it with GitHub-generated release notes after attestation succeeds.

If CI has not succeeded, rerun after it completes. If `main` has advanced before
the version commit is pushed, start a new workflow run. Use **Re-run failed jobs**
to retry a failed build or publication. Artifacts are retained for seven days;
use **Re-run all jobs** to rebuild the existing tag if they have expired.
Retries can replace draft artifacts and leave published releases intact.
Source or workflow fixes require a new run from the corrected `main`.

To build release artifacts locally without publishing (requires macOS and Xcode
Command Line Tools):

```sh
MISE_ENV=release mise install
MISE_ENV=release mise exec -- goreleaser release --snapshot --clean
```

Artifacts are written to `dist/` using GoReleaser's default file names.

Release binaries are [reproducible](https://reproducible-builds.org/). To verify
a release, check out its tag and build it as above; the SHA-256 digests of the
binaries in `dist/` should match the entries in the release's `checksums.txt`.

Release binaries also carry [SLSA Build Level 3](https://slsa.dev/spec/v1.0/levels#build-l3)
provenance. Verify a downloaded binary with:

```sh
gh attestation verify <file> --repo mono0x/ucmv \
  --signer-workflow mono0x/ucmv/.github/workflows/release-build.yml
```
