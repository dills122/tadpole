//! Answers a request from the kept looks: queues what is missing or old, waits within the one
//! budget of the call, and shows what there is.
//!
//! The locks it takes, and their order, are in [`state`](super::state).

#[cfg(test)]
use std::sync::atomic::Ordering;
use std::time::Instant;

use serde_json::Value;
use tadpole_core::types::RepoId;

use super::classification::cleanup_group;
use super::look::{apply_look, kind_of, shown, store_glance, take_look, Depth, Glance, Policy};
use super::look_worker::announce;
use crate::registry::{Registry, RepoRecord, WorktreeRecord};
use crate::remove::Settings;
use crate::server::{lock, RpcError, Server};

/// How a handler wants a worktree looked at.
#[derive(Clone, Copy)]
pub(in crate::server) enum Look {
    /// A fresh look now, however long it takes (`worktrees.inspect`).
    Fresh,
    /// The last look, at once, however old; an old or missing one is refreshed in the
    /// background. Nothing looked at yet: wait for the first look until the instant given,
    /// then answer without it.
    Cached { wait_until: Instant },
}

/// What one call has asked about rows of one repository: [`Server::ask`] queues,
/// [`Server::answer`] waits and reads.
pub(in crate::server) struct Asking<'a> {
    repo: &'a RepoRecord,
    /// A paused or absent repository: nothing is read or queued.
    untouched: bool,
    rows: Vec<&'a WorktreeRecord>,
    /// The rows waited for: their place in `rows`, and when the look there was to show
    /// then was made.
    waiting: Vec<(usize, Option<Instant>)>,
    wait_until: Instant,
}

/// The rows of one repository that its counts are made of.
pub(in crate::server) struct Counted {
    repo: RepoRecord,
    rows: Vec<WorktreeRecord>,
    cutoff: Option<i64>,
}

impl Server {
    /// Looks at one worktree through the removal engine (the same preview as
    /// `cleanup.candidates`) and fills its state fields. Runs Git and the idle check, so the
    /// registry must not be locked by the caller.
    ///
    /// With [`Look::Cached`] (the list) the last look is shown at once, however old, and
    /// an old one is refreshed on the background worker; `checked_at` stays the time of
    /// the look shown. [`Look::Fresh`] (`worktrees.inspect`) makes a new look and waits.
    pub(in crate::server) fn classify_into(
        &self,
        repo: &RepoRecord,
        w: &WorktreeRecord,
        settings: &Settings,
        value: &mut Value,
        now: i64,
        how: Look,
    ) {
        apply_look(value, self.look(repo, w, settings, now, how));
    }

    /// The deadline for the first looks of one call.
    pub(in crate::server) fn first_look_deadline(&self) -> Look {
        Look::Cached {
            wait_until: Instant::now() + self.removal.wait,
        }
    }

    /// The one look at a worktree that the list, the repository counts and the cleanup
    /// screen take, so they cannot disagree. A call over many rows takes it a repository at
    /// a time ([`Server::ask`], [`Server::answer`]); this is the same for one row.
    /// `None`: nobody could look (paused or absent repository, the engine could not, or
    /// the first look is not done yet).
    /// Runs Git and the idle check: the registry must not be locked by the caller.
    fn look(
        &self,
        repo: &RepoRecord,
        w: &WorktreeRecord,
        settings: &Settings,
        now: i64,
        how: Look,
    ) -> Option<Glance> {
        if matches!(how, Look::Fresh) {
            if Self::untouchable(repo).is_some() {
                return None;
            }
            let _preview = self.removal.own.preview();
            let running = self.removal.own.look(&w.path);
            let glance = take_look(
                &self.removal.env,
                &running,
                repo,
                w,
                settings,
                now,
                Depth::Full,
            );
            drop(running);
            let glance = glance?;
            lock(&self.removal.failed).remove(&w.path);
            // Not kept over a newer check if the policy moved while this one was made.
            let reg = self.registry();
            let mut changed = false;
            if Self::removal_settings(&reg, repo)
                .is_ok_and(|s| Policy::of(&s) == glance.basis.policy)
            {
                // It stands as of now: a batch read before this, and still on its way
                // or waiting, must not replace it (#998). `served` is held so a worker
                // cannot check and store around these two.
                let mut served = lock(&self.removal.served);
                if reg
                    .worktree(&w.id)
                    .is_ok_and(|r| r.is_some_and(|r| r.last_activity == w.last_activity))
                {
                    lock(&self.removal.looks)
                        .repos
                        .entry(repo.id.as_str().to_owned())
                        .or_default()
                        .note(&w.path, &glance.basis, crate::space_report::read_order());
                    // A look this one replaces ends without a word, so a row shown
                    // otherwise is announced from here.
                    let now = shown(kind_of(w), Some(&glance));
                    changed = served.get(&w.path).is_some_and(|was| *was != now);
                    if changed {
                        served.insert(w.path.clone(), now);
                    }
                }
                store_glance(&self.removal.glances, &w.path, glance.clone());
            }
            drop(reg);
            if changed {
                announce(&mut lock(&self.hub), &repo.id, &w.id);
            }
            return Some(glance);
        }
        self.answer(self.ask(repo, vec![w], how)).pop().flatten()
    }

