//! Collection of worktrees that left Git (backlog item 5.4; scenarios S10 and S12, review
//! focus 4 and 5), and the E13 lock for worktrees on removable volumes.
//!
//! When a worktree is removed outside Tadpole (`git worktree remove`, an editor, a
//! shell), Tadpole's own bookkeeping for it becomes unused. This module decides **when
//! that is certain enough to collect it** and collects only that. It sits next to the
//! removal engine ([`crate::remove`], item 5.1), which removes worktrees on the user's
//! request; this module never removes one.
//!
//! # What is collected
//!
//! Only data Tadpole owns and nothing else uses: the registry's pending-adoption entry
//! for the path ([`Registry::resolve_pending_adoption`]). The registry's worktree row is
//! dropped by the reconcile pass (item 2.4) under its own volume checks; this module
//! leaves it alone. Never collected: a directory, a branch, a ref, a lock the user set,
//! the conflict copies and kept originals under `<common>/tadpole`.
//!
//! # Rules
//!
//! - **Git decides, the disk confirms.** Every call re-reads `git worktree list` and the
//!   path. Nothing from the registry, a preview or an earlier call is trusted.
//! - **A volume that is not mounted is never deletion.** `Keep::VolumeOffline`. Git's
//!   listing says nothing about a worktree whose volume is away, and the path of an
//!   unmounted volume reads as missing.
//! - **A registration that vanished while the path is missing is not deletion by anyone**
//!   (E13, `docs/gates/evidence/e13.md`, section 5 rule 6). Git's own `prune` or `gc`
//!   removes the registration of a missing path, immediately for `prune` and, for an idle
//!   worktree, at the next `gc`. On a removable or network volume that is the likely
//!   cause, so the verdict is `Keep::RegistrationLost`: nothing is collected, and the
//!   caller reports Missing or Unknown and keeps the branch and the registry record. On
//!   an internal volume, which cannot vanish, a missing directory with no registration is
//!   a removal someone chose, and it is [`Verdict::Collectable`].
//! - **A directory that is still there is user data.** A registration Git dropped while
//!   the directory remains is `Keep::DirectoryRemains`; it is never touched.
//! - **No Git write in the collection path.** Nothing here runs `git worktree prune` or
//!   `remove`, and nothing is forced ([`lock_args`] and [`unlock_args`] are the only
//!   Git writes in this file, and a test pins them).
//!
//! # The lock (E13 recommendation, section 5)
//!
//! [`Collector::guard`] locks a worktree on a removable or network volume so Git's prune
//! cannot drop its registration (and its staged index) while the volume is away. It works
//! on a missing path as long as Git still lists the worktree.
//!
//! - Internal volumes and the primary checkout are never locked.
//! - The lock is taken only when Git shows none. A user's lock is left as it is
//!   ([`Guarded::UserLocked`]) and is never unlocked by Tadpole.
//! - Tadpole's lock carries the reason [`LOCK_REASON`]. [`Collector::unlock_own`] removes
//!   a lock only if its reason starts with that text. The removal paths call it before
//!   [`crate::remove`], which refuses locked worktrees.
//! - A lock is not a write guard (E13 section 4.3). It is not used for busy checks.
//!
//! # Known limits
//!
//! - The caller says whether the volume is removable and mounted ([`Volume`]). No volume
//!   kind probe exists yet; until it does, a caller that cannot tell must pass
//!   [`VolumeKind::Removable`], which collects nothing for a missing path.
//! - A lock does not stop a registration Git already pruned. A worktree pruned before it
//!   was locked is `Keep::RegistrationLost` and cannot be restored (E13 section 3).
//! - Plain `git worktree remove` of a locked worktree is refused by Git ("cannot remove
//!   a locked working tree"), so a user needs `unlock` or `-f -f` first.
//! - Only Apple Git 2.50.1 was measured by E13 [measured]; other versions [unverified].

// The reading half is served (`server/live.rs`). The removable-volume lock half (`guard`,
// `unlock_own`, `Guarded`, `Released`, `Lock`, `LOCK_REASON`, `is_own_lock_reason` and the
// lock argument helpers) has no caller outside tests: no RPC method or reconcile pass takes
// a lock. Kept for the lock design (E13 section 5), not deleted. Each of those items
// carries its own `allow(dead_code)`, so the compiler still watches the rest of the module.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use tadpole_core::git::{Git, Marker, Worktree, REPO_ENV_VARS};
use tadpole_core::types::RepoId;

