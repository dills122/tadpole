//! Cleanup classification building blocks (items 4.3 to 4.5).

pub mod activity;
pub mod groups;
pub mod merge;
pub mod observed;

#[cfg(test)]
mod sandbox {
    use crate::git::Git;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    static N: AtomicU64 = AtomicU64::new(0);

    pub(super) struct Sandbox {
        pub(super) root: PathBuf,
    }

    impl Sandbox {
        pub(super) fn new(suite: &str, label: &str) -> Self {
            let n = N.fetch_add(1, Ordering::Relaxed);
            let root = std::env::temp_dir().join(format!(
                "tadpole-{suite}-{label}-{}-{n}",
                std::process::id()
            ));
            fs::create_dir_all(root.join("home")).unwrap();
            Self {
                root: root.canonicalize().unwrap(),
            }
        }
        fn home(&self) -> PathBuf {
            self.root.join("home")
        }
        pub(super) fn git(&self) -> Git {
            Git::new().scrubbed(self.home())
        }
        pub(super) fn p(&self, name: &str) -> PathBuf {
            self.root.join(name)
        }
        /// Raw git, independent of the code under test. Returns trimmed stdout.
        pub(super) fn g(&self, cwd: &Path, args: &[&str]) -> String {
            self.g_env(cwd, args, &[])
        }
        fn g_env(&self, cwd: &Path, args: &[&str], env: &[(&str, &str)]) -> String {
            use crate::git::testutil::{checked, git_cmd_undated};
            let mut cmd = git_cmd_undated(&self.home(), cwd, args);
            cmd.envs(env.iter().copied());
            checked(cmd, args)
        }
        /// Commits a file change on the current branch of `repo`.
        pub(super) fn commit(&self, repo: &Path, file: &str, msg: &str) -> String {
            fs::write(repo.join(file), msg).unwrap();
            self.g(repo, &["add", "-A"]);
            self.g(repo, &["commit", "-q", "-m", msg]);
            self.g(repo, &["rev-parse", "HEAD"])
        }
        /// Like [`Sandbox::commit`] with author and committer date `iso`.
        pub(super) fn commit_dated(&self, repo: &Path, file: &str, msg: &str, iso: &str) -> String {
            fs::write(repo.join(file), msg).unwrap();
            self.g(repo, &["add", "-A"]);
            let env = [("GIT_AUTHOR_DATE", iso), ("GIT_COMMITTER_DATE", iso)];
            self.g_env(repo, &["commit", "-q", "-m", msg], &env);
            self.g(repo, &["rev-parse", "HEAD"])
        }
        /// Bare `origin` plus a working clone `a` on `main` with one commit, pushed.
        pub(super) fn with_origin(&self) -> PathBuf {
            let origin = self.p("origin.git");
            fs::create_dir_all(&origin).unwrap();
            self.g(&origin, &["init", "-q", "--bare", "-b", "main"]);
            let a = self.p("a");
            self.g(&self.root, &["clone", "-q", origin.to_str().unwrap(), "a"]);
            self.g(&a, &["checkout", "-q", "-b", "main"]);
            self.commit(&a, "base.txt", "base");
            self.g(&a, &["push", "-q", "-u", "origin", "main"]);
            // Gives the clone the remote default-branch pointer a real clone has.
            self.g(&a, &["remote", "set-head", "origin", "main"]);
            self.g(&a, &["fetch", "-q", "origin"]);
            a
        }
    }

    impl Drop for Sandbox {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }
}
