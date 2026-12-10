# Rust Steering

## Scope And Enforcement

Use this guidance for Rust crates and workspaces under the repository root (`crates/`; `vfs/` remains parked).

Project instructions and dated owner decisions take precedence. This is adapted from AI Central;
see [provenance and conflicts](../AI-CENTRAL.md). No rule here authorizes frozen-file edits,
new tooling, installs, benchmarks, new PR CI jobs or work in the parked VFS track.

The words **must**, **do not**, and **never** describe default requirements. Exceptions require a
documented reason, narrow scope, and a regression guard. Do not relax compiler, lint, test, safety,
or supply-chain gates merely to make a change pass.

## Toolchain, Cargo, And Reproducibility

- Declare the Rust edition and supported toolchain or MSRV explicitly.
- Pin repository development toolchains with `rust-toolchain.toml` when reproducibility requires it.
- Follow the existing supported toolchain policy; do not add an MSRV matrix or CI jobs for this template.
- Commit `Cargo.lock` for applications, binaries, and top-level workspaces. CI must use `--locked` or
  `--frozen` where network access is intentionally disabled.
- Centralize shared package metadata, dependencies, and lints in workspace tables and explicitly
  inherit them in members.
- Use the resolver appropriate to the declared edition and workspace policy.
- Do not use wildcard versions, unpinned Git revisions, mutable branches, or undocumented path
  overrides in release builds.
- Keep build scripts and procedural macros deterministic. Declare rerun inputs and do not perform
  hidden network access.
- Treat generated sources as outputs: change their source or generator, regenerate, and verify drift.

## Formatting, Lints, And Documentation

- `cargo fmt --check` must pass for all project-owned Rust source.
- `cargo clippy --workspace --all-targets` must pass with warnings denied.
- Enable `clippy::all`; consider `clippy::pedantic` deliberately. Never enable the entire
  `clippy::restriction` group—select individual restriction lints with documented intent.
- Configure workspace lints in `Cargo.toml` so local and CI behavior match.
- Lint allowances must be narrow and include a reason. Do not add crate-wide `allow` attributes to
  land a feature.
- Public items must have useful rustdoc when the crate exposes a supported API.
- Documentation examples must compile as doctests unless explicitly marked otherwise with a reason.
- Remove dead code and obsolete feature gates; do not retain commented-out implementations.

## Modules, Visibility, And DRY

- Keep module responsibilities cohesive and dependency direction explicit.
- Keep exports narrow. Default cross-module implementation details to `pub(crate)` and local details
  to private visibility.
- Do not expose dependency types, mutable internals, or synchronization primitives through a public
  API without making them part of the intentional compatibility contract.
- Avoid catch-all `utils`, `helpers`, or `common` modules with unrelated behavior.
- Separate pure computation and policy from I/O, serialization, persistence, UI, FFI, and runtime
  adapters.
- Reuse an existing parser, codec, validator, retry loop, client, or error mapping before adding a
  parallel implementation.
- Extract shared code when behavior and invariants are genuinely identical and copies could drift;
  do not add a generic abstraction solely to remove similar syntax.
- Remove obsolete implementations after migration. One behavior must have one authoritative path.
- Keep macros small and inspectable. Prefer functions and traits when compile-time generation adds no
  concrete value.

## Ownership And API Design

- Express ownership honestly. Do not add cloning, reference counting, interior mutability, or global
  state merely to bypass a design problem.
- Avoid unnecessary `clone`, `to_owned`, allocation, and collection materialization in hot or repeated
  paths; keep them when they make non-hot ownership clearer.
- Use newtypes for identifiers, units, validated values, or capabilities when they prevent invalid
  combinations.
- Use enums for closed states and make impossible states unrepresentable where doing so remains clear.
- Mark important returned values `#[must_use]` or use a type already carrying that contract.
- Implement standard conversion and borrowing traits consistently; do not invent parallel conversion
  naming when `From`, `TryFrom`, `AsRef`, or `Borrow` expresses the contract.
- Avoid panicking index operations when bounds are not proven. Prefer checked access at untrusted or
  data-dependent boundaries.
- Keep public trait bounds and generic parameters no broader than required.
- Review public API changes for SemVer compatibility, including feature and trait-implementation
  changes that may break downstream code.

## Errors And Failure Semantics

- Return `Result` for recoverable failure and `Option` only for expected absence.
- Use structured error types with stable variants at library boundaries and preserve error sources.
- Add context at boundaries where it helps diagnose the failed operation without exposing secrets.
- Do not use strings as programmatic error classifications.
- `unwrap`, `expect`, `panic!`, `todo!`, and `unimplemented!` are prohibited in production paths that
  can be reached through input, I/O, configuration, concurrency, or ordinary runtime state.