use crate::registry::{Registry, RegistryError};

/// The reason on every lock Tadpole takes. Only a lock whose reason starts with this is
/// ever removed by Tadpole.
#[allow(dead_code)] // Lock half: tests only (see the note above).
pub const LOCK_REASON: &str = "tadpole: removable volume";

/// The reason an old build wrote into Git's own lock file. Such a lock is still ours to
/// recognise and remove; nothing writes this reason any more (R1 change request 1.7).
#[allow(dead_code)] // Lock half: tests only (see the note above).
const LEGACY_LOCK_REASON: &str = "treepool: removable volume"; // legacy-name: locks taken before the rename

/// Whether a lock reason is one Tadpole wrote (now or before the rename).
#[allow(dead_code)] // Lock half: tests only (see the note above).
pub(crate) fn is_own_lock_reason(reason: &str) -> bool {
    reason.starts_with(LOCK_REASON) || reason.starts_with(LEGACY_LOCK_REASON)
}

/// Most characters of Git's stderr kept in a failure.
#[allow(dead_code)] // Lock half: tests only (see the note above).
const DETAIL_MAX: usize = 300;

/// What kind of volume a worktree is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VolumeKind {
    /// The boot volume or another internal one. It cannot vanish.
    Internal,
    /// Removable or network. It can be unmounted under a worktree.
    Removable,
}

/// The caller's observation of the worktree's volume.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Volume {
    pub kind: VolumeKind,
    /// The volume is demonstrably mounted now.
    pub mounted: bool,
}

/// Which worktree to look at.
#[derive(Debug, Clone, Copy)]
pub struct Request<'a> {
    /// The repository's primary checkout. Git runs here, never inside the worktree.
    pub repo_dir: &'a Path,
    /// The linked worktree.
    pub worktree: &'a Path,
    pub volume: Volume,
}

/// Why nothing may be collected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Keep {
    /// Git cannot answer, so nothing is known.
    GitUnreadable(String),
    /// Git still lists the worktree (its directory may be present or missing).
    StillRegistered,
    /// The volume is not mounted: a missing path says nothing.
    VolumeOffline,
    /// The path cannot be read (permissions, a parent that is gone, not a directory
    /// where one was).
    PathUnreadable,
    /// Git no longer lists it but the directory is there. User data, never touched.
    DirectoryRemains,
    /// Git no longer lists it, the path is missing and the volume can vanish. Git's
    /// prune is the likely cause (E13). Not deletion by anyone.
    RegistrationLost,
}

/// What a fresh look found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Git does not list it, the directory is missing, the volume is internal and mounted:
    /// an external removal. Tadpole's own data for it may be collected.
    Collectable,
    Keep(Keep),
}

/// The result of [`Collector::collect`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Collected {
    Collected {
        /// A pending-adoption entry for the path existed and was dropped.
        pending_adoption: bool,
    },
    Kept(Keep),
}

/// The result of [`Collector::guard`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(dead_code)] // Lock half: tests only (see the note above).
pub enum Guarded {
    /// Internal volume, or the primary checkout: no lock is wanted.
    NotNeeded,
    /// Tadpole locked it just now.
    Locked,
    /// Tadpole's lock was already there.
    AlreadyLocked,
    /// Someone else's lock. Left as it is; Tadpole records "user-locked".
    UserLocked(Option<String>),
    /// Git does not list the path, so there is nothing to lock.
    NotRegistered,
    /// Git could not list the worktrees, lock it, or confirm the lock.
    Failed(String),
}

/// The result of [`Collector::unlock_own`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(dead_code)] // Lock half: tests only (see the note above).
pub enum Released {
    Unlocked,
    NotLocked,
    /// A lock that is not Tadpole's. Never removed.
    UserLock(Option<String>),
    NotRegistered,
    Failed(String),
}

/// Whose lock a worktree carries.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(dead_code)] // Lock half: tests only (see the note above).
enum Lock {
    None,
    Tadpole,
    User(Option<String>),
}

/// The collection and lock engine.
pub struct Collector {
    git: Git,
    /// `Some` when Git runs with a scrubbed environment and this `HOME`.
    #[allow(dead_code)] // Lock half: tests only (see the note above).
    git_home: Option<PathBuf>,
}

