//! Repository, worktree and diagnostics handlers (backlog item 2.2b).
//!
//! Built on the registry (2.1), enrollment (2.3) and the marker file (`crate::marker`).
//! Nothing here deletes or prunes anything on disk or in the registry because a path is
//! missing; `repos.remove` only deregisters.
//!
//! **Values the daemon does not know yet are reported as unknown, never guessed.** Local
//! changes, merge status and the file counts of `worktrees.inspect` are `unknown` or
//! `null`. The `needs_review` and `ready_to_remove` counts of `repos.list` come from the same
//! look at each worktree that `worktrees.list` and `cleanup.candidates` take
//! (`removal/look_requests.rs`, [`Server::review_counts`]). Space fields come
//! from `crate::space_report` (item 4.1): measured from the volume, cached, bounded; a
//! worktree that cannot be measured is encoded as documented there, never as a plain 0.
//! **Neither the look nor the space scan is waited for** by `worktrees.list` and
//! `repos.list`: both answer from what is known (a first call waits about a second for the
//! first looks, then shows rows as not looked at yet), refresh in the background one
//! worktree or repository at a time, and announce changes with `events.worktreeChanged`.
//! `diagnostics.status` reports `launchers` and `delegations` from the shim spool, which
//! the daemon's spool watcher reads every second (`live.rs`).
//!
//! **Marker ordering.** Pausing and removing write the `paused` marker first and change
//! the registry second, so a failure between the two leaves the shim on plain Git (the
//! safe side). Enrolling and resuming change the registry first and write `enabled`
//! second, for the same reason. A marker that cannot be written is an `internal_error`
//! that says so; calling the same method again repairs it.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::volume::wire_id;
use serde_json::{json, Value};
use tadpole_core::classify::activity::{
    self, ActiveReason, Activity, Clock, InactivityPolicy, Observation,
};
use tadpole_core::classify::merge::{self, MergeRequest, MergeVerdict, Note, TargetSpec};
use tadpole_core::git::Git;
use tadpole_core::types::{Coverage, PendingReason, RepoId};

use super::removal::apply_look;
use super::{id_with_prefix, lock, unknown_keys, Call, ErrorKind, Reply, RpcError, Server, Topic};
use crate::enroll::{reach, EnrollError, EnrollOutcome, Reach};
use crate::install_epoch;
use crate::marker::{self, Marker};
use crate::registry::{
    Availability, Head, Management, Presence, Registry, RepoRecord, WorktreeId, WorktreeRecord,
};
use crate::space_policy::Policy;

/// The methods item 2.2b wires, for tests that tell them from the rest.
#[cfg(test)]
pub(super) const WIRED_2_2B: [&str; 8] = [
    "repos.list",
    "repos.enroll",
    "repos.pause",
    "repos.resume",
    "repos.remove",
    "worktrees.list",
    "worktrees.inspect",
    "diagnostics.status",
];

/// Git's all-zero object id, shown for a branch with no commit yet.
const NULL_COMMIT: &str = "0000000000000000000000000000000000000000";

// ---------------------------------------------------------------------------
// Time
// ---------------------------------------------------------------------------

pub(super) fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// `2026-12-06T14:30:00Z` for seconds since the Unix epoch.
pub(super) fn rfc3339(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // Civil date from a day count (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

// ---------------------------------------------------------------------------
// Views
// ---------------------------------------------------------------------------

fn availability_text(a: Availability) -> &'static str {
    match a {
        Availability::Available => "available",
        Availability::Moved => "moved",
        Availability::VolumeOffline => "volume_offline",
        Availability::Unknown => "unknown",
    }
}

fn presence_text(p: Presence) -> &'static str {
    match p {
        Presence::Present => "present",
        Presence::Missing => "missing",
        Presence::VolumeOffline => "volume_offline",
        Presence::Unknown => "unknown",
    }
}

fn management_text(m: Management) -> &'static str {
    match m {
        Management::Enabled => "enabled",
        Management::Paused => "paused",
    }
}

fn pending_text(r: PendingReason) -> &'static str {
    match r {
        PendingReason::WriterActive => "busy_process",
        PendingReason::Settling | PendingReason::OperationInProgress => "awaiting_settle",
        PendingReason::IdleUnknown => "permission_unknown",
    }
}

fn coverage_value(c: Coverage) -> Value {
    let (state, reason) = match c {
        Coverage::Managed => ("managed", Value::Null),
        Coverage::Pending { reason } => ("pending", json!(pending_text(reason))),
        Coverage::Missed => ("missed", Value::Null),
        Coverage::Unmanaged => ("unmanaged", Value::Null),
        Coverage::Unknown => ("unknown", Value::Null),
    };
    json!({ "state": state, "reason": reason })
}

/// What the daemon can say about a volume, from the repositories that live on it.
struct VolumeInfo {
    id: String,
    mount_path: PathBuf,
    online: bool,
    apfs: Option<bool>,
    free_bytes: Option<u64>,
}