    /// The first half of one call's look at rows of one repository. Rows whose look is
    /// missing or older than the cache time are queued in one batch, those the call waits
    /// for first and linked worktrees before the main checkout. A call over several
    /// repositories asks about every one before it waits, so its one budget is waited once.
    pub(in crate::server) fn ask<'a>(
        &self,
        repo: &'a RepoRecord,
        rows: Vec<&'a WorktreeRecord>,
        how: Look,
    ) -> Asking<'a> {
        // A fresh look is made by its own caller: the worker has nothing to do for it.
        let wait_until = match how {
            Look::Cached { wait_until } => Some(wait_until),
            Look::Fresh => None,
        };
        let mut asking = Asking {
            repo,
            untouched: wait_until.is_none() || Self::untouchable(repo).is_some(),
            rows,
            waiting: Vec::new(),
            wait_until: wait_until.unwrap_or_else(Instant::now),
        };
        if asking.untouched {
            return asking;
        }
        let kept = self.kept(repo, &asking.rows);
        let (mut first, mut behind) = (Vec::new(), Vec::new());
        {
            let failed = lock(&self.removal.failed);
            for (at, (w, g)) in asking.rows.iter().zip(&kept).enumerate() {
                match g {
                    Some(g) if g.at.elapsed() < self.removal.ttl => {}
                    // A young enough look is shown while the new one is made.
                    Some(g) if g.at.elapsed() < self.removal.stale_after => behind.push(*w),
                    // A look that failed lately is not waited for and not repeated yet: the
                    // row says "not looked at", and the retry after the cache time runs in
                    // the background.
                    None if failed.contains_key(&w.path) => {
                        if failed[&w.path].elapsed() >= self.removal.retry_failed {
                            behind.push(*w);
                        }
                    }
                    // Otherwise the worker has until the deadline: then the old look, or
                    // "not looked at", is shown.
                    g => {
                        asking.waiting.push((at, g.as_ref().map(|g| g.at)));
                        first.push(*w);
                    }
                }
            }
        }
        first.sort_by_key(|w| w.admin_id.is_empty());
        first.append(&mut behind);
        if !first.is_empty() {
            self.queue_looks(repo, &first, Some(asking.wait_until));
        }
        asking
    }

    /// The second half: waits, within the call's one budget, for what it asked about, then
    /// reads what is shown, in the order of the rows.
    pub(in crate::server) fn answer(&self, asking: Asking<'_>) -> Vec<Option<Glance>> {
        let Asking {
            repo,
            untouched,
            rows,
            waiting,
            wait_until,
        } = asking;
        if untouched {
            return rows.iter().map(|_| None).collect();
        }
        self.wait_for(repo, &rows, waiting, wait_until);
        let (looks, overtaken) = self.show_rows(repo, &rows);
        // A check that ran under an old policy may have ended before its row was ever
        // shown, so nothing announced it. Ask again: its end is announced now that the
        // row is in `served`.
        if !overtaken.is_empty() {
            self.queue_looks(repo, &overtaken, Some(wait_until));
        }
        looks
    }

    /// Each row's kept look, if it was judged under what applies now. Only such a look can
    /// be shown, however young: a changed activity, idle period or merge target changes the
    /// classification, and an out-of-date "ready to remove" must never be shown. Age alone
    /// only asks for a new one. The policy is read from the registry each time, not from
    /// what the call read when it started.
    fn kept(&self, repo: &RepoRecord, rows: &[&WorktreeRecord]) -> Vec<Option<Glance>> {
        let mut out = Vec::with_capacity(rows.len());
        for some in rows.chunks(self.removal.rows_per_hold) {
            let reg = self.registry();
            let policy = Self::removal_settings(&reg, repo)
                .ok()
                .map(|s| Policy::of(&s));
            let glances = lock(&self.removal.glances);
            out.extend(some.iter().map(|w| {
                let policy = policy.as_ref()?;
                glances
                    .get(&w.path)
                    .filter(|g| g.basis.is(w, policy))
                    .cloned()
            }));
        }
        out
    }

    /// Waits until each of `waiting` has an answer or the deadline passes. A check that
    /// ended under a policy that has since changed is asked for once more. Rows are waited
    /// for one after another, so a wake costs one row however many are still open.
    fn wait_for(
        &self,
        repo: &RepoRecord,
        rows: &[&WorktreeRecord],
        waiting: Vec<(usize, Option<Instant>)>,
        wait_until: Instant,
    ) {
        #[cfg(test)]
        {
            let stale = waiting.iter().filter(|(_, old)| old.is_some()).count();
            self.removal.stale_waits.fetch_add(stale, Ordering::SeqCst);
            self.removal
                .waits_begun
                .fetch_add(waiting.len(), Ordering::SeqCst);
        }
        let policy = || {
            Self::removal_settings(&self.registry(), repo)
                .ok()
                .map(|s| Policy::of(&s))
        };
        let (counter, wake) = &*self.removal.settled;
        for (at, old) in waiting {
            let w = rows[at];
            let mut asked_again = false;
            loop {
                // Read before the checks: a look that ends while they run is not slept
                // through.
                let seen = *lock(counter);
                if Instant::now() >= wait_until {
                    return;
                }
                let queued = || {
                    lock(&self.removal.looks)
                        .repos
                        .get(repo.id.as_str())
                        .is_some_and(|q| q.queued.contains(&w.path))
                };
                let was_queued = queued();
                let held = lock(&self.removal.glances)
                    .get(&w.path)
                    .map(|g| (g.at, g.basis.clone()));
                // A newer look than the one there was to show, judged under what applies.
                if held.as_ref().is_some_and(|(made, basis)| {
                    Some(*made) != old && policy().is_some_and(|p| basis.is(w, &p))
                }) {
                    break;
                }
                if !was_queued {
                    let overtaken = !asked_again
                        && held
                            .is_some_and(|(_, basis)| policy().is_some_and(|p| basis.policy != p));
                    if !overtaken {
                        break;
                    }
                    asked_again = true;
                    self.queue_looks(repo, &[w], Some(wait_until));
                    continue;
                }
                let now_seen = lock(counter);
                // Measured here: the checks above can wait for the registry.
                let left = wait_until.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return;
                }
                // Asked again with the counter held: a pause empties the queue without
                // finishing a look, and takes the counter before it wakes the waiters.
                if *now_seen == seen && queued() {
                    drop(
                        wake.wait_timeout(now_seen, left)
                            .unwrap_or_else(std::sync::PoisonError::into_inner),
                    );
                }
            }
        }
    }

    /// Reads the looks shown and records them as one step against the worker's
    /// store-and-compare (it holds `served` for both), so a look finished just as a call
    /// gives up waiting is either seen by the call or announced to it. The registry is held
    /// too: a settings write either comes first and applies here, or finds the row in
    /// `served` and announces it. A few rows a hold.
    ///
    /// Also returns the rows whose kept look was judged under a policy since changed.
    fn show_rows<'a>(
        &self,
        repo: &RepoRecord,
        rows: &[&'a WorktreeRecord],
    ) -> (Vec<Option<Glance>>, Vec<&'a WorktreeRecord>) {
        let mut out = Vec::with_capacity(rows.len());
        let mut overtaken = Vec::new();
        for some in rows.chunks(self.removal.rows_per_hold) {
            let reg = self.registry();
            let policy = Self::removal_settings(&reg, repo)
                .ok()
                .map(|s| Policy::of(&s));
            let mut served = lock(&self.removal.served);
            let glances = lock(&self.removal.glances);
            for w in some {
                let held = glances.get(&w.path);
                let look = held
                    .filter(|g| policy.as_ref().is_some_and(|p| g.basis.is(w, p)))
                    .cloned();
                served.insert(w.path.clone(), shown(kind_of(w), look.as_ref()));
                if look.is_none()
                    && held.is_some_and(|g| policy.as_ref().is_some_and(|p| g.basis.policy != *p))
                {
                    overtaken.push(*w);
                }
                out.push(look);
            }
        }
        (out, overtaken)
    }

    /// What [`Server::review_counts`] counts in a repository, read in one hold.
    pub(in crate::server) fn counted(&self, id: &RepoId) -> Result<Option<Counted>, RpcError> {
        let reg = self.registry();
        let Some(repo) = reg.repo(id)? else {
            return Ok(None);
        };
        // A registry that cannot say what applies fails the call, as for the rows.
        Self::removal_settings(&reg, &repo)?;
        let mut rows = reg.worktrees(id)?;
        rows.retain(|w| !w.admin_id.is_empty());
        let cutoff = crate::install_epoch::cutoff_for(&reg, id)?;
        Ok(Some(Counted { repo, rows, cutoff }))
    }

    /// The policy of every repository the service looks at.
    pub(in crate::server) fn policies(reg: &Registry) -> Vec<(RepoId, Policy)> {
        let Ok(repos) = reg.repos() else {
            return Vec::new();
        };
        repos
            .iter()
            .filter(|r| Self::untouchable(r).is_none())
            .filter_map(|r| {
                let settings = Self::removal_settings(reg, r).ok()?;
                Some((r.id.clone(), Policy::of(&settings)))
            })
            .collect()
    }

    /// After a settings write: says which shown worktrees are now judged differently from
    /// `before`, so a screen reads again (the Cleanup screen reads on this event only).
    /// Nothing is looked at here; the next request does that (issue #969).
    pub(in crate::server) fn announce_rejudged(&self, before: &[(RepoId, Policy)]) {
        let rows: Vec<(RepoId, WorktreeRecord)> = {
            let reg = self.registry();
            Self::policies(&reg)
                .into_iter()
                .filter(|(repo, now)| before.iter().any(|(r, was)| r == repo && was != now))
                .filter_map(|(repo, _)| {
                    let rows = reg.worktrees(&repo).ok()?;
                    Some(rows.into_iter().map(move |w| (repo.clone(), w)))
                })
                .flatten()
                .collect()
        };
        let shown: Vec<(RepoId, WorktreeRecord)> = {
            let served = lock(&self.removal.served);
            rows.into_iter()
                .filter(|(_, w)| served.contains_key(&w.path))
                .collect()
        };
        let mut hub = lock(&self.hub);
        for (repo, w) in &shown {
            announce(&mut hub, repo, &w.id);
        }
    }

    /// How many of a repository's worktrees `worktrees.list` shows as `needs_review` and as
    /// `ready_to_remove` (the `repos.list` counts, issue #202). Each worktree gets the
    /// list's own look, through the same short-lived cache, so a repository row and the
    /// list agree, and the ready count is the cleanup screen's. A worktree nobody could look
    /// at counts as the list shows it (`needs_review`): never a measured zero. The main
    /// checkout is protected, so it is never counted and is not looked at here.
    pub(in crate::server) fn review_counts(
        &self,
        counted: &Counted,
        asking: Asking<'_>,
    ) -> (u64, u64) {
        let (mut review, mut ready) = (0, 0);
        for (w, look) in counted.rows.iter().zip(self.answer(asking)) {
            let group = match look {
                Some(g) => cleanup_group(g.classification.group),
                None => "needs_review",
            };
            match group {
                // A worktree created before Tadpole was installed is still listed with its
                // group and removable by the same rules, but it is not Tadpole's to count
                // as needing attention.
                "needs_review"
                    if !crate::install_epoch::is_legacy_row(
                        &counted.repo.common_dir,
                        w,
                        counted.cutoff,
                    ) =>
                {
                    review += 1
                }
                "ready_to_remove" => ready += 1,
                _ => {}
            }
        }
        (review, ready)
    }

    /// [`Server::ask`] for the rows [`Server::review_counts`] counts.
    pub(in crate::server) fn ask_counts<'a>(&self, counted: &'a Counted, how: Look) -> Asking<'a> {
        self.ask(&counted.repo, counted.rows.iter().collect(), how)
    }
}
