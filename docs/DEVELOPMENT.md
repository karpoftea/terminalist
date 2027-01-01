# Development Guide

This document contains information for developers contributing to Terminalist.

## Development Setup

This project is set up with modern Rust development tooling.

### Quick Start

```bash
# Install Rust components
rustup component add rustfmt clippy

# Development workflow
cargo fmt && cargo clippy --fix --allow-dirty && cargo check  # Format + lint + check
```

### Available Commands

```bash
cargo fmt         # Format code with rustfmt
cargo clippy      # Run clippy linter
cargo clippy --fix --allow-dirty  # Auto-fix clippy issues
cargo check       # Check code without building
cargo test        # Run tests
cargo build       # Build the project
cargo run         # Run the main application
cargo clean       # Clean build artifacts
cargo clippy -- -W clippy::all -W clippy::pedantic  # Run all clippy lints (strict)
cargo doc --open --no-deps  # Generate and open documentation
```

### Configuration Files

- `rustfmt.toml` - Code formatting rules
- `clippy.toml` - Linting rules
- `covgate.toml` - Diff-coverage thresholds (see [Coverage](#coverage))

### Development Workflow

1. `cargo fmt` - Format your code
2. `cargo clippy --fix --allow-dirty` - Auto-fix linting issues
3. `cargo test` - Run tests
4. `scripts/coverage.sh` - Check coverage (see [Coverage](#coverage))
5. `cargo check` - Quick compile check
6. `git commit` - Commit your changes

## Coverage

Coverage is gated two ways, both driven by `scripts/coverage.sh` so the same
check runs locally and in CI:

- **Per-PR (diff) coverage** - lines and regions touched by a branch must be
  at least 80% covered, enforced by [covgate](https://github.com/jesse-black/covgate)
  against `covgate.toml`.
- **Whole-project coverage** - the project total must not fall below a floor
  (currently 58%, ratcheted up as coverage grows), enforced by
  [cargo-llvm-cov](https://github.com/taiki-e/cargo-llvm-cov)'s
  `--fail-under-lines`. `PROJECT_MIN_LINES` in `scripts/coverage.sh` is the
  single source of truth for that number.

### Install

```bash
cargo install cargo-llvm-cov
cargo install covgate --locked --version 0.2.0
rustup component add llvm-tools-preview  # if not already present
```

### Usage

```bash
scripts/coverage.sh                 # print both numbers, always exits 0
scripts/coverage.sh --check         # also fail the build if either gate is missed
scripts/coverage.sh --check --base origin/main   # diff against a specific ref
```

covgate prints the files and exact line numbers that are missing coverage when
a gate fails, so a failing diff check tells you precisely what to test next.

### Why covgate instead of diff-cover

[diff-cover](https://github.com/Bachmann1234/diff_cover) is the more
established tool for this (12+ years old, ~27M downloads/month on PyPI), but
it's a Python dependency. covgate is a Rust-native port of the same idea,
verified to produce matching results on this project (85% vs 85.04% on the
same branch), with the added benefit of region coverage. It is younger and has
a single maintainer, so if it becomes unmaintained, diff-cover is a drop-in
replacement — both consume the same `cargo llvm-cov` output, just in
different formats (`--lcov` for diff-cover, `--json` for covgate):

```bash
pip install diff-cover
cargo llvm-cov report --lcov --output-path lcov.info
diff-cover lcov.info --compare-branch=origin/main --fail-under=80
```

## CI/CD

GitHub Actions workflow is configured in `.github/workflows/ci.yml` with:
- Format checking with rustfmt
- Linting with clippy
- Testing on multiple Rust versions and OSes
- MSRV 1.94 build job
- Smoke tests for `--help` and `--version`
- Security auditing
- Coverage gates (`scripts/coverage.sh --check`)

## Contributing

This is a fully-featured TUI application for Todoist. You can extend it by:

- Adding more keyboard shortcuts
- Implementing additional task filters
- Extending the configuration system
- Enhancing the badge system
- Adding more dialog types

## Dependencies

The crates this project uses and what each one is for. `Cargo.toml` is the source of truth for
versions, so none are repeated here.

- `todoist-api` - Unofficial Todoist API client
- `ratatui` - Terminal UI framework
- `crossterm` - Cross-platform terminal handling
- `tokio` - Async runtime (only the `rt-multi-thread`, `macros`, `time` and `sync` features)
- `sea-orm` - ORM with SQLite support (via its `sqlx-sqlite` feature, default features off)
- `serde` / `serde_json` - Serialization/deserialization
- `chrono` - Date and time handling
- `uuid` - Entity primary keys
- `anyhow` / `thiserror` - Error handling
- `async-trait` - Async methods in the backend trait
- `toml` - Configuration file parsing
- `dirs` - Platform-specific directory paths
- `log` - Logging facade