impl Collector {
    /// Git with the caller's environment minus repository-selecting variables.
    pub fn inherit() -> Self {
        Self {
            git: Git::new(),
            git_home: None,
        }
    }

    /// Git with a scrubbed environment: no global or system config, `HOME=home`.
    #[allow(dead_code)] // Lock half: tests only (see the note above).
    pub fn scrubbed(home: impl Into<PathBuf>) -> Self {
        let home = home.into();
        Self {
            git: Git::new().scrubbed(home.clone()),
            git_home: Some(home),
        }
    }

    /// A fresh, read-only look: may Tadpole's data for this worktree be collected?
    pub fn assess(&self, req: &Request<'_>) -> Verdict {
        let list = match self.git.worktree_list(req.repo_dir) {
            Ok(list) => list,
            Err(e) => return Verdict::Keep(Keep::GitUnreadable(e.to_string())),
        };
        if find(&list, req.worktree).is_some() {
            return Verdict::Keep(Keep::StillRegistered);
        }
        if !req.volume.mounted {
            return Verdict::Keep(Keep::VolumeOffline);
        }
        match fs::symlink_metadata(req.worktree) {
            Ok(_) => Verdict::Keep(Keep::DirectoryRemains),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                // A missing path counts only if the place it was in is readable: a parent
                // that is gone too is an unmount, not a removal.
                let parent_ok = req
                    .worktree
                    .parent()
                    .is_some_and(|p| fs::metadata(p).is_ok_and(|m| m.is_dir()));
                match (parent_ok, req.volume.kind) {
                    (false, _) => Verdict::Keep(Keep::PathUnreadable),
                    (true, VolumeKind::Removable) => Verdict::Keep(Keep::RegistrationLost),
                    (true, VolumeKind::Internal) => Verdict::Collectable,
                }
            }
            Err(_) => Verdict::Keep(Keep::PathUnreadable),
        }
    }

    /// Looks again and, only for a [`Verdict::Collectable`] worktree, drops Tadpole's
    /// pending-adoption entry for the path. Touches no directory, branch, ref, lock or
    /// registry row.
    pub fn collect(
        &self,
        reg: &mut Registry,
        repo: &RepoId,
        req: &Request<'_>,
    ) -> Result<Collected, RegistryError> {
        match self.assess(req) {
            Verdict::Keep(keep) => Ok(Collected::Kept(keep)),
            Verdict::Collectable => Ok(Collected::Collected {
                pending_adoption: reg.resolve_pending_adoption(repo, req.worktree)?,
            }),
        }
    }

    /// Locks a worktree on a removable volume so Git's prune cannot drop it. See the
    /// module docs. Works whether the directory is present or missing.
    #[allow(dead_code)] // Lock half: tests only (see the note above).
    pub fn guard(&self, req: &Request<'_>) -> Guarded {
        if req.volume.kind == VolumeKind::Internal {
            return Guarded::NotNeeded;
        }
        let list = match self.git.worktree_list(req.repo_dir) {
            Ok(list) => list,
            Err(e) => return Guarded::Failed(e.to_string()),
        };
        let Some(index) = find(&list, req.worktree) else {
            return Guarded::NotRegistered;
        };
        if index == 0 {
            return Guarded::NotNeeded; // the primary checkout
        }
        match lock_of(&list[index]) {
            Lock::Tadpole => return Guarded::AlreadyLocked,
            Lock::User(reason) => return Guarded::UserLocked(reason),
            Lock::None => {}
        }
        if let Err(detail) = self.git_write(req.repo_dir, &lock_args(&list[index].path)) {
            return Guarded::Failed(detail);
        }
        // Plain Git is the oracle: believe the listing, not the exit code.
        match self.current_lock(req) {
            Some(Lock::Tadpole) => Guarded::Locked,
            Some(Lock::User(reason)) => Guarded::UserLocked(reason),
            Some(Lock::None) => {
                Guarded::Failed("Git reported success but the lock is not there".into())
            }
            None => Guarded::Failed("the lock could not be confirmed".into()),
        }
    }

    /// Removes Tadpole's own lock, before a removal that needs the worktree unlocked.
    /// A lock Tadpole did not take is never removed.
    #[allow(dead_code)] // Lock half: tests only (see the note above).
    pub fn unlock_own(&self, req: &Request<'_>) -> Released {
        let list = match self.git.worktree_list(req.repo_dir) {
            Ok(list) => list,
            Err(e) => return Released::Failed(e.to_string()),
        };
        let Some(index) = find(&list, req.worktree) else {
            return Released::NotRegistered;
        };
        match lock_of(&list[index]) {
            Lock::None => return Released::NotLocked,
            Lock::User(reason) => return Released::UserLock(reason),
            Lock::Tadpole => {}
        }
        if let Err(detail) = self.git_write(req.repo_dir, &unlock_args(&list[index].path)) {
            return Released::Failed(detail);
        }
        match self.current_lock(req) {
            Some(Lock::None) => Released::Unlocked,
            Some(_) => {
                Released::Failed("Git reported success but the worktree is still locked".into())
            }
            None => Released::Failed("the unlock could not be confirmed".into()),
        }
    }

    #[allow(dead_code)] // Lock half: tests only (see the note above).
    fn current_lock(&self, req: &Request<'_>) -> Option<Lock> {
        let list = self.git.worktree_list(req.repo_dir).ok()?;
        find(&list, req.worktree).map(|i| lock_of(&list[i]))
    }

    /// One of the two Git writes in this file. Plain Git, no force.
    #[allow(dead_code)] // Lock half: tests only (see the note above).
    fn git_write(&self, repo_dir: &Path, args: &[OsString]) -> Result<(), String> {
        let out = self
            .git_command(repo_dir)
            .args(args)
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("could not run Git: {e}"))?;
        if out.status.success() {
            Ok(())
        } else {
            let text = String::from_utf8_lossy(&out.stderr);
            Err(text.trim().chars().take(DETAIL_MAX).collect())
        }
    }

    #[allow(dead_code)] // Lock half: tests only (see the note above).
    fn git_command(&self, cwd: &Path) -> Command {
        let mut cmd = Command::new(self.git.spawn_path());
        cmd.current_dir(cwd).env_clear();
        match &self.git_home {
            Some(home) => {
                cmd.env("PATH", "/usr/bin:/bin")
                    .env("HOME", home)
                    .env("XDG_CONFIG_HOME", home.join(".config"))
                    .env("GIT_CONFIG_GLOBAL", "/dev/null")
                    .env("GIT_CONFIG_SYSTEM", "/dev/null")
                    .env("GIT_CONFIG_NOSYSTEM", "1")
                    .env("GIT_ATTR_NOSYSTEM", "1");
            }
            None => {
                cmd.envs(
                    std::env::vars_os()
                        .filter(|(k, _)| !REPO_ENV_VARS.iter().any(|v| OsStr::new(v) == k)),
                );
            }
        }
        cmd.env("GIT_TERMINAL_PROMPT", "0").env("LC_ALL", "C");
        cmd
    }
}

