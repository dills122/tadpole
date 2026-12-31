//! Enrolls, pauses, resumes and releases a repository, and tells the clients.
//!
//! **Marker ordering.** Pausing and removing write the `paused` marker first and change
//! the registry second, so a failure between the two leaves the shim on plain Git (the
//! safe side). Enrolling and resuming change the registry first and write `enabled`
//! second, for the same reason. Both steps are in one registry hold: otherwise a pause and
//! a resume that cross could leave `enabled` on a paused repository.
//!
//! A marker that cannot be written is an `internal_error` that says so; calling the same
//! method again repairs it. A Git directory that is gone needs no marker and is no error.
//! Enrolling a repository that is already registered writes the marker of its present
//! state, which may be `paused`.
//!
//! Enrolling and resuming run Git inside that hold, so every call that needs the registry
//! waits for it.
//!
//! `publish_repo` locks the registry itself, so it is called after the hold that made the change.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use tadpole_core::types::RepoId;

use super::view::repo_value;
use crate::enroll::{EnrollError, EnrollOutcome};
use crate::install_epoch;
use crate::marker::{self, Marker};
use crate::server::call::{id_with_prefix, unknown_keys, Call, Reply};
use crate::server::error::{ErrorKind, RpcError};
use crate::server::events::Topic;
use crate::server::{lock, Server};
use crate::volume::wire_id;

// ---------------------------------------------------------------------------
// Parameters and errors
// ---------------------------------------------------------------------------

fn repo_id_param(call: &Call<'_>) -> Result<RepoId, RpcError> {
    unknown_keys(call.params, &["repo_id"], "")?;
    match call.params.get("repo_id") {
        Some(Value::String(s)) if id_with_prefix(s, "repo_") => Ok(RepoId::new(s.clone())),
        _ => Err(RpcError::invalid_params("repo_id", "Needs a repo id.")),
    }
}

fn internal(message: &str) -> RpcError {
    RpcError::new(ErrorKind::InternalError, message)
}

fn map_enroll(e: EnrollError) -> RpcError {
    match e {
        EnrollError::NotARepository { path } => RpcError::new(
            ErrorKind::NotARepository,
            "That folder is not inside a Git repository.",
        )
        .with_details(json!({ "path": path.to_string_lossy() })),
        EnrollError::VolumeUnsupported { volume, .. } => RpcError::new(
            ErrorKind::VolumeUnsupported,
            "The volume is not APFS, so clones are not available.",
        )
        .with_details(json!({ "volume_id": wire_id(volume, None) })),
        // The contract has no kind for "could not tell"; it is reported as unsupported
        // with a message that says so. Nothing was enrolled.
        EnrollError::VolumeUnknown { volume } => RpcError::new(
            ErrorKind::VolumeUnsupported,
            "The volume could not be checked for clone support. Nothing was enrolled.",
        )
        .with_details(json!({ "volume_id": wire_id(volume, None) })),
        EnrollError::VolumeOffline => RpcError::new(
            ErrorKind::VolumeUnsupported,
            "The volume could not be read. Nothing was enrolled.",
        ),
        EnrollError::RepoNotFound { repo } => RpcError::repo_not_found(repo.as_str()),
        EnrollError::VolumeUnavailable {
            repo,
            volume,
            volume_uuid,
        } => RpcError::new(
            ErrorKind::VolumeUnavailable,
            "The repository volume is offline. Nothing was changed.",
        )
        .with_details(json!({
            "repo_id": repo.as_str(),
            "volume_id": wire_id(volume, volume_uuid),
        })),
        EnrollError::Registry(e) => RpcError::registry(e),
        other
        @ (EnrollError::Moved { .. } | EnrollError::NotMoved { .. } | EnrollError::Git(_)) => {
            eprintln!("tadpoled: enrollment error: {other}");
            internal("The repository could not be examined.")
        }
    }
}

/// Write the marker. A Git directory that is gone has nothing to protect and is skipped.
fn write_marker(common_dir: &Path, marker: Marker, then: &str) -> Result<(), RpcError> {
    match marker::write(common_dir, marker) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => {
            eprintln!("tadpoled: marker for {}: {e}", common_dir.display());
            Err(internal(&format!(
                "The repository marker could not be written. {then}"
            )))
        }
    }
}

const MARKER_RETRY: &str = "Worktree creation stays on plain Git. Try again.";
const MARKER_UNCHANGED: &str = "Nothing was changed.";

