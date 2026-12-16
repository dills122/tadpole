//! The scoped `git` shim (backlog item 1.6).
//!
//! A binary named `git` that sits ahead of the real one on an opted-in
//! launcher's `PATH`. It recognizes only the supported `worktree add` forms and
//! hands those to a [`dispatch::AddHandler`]. Everything else, and anything it
//! is unsure about, is executed unchanged by the pinned real Git before any
//! mutation. The shim is never installed anywhere by this crate.
//!
//! It starts on every `git` call of a launcher, so it does little before the
//! decision: signal handlers are installed only when a handler may run, and a
//! repository's enabled marker (`handler`) is read only for a supported form.
//! Creation in an enabled repository is `handler::CloneHandler` (item 1.6b),
//! which calls the clone backend of `tadpole-core` in-process.

pub mod config;
pub mod deps_hook;
pub mod dispatch;
pub mod entry;
pub mod fallback;
pub mod guard;
pub mod handler;
mod injected;
pub mod parse;
pub mod report;
pub mod signals;
pub mod spool;