impl VolumeInfo {
    fn to_value(&self) -> Value {
        json!({
            "id": self.id,
            "mount_path": self.mount_path.to_string_lossy(),
            "online": self.online,
            "apfs": self.apfs,
            "free_bytes": self.free_bytes,
        })
    }
}

/// Mount point, file system and free bytes of the volume holding `path`, if it can be
/// asked. Read-only.
#[cfg(target_os = "macos")]
fn statfs_of(path: &Path) -> Option<(PathBuf, bool, u64)> {
    use std::ffi::{CStr, CString, OsStr};
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    let c = CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut s = std::mem::MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: `c` is a valid NUL-terminated path and `s` is a valid out pointer; the
    // struct is only read after statfs reports success.
    let s = unsafe {
        if libc::statfs(c.as_ptr(), s.as_mut_ptr()) != 0 {
            return None;
        }
        s.assume_init()
    };
    // SAFETY: statfs fills both name fields with NUL-terminated strings.
    let (mount, fstype) = unsafe {
        (
            CStr::from_ptr(s.f_mntonname.as_ptr()).to_bytes().to_vec(),
            CStr::from_ptr(s.f_fstypename.as_ptr()).to_bytes().to_vec(),
        )
    };
    let free = u64::from(s.f_bsize).saturating_mul(s.f_bavail);
    Some((
        PathBuf::from(std::ffi::OsString::from_vec(mount)),
        OsStr::from_bytes(&fstype) == "apfs",
        free,
    ))
}

#[cfg(not(target_os = "macos"))]
fn statfs_of(_path: &Path) -> Option<(PathBuf, bool, u64)> {
    None
}

/// Free bytes on the volume holding `path`, if it can be asked. Read-only.
pub(super) fn free_bytes_of(path: &Path) -> Option<u64> {
    statfs_of(path).map(|(_, _, free)| free)
}

/// Where a volume's free bytes come from. The daemon asks the kernel; tests pass a fake.
pub(super) type FreeFn = Arc<dyn Fn(&Path) -> Option<u64> + Send + Sync>;

fn volume_info(repo: &RepoRecord, free: Option<&FreeFn>) -> VolumeInfo {
    let mut info = volume_info_from_kernel(repo);
    if let (Some(free), true) = (free, info.online) {
        info.free_bytes = free(&repo.common_dir);
    }
    info
}

fn volume_info_from_kernel(repo: &RepoRecord) -> VolumeInfo {
    let online = reach(repo) != Reach::VolumeOffline;
    if online {
        // The nearest existing ancestor is on the repository's volume (reach checked it
        // for a vanished path; a present path is on it by definition).
        let mut probe = Some(repo.common_dir.as_path());
        while let Some(p) = probe {
            if p.exists() {
                if let Some((mount_path, apfs, free)) = statfs_of(p) {
                    return VolumeInfo {
                        id: repo.volume_key(),
                        mount_path,
                        online: true,
                        apfs: Some(apfs),
                        free_bytes: Some(free),
                    };
                }
                break;
            }
            probe = p.parent();
        }
    }
    // Offline, or not askable. The mount point is a best guess from the path.
    let mount_path = repo
        .common_dir
        .strip_prefix("/Volumes")
        .ok()
        .and_then(|rest| rest.components().next())
        .map_or_else(
            || PathBuf::from("/"),
            |name| Path::new("/Volumes").join(name),
        );
    VolumeInfo {
        id: repo.volume_key(),
        mount_path,
        online,
        apfs: None,
        free_bytes: None,
    }
}

