# Changelog

All notable changes to this project are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses
[Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added

- `--dry-run` for `sync`, prints what would change.
- Config key `retry.max_delay`, default `30s`.

### Fixed

- A file with a BOM no longer reads as having an empty first line (#214).

## [2.3.0] - 2026-04-02

### Added

- Windows builds. Thanks @pkowal!
- `export --format=csv`.

### Changed

- **Breaking:** `--quiet` is now `-q`/`--quiet` and no longer implies `--yes`.
- Logs go to stderr instead of stdout.

### Deprecated

- `config.legacy_paths`. It goes away in 3.0.

## [2.2.1] - 2026-02-18

### Fixed

- Crash when the home directory contains `#`.
- Wrong exit code (`0` instead of `2`) on a bad flag.

## [2.2.0] - 2026-01-30

### Added

- Shell completions for bash, zsh and fish:
  ```sh
  tool completions zsh > ~/.zfunc/_tool
  ```

### Removed

- Support for Python 3.8.

[Unreleased]: https://example.com/tool/compare/v2.3.0...HEAD
[2.3.0]: https://example.com/tool/compare/v2.2.1...v2.3.0
[2.2.1]: https://example.com/tool/compare/v2.2.0...v2.2.1
[2.2.0]: https://example.com/tool/releases/tag/v2.2.0