- A remaining panic must represent a locally proven invariant and include enough context to audit the
  proof. Tests may use panic assertions deliberately.
- Do not silently discard `Result`, partial-write, close, flush, join, or shutdown failures.
- Keep internal rich errors until the adapter responsible for mapping them to a stable external form.

## Unsafe Rust, FFI, And Native Boundaries

- Follow the existing unsafe-code policy; the APFS/FFI implementation requires audited unsafe boundaries.
- If unsafe code is required, keep each block minimal and place a `SAFETY:` comment immediately next
  to it explaining every invariant used to discharge the proof obligation.
- Enable `unsafe_op_in_unsafe_fn`; an unsafe function body is not an implicit justification.
- Every `unsafe fn` and unsafe trait must document its caller or implementer obligations in a
  `# Safety` section.
- Wrap FFI behind a small safe API that validates pointers, lengths, ownership, lifetimes, threading,
  encodings, and error conventions.
- Use explicit `repr` attributes only where an external layout contract requires them and test that
  contract on supported targets.
- Do not unwind across FFI boundaries unless the ABI explicitly supports it and the behavior is
  tested.
- Unsafe changes require targeted tests and, when applicable, Miri, sanitizer, or platform-specific
  validation.

## Untrusted Input And Resource Bounds

- Validate lengths, ranges, encodings, variants, and structural limits before indexing, allocating,
  recursing, converting, or mutating durable state.
- Use checked arithmetic when overflow changes correctness or safety; use saturating/wrapping
  arithmetic only when that behavior is the documented contract.
- Bound payloads, decoded output, recursion, decompression ratios, redirects, retries, queues,
  collections, tasks, and process output.
- Reject malformed or oversized input deterministically. Do not silently truncate semantic data.
- Treat partial reads/writes, interrupted operations, unknown variants, and invalid encodings as
  normal failure cases to test.
- Normalize and constrain filesystem paths when input can influence them.
- Keep secrets out of errors, debug output, traces, fixtures, and serialized snapshots.
- Avoid deserializing directly into privileged or side-effecting types; validate before use.

## Concurrency, Async, And I/O

- Do not introduce or replace an async runtime incidentally.
- Every spawned task or thread must have a lifecycle owner, failure policy, and shutdown behavior.
- Bound task creation, worker pools, channels, retries, and buffered work.
- Keep blocking work off async executors through the runtime's documented blocking boundary.
- Do not hold synchronous lock guards across `.await`.
- Prefer message passing, ownership transfer, or immutable snapshots over shared mutable state when
  they simplify correctness.
- Treat cancellation as a normal path and make cleanup safe if a future is dropped at any await point.
- Apply explicit timeouts to external I/O and make retry safety and backoff observable.
- Never add `unsafe impl Send` or `unsafe impl Sync` without a documented proof and concurrency tests.
- Close files, sockets, child processes, temporary data, and runtime handles on every exit path.

## Dependencies, Features, And Supply Chain

- Add a crate only after checking the standard library and existing workspace dependencies.
- Keep default features intentional and dependency features minimal.
- Cargo features must be additive and safe to combine. Avoid mutually exclusive features; if they
  cannot be avoided, detect invalid combinations at compile time and test them.
- Review build dependencies and procedural macros as executable code with host access.
- Commit manifest and lock changes together and inspect duplicate versions and feature activation
  with `cargo tree` when dependency shape changes.
- Use the existing dependency-policy checks; do not add PR CI jobs. The owner placed cargo-deny in the nightly lane.
- Do not suppress an advisory without a scoped rationale, affected-version analysis, owner, and
  review/removal condition.

## Performance And Efficiency

- Use existing evidence for performance-sensitive changes; new benchmarks need a separately authorized task.
- Choose algorithms and data structures with bounded, understood time and memory behavior.
- Avoid repeated allocation, copying, parsing, hashing, and lock acquisition in measured hot paths.
- Stream or iterate over large data instead of collecting it eagerly when ownership permits.
- Preallocate only from trusted or bounded size information.
- Caches must define keys, invalidation, synchronization, and memory bounds.
- Preserve clarity unless profiling demonstrates that a less direct implementation is necessary.

## Testing And Quality Gates

Test behavior first, including normal paths and safety refusals, against plain Git or the written
contract. Use deterministic disposable fixtures. Target malformed input and unsafe invariants
when relevant to the task; do not start speculative fuzzing, feature matrices or new CI lanes.

## Verification

Run `scripts/check.sh fast` and focused tests for the changed crate. The
[project testing gates](testing-quality-gates-steering.md) control scope and cost.
Report exact commands and results, including checks that could not run.
