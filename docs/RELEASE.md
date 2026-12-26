# Releasing

CI makes the release; nothing is built or uploaded by hand.

1. Set `version` in `Cargo.toml` (and run `cargo build` so `Cargo.lock` follows).
2. Commit, then tag that commit `v<version>` and push the tag.
3. The `release-binaries` jobs in `.github/workflows/ci.yml` run once lint, tests and the
   install and shared-disk jobs pass. Each runs the binary it packed before uploading it.
   They check that the tag matches the version, build `qemumac` for macOS (universal),
   Linux x86_64 and Linux aarch64, and attach each as `qemumac-<name>.tar.gz`
   (`qemumac` and `LICENSE`) to a draft release.
4. `release-publish` adds `SHA256SUMS` and publishes the draft.

Versions 1.0.0 to 1.0.2 were the shell scripts; the program starts at 2.0.0.