/// `git worktree lock --reason <LOCK_REASON> -- <path>`.
#[allow(dead_code)] // Lock half: tests only (see the note above).
fn lock_args(path: &Path) -> Vec<OsString> {
    vec![
        "worktree".into(),
        "lock".into(),
        "--reason".into(),
        LOCK_REASON.into(),
        "--".into(),
        path.as_os_str().to_owned(),
    ]
}

/// `git worktree unlock -- <path>`.
#[allow(dead_code)] // Lock half: tests only (see the note above).
fn unlock_args(path: &Path) -> Vec<OsString> {
    vec![
        "worktree".into(),
        "unlock".into(),
        "--".into(),
        path.as_os_str().to_owned(),
    ]
}

#[allow(dead_code)] // Lock half: tests only (see the note above).
fn lock_of(w: &Worktree) -> Lock {
    match &w.locked {
        None => Lock::None,
        Some(Marker {
            reason: Some(reason),
        }) if is_own_lock_reason(reason) => Lock::Tadpole,
        Some(Marker { reason }) => Lock::User(reason.clone()),
    }
}

fn find(list: &[Worktree], path: &Path) -> Option<usize> {
    let want = normalize(path);
    list.iter().position(|w| normalize(&w.path) == want)
}

/// The path with links resolved. A missing leaf is resolved through its parent, so a
/// missing worktree still compares equal to Git's spelling (`/var` is a link on macOS).
fn normalize(path: &Path) -> PathBuf {
    if let Ok(p) = path.canonicalize() {
        return p;
    }
    match (
        path.parent().and_then(|p| p.canonicalize().ok()),
        path.file_name(),
    ) {
        (Some(parent), Some(name)) => parent.join(name),
        _ => path.to_path_buf(),
    }
}

