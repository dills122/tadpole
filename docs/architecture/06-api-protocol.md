# 06 · API and protocol (`tadpole/0`)

**In plain words.** The daemon talks to the menu-bar app and the command line in one fixed language, written down in one file (`api/schema.json`) with a worked example of every call and every error (`api/golden/`). The conversation is lines of JSON over a private local socket. The language is frozen: both sides test against the same files, so neither can quietly drift away from the other. Notifications from the daemon are only hints ("something changed"); the client always asks again for the facts.

## Purpose

Define the single contract between the daemon and its clients: transport, framing, the 15 methods, the 5 notifications, 18 error kinds, id rules and per-connection concurrency. Nothing in the contract carries file contents: payloads hold ids, paths Git already shows, and aggregate numbers.

## Where the code lives

- `api/schema.json`: JSON Schema (draft 2020-12 style) with `x-version` (`tadpole/0`), `x-methods` (params, result, method-specific errors), `x-notifications`, `x-transport-errors`, `x-errors` (code table) and `$defs` (about 60 shared types). **Frozen.**
- `api/golden/*.json`: 66 example files: the base request and response for each method (`<method>.request.json`, `<method>.response.json`), named request and response variants (`<method>.request.<variant>.json`, `<method>.response.<variant>.json`; the `settings.get` repo cases), method errors (`.error.<kind>.json`), notifications (`events.<name>.notification.json`) and transport errors (`rpc.error.*.json`). **Frozen.**
- `crates/daemon/src/server.rs` and `server/`: the Rust server (`API_VERSION`; `ErrorKind` in `error.rs`; `HANDLERS` and `handle_line` in `dispatch.rs`; `Hub` in `events.rs`; `serve_connection` in `connection.rs`).
- `crates/daemon/src/stub.rs`: `tadpole-stub`, answers every method from the golden files; also hosts the test that pins the schema and the golden files together.
- `crates/cli/src/client.rs`: the CLI's blocking client. `app/Sources/Client/`: the app's client (`DaemonClient`, `DaemonClient+Methods`, `UnixSocketConnection`, `LineFramer`, `RPC.swift`, `Models.swift`, `ConnectionState.swift`, `ConnectionLog.swift`; piece 10).
- Tests that read the contract: `crates/daemon/src/server/tests.rs`, `repos_tests.rs`, `removal_tests.rs`, `crates/daemon/src/coverage/tests.rs` (via `include_str!` of the schema), `crates/cli/tests/support/mod.rs`; Swift `GoldenDecodingTests`, `MethodContractTests`, `WireEnumPolicyTests`, `TestDaemon` (piece 13).

## Technology and patterns

