# Rust notes (stub)

**STATUS: DRAFT FOR OWNER APPROVAL. Brief, grow later.** This file only lists conventions that can be read from the Rust code today. It invents no rules. Where something is a habit and not a rule, it says so.

Layout: a Cargo workspace of six crates (`crates/core`, `daemon`, `cli`, `git-shim`, `conformance`, `demo`) in the root `Cargo.toml`. The compiler is pinned in `rust-toolchain.toml` (`channel = "1.97.1"`, with `rustfmt` and `clippy`).

## What the code does now

- **Lints.** The workspace sets `unsafe_op_in_unsafe_fn = "warn"` and `clippy::all = warn` (`Cargo.toml`, `[workspace.lints]`); each crate opts in with `[lints] workspace = true`. `scripts/check.sh` runs `cargo fmt --check` and `cargo clippy ... -D warnings`, so a warning fails the check.
- **Errors.** Hand-written error enums with plain-language text, no `thiserror` or `anyhow` dependency in any `Cargo.toml` [measured: grep]. The CLI has one `CliError` with a documented exit code per kind (`crates/cli/src/error.rs`: 0 ok, 1 failure, 2 usage, 3 not running, 4 refused, 5 attention). The conformance harness has its own `OracleError` with `Display` and `Error` impls (`crates/conformance/src/oracle.rs`).
- **Journaling.** An operation writes an `Intent` line, flushed, before the step it announces, then a `Done` line. The file journal at `<common>/tadpole/journal.log` and the op records are the authority; the daemon's SQLite table is a mirror (`crates/core/src/clone/journal.rs`, module docs). Recovery reads the journal (`crates/core/src/clone/recovery.rs`).
- **Test oracle.** Plain Git is the oracle: the conformance crate captures what plain Git does and compares (`crates/conformance/src/oracle.rs`, `parity.rs`). Tests are tiered (fast, clone, extended) in `scripts/ci-tiers.txt`; `scripts/check.sh tiers` checks every test is in exactly one tier.
- **Fail open.** The shim falls through to the next real `git` when its pin is lost (`crates/git-shim/src/fallback.rs`, `entry.rs`).
- **`unsafe`.** Used for system calls (clone, signals, process groups) mostly in `crates/core/src/clone/`, `crates/git-shim/src/signals.rs` and the conformance harness. About 255 `SAFETY` comments sit next to the uses [measured: `grep -rn SAFETY crates --include='*.rs'` printed 255 lines against 272 lines containing `unsafe `, on 2026-12-08, so the habit is a comment at each use; whether any use lacks one is not checked]. `libc` is the one system dependency of `core`.
- **Dependencies.** `core` depends on `libc`, `serde_json`, `sha1`, `sha2` (dev: `tempfile`); see each `Cargo.toml`. Adding one is an owner-visible change (checklist 1.6).
- **Frozen files.** `crates/core/src/backend.rs` and `crates/core/src/types.rs` are frozen contracts; see the [charter](../swarm-charter.md).

## Not written here yet

Naming, module layout, logging in the daemon, panic policy and async runtime use are not recorded as rules. Add them when the owner or a reviewer states one.

See also: the [core tenets](core-tenets.md) and the [review checklist](review-checklist.md).