#[cfg(test)]
mod tests {
    //! Every repository and worktree lives in a temp directory; Git runs with an empty
    //! HOME and no global or system config. "Offline" is the E13 simulation: the
    //! directory is renamed away. Refusals come first, each asserting what must survive.

    use super::*;
    use crate::registry::{Availability, Management, RepoRecord};
    use crate::testsupport::Sandbox;
    use tadpole_core::classify::activity::ManualClock;
    use tadpole_core::classify::groups::Protection;
    use tadpole_core::clone::idle::Idle;
    use tadpole_core::types::{BackendId, PendingReason, VolumeId};

    use crate::remove::{self, Remover};

    struct Fx(Sandbox);

    impl std::ops::Deref for Fx {
        type Target = Sandbox;
        fn deref(&self) -> &Sandbox {
            &self.0
        }
    }

    impl Fx {
        fn new() -> Self {
            Fx(Sandbox::new())
        }

        /// A repository with one commit on `main`, and a linked worktree on `feat`.
        fn pair(&self) -> (PathBuf, PathBuf) {
            let main = self.repo("main-repo");
            let wt = self.linked(&main, "wt-feat", "feat");
            (main, wt)
        }
        /// The worktree's directory goes away without Git knowing (a volume unmounts).
        fn offline(&self, wt: &Path) -> PathBuf {
            let away = self.root.join("away");
            fs::rename(wt, &away).unwrap();
            away
        }

        fn collector(&self) -> Collector {
            Collector::scrubbed(self.home())
        }
    }

    const INTERNAL: Volume = Volume {
        kind: VolumeKind::Internal,
        mounted: true,
    };
    const REMOVABLE: Volume = Volume {
        kind: VolumeKind::Removable,
        mounted: true,
    };
    const UNMOUNTED: Volume = Volume {
        kind: VolumeKind::Removable,
        mounted: false,
    };

    fn req<'a>(repo: &'a Path, wt: &'a Path, volume: Volume) -> Request<'a> {
        Request {
            repo_dir: repo,
            worktree: wt,
            volume,
        }
    }

    fn registry(fx: &Fx, main: &Path) -> (Registry, RepoId) {
        fs::create_dir_all(fx.root.join("db")).unwrap();
        let mut reg = Registry::open(&fx.root.join("db/registry.db")).unwrap();
        let common_dir = main.join(".git");
        let repo = RepoRecord {
            id: crate::registry::derive_repo_id(&common_dir),
            display_name: "main-repo".into(),
            common_dir,
            primary_path: main.to_path_buf(),
            volume: VolumeId(1),
            volume_uuid: None,
            backend: BackendId::new("clone"),
            management: Management::Paused,
            availability: Availability::Available,
        };
        reg.upsert_repo(&repo).unwrap();
        (reg, repo.id)
    }

    fn branch_tip(fx: &Fx, main: &Path) -> String {
        fx.git(main, &["rev-parse", "refs/heads/feat"])
    }

    #[test]
    fn git_command_uses_spawn_path_and_preserves_custom_program_fallback() {
        let fx = Fx::new();
        let collector = fx.collector();
        assert_eq!(
            collector.git_command(&fx.root).get_program(),
            collector.git.spawn_path().as_os_str()
        );

        let custom = fx.root.join("custom-git");
        let collector = Collector {
            git: Git::new().program(&custom),
            git_home: None,
        };
        assert_eq!(
            collector.git_command(&fx.root).get_program(),
            custom.as_os_str()
        );
    }

    // ---- nothing is collected -------------------------------------------------------