- **JSON-RPC 2.0, newline-delimited, over a Unix domain socket.** One JSON object per line, UTF-8, no pretty printing; a request line may be at most 1 MiB (`MAX_LINE` in `server/connection.rs`). The app's reader caps a reply line at 16 MiB (`UnixSocketConnection.maxLineBytes` in `UnixSocketConnection.swift`). Chosen for: no port, no network exposure, filesystem permissions as authentication (the socket is `0600`, in a directory that is owned by the user and that nobody else can write to; the service creates it `0700`, and accepts an existing one that others can read), and trivial clients in Rust and Swift with no framework.
- **Versioned in every request.** Each request carries `"tadpole": "tadpole/0"` besides `"jsonrpc": "2.0"`. Any other value is answered with `unsupported_version` and `details: { supported, requested }`, so a new CLI against an old daemon (or the reverse) gets a clear refusal and changes nothing.
- **Additive within `tadpole/0` (ADR-1, #732).** Owner decision 2026-12-12 (Q1): the service may add response fields and values to advisory enums without a new tag; removing or renaming a field, or changing what one means, needs a new tag. The Swift app decodes advisory enums (`AttentionKind`, `DelegateReason`, `PendingReason`, `CoverageState`, `RegistryState`, `ResyncReason`) with `AdvisoryWireEnum` and `unrecognized(String)` (`Models.swift`), keeps safety-bearing enums strict, and treats new fields as optional (`StatusResult.delegations` is optional). An unreadable handshake answer is `DownReason.unreadableAnswer`, told apart from "not running" (`ConnectionState.swift`, `DaemonClient.swift`). [verified in Models.swift and the ADR-1 tests]
- **Schema first, golden files as the shared test.** The Rust daemon's tests validate its replies against the schema (dev-dependency `jsonschema`, used in `stub.rs` and the `server` tests) and compares against golden shapes; the Swift app decodes the same golden files with its real models. A drift on either side fails a test on that side.
- **Closed objects.** Almost every schema object sets `additionalProperties: false`, and the server rejects unknown parameters (`unknown_keys` returns `invalid_params` naming the field). The schema and golden files are frozen, so a field is not added by accident; ADR-1's additive response fields and advisory enum values are the deliberate exception within `tadpole/0` (piece 10).
- **Notifications are hints.** They carry ids and a strictly increasing `seq`, never state. Clients refetch.
- **Typed errors, never made-up success.** An error is `{ code, message, data: { kind, details? } }`. A method without a handler would answer `not_implemented`; all 15 now have one.

## Message shapes

Request:

```json
{ "jsonrpc": "2.0", "tadpole": "tadpole/0", "id": 5, "method": "repos.remove", "params": { "repo_id": "repo_a1b2c3" } }
```

Success: `{ "jsonrpc": "2.0", "id": 5, "result": { ... } }`. Error: `{ "jsonrpc": "2.0", "id": 5, "error": { "code": -32009, "message": "...", "data": { "kind": "low_space", "details": { ... } } } }`. Notification (no id): `{ "jsonrpc": "2.0", "method": "events.worktreeChanged", "params": { "subscription_id": "sub_01", "seq": 2, ... } }`.

**Request ids.** The client chooses an integer or a non-empty string. `handle_line` echoes it back. A request with no `id` (a JSON-RPC notification) gets no reply. An invalid `id` (empty string, float, object) makes the request invalid; the error echoes the id only if it was itself valid, else `null`. An invalid JSON line is `parse_error` with `id: null`.

**Order of checks in `handle_line`:** JSON parse, then the request shape (`jsonrpc` is `"2.0"`, `method` a string, `params` an object, `id` valid), then the `tadpole` member, then method lookup (`method_not_found`), then the handler (which validates its own params).

## Methods

| Group | Method | Purpose | Main errors |
|---|---|---|---|
| Repositories | `repos.list` | repositories with counts, plus volumes; optional `volume_id` filter | `registry_unavailable` |
| | `repos.enroll` | enroll the repository containing an absolute path (`already_enrolled`, `resolved_from`) | `not_a_repository`, `volume_unsupported` |
| | `repos.pause` | marker to `paused`; the shim passes everything to Git | `repo_not_found` |
| | `repos.resume` | reconcile then enable (`reconcile_started`) | `volume_unavailable` |
| | `repos.remove` | release the repository to plain Git; never touches a worktree (`released_worktrees`) | `busy`, `low_space` |
| Worktrees | `worktrees.list` | all worktrees of a repository with coverage, local changes, merge status, activity, cleanup group, space | `repo_not_found` |
| | `worktrees.inspect` | one worktree with a fresh look and `details` (local data counts) | `worktree_not_found` |
| Removal | `worktrees.remove` | remove one worktree; `dry_run` previews and keeps the review | `protected`, `changed` |
| | `worktrees.forceRemove` | force path; needs the typed `confirm_path`; separate from normal removal | `confirmation_mismatch` |
| Cleanup | `cleanup.candidates` | worktrees by group (`current`, `needs_review`, `ready_to_remove`) and a combined estimate | `invalid_params` |
| | `cleanup.remove` | remove selected `ready_to_remove` worktrees; `dry_run` first | `invalid_params` |
| Settings | `settings.get` | app settings, per-repository overrides, resolved values | `repo_not_found` |
| | `settings.set` | patch app settings and one repository override | `invalid_params`, `repo_not_found` |
| Diagnostics | `diagnostics.status` | API version, daemon (pid, uptime), socket path, registry state and schema version, volumes, counts by coverage, launchers, delegations, attention items | `registry_unavailable` |
| Events | `events.subscribe` | turn on notifications for this connection for topics | `invalid_params` |

Method names use dots and camelCase after the dot (`forceRemove`). The authoritative list is `HANDLERS` in `server/dispatch.rs` (a test pins it to `x-methods`).

**Settings keys** (schema `AppSettings`): `inactivity_days` (integer ≥ 1; default 14 in core, `DEFAULT_INACTIVITY_DAYS`), `launch_at_login`, `notifications { attention, cleanup }`, `low_space { mode: warn | decline, volume_minimums[] }`. Per-repository overrides: `inactivity_days` and `merge_target`.

## Events

`events.subscribe { topics: [...] }` with topics `repos`, `worktrees`, `attention`, `settings` (at least one, unique). The reply is `{ subscription_id, topics, seq: 0 }`. Notifications: `events.repoChanged`, `events.worktreeChanged` (with `change: added | updated | removed` and `fields` from `presence`, `coverage`, `local_changes`, `merge`, `activity`, `cleanup`, `space`), `events.attentionChanged` (the full current list), `events.settingsChanged`, and `events.resync`.

- Each subscription has its own `seq`, strictly increasing from 1. Events fired before the subscribe reply is queued are **held** so the reply always arrives first.
- Each connection has a bounded outbound queue (`DEFAULT_QUEUE` = 256). When it is full the event is **dropped but its `seq` is consumed**, so the client sees a gap. The next delivery is preceded by `events.resync { reason: "events_dropped" }`, which tells the client to refetch everything.
- Closing the connection unsubscribes. A disconnected subscriber is removed on the next publish.

## Error kinds

| Kind | Code | Typical cause |
|---|---|---|
| `parse_error` | -32700 | line is not valid UTF-8 JSON |
| `invalid_request` | -32600 | not JSON-RPC 2.0, bad id, or line over 1 MiB |
| `method_not_found` | -32601 | unknown method |
| `invalid_params` | -32602 | unknown key, wrong type; `details.field` names it |
| `internal_error` | -32603 | unexpected failure, including a marker that could not be written |
| `unsupported_version` | -32001 | `tadpole` member is not `tadpole/0` |
| `registry_unavailable` | -32002 | the SQLite registry cannot be read or written |
| `repo_not_found` | -32003 | unknown repository id |
| `worktree_not_found` | -32004 | unknown worktree id |
| `not_a_repository` | -32005 | path is not inside a Git repository |
| `volume_unsupported` | -32006 | volume cannot clone (not APFS, or a clone test failed) |
| `volume_unavailable` | -32007 | volume is offline |
| `busy` | -32008 | an operation is unfinished or a writer holds a worktree |
| `low_space` | -32009 | not enough free space, with `needed_bytes` and `available_bytes`; declared and golden-tested but not raised by any handler today (piece 08) |
| `protected` | -32010 | main checkout, locked worktree, or paused repository |
| `changed` | -32011 | the worktree is not what was reviewed, or is no longer known |
| `confirmation_mismatch` | -32012 | force-remove typed path is wrong |
| `not_implemented` | -32013 | a method with no handler (none today) |

`x-transport-errors` (`parse_error`, `invalid_request`, `method_not_found`, `unsupported_version`, `internal_error`, `not_implemented`) may follow any request. A test compares the `ErrorKind` table in `server/error.rs` with `x-errors`.

## Concurrency per connection

Added by the speed work (PR #319): within one connection, requests are normally answered **in the order asked**, but the six read-only methods `repos.list`, `worktrees.list`, `worktrees.inspect`, `cleanup.candidates`, `settings.get` and `diagnostics.status` run on their own `tadpole-read` threads, at most 8 at once (`MAX_CONCURRENT_READS`). A slow list therefore does not hold up a quick status behind it. Consequences clients must respect: **match replies to requests by `id`, never by order**; `events.subscribe` and every mutating method stay in line, so a mutation is never overtaken by a later request. If a ninth read arrives while 8 run, or a thread cannot be started, it is answered in line.

## Sequence: the app connects, subscribes and lists

```mermaid
sequenceDiagram
  autonumber
  participant App as Menu-bar app
  participant Sock as tadpole.sock
  participant Srv as Daemon server
  participant Reg as Registry
  participant Hub as Event hub
  App->>Sock: connect (path from Application Support)
  Srv->>Srv: reader and writer thread for this connection
  App->>Srv: diagnostics.status (id 1)
  Srv->>Reg: lock briefly, read counts
  Srv-->>App: result, attention items
  App->>Srv: events.subscribe topics repos worktrees attention (id 2)
  Srv->>Hub: add subscription, hold early events
  Srv-->>App: subscription_id, seq 0
  Hub-->>App: events now flow, seq 1, 2, ...
  App->>Srv: repos.list (id 3)
  App->>Srv: worktrees.list repo_a (id 4)
  Note over Srv: both are read-only, run side by side
  Srv-->>App: result for id 4 (cached looks, rows marked not looked at yet)
  Srv-->>App: result for id 3
  Hub-->>App: events.worktreeChanged fields coverage, space
  App->>Srv: worktrees.list repo_a (refetch after the hint)
  Srv-->>App: result with fresh looks
```

*The first reply for a never-looked-at worktree waits at most about a second (`FIRST_LOOK_WAIT`); after that rows are shown without a look and the look arrives later as an event (piece 07).*

## Freeze and change control

`api/schema.json`, `api/golden/*` and the core types they mirror are frozen contracts. They change only at a gate through an owner-approved change request ([swarm charter](../swarm-charter.md), section 4 rule 4; the one such change, D3c, is [documented](../gates/evidence/d3c-change-request.md)). Within `tadpole/0`, ADR-1 (#732, owner decision 2026-12-12) allows additive response fields and advisory enum values without a new tag; that change touched the Swift models and tests only, not `api/`. The CI rule is that a change under `api/` runs both the Rust and the Swift jobs because both read the files ([CI guide](../ci.md)). A wire value that has no schema field is not added: for example, "not measured" space is encoded as all-zero fields (piece 08), and the install dates travel to the CLI through a side file `epochs.json`, not the wire (piece 05).

**Two vocabularies.** The wire `PendingReason` is `busy_process`, `recent_change`, `awaiting_settle`, `permission_unknown`; the core enum is `WriterActive`, `Settling`, `IdleUnknown`, `OperationInProgress`. The daemon maps them in `server/repos/coverage.rs` (`WriterActive` is `busy_process`; `Settling` and `OperationInProgress` are `awaiting_settle`; `IdleUnknown` is `permission_unknown`); the wire value `recent_change` has no core source and is not produced by that mapping. [verified by reading the mapping]

## Failure behaviour

- Wrong version or unknown method: a typed error, nothing changed.
- A client that sends invalid JSON or an oversized line gets the error and, for an oversized line, is disconnected.
- A client that stops reading: events drop and `events.resync` follows; requests still answer as the queue drains.
- A daemon that is not running: clients fail to connect. The CLI says so and what to do (`tadpole service start`, piece 09); the app shows a connection banner and keeps polling (piece 10). An answer the app cannot decode is told apart from "not running" as `DownReason.unreadableAnswer` (`ConnectionState.swift`, `DaemonClient.swift`; ADR-1).
- A reply over 16 MiB: the app's `LineFramer` drops the line as it arrives, fails only the request it answered with `ClientError.replyTooLarge`, and keeps the connection up (`UnixSocketConnection.maxLineBytes`, `DaemonClient.swift`). The six read-only calls are cancellable in the app; calls that change something are never cancelled (piece 10).

## Not built yet

- No streaming of long operations (removal and cleanup are request and reply; `measured_reclaimed_bytes` is read after the fact).
- No review token in the schema: the daemon keeps dry-run reviews in memory and a daemon restart makes the user preview again (piece 08).
- No authentication beyond file permissions; no remote access (by design).
- No wire field for Tier B dependency counts, install dates or per-method timing; drafted change requests exist, none merged.
