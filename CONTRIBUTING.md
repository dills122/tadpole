# Contributing to Tadpole

Tadpole is an alpha. Please read the [README](README.md) first, then the [alpha tester guide](docs/alpha.md) if you want to try it.

## Build and test

You need macOS on APFS, a Rust toolchain (`rustup` selects the version pinned in `rust-toolchain.toml`) and Xcode with Swift for the app.

```sh
scripts/check.sh
```

This is the single check command: `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, then `swift build` and `swift test` in `app/`. Some tests create small disposable APFS disk images, so it can take several minutes. Do not run research scripts from `docs/spikes` on a repository you care about; follow [docs/spikes/README.md](docs/spikes/README.md).

## How work is organised

Work is planned in [backlog v2](docs/superpowers/plans/2026-12-06-treepool-mvp-backlog-v2.md) and run under the [swarm charter](docs/swarm-charter.md): one item per pull request, branched from `main`, touching only the paths that item owns, with no edits to the frozen contract files the charter lists. Tests come first for behaviour, and an existing test is never weakened or skipped. Plain Git is the oracle: a behaviour that differs from plain Git is a bug. Numbers carry an evidence label ([measured], [modeled], [inferred] or [unverified]) as the charter describes. A maintainer merges after review and green CI. <!-- legacy-name: the link target is a historical file whose name is kept -->

## Standards

How we write Swift for the app, the project's core tenets (approved by the owner 2026-12-09) and the checklist every PR is reviewed against are in [docs/standards/](docs/standards/README.md).

## Scope: MVP only

Only work that moves the first release forward is in scope: real features with tests for the normal paths and the safety refusals. Benchmarks for their own sake, exotic edge cases and speculative extras are not. If you have an idea outside that, open an issue and say so; it may be parked as a follow-up.

## Before you open a pull request

- One item per pull request. Keep it small.
- Run `scripts/check.sh` (or `scripts/check.sh fast`) and say what it printed.
- Do not commit credentials, private repository names or paths, or machine-specific scratch data.
- By contributing you agree that your contribution is licensed under the [Apache License 2.0](LICENSE). The files in `docs/brand/` are all rights reserved and are not part of that license (see [NOTICE](NOTICE)).

Security problems: see [SECURITY.md](SECURITY.md), not a public issue.