    #[test]
    fn an_unmounted_volume_is_never_deletion() {
        let fx = Fx::new();
        let (main, wt) = fx.pair();
        let (mut reg, repo) = registry(&fx, &main);
        reg.add_pending_adoption(&repo, &wt, PendingReason::Settling, None)
            .unwrap();
        let away = fx.offline(&wt);
        // Even if Git no longer lists it (pruned while the volume was away).
        fx.git(&main, &["worktree", "prune"]);
        assert!(!fx.registered(&main, &wt));

        let out = fx
            .collector()
            .collect(&mut reg, &repo, &req(&main, &wt, UNMOUNTED))
            .unwrap();
        assert_eq!(out, Collected::Kept(Keep::VolumeOffline));
        assert_eq!(reg.pending_adoptions(&repo).unwrap().len(), 1);
        assert!(away.join("README").exists());
        assert_eq!(branch_tip(&fx, &main).len(), 40);
    }

    #[test]
    fn a_pruned_registration_on_a_removable_volume_is_not_collected() {
        let fx = Fx::new();
        let (main, wt) = fx.pair();
        let (mut reg, repo) = registry(&fx, &main);
        reg.add_pending_adoption(&repo, &wt, PendingReason::Settling, None)
            .unwrap();
        let tip = branch_tip(&fx, &main);
        let away = fx.offline(&wt);
        fx.git(&main, &["worktree", "prune"]); // Git's own prune (E13)
        assert!(!fx.registered(&main, &wt));
        // The volume is back and mounted, with the directory still absent.
        let c = fx.collector();
        let out = c
            .collect(&mut reg, &repo, &req(&main, &wt, REMOVABLE))
            .unwrap();
        assert_eq!(out, Collected::Kept(Keep::RegistrationLost));
        assert_eq!(reg.pending_adoptions(&repo).unwrap().len(), 1);
        assert_eq!(branch_tip(&fx, &main), tip, "the branch is kept");
        assert!(away.join("README").exists());
    }

    #[test]
    fn a_registration_git_dropped_with_the_directory_still_there_is_kept() {
        let fx = Fx::new();
        let (main, wt) = fx.pair();
        let (mut reg, repo) = registry(&fx, &main);
        reg.add_pending_adoption(&repo, &wt, PendingReason::Settling, None)
            .unwrap();
        fs::write(wt.join("mine.txt"), "unsaved\n").unwrap();
        // Git forgets the registration but the directory stays.
        let admin = main.join(".git/worktrees/wt-feat");
        fs::remove_dir_all(admin).unwrap();
        assert!(!fx.registered(&main, &wt));
        let out = fx
            .collector()
            .collect(&mut reg, &repo, &req(&main, &wt, INTERNAL))
            .unwrap();
        assert_eq!(out, Collected::Kept(Keep::DirectoryRemains));
        assert_eq!(reg.pending_adoptions(&repo).unwrap().len(), 1);
        assert_eq!(
            fs::read_to_string(wt.join("mine.txt")).unwrap(),
            "unsaved\n"
        );
    }

    #[test]
    fn a_missing_directory_that_git_still_lists_is_kept_and_not_pruned() {
        let fx = Fx::new();
        let (main, wt) = fx.pair();
        let (mut reg, repo) = registry(&fx, &main);
        reg.add_pending_adoption(&repo, &wt, PendingReason::Settling, None)
            .unwrap();
        fx.offline(&wt);
        for volume in [INTERNAL, REMOVABLE, UNMOUNTED] {
            let out = fx
                .collector()
                .collect(&mut reg, &repo, &req(&main, &wt, volume))
                .unwrap();
            assert_eq!(out, Collected::Kept(Keep::StillRegistered));
        }
        assert!(fx.registered(&main, &wt), "nothing pruned the registration");
        assert_eq!(reg.pending_adoptions(&repo).unwrap().len(), 1);
    }

    #[test]
    fn a_repository_git_cannot_read_collects_nothing() {
        let fx = Fx::new();
        let (main, wt) = fx.pair();
        let (mut reg, repo) = registry(&fx, &main);
        reg.add_pending_adoption(&repo, &wt, PendingReason::Settling, None)
            .unwrap();
        let plain = fx.root.join("plain");
        fs::create_dir_all(&plain).unwrap();
        let out = fx
            .collector()
            .collect(&mut reg, &repo, &req(&plain, &wt, INTERNAL))
            .unwrap();
        assert!(
            matches!(out, Collected::Kept(Keep::GitUnreadable(_))),
            "{out:?}"
        );
        assert_eq!(reg.pending_adoptions(&repo).unwrap().len(), 1);
    }