/// One entry per volume that holds an enrolled repository, ordered by id. When several
/// repositories share a volume, one that could be asked wins.
fn volumes_of(repos: &[RepoRecord], free: Option<&FreeFn>) -> Vec<VolumeInfo> {
    let mut out: Vec<VolumeInfo> = Vec::new();
    for repo in repos {
        let info = volume_info(repo, free);
        match out.iter_mut().find(|v| v.id == info.id) {
            Some(existing) if !existing.online && info.online => *existing = info,
            Some(_) => {}
            None => out.push(info),
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

/// The coverage the daemon reports for a row. A worktree whose directory is gone cannot
/// have been missed by Tadpole and there is nothing left for anyone to fix, so it is
/// reported as `unmanaged`, not `missed`: it is not counted as a miss and is no attention
/// item (#257). The row itself still says `presence: missing`, and the stored value is
/// kept, so a directory that comes back is a miss again. A row on an offline volume has
/// presence `volume_offline`, not `missing`, and is left as it is.
fn reported_coverage(w: &WorktreeRecord) -> Coverage {
    if w.presence == Presence::Missing && w.coverage == Coverage::Missed {
        Coverage::Unmanaged
    } else {
        w.coverage
    }
}

#[derive(Default)]
struct CoverageCounts {
    worktrees: u64,
    managed: u64,
    pending: u64,
    missed: u64,
    unmanaged: u64,
    unknown: u64,
}

impl CoverageCounts {
    fn add(&mut self, c: Coverage) {
        self.worktrees += 1;
        match c {
            Coverage::Managed => self.managed += 1,
            Coverage::Pending { .. } => self.pending += 1,
            Coverage::Missed => self.missed += 1,
            Coverage::Unmanaged => self.unmanaged += 1,
            Coverage::Unknown => self.unknown += 1,
        }
    }
}

/// What the attention list needs from the registry: a repository and the worktrees whose
/// coverage was missed. Read under the registry lock; [`attention_items`] then needs no lock.
struct AttentionInput {
    repo: RepoRecord,
    missed: Vec<WorktreeId>,
    /// Old-name state is still present next to (or instead of) the new one: the daemon's
    /// move could not be done safely and nothing was touched (R1 change request 7.4).
    unmoved_state: bool,
}

struct AttentionInputs {
    repos: Vec<AttentionInput>,
    /// The stored `app.low_space` setting; its per-volume minimums are what "low" means.
    policy: Policy,
}

fn attention_inputs(reg: &Registry) -> Result<AttentionInputs, RpcError> {
    let mut repos = Vec::new();
    for repo in reg.repos()? {
        let cutoff = install_epoch::cutoff_for(reg, &repo.id)?;
        // A worktree created before Tadpole was installed is not Tadpole's to manage; it is
        // never an attention item, even while an older build's `missed` row awaits a pass.
        // Neither is one whose directory is gone ([`reported_coverage`]).
        let missed = reg
            .worktrees(&repo.id)?
            .into_iter()
            .filter(|w| reported_coverage(w) == Coverage::Missed)
            .filter(|w| !install_epoch::is_legacy_row(&repo.common_dir, w, cutoff))
            .map(|w| w.id)
            .collect();
        let unmoved_state = crate::migrate::legacy_state_present(&repo.common_dir);
        repos.push(AttentionInput {
            repo,
            missed,
            unmoved_state,
        });
    }
    // A setting the schema does not allow cannot be read as a minimum: no volume is low.
    let policy = Policy::from_setting(reg.app_setting("low_space")?.as_ref()).unwrap_or_else(|e| {
        eprintln!("tadpoled: low space setting ignored: {}", e.0);
        Policy::default()
    });
    Ok(AttentionInputs { repos, policy })
}

/// The `attention` list of `diagnostics.status` and of `events.attentionChanged`: one
/// definition, so the event always carries what the status call would say.
///
/// `low_space`: an online volume whose free bytes are below the minimum the owner set for
/// it in `app.low_space` (warn or decline mode alike; exactly the minimum is not low, as in
/// the policy's own floor). A volume with no minimum is never low: no number was chosen
/// [S43]. A volume whose free space cannot be read is not reported.
/// `daemon_trouble`: the reconcile loop's passes keep failing ([`Attention::in_trouble`]).
fn attention_items(inputs: &AttentionInputs, ctx: &Attention) -> Vec<Value> {
    let mut attention = Vec::new();
    for AttentionInput {
        repo,
        missed,
        unmoved_state,
    } in &inputs.repos
    {
        for id in missed {
            attention.push(json!({
                "kind": "missed_coverage", "repo_id": repo.id.as_str(),
                "worktree_id": id.as_str(), "volume_id": null,
            }));
        }
        if *unmoved_state {
            // `daemon_trouble` for this repository: the schema has no kind for "state
            // directory needs attention" and this change adds none.
            attention.push(json!({
                "kind": "daemon_trouble", "repo_id": repo.id.as_str(),
                "worktree_id": null, "volume_id": null,
            }));
        }
        if repo.availability == Availability::Moved {
            attention.push(json!({
                "kind": "repo_moved", "repo_id": repo.id.as_str(),
                "worktree_id": null, "volume_id": null,
            }));
        }
        if reach(repo) == Reach::VolumeOffline {
            attention.push(json!({
                "kind": "volume_offline", "repo_id": repo.id.as_str(),
                "worktree_id": null, "volume_id": repo.volume_key(),
            }));
        }
    }
    if inputs.policy.has_minimums() {
        let repos: Vec<RepoRecord> = inputs.repos.iter().map(|i| i.repo.clone()).collect();
        for v in volumes_of(&repos, ctx.free.as_ref()) {
            let low = match (v.online, v.free_bytes, inputs.policy.minimum_for(&v.id)) {
                (true, Some(free), Some(minimum)) => free < minimum,
                _ => false,
            };
            if low {
                attention.push(json!({
                    "kind": "low_space", "repo_id": null,
                    "worktree_id": null, "volume_id": v.id,
                }));
            }
        }
    }
    if ctx.in_trouble() {
        attention.push(trouble_item());
    }
    attention
}

fn trouble_item() -> Value {
    json!({"kind": "daemon_trouble", "repo_id": null, "worktree_id": null, "volume_id": null})
}

/// Passes in a row that must fail before the daemon says it is in trouble. One or two can
/// be a passing hiccup (a busy registry); three in a row, at the pass interval, is not.
const TROUBLE_AFTER: u32 = 3;

/// What `refresh_attention` remembers and reads besides the registry.
#[derive(Default)]
pub(super) struct Attention {
    /// The list last published (or seeded). `None` until first looked at, which counts as
    /// an empty list.
    last: Mutex<Option<Vec<Value>>>,
    /// Reconcile passes that failed since the last good one.
    failures: AtomicU32,
    /// Free bytes of a volume, if not asked of the kernel (tests).
    free: Option<FreeFn>,
}

impl Attention {
    #[cfg(test)]
    pub(super) fn with_free(free: FreeFn) -> Self {
        Self {
            free: Some(free),
            ..Self::default()
        }
    }

    /// A reconcile pass failed.
    pub(super) fn pass_failed(&self) {
        let _ = self
            .failures
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
                Some(n.saturating_add(1))
            });
    }

    /// A reconcile pass worked.
    pub(super) fn pass_succeeded(&self) {
        self.failures.store(0, Ordering::SeqCst);
    }

    fn in_trouble(&self) -> bool {
        self.failures.load(Ordering::SeqCst) >= TROUBLE_AFTER
    }
}

fn repo_setting(reg: &Registry, id: &RepoId, key: &str) -> Result<Value, RpcError> {
    Ok(reg
        .repo_settings(id)?
        .get(key)
        .cloned()
        .unwrap_or(Value::Null))
}

fn repo_value(reg: &Registry, repo: &RepoRecord) -> Result<Value, RpcError> {
    let mut counts = CoverageCounts::default();
    for w in reg.worktrees(&repo.id)? {
        counts.add(reported_coverage(&w));
    }
    Ok(json!({
        "id": repo.id.as_str(),
        "display_name": repo.display_name,
        "common_dir": repo.common_dir.to_string_lossy(),
        "primary_path": repo.primary_path.to_string_lossy(),
        "volume_id": repo.volume_key(),
        "backend": repo.backend.as_str(),
        "management": management_text(repo.management),
        "availability": availability_text(repo.availability),
        "counts": {
            "worktrees": counts.worktrees,
            "managed": counts.managed,
            "pending": counts.pending,
            "missed": counts.missed,
            "unmanaged": counts.unmanaged,
            "unknown": counts.unknown,
            // Placeholders. Looking at a worktree runs Git, which never happens with the
            // registry locked, so the handlers fill these in afterwards
            // ([`Server::fill_review_counts`]).
            "needs_review": 0,
            "ready_to_remove": 0,
        },
        "merge_target": repo_setting(reg, &repo.id, "merge_target")?,
        "inactivity_days_override": repo_setting(reg, &repo.id, "inactivity_days")?,
    }))
}

/// Git's lock file for a linked worktree: present when locked, its text the reason.
fn lock_state(repo: &RepoRecord, w: &WorktreeRecord) -> (bool, Option<String>) {
    use std::io::Read;
    if w.admin_id.is_empty() {
        return (false, None);
    }
    let path = repo
        .common_dir
        .join("worktrees")
        .join(&w.admin_id)
        .join("locked");
    let Ok(file) = std::fs::File::open(&path) else {
        return (false, None);
    };
    let mut text = String::new();
    // A lock reason is a short sentence; read a bounded amount.
    let _ = file.take(4096).read_to_string(&mut text);
    let reason = text.trim();
    (true, (!reason.is_empty()).then(|| reason.to_owned()))
}

/// The instant a request was handled at, as the classifier's clock.
struct At(i64);

impl Clock for At {
    fn now_secs(&self) -> i64 {
        self.0
    }
}

/// Put a repository's counts in its view.
fn set_counts(view: &mut Value, review: u64, ready: u64) {
    view["counts"]["needs_review"] = json!(review);
    view["counts"]["ready_to_remove"] = json!(ready);
}

/// What a repository's rows are built from besides their records. Read in the same registry
/// hold as the records, so a reply is one view of both; the rows are then built with the
/// registry free.
pub(super) struct RowSettings {
    idle: InactivityPolicy,
    /// The stored override as it is, `null` when there is none.
    merge_target: Value,
}

impl RowSettings {
    /// `idle` is the period of [`Server::removal_settings`] for the same repository.
    pub(super) fn read(
        reg: &Registry,
        repo: &RepoRecord,
        idle: InactivityPolicy,
    ) -> Result<Self, RpcError> {
        Ok(Self {
            idle,
            merge_target: repo_setting(reg, &repo.id, "merge_target")?,
        })
    }
}

/// The wire `activity` of a worktree, from the core classifier (item 4.4): the
/// repository's override, else the app default, else 30 days. The idle detector is not
/// asked (it walks the directory), so this is only a placeholder until a look answers
/// (`apply_classification` in `removal/classification.rs` overwrites it). A
/// recorded time can say "used within the threshold" (`active`), but never "idle": that
/// needs the idle check. An old time stays as history (`unknown` with its day count, shown
/// as "last used N days ago"), and a worktree nobody has observed is `unknown` with no
/// count (issue #940).
fn activity_value(policy: &InactivityPolicy, w: &WorktreeRecord, now: i64) -> Value {
    let observation = Observation {
        last_activity: w.last_activity,
        idle: None,
    };
    let verdict = activity::assess(&observation, policy, &At(now));
    let (state, days) = match verdict {
        Activity::Active(ActiveReason::WithinThreshold { inactive_days, .. }) => {
            ("active", Some(inactive_days))
        }
        // Quiet by the record alone, with no idle check behind it: history, not a claim.
        Activity::Inactive { inactive_days, .. } => ("unknown", Some(inactive_days)),
        Activity::Active(ActiveReason::InUse(_)) => ("active", None),
        Activity::Unknown(_) => ("unknown", None),
    };
    json!({
        "state": state,
        "last_observed": w.last_activity.map(rfc3339),
        "inactive_days": days,
    })
}

/// The wire `merge` of one worktree, asked of Git through the core classifier (item
/// 4.3), with its exact target and freshness. Only `worktrees.inspect` calls it; the list
/// takes the merge state from the removal engine's classification instead (the same look
/// `cleanup.candidates` takes). The repository's `merge_target` setting names the target, else Git's own
/// default is detected. `stale` is true when the answer leans on a target that may be out
/// of date or never fetched.
fn merge_value(w: &WorktreeRecord, target_setting: Value, now: i64) -> Value {
    let spec = match target_setting.as_str() {
        Some(r) if !r.is_empty() => TargetSpec::Ref(r.to_owned()),
        _ => TargetSpec::Auto,
    };
    // The registry's commit is as old as the last reconcile pass, and commits and
    // checkouts raise no hint. Ask the worktree for its own HEAD, so the answer is about
    // what is checked out now. If the worktree is gone, or its HEAD is not the commit the
    // row shows (the row is about to be refreshed), nothing can be said consistently: the
    // answer is `unknown`, never a cached commit's ancestry shown as a fresh check.
    let unknown = |target: Value| json!({"state": "unknown", "target": target, "checked_at": null, "stale": true});
    if !w.path.is_dir() {
        return unknown(target_setting);
    }
    let request = MergeRequest::new(&w.path, "HEAD").with_target(spec);
    let assessment = merge::assess(&Git::new(), &request);
    let cached = match &w.head {
        Head::Branch { commit, .. } => commit.as_ref(),
        Head::Detached(c) => Some(c),
    };
    if assessment.head.as_ref() != cached {
        return unknown(
            assessment
                .target
                .map_or(target_setting, |t| Value::from(t.reference)),
        );
    }
    let stale = assessment
        .notes
        .iter()
        .any(|n| matches!(n, Note::StaleTarget { .. } | Note::FreshnessUnknown));
    let state = match assessment.verdict {
        MergeVerdict::Included => "included",
        MergeVerdict::NotConfirmed => "not_confirmed",
        MergeVerdict::Unknown => "unknown",
    };
    let target = assessment.target.map(|t| t.reference);
    json!({
        "state": state,
        "target": target.map_or(target_setting, Value::from),
        "checked_at": rfc3339(now),
        "stale": stale,
    })
}

/// One row, before any look. Reads the worktree's lock file, so the registry must not be
/// locked by the caller.
pub(super) fn worktree_value(
    repo: &RepoRecord,
    w: &WorktreeRecord,
    settings: &RowSettings,
    now: i64,
) -> Value {
    row_value(repo, w, settings, lock_state(repo, w).0, now)
}

/// [`worktree_value`] for a caller that has read the lock file already.
fn row_value(
    repo: &RepoRecord,
    w: &WorktreeRecord,
    settings: &RowSettings,
    locked: bool,
    now: i64,
) -> Value {
    let main = w.admin_id.is_empty();
    let (branch, commit, detached) = match &w.head {
        Head::Branch { name, commit } => (Some(name.clone()), commit.clone(), false),
        Head::Detached(c) => (None, Some(c.clone()), true),
    };
    let activity = activity_value(&settings.idle, w, now);
    let mut protections = Vec::new();
    if main {
        protections.push("main");
    }
    if locked {
        protections.push("locked");
    }
    json!({
        "id": w.id.as_str(),
        "repo_id": repo.id.as_str(),
        "path": w.path.to_string_lossy(),
        "kind": if main { "main" } else { "linked" },
        "branch": branch,
        "head": commit.as_ref().map_or(NULL_COMMIT, |c| c.as_str()),
        "detached": detached,
        "presence": presence_text(w.presence),
        "coverage": coverage_value(reported_coverage(w)),
        "local_changes": {
            "state": "unknown", "staged": null, "unstaged": null,
            "untracked": null, "ignored": null,
        },
        "merge": {
            "state": "unknown", "target": settings.merge_target,
            "checked_at": null, "stale": false,
        },
        "activity": activity,
        "protections": protections,
        "cleanup": { "group": "current", "reasons": [] },
        // Filled from the repository snapshot after the request's looks are queued.
        "space": Value::Null,
    })
}

fn worktree_details(repo: &RepoRecord, w: &WorktreeRecord) -> Value {
    let (locked, reason) = lock_state(repo, w);
    json!({
        "admin_id": w.admin_id,
        "locked": locked,
        "lock_reason": reason,
        // Not scanned yet: an empty list is "none found by this daemon so far".
        "nested_repositories": [],
        "commits_at_risk": null,
        "local_data": {
            "staged_files": null, "unstaged_files": null,
            "untracked_files": null, "ignored_files": null,
        },
    })
}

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

    /// Publish `events.attentionChanged` when the attention list is not what was last
    /// published (or seeded). Called after every reconcile pass and every `repos.*` change,
    /// never with the registry locked. The registry is read, then dropped, before the stat
    /// that finds an offline volume. A poll of `diagnostics.status` never calls it.
    pub(super) fn refresh_attention(&self) {
        refresh_attention(&self.registry, &self.hub, &self.attention, true);
    }

    /// Record the attention list as it is, without telling anyone. Run when the live parts
    /// start, so the first pass is compared with startup, not with an empty list.
    pub(super) fn seed_attention(&self) {
        refresh_attention(&self.registry, &self.hub, &self.attention, false);
    }

    /// One snapshot for all rows of this repository in the request: the last
    /// known numbers, at once, never a wait for a scan. A repository whose numbers are
    /// missing or old is scanned on a background thread (one scan at a time, one per
    /// repository, no registry lock), and when the scan is done the worktrees whose numbers
    /// changed are announced as `events.worktreeChanged` with `fields: ["space"]`.
    /// Numbers not known yet are the documented "not measured" value (space_report.rs).
    ///
    /// The scan starts once no look is queued or running ([`Server::scan_turn`]), so call
    /// this after queueing the looks of the same request.
    pub(super) fn space_snapshot(
        &self,
        repo: &RepoRecord,
        siblings: &[WorktreeRecord],
        order: u64,
    ) -> crate::space_report::Snapshot {
        self.space.snapshot_after(
            repo,
            siblings,
            order,
            self.scan_turn(),
            space_notify(&self.hub, repo),
        )
    }

    /// Put the `needs_review` and `ready_to_remove` counts into a repository view, from the
    /// same look `worktrees.list` takes. Takes no registry lock while it looks.
    fn fill_review_counts(&self, view: &mut Value) -> Result<(), RpcError> {
        let Some(id) = view["id"].as_str() else {
            return Ok(());
        };
        let counted = self.counted(&RepoId::new(id))?;
        let (review, ready) = counted.as_ref().map_or((0, 0), |c| {
            self.review_counts(c, self.ask_counts(c, self.first_look_deadline()))
        });
        set_counts(view, review, ready);
        Ok(())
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

    // ---- repos.list ---------------------------------------------------------

    pub(super) fn repos_list(&self, call: &Call<'_>) -> Result<Reply, RpcError> {
        unknown_keys(call.params, &["volume_id"], "")?;
        let volume = match call.params.get("volume_id") {
            None => None,
            Some(Value::String(s)) if id_with_prefix(s, "vol_") => Some(s.clone()),
            Some(_) => return Err(RpcError::invalid_params("volume_id", "Needs a volume id.")),
        };
        let (repos, mut views) = {
            let reg = self.registry();
            let repos: Vec<RepoRecord> = reg
                .repos()?
                .into_iter()
                .filter(|r| volume.as_ref().is_none_or(|v| *v == r.volume_key()))
                .collect();
            let views = repos
                .iter()
                .map(|r| repo_value(&reg, r))
                .collect::<Result<Vec<_>, _>>()?;
            (repos, views)
        };
        // Git and the idle check run with no lock held.
        // One deadline for the whole call, however many repositories are cold, and every
        // repository is asked about before any is waited for.
        let how = self.first_look_deadline();
        let counted = repos
            .iter()
            .map(|repo| self.counted(&repo.id))
            .collect::<Result<Vec<_>, _>>()?;
        let asked: Vec<_> = counted
            .iter()
            .map(|c| c.as_ref().map(|c| self.ask_counts(c, how)))
            .collect();
        for ((view, counted), asking) in views.iter_mut().zip(&counted).zip(asked) {
            let (review, ready) = counted
                .as_ref()
                .zip(asking)
                .map_or((0, 0), |(c, a)| self.review_counts(c, a));
            set_counts(view, review, ready);
        }
        let volumes: Vec<Value> = volumes_of(&repos, self.attention.free.as_ref())
            .iter()
            .map(VolumeInfo::to_value)
            .collect();
        Ok(Reply::ok(json!({ "repos": views, "volumes": volumes })))
    }

    // ---- repos.enroll -------------------------------------------------------

    pub(super) fn repos_enroll(&self, call: &Call<'_>) -> Result<Reply, RpcError> {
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

    pub(super) fn repos_pause(&self, call: &Call<'_>) -> Result<Reply, RpcError> {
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

    pub(super) fn repos_resume(&self, call: &Call<'_>) -> Result<Reply, RpcError> {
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
    pub(super) fn repos_remove(&self, call: &Call<'_>) -> Result<Reply, RpcError> {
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

    // ---- worktrees.list -----------------------------------------------------

    pub(super) fn worktrees_list(&self, call: &Call<'_>) -> Result<Reply, RpcError> {
        unknown_keys(call.params, &["repo_id"], "")?;
        let only = match call.params.get("repo_id") {
            None => None,
            Some(Value::String(s)) if id_with_prefix(s, "repo_") => Some(RepoId::new(s.clone())),
            Some(_) => return Err(RpcError::invalid_params("repo_id", "Needs a repo id.")),
        };
        let now = now_secs();
        // Registry first, and only reads of it: repositories, rows and settings as they
        // are together. Everything else runs after the lock is released.
        let mut read = Vec::new();
        let order;
        {
            let reg = self.registry();
            order = crate::space_report::read_order();
            let repos = match &only {
                None => reg.repos()?,
                Some(id) => vec![reg
                    .repo(id)?
                    .ok_or_else(|| RpcError::repo_not_found(id.as_str()))?],
            };
            for repo in repos {
                let settings = Self::removal_settings(&reg, &repo)?;
                let records = reg.worktrees(&repo.id)?;
                if records.is_empty() {
                    continue;
                }
                let shown = RowSettings::read(&reg, &repo, settings.policy)?;
                read.push((repo, records, shown));
            }
        }
        let mut values: Vec<Vec<Value>> = read
            .iter()
            .map(|(repo, records, shown)| {
                records
                    .iter()
                    .map(|w| worktree_value(repo, w, shown, now))
                    .collect()
            })
            .collect();
        // The same look `cleanup.candidates` takes, so the two screens agree.
        // One budget for the whole call: a worktree never looked at is waited for only
        // until it runs out, then shown as not looked at (the worker's event fills it in).
        let how = self.first_look_deadline();
        let asked: Vec<_> = read
            .iter()
            .map(|(repo, records, _)| self.ask(repo, records.iter().collect(), how))
            .collect();
        for (asking, values) in asked.into_iter().zip(&mut values) {
            for (value, look) in values.iter_mut().zip(self.answer(asking)) {
                apply_look(value, look);
            }
        }
        // Space last: a scan it starts waits for every look queued above, the refreshes of
        // expired ones included.
        let mut out = Vec::with_capacity(read.iter().map(|e| e.1.len()).sum());
        for ((repo, records, _), values) in read.iter().zip(values) {
            let space = self.space_snapshot(repo, records, order);
            for (w, mut value) in records.iter().zip(values) {
                value["space"] = space.value(w);
                out.push(value);
            }
        }
        Ok(Reply::ok(json!({ "worktrees": out })))
    }

    // ---- worktrees.inspect --------------------------------------------------

    pub(super) fn worktrees_inspect(&self, call: &Call<'_>) -> Result<Reply, RpcError> {
        unknown_keys(call.params, &["worktree_id"], "")?;
        let id = match call.params.get("worktree_id") {
            Some(Value::String(s)) if id_with_prefix(s, "wt_") => WorktreeId::new(s.clone()),
            _ => {
                return Err(RpcError::invalid_params(
                    "worktree_id",
                    "Needs a worktree id.",
                ))
            }
        };
        let not_found = || {
            RpcError::new(ErrorKind::WorktreeNotFound, "The worktree id is unknown.")
                .with_details(json!({ "worktree_ids": [id.as_str()], "field": "worktree_id" }))
        };
        let find = |reg: &Registry| -> Result<(WorktreeRecord, RepoRecord), RpcError> {
            let w = reg.worktree(&id)?.ok_or_else(not_found)?;
            let repo = reg.repo(&w.repo)?.ok_or_else(not_found)?;
            Ok((w, repo))
        };
        // The lock file is read first, with the registry free, so a disk that is slow to
        // answer holds up no other call. Everything the answer is judged by is read after
        // it, in one hold: what was saved while that read waited applies.
        let (w, repo) = find(&self.registry())?;
        let locked = lock_state(&repo, &w).0;
        let reg = self.registry();
        let (w, repo) = find(&reg)?;
        let now = now_secs();
        let settings = Self::removal_settings(&reg, &repo)?;
        let shown = RowSettings::read(&reg, &repo, settings.policy)?;
        let siblings = reg.worktrees(&repo.id)?;
        let order = crate::space_report::read_order();
        // Git can be slow: never ask it with the registry locked.
        drop(reg);
        let mut worktree = row_value(&repo, &w, &shown, locked, now);
        let target_setting = shown.merge_target;
        // The list's look, then the merge answer with its exact target and freshness.
        self.classify_into(
            &repo,
            &w,
            &settings,
            &mut worktree,
            now,
            super::removal::Look::Fresh,
        );
        // After the fresh look, so a scan this starts does not run alongside it.
        worktree["space"] = self.space_snapshot(&repo, &siblings, order).value(&w);
        worktree["merge"] = merge_value(&w, target_setting, now);
        Ok(Reply::ok(json!({
            "worktree": worktree,
            "details": worktree_details(&repo, &w),
        })))
    }

    // ---- diagnostics.status -------------------------------------------------

    pub(super) fn diagnostics_status(&self, call: &Call<'_>) -> Result<Reply, RpcError> {
        unknown_keys(call.params, &[], "")?;
        let now = now_secs();
        let started = self
            .started
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0));
        let reg = self.registry();
        let schema_version = reg.schema_version()?;
        let repos = reg.repos()?;
        let mut counts = CoverageCounts::default();
        for repo in &repos {
            for w in reg.worktrees(&repo.id)? {
                counts.add(reported_coverage(&w));
            }
        }
        let attention = attention_items(&attention_inputs(&reg)?, &self.attention);
        let volumes: Vec<Value> = volumes_of(&repos, self.attention.free.as_ref())
            .iter()
            .map(VolumeInfo::to_value)
            .collect();
        let (launchers, delegations) = self.observed_values(now);
        Ok(Reply::ok(json!({
            "api_version": super::API_VERSION,
            "daemon": {
                "version": env!("CARGO_PKG_VERSION"),
                "pid": std::process::id(),
                "started_at": rfc3339(started),
                "uptime_seconds": (now - started).max(0),
            },
            "socket_path": self.socket_path.to_string_lossy(),
            "registry": { "state": "ok", "schema_version": schema_version },
            "volumes": volumes,
            "counts": {
                "repos": repos.len(),
                "worktrees": counts.worktrees,
                "managed": counts.managed,
                "pending": counts.pending,
                "missed": counts.missed,
                "unmanaged": counts.unmanaged,
                "unknown": counts.unknown,
            },
            // From the shim spool (live.rs). Empty until the daemon reads it.
            "launchers": launchers,
            "delegations": delegations,
            "attention": attention,
        })))
    }
}

/// Compare the attention list with the one last recorded, record it, and (unless
/// `publish` is false, which is how it is seeded) publish `events.attentionChanged` with
/// the current items when they differ. A list never looked at counts as empty.
///
/// `ctx.last` is held across the read and the publish, so two refreshes cannot publish out
/// of order. The registry is locked only to read, and never by a caller that is waiting
/// for `ctx.last`, so the order is always `last` first, then the registry or the hub.
pub(super) fn refresh_attention(
    registry: &Mutex<Registry>,
    hub: &Mutex<super::Hub>,
    ctx: &Attention,
    publish: bool,
) {
    let mut last = lock(&ctx.last);
    let inputs = {
        let reg = lock(registry);
        attention_inputs(&reg)
    };
    let items = match inputs {
        // The stat that finds an offline volume or a low one runs with the registry unlocked.
        Ok(inputs) => attention_items(&inputs, ctx),
        // A registry that cannot be read says nothing about coverage, so no "all clear" is
        // published from it. If passes have kept failing, that is itself the news.
        Err(e) if ctx.in_trouble() => {
            eprintln!("tadpoled: attention list unavailable: {}", e.message);
            vec![trouble_item()]
        }
        Err(e) => {
            eprintln!("tadpoled: attention list unavailable: {}", e.message);
            return;
        }
    };
    let changed = last
        .as_ref()
        .map_or(!items.is_empty(), |before| *before != items);
    *last = Some(items.clone());
    if publish && changed {
        lock(hub).publish(
            Topic::Attention,
            "events.attentionChanged",
            &json!({ "attention": items }),
        );
    }
}

/// What a background space scan of `repo` calls when it is done: each worktree whose
/// numbers changed is announced as `events.worktreeChanged` with `fields: ["space"]`.
pub(super) fn space_notify(
    hub: &Arc<Mutex<super::Hub>>,
    repo: &RepoRecord,
) -> crate::space_report::Notify {
    let hub = Arc::clone(hub);
    let repo_id = repo.id.clone();
    Box::new(move |ids| {
        let mut hub = lock(&hub);
        for id in ids {
            hub.publish(
                Topic::Worktrees,
                "events.worktreeChanged",
                &json!({
                    "change": "updated",
                    "repo_id": repo_id.as_str(),
                    "worktree_id": id,
                    "fields": ["space"],
                }),
            );
        }
    })
}