impl Server {
    fn publish_repo(&self, change: &str, repo: &RepoId) {
        // A repository added or released changes the dates the CLI shows.
        self.export_epochs();
        // Every repos.* call that changes a repository also asks for a coverage pass.
        if change != "removed" {
            self.hint_repo(repo);
        }
        lock(&self.hub).publish(
            Topic::Repos,
            "events.repoChanged",
            &json!({ "change": change, "repo_id": repo.as_str() }),
        );
        // Removing a repository, or a moved one coming back, changes the attention list.
        self.refresh_attention();
    }

    /// Rewrite the read-only dates file the CLI reads ([`install_epoch::export`]), if this
    /// server was given a place for it. Never with the registry locked by the caller.
    pub fn export_epochs(&self) {
        let Some(path) = &self.epochs_file else {
            return;
        };
        if let Err(e) = install_epoch::export(&self.registry(), path) {
            eprintln!("tadpoled: dates file: {e}");
        }
    }

    /// Write the marker of every registered repository from its registry state. Run at
    /// startup so a rebuilt registry (repositories paused) turns the shim off for them,
    /// and a lost marker is restored. Failures are logged and counted, not fatal.
    pub fn sync_markers(&self) -> usize {
        let reg = self.registry();
        let Ok(repos) = reg.repos() else {
            eprintln!("tadpoled: marker sync skipped: registry unavailable");
            return 0;
        };
        let mut failed = 0;
        for repo in repos {
            if let Err(e) = marker::write(&repo.common_dir, repo.management.into()) {
                if e.kind() != std::io::ErrorKind::NotFound {
                    eprintln!("tadpoled: marker for {}: {e}", repo.common_dir.display());
                    failed += 1;
                }
            }
        }
        failed
    }

    // ---- repos.enroll -------------------------------------------------------

    pub(in crate::server) fn repos_enroll(&self, call: &Call<'_>) -> Result<Reply, RpcError> {
        unknown_keys(call.params, &["path"], "")?;
        let path = match call.params.get("path") {
            Some(Value::String(s)) if s.starts_with('/') => PathBuf::from(s),
            _ => return Err(RpcError::invalid_params("path", "Needs an absolute path.")),
        };
        // The registry change commits inside `enroll`. Whatever happens after it (the
        // marker, building the reply), the change event is published, so a subscriber
        // sees the repository even when the caller is told to try again.
        let (result, event): (Result<Value, RpcError>, _) = {
            let mut reg = self.registry();
            match self.enroller.enroll(&mut reg, &path).map_err(map_enroll)? {
                EnrollOutcome::Enrolled {
                    repo,
                    resolved_from,
                } => {
                    let reply = write_marker(&repo.common_dir, Marker::Enabled, MARKER_RETRY)
                        .map(|()| {
                            // Read the worktrees now, not on the next pass: a returning
                            // repository's own worktrees are managed and the main checkout
                            // is unmanaged from the first answer (#208 m2, m6).
                            if let Err(e) = self.enroller.settle(&mut reg, &repo.id) {
                                eprintln!("tadpoled: first read of {}: {e}", repo.id.as_str());
                            }
                        })
                        .and_then(|()| repo_value(&reg, &repo))
                        .map(|view| {
                            let from = resolved_from.map(|p| p.to_string_lossy().into_owned());
                            json!({"repo": view, "already_enrolled": false, "resolved_from": from})
                        });
                    (reply, Some(("added", repo.id)))
                }
                EnrollOutcome::AlreadyEnrolled {
                    repo,
                    resolved_from,
                } => {
                    // Calling enroll again repairs a missing or stale marker.
                    let reply = write_marker(
                        &repo.common_dir,
                        repo.management.into(),
                        MARKER_RETRY,
                    )
                    .and_then(|()| repo_value(&reg, &repo))
                    .map(|view| {
                        let from = resolved_from.map(|p| p.to_string_lossy().into_owned());
                        json!({"repo": view, "already_enrolled": true, "resolved_from": from})
                    });
                    (reply, None)
                }
                // The repository already has an entry and is flagged moved. Nothing new
                // is enrolled; the entry is returned as it is, with the asked path.
                EnrollOutcome::MovedCandidate { existing, .. } => {
                    let reply = repo_value(&reg, &existing).map(|view| {
                        json!({
                            "repo": view,
                            "already_enrolled": true,
                            "resolved_from": path.to_string_lossy(),
                        })
                    });
                    (reply, Some(("updated", existing.id)))
                }
            }
        };
        if let Some((change, id)) = event {
            self.publish_repo(change, &id);
        }
        // The counts need a look at each worktree, so they are added with no lock held.
        result
            .and_then(|mut reply| {
                self.fill_review_counts(&mut reply["repo"])?;
                Ok(reply)
            })
            .map(Reply::ok)
    }

    // ---- repos.pause --------------------------------------------------------

