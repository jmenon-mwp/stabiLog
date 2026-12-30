# Contributing

Thanks for helping. Bug reports, log samples (with anything private
removed) and pull requests are welcome.

## Layout

- `crates/stabilog-core`: parsing and analysis with no I/O of its own. It
  turns log text into events and works out issues and suspects, so all of
  it is tested with sample text.
  - `journal.rs`: what a journal entry means (crash, failed unit, kernel
    problem, sleep, shutdown).
  - `dpkg.rs`, `apt.rs`, `debver.rs`: package changes and Debian version
    order.
  - `apport.rs`: apport crash reports.
  - `analysis.rs`: the stability index, issues and suspect ranking.
  - `report.rs`, `demo.rs`: bug-report text and the demo history.
- `crates/stabilog`: the app.
  - `collect.rs`: runs `journalctl` and reads the logs.
  - `store.rs`: the SQLite history.
  - `tray.rs`, `icon.rs`: the tray icon and notifications.
  - `window.rs`: the window.
  - `main.rs`: the command line.

## Before a pull request

```sh
cargo fmt
cargo clippy --all-targets -- -D warnings
cargo test
```

- New log formats need a test in `stabilog-core` with a sample line.
- Keep the promises in [SECURITY.md](SECURITY.md): no network access, no
  root, and nothing written outside stabiLog's own files. If a change needs
  something new, add it to SECURITY.md with the reason.
- Write code yourself rather than copying it from other projects. If you
  do bring in third-party code, it must have a compatible license (MIT,
  Apache-2.0 or similar), and the pull request should say where it came
  from.
- By contributing, you agree that your contribution is licensed under both
  the MIT and Apache-2.0 licenses, like the rest of the project.

## Adding a log source

1. Parse it in `stabilog-core` into `Event`s with stable `key`s, so reading
   the same entry twice changes nothing.
2. Read it in `collect.rs` with the least access possible, and list it in
   SECURITY.md.
3. If it brings a new kind of problem, add a `Kind` with its weight and
   group, and teach `analysis::relevance` which changes relate to it.

## Releasing

1. Set `version` in the root `Cargo.toml`, run `cargo build` so
   `Cargo.lock` follows, and commit.
2. Tag the commit and push the tag: `git tag v0.2.0 && git push origin v0.2.0`.
3. The Release workflow builds the `.deb`, `.rpm` and `.tar.gz` on
   Ubuntu 22.04 (for older glibc) and attaches them, with checksums, to a
   draft release. Check it, then publish it by hand.
