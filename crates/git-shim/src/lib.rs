//! The scoped `git` shim (backlog item 1.6).
//!
//! A binary named `git` that sits ahead of the real one on an opted-in
//! launcher's `PATH`. It recognizes only the supported `worktree add` forms and
//! hands those to a [`dispatch::AddHandler`]. Everything else, and anything it
//! is unsure about, is executed unchanged by the pinned real Git before any
//! mutation. The shim is never installed anywhere by this crate.
//!
//! Standard library plus `libc` (signal handlers): it starts on every `git`
//! call of a launcher, and installs handlers only when a handler may run.

pub mod config;
pub mod dispatch;
pub mod entry;
pub mod guard;
pub mod parse;
pub mod signals;