    #[test]
    fn a_missing_parent_directory_is_an_unmount_not_a_removal() {
        let fx = Fx::new();
        let (main, wt) = fx.pair();
        let (mut reg, repo) = registry(&fx, &main);
        reg.add_pending_adoption(&repo, &wt, PendingReason::Settling, None)
            .unwrap();
        fx.git(&main, &["worktree", "remove", wt.to_str().unwrap()]);
        // The caller says mounted, but the place the worktree sat in is gone too.
        let gone = fx.root.join("no-such-mount/wt-feat");
        let out = fx
            .collector()
            .collect(&mut reg, &repo, &req(&main, &gone, INTERNAL))
            .unwrap();
        assert_eq!(out, Collected::Kept(Keep::PathUnreadable));
        assert_eq!(reg.pending_adoptions(&repo).unwrap().len(), 1);
    }

    // ---- collection ---------------------------------------------------------------------

    #[test]
    fn an_external_removal_on_an_internal_volume_is_collected_and_the_branch_kept() {
        let fx = Fx::new();
        let (main, wt) = fx.pair();
        let (mut reg, repo) = registry(&fx, &main);
        reg.add_pending_adoption(&repo, &wt, PendingReason::Settling, None)
            .unwrap();
        let other = fx.root.join("other-wt");
        reg.add_pending_adoption(&repo, &other, PendingReason::Settling, None)
            .unwrap();
        let tip = branch_tip(&fx, &main);
        fx.git(&main, &["worktree", "remove", wt.to_str().unwrap()]); // outside Tadpole

        let c = fx.collector();
        assert_eq!(c.assess(&req(&main, &wt, INTERNAL)), Verdict::Collectable);
        let out = c
            .collect(&mut reg, &repo, &req(&main, &wt, INTERNAL))
            .unwrap();
        assert_eq!(
            out,
            Collected::Collected {
                pending_adoption: true
            }
        );
        // Only this path's entry went.
        let left = reg.pending_adoptions(&repo).unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].path, other);
        assert_eq!(branch_tip(&fx, &main), tip, "the branch is kept");
        assert!(!wt.exists(), "no directory was recreated");

        // Collecting again finds nothing to drop and does nothing else.
        let again = c
            .collect(&mut reg, &repo, &req(&main, &wt, INTERNAL))
            .unwrap();
        assert_eq!(
            again,
            Collected::Collected {
                pending_adoption: false
            }
        );
    }

    // ---- the lock (E13) --------------------------------------------------------------

    #[test]
    fn a_removable_worktree_is_locked_and_survives_prune_and_gc_while_offline() {
        let fx = Fx::new();
        let (main, wt) = fx.pair();
        fs::write(wt.join("staged.txt"), "staged\n").unwrap();
        fx.git(&wt, &["add", "staged.txt"]);
        let c = fx.collector();
        assert_eq!(c.guard(&req(&main, &wt, REMOVABLE)), Guarded::Locked);
        assert_eq!(c.guard(&req(&main, &wt, REMOVABLE)), Guarded::AlreadyLocked);

        let away = fx.offline(&wt);
        fx.git(&main, &["worktree", "prune"]);
        fx.git(&main, &["gc", "-q"]);
        assert!(fx.registered(&main, &wt), "the lock kept the registration");

        // The volume returns with the staged file intact.
        fs::rename(&away, &wt).unwrap();
        assert!(fx
            .git(&wt, &["status", "--porcelain"])
            .contains("A  staged.txt"));
    }

    #[test]
    fn a_missing_but_still_listed_worktree_can_still_be_locked() {
        let fx = Fx::new();
        let (main, wt) = fx.pair();
        let c = fx.collector();
        fx.offline(&wt);
        assert_eq!(c.guard(&req(&main, &wt, UNMOUNTED)), Guarded::Locked);
        fx.git(&main, &["worktree", "prune"]);
        assert!(fx.registered(&main, &wt));
    }

    #[test]
    fn internal_volumes_and_the_primary_checkout_are_not_locked() {
        let fx = Fx::new();
        let (main, wt) = fx.pair();
        let c = fx.collector();
        assert_eq!(c.guard(&req(&main, &wt, INTERNAL)), Guarded::NotNeeded);
        assert_eq!(c.guard(&req(&main, &main, REMOVABLE)), Guarded::NotNeeded);
        let list = fx.git(&main, &["worktree", "list", "--porcelain"]);
        assert!(!list.contains("locked"), "{list}");
    }

    #[test]
    fn a_users_lock_is_left_alone() {
        let fx = Fx::new();
        let (main, wt) = fx.pair();
        fx.git(
            &main,
            &["worktree", "lock", "--reason", "mine", wt.to_str().unwrap()],
        );
        let c = fx.collector();
        let r = req(&main, &wt, REMOVABLE);
        assert_eq!(c.guard(&r), Guarded::UserLocked(Some("mine".into())));
        assert_eq!(c.unlock_own(&r), Released::UserLock(Some("mine".into())));
        let lock_file = main.join(".git/worktrees/wt-feat/locked");
        assert_eq!(fs::read_to_string(lock_file).unwrap().trim_end(), "mine");
        // A user lock with no reason at all is also theirs.
        fx.git(&main, &["worktree", "unlock", wt.to_str().unwrap()]);
        fx.git(&main, &["worktree", "lock", wt.to_str().unwrap()]);
        assert_eq!(c.unlock_own(&r), Released::UserLock(None));
        assert!(fx
            .git(&main, &["worktree", "list", "--porcelain"])
            .contains("locked"));
    }

    #[test]
    fn unlock_own_removes_only_the_lock_tadpole_took() {
        let fx = Fx::new();
        let (main, wt) = fx.pair();
        let c = fx.collector();
        let r = req(&main, &wt, REMOVABLE);
        assert_eq!(c.unlock_own(&r), Released::NotLocked);
        assert_eq!(c.guard(&r), Guarded::Locked);
        assert_eq!(c.unlock_own(&r), Released::Unlocked);
        assert!(!fx
            .git(&main, &["worktree", "list", "--porcelain"])
            .contains("locked"));
        let stray = fx.root.join("not-a-worktree");
        fs::create_dir_all(&stray).unwrap();
        assert_eq!(
            c.unlock_own(&req(&main, &stray, REMOVABLE)),
            Released::NotRegistered
        );
        assert_eq!(
            c.guard(&req(&main, &stray, REMOVABLE)),
            Guarded::NotRegistered
        );
    }

    #[test]
    fn the_removal_engine_refuses_a_locked_worktree_until_tadpole_unlocks_its_own() {
        let fx = Fx::new();
        let (main, wt) = fx.pair();
        let c = fx.collector();
        let r = req(&main, &wt, REMOVABLE);
        assert_eq!(c.guard(&r), Guarded::Locked);

        let clock = ManualClock::at(1_800_000_000);
        let remover = Remover::scrubbed(fx.home(), &clock).with_idle_probe(|_, _, _| Idle::Yes);
        let rq = remove::Request {
            repo_dir: &main,
            worktree: &wt,
            last_activity: None,
        };
        let locked = remover.preview(&rq).unwrap();
        assert_eq!(locked.classification.protection, Some(Protection::Locked));
        assert!(!locked.removable());

        assert_eq!(c.unlock_own(&r), Released::Unlocked);
        let open = remover.preview(&rq).unwrap();
        assert_eq!(open.classification.protection, None);
        assert!(wt.join("README").exists() && fx.registered(&main, &wt));
    }

    // ---- no force, no prune -------------------------------------------------------------

    #[test]
    fn the_only_git_writes_are_lock_and_unlock_without_force() {
        let lock: Vec<_> = lock_args(Path::new("/x/wt"));
        let lock: Vec<_> = lock.iter().map(|a| a.to_str().unwrap()).collect();
        assert_eq!(
            lock,
            ["worktree", "lock", "--reason", LOCK_REASON, "--", "/x/wt"]
        );
        let unlock: Vec<_> = unlock_args(Path::new("/x/wt"));
        let unlock: Vec<_> = unlock.iter().map(|a| a.to_str().unwrap()).collect();
        assert_eq!(unlock, ["worktree", "unlock", "--", "/x/wt"]);

        let source = include_str!("collect.rs");
        let code = source.split("#[cfg(test)]").next().unwrap();
        for forbidden in [
            "\"prune\"",
            "\"remove\"",
            "\"--force\"",
            "\"-f\"",
            "\"repair\"",
        ] {
            assert!(!code.contains(forbidden), "{forbidden} in the collector");
        }
    }
}
