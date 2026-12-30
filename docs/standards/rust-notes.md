# Rust notes (stub)

**STATUS: DRAFT FOR OWNER APPROVAL. Brief, grow later.** This file only lists conventions that can be read from the Rust code today. It invents no rules, except in [Splitting a file](#splitting-a-file), which the owner asked for. Where something is a habit and not a rule, it says so.

Layout: a Cargo workspace of five crates (`crates/core`, `daemon`, `cli`, `git-shim`, `conformance`) in the root `Cargo.toml`. The compiler is pinned in `rust-toolchain.toml` (`channel = "1.97.1"`, with `rustfmt` and `clippy`).

## What the code does now

- **Lints.** The workspace sets `unsafe_op_in_unsafe_fn = "warn"` and `clippy::all = warn` (`Cargo.toml`, `[workspace.lints]`); each crate opts in with `[lints] workspace = true`. `scripts/check.sh` runs `cargo fmt --check` and `cargo clippy ... -D warnings`, so a warning fails the check.
- **Errors.** Hand-written error enums with plain-language text, no `thiserror` or `anyhow` dependency in any `Cargo.toml` [measured: grep]. The CLI has one `CliError` with a documented exit code per kind (`crates/cli/src/error.rs`: 0 ok, 1 failure, 2 usage, 3 not running, 4 refused, 5 attention). The conformance harness has its own `OracleError` with `Display` and `Error` impls (`crates/conformance/src/oracle.rs`).
- **Journaling.** An operation writes an `Intent` line, flushed, before the step it announces, then a `Done` line. The file journal at `<common>/tadpole/journal.log` and the op records are the authority; the daemon's SQLite table is a mirror (`crates/core/src/clone/journal.rs`, module docs). Recovery reads the journal (`crates/core/src/clone/recovery.rs`).
- **Test oracle.** Plain Git is the oracle: the conformance crate captures what plain Git does and compares (`crates/conformance/src/oracle.rs`, `parity.rs`). Tests are tiered (fast, clone, extended) in `scripts/ci-tiers.txt`; `scripts/check.sh tiers` checks every test is in exactly one tier.
- **Fail open.** The shim falls through to the next real `git` when its pin is lost (`crates/git-shim/src/fallback.rs`, `entry.rs`).
- **`unsafe`.** Used for system calls (clone, signals, process groups) mostly in `crates/core/src/clone/`, `crates/git-shim/src/signals.rs` and the conformance harness. About 255 `SAFETY` comments sit next to the uses [measured: `grep -rn SAFETY crates --include='*.rs'` printed 255 lines against 272 lines containing `unsafe `, on 2026-12-08, so the habit is a comment at each use; whether any use lacks one is not checked]. `libc` is the one system dependency of `core`.
- **Dependencies.** `core` depends on `libc`, `serde_json`, `sha1`, `sha2` (dev: `tempfile`); see each `Cargo.toml`. Adding one is an owner-visible change (checklist 1.6).
- **Frozen files.** `crates/core/src/backend.rs` and `crates/core/src/types.rs` are frozen contracts; see the [charter](../swarm-charter.md).

## Splitting a file

**Owner's direction, 2026-12-30:** break up the very large files so the code is easier to maintain. The rules below are how that work is done. Unlike the rest of this page, they are rules and not a record of habits.

1. **Split by job, not by length.** You can name the one job of a module in a short phrase. It keeps the state and constants of that job to itself. A module that exposes a lot and hides little is cut in the wrong place.
2. **Move first, change later.** The first commit only moves code: no change to behaviour, names, signatures, log or journal text, or the order of steps. Only imports, module lines and visibility differ. Prove it by comparing every item before and after, and the list of test names. Moving and changing in one step hides the change ([Google's guide to small changes](https://google.github.io/eng-practices/review/developer/small-cls.html)).
3. **Dependencies go one way.** Plain types and pure rules at the bottom, then file and Git helpers, then the operations that use them. No cycles between the new modules.
4. **Keep visibility as narrow as it will go.** Private first, then `pub(super)`, then the nearest parent that needs it. The original file stays at its path, stays thin, and re-exports by name only what callers outside already use. No glob re-exports. The [rust-analyzer style guide](https://rust-analyzer.github.io/book/contributing/style.html) is wary of new `pub` items and re-exports for the same reason.
5. **Size is a hint, not a limit.** A few hundred lines of production code is comfortable to read. A module that grows well past that should have a reason, and a small one is fine when it hides one rule. Never cut something that belongs together to reach a number.
6. **Tests come along unharmed.** None is deleted, weakened or renamed. A test's module path is part of its name in `scripts/ci-tiers.txt`, so moving a test between modules renames it. Keep a large test module in its own file, not inline, so that editing tests does not rebuild the library ([matklad](https://matklad.github.io/2021/02/27/delete-cargo-integration-tests.html)).
7. **Long functions and repeated code are later, separate steps.** List them while you split. Merge two pieces only when they change for the same reason; a little repetition costs less than [the wrong abstraction](https://sandimetz.com/blog/2016/1/20/the-wrong-abstraction).

Worked example: [`clone/backend.rs`](../../crates/core/src/clone/backend.rs) and the modules under it.

## Not written here yet

Naming, logging in the daemon, panic policy and async runtime use are not recorded as rules. Add them when the owner or a reviewer states one.

See also: the [core tenets](core-tenets.md) and the [review checklist](review-checklist.md).