    pub(in crate::server) fn repos_pause(&self, call: &Call<'_>) -> Result<Reply, RpcError> {
        let id = repo_id_param(call)?;
        let view = {
            let mut reg = self.registry();
            let repo = reg
                .repo(&id)?
                .ok_or_else(|| RpcError::repo_not_found(id.as_str()))?;
            // Marker first: if it cannot be written the repository stays as it was.
            write_marker(&repo.common_dir, Marker::Paused, MARKER_UNCHANGED)?;
            let repo = self.enroller.pause(&mut reg, &id).map_err(map_enroll)?;
            self.drop_looks(&id);
            repo_value(&reg, &repo)?
        };
        self.publish_repo("updated", &id);
        let mut view = view;
        self.fill_review_counts(&mut view)?;
        Ok(Reply::ok(json!({ "repo": view })))
    }

    // ---- repos.resume -------------------------------------------------------

    pub(in crate::server) fn repos_resume(&self, call: &Call<'_>) -> Result<Reply, RpcError> {
        let id = repo_id_param(call)?;
        // As in enroll: once the registry has changed, the event goes out even if the
        // marker write or the reply fails.
        let view: Result<Value, RpcError> = {
            let mut reg = self.registry();
            match self.enroller.resume(&mut reg, &id) {
                Ok(out) => write_marker(&out.repo.common_dir, Marker::Enabled, MARKER_RETRY)
                    .and_then(|()| repo_value(&reg, &out.repo))
                    .map(|repo| json!({"repo": repo, "reconcile_started": true})),
                // The path is gone on a mounted volume: it is flagged moved and stays
                // paused. Not an error; nothing was reconciled.
                Err(EnrollError::Moved { .. }) => reg
                    .repo(&id)?
                    .ok_or_else(|| RpcError::repo_not_found(id.as_str()))
                    .and_then(|repo| repo_value(&reg, &repo))
                    .map(|repo| json!({"repo": repo, "reconcile_started": false})),
                Err(e) => return Err(map_enroll(e)),
            }
        };
        self.publish_repo("updated", &id);
        view.and_then(|mut reply| {
            self.fill_review_counts(&mut reply["repo"])?;
            Ok(reply)
        })
        .map(Reply::ok)
    }

    // ---- repos.remove -------------------------------------------------------

    /// Deregister a repository through `leave::leave` (item 2.9). Worktrees, branches and
    /// files stay exactly where they are; only the registry rows go. The marker is set to
    /// `paused`, never deleted. Refused with `busy` (nothing changed) while a creation is
    /// unfinished or a worktree is held. The schema has no purge flag, so Tadpole's own
    /// state directory is never purged here.
    pub(in crate::server) fn repos_remove(&self, call: &Call<'_>) -> Result<Reply, RpcError> {
        use crate::leave::{self, LeaveError};
        let id = repo_id_param(call)?;
        let released = {
            let mut reg = self.registry();
            let rows = reg.worktrees(&id)?;
            match leave::leave(&mut reg, &id, false) {
                Ok(left) => {
                    self.drop_looks(&id);
                    left.released_worktrees
                }
                Err(LeaveError::NotFound(_)) => return Err(RpcError::repo_not_found(id.as_str())),
                Err(LeaveError::Busy(why)) => {
                    let paths: Vec<&Path> =
                        why.iter()
                            .filter_map(|b| match b {
                                leave::Busy::WriterActive(p)
                                | leave::Busy::OperationInProgress(p) => Some(p.as_path()),
                                leave::Busy::CreationUnfinished => None,
                            })
                            .collect();
                    let ids: Vec<&str> = rows
                        .iter()
                        .filter(|w| paths.contains(&w.path.as_path()))
                        .map(|w| w.id.as_str())
                        .collect();
                    return Err(RpcError::new(
                        ErrorKind::Busy,
                        "A worktree is busy. The repository stays registered.",
                    )
                    .with_details(json!({ "repo_id": id.as_str(), "worktree_ids": ids })));
                }
                Err(LeaveError::Marker(e)) => {
                    eprintln!("tadpoled: marker for repository {}: {e}", id.as_str());
                    return Err(internal(&format!(
                        "The repository marker could not be written. {MARKER_UNCHANGED}"
                    )));
                }
                Err(LeaveError::Registry(e)) => return Err(e.into()),
                // Not reachable: no purge is asked for.
                Err(e @ LeaveError::PurgeBlocked(_)) => {
                    eprintln!("tadpoled: release: {e}");
                    return Err(internal("The repository could not be released."));
                }
            }
        };
        self.publish_repo("removed", &id);
        Ok(Reply::ok(
            json!({ "repo_id": id.as_str(), "released_worktrees": released }),
        ))
    }
}
