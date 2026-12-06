//! Disposable synthetic repositories. Git's global and system config are off
//! (`HOME` points inside the fixture), so results do not depend on the host.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use crate::gitcmd::Env;

pub struct Fixture {
    _tmp: Option<tempfile::TempDir>,
    root: PathBuf,
    home: PathBuf,
    repo: PathBuf,
}

/// Which parts of a Git LFS setup a fixture carries. No git-lfs is installed
/// or needed: the pieces are files and config that Git itself reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LfsShape {
    /// `.gitattributes` filter and pointer files only.
    FilterOnly,
    /// A `post-checkout` hook as `git lfs install` writes it, no attributes.
    HookOnly,
    /// Attributes, pointer files, filter config and hook.
    Full,
}

/// Husky layouts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Husky {
    /// `core.hooksPath=.husky`, hooks tracked in `.husky/`.
    V8,
    /// `core.hooksPath=.husky/_`, generated and ignored `.husky/_/<hook>` stubs.
    V9,
}

fn canonical(p: &Path) -> PathBuf {
    p.canonicalize().unwrap_or_else(|_| p.to_path_buf())
}

impl Fixture {
    /// A temp root with a `home` directory and no repository yet.
    pub fn empty(label: &str) -> Self {
        Self::empty_in(None, label)
    }

    /// Like [`Fixture::empty`], with the temp directory created inside `base`.
    pub fn empty_in(base: Option<&Path>, label: &str) -> Self {
        let prefix = format!("treepool-census-{label}-");
        let mut b = tempfile::Builder::new();
        b.prefix(&prefix);
        let tmp = match base {
            Some(base) => b.tempdir_in(base),
            None => b.tempdir(),
        }
        .expect("tempdir");
        let root = canonical(tmp.path());
        let mut fx = Self::at(&root);
        fx._tmp = Some(tmp);
        fx
    }

    /// A fixture rooted at an existing directory (`root/home`, `root/repo`).
    pub fn at(root: &Path) -> Self {
        let root = canonical(root);
        let home = root.join("home");
        fs::create_dir_all(&home).expect("home");
        Self {
            _tmp: None,
            repo: root.join("repo"),
            home,
            root,
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn home(&self) -> &Path {
        &self.home
    }
    pub fn repo(&self) -> &Path {
        &self.repo
    }

    fn env(&self) -> Env {
        Env {
            scrub_home: Some(self.home.clone()),
        }
    }

    /// Runs git in `cwd`. Panics on failure (fixture setup must succeed).
    pub fn git_in(&self, cwd: &Path, args: &[&str]) -> String {
        let out = self
            .env()
            .command(cwd)
            .args(args)
            .stderr(Stdio::piped())
            .output()
            .expect("spawn git");
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim_end().to_string()
    }

    /// Runs git in `cwd` and returns the exit code (no panic).
    pub fn git_status(&self, cwd: &Path, args: &[&str]) -> Option<i32> {
        self.env()
            .command(cwd)
            .args(args)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .ok()
            .and_then(|s| s.code())
    }

    pub fn g(&self, args: &[&str]) -> String {
        self.git_in(&self.repo, args)
    }

    pub fn init_repo(&self) {
        fs::create_dir_all(&self.repo).expect("repo dir");
        self.g(&["init", "-q", "-b", "main"]);
    }

    pub fn write(&self, rel: &str, content: &str) {
        let p = self.repo.join(rel);
        fs::create_dir_all(p.parent().expect("parent")).expect("mkdir");
        fs::write(p, content).expect("write");
    }

    pub fn make_executable(&self, rel: &str) {
        fs::set_permissions(self.repo.join(rel), fs::Permissions::from_mode(0o755)).expect("chmod");
    }

    pub fn commit_all(&self, msg: &str) {
        self.g(&["add", "-A"]);
        self.g(&["commit", "-q", "-m", msg]);
    }

    /// A repository with `n` distinct text files of `size` bytes each
    /// (`f0.txt`, `f1.txt`, ...) in one commit.
    pub fn plain(label: &str, n: usize, size: usize) -> Self {
        Self::plain_in(None, label, n, size)
    }

    pub fn plain_in(base: Option<&Path>, label: &str, n: usize, size: usize) -> Self {
        let fx = Self::empty_in(base, label);
        fx.init_repo();
        fx.fill_plain(n, size);
        fx.commit_all("base");
        fx
    }

    pub fn fill_plain(&self, n: usize, size: usize) {
        for i in 0..n {
            let c = (b'a' + (i % 26) as u8) as char;
            // Distinct content per file even beyond 26 files.
            let head = format!("{i}:");
            let body: String = std::iter::repeat_n(c, size.saturating_sub(head.len())).collect();
            self.write(&format!("f{i}.txt"), &format!("{head}{body}"));
        }
    }

    /// Adds a worktree `root/<name>` detached at HEAD with plain Git.
    pub fn add_worktree(&self, name: &str) -> PathBuf {
        let p = self.root.join(name);
        self.g(&["worktree", "add", "-q", "--detach", &p.to_string_lossy()]);
        canonical(&p)
    }

    /// Commits a gitlink at `path` (a submodule entry), no submodule clone needed.
    pub fn add_gitlink(&self, path: &str) {
        let oid = "1".repeat(40);
        self.g(&[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("160000,{oid},{path}"),
        ]);
        self.write(
            ".gitmodules",
            &format!("[submodule \"s\"]\n\tpath = {path}\n\turl = ./nowhere\n"),
        );
        self.g(&["add", ".gitmodules"]);
        self.g(&["commit", "-q", "-m", "gitlink"]);
    }

    /// Text of the post-checkout hook `git lfs install` writes, from memory of
    /// its output [unverified wording]. Appends to `marker` first so a test can
    /// see that Git ran it. The engine reads only that the hook is an executable
    /// file, never its text.
    pub fn lfs_hook(marker: &Path) -> String {
        format!(
            "#!/bin/sh\necho ran >> '{}'\ncommand -v git-lfs >/dev/null 2>&1 || {{ echo >&2 \"This repository is configured for Git LFS but 'git-lfs' was not found on your path.\"; exit 2; }}\ngit lfs post-checkout \"$@\"\n",
            marker.display()
        )
    }

    pub fn marker(&self) -> PathBuf {
        self.root.join("hook-ran.marker")
    }

    fn write_hook(&self, rel: &str, marker: &Path) {
        self.write(
            rel,
            &format!("#!/bin/sh\necho ran >> '{}'\n", marker.display()),
        );
        self.make_executable(rel);
    }

    fn pointer(oid_seed: usize, size: usize) -> String {
        format!(
            "version https://git-lfs.github.com/spec/v1\noid sha256:{:064x}\nsize {size}\n",
            oid_seed
        )
    }

    /// A repository with `n_text` ordinary files (1000 bytes) and `n_lfs` LFS
    /// pointer files (`*.bin`), in the shape asked for.
    pub fn lfs_in(base: Option<&Path>, shape: LfsShape, n_text: usize, n_lfs: usize) -> Self {
        let fx = Self::empty_in(base, "lfs");
        fx.init_repo();
        fx.fill_plain(n_text, 1000);
        let marker = fx.marker();
        if shape != LfsShape::HookOnly {
            fx.write(
                ".gitattributes",
                "*.bin filter=lfs diff=lfs merge=lfs -text\n",
            );
            for i in 0..n_lfs {
                fx.write(&format!("asset{i}.bin"), &Self::pointer(i + 1, 10_000_000));
            }
        }
        if shape == LfsShape::Full {
            fx.g(&["config", "filter.lfs.clean", "git-lfs clean -- %f"]);
            fx.g(&["config", "filter.lfs.smudge", "git-lfs smudge -- %f"]);
            fx.g(&["config", "filter.lfs.process", "git-lfs filter-process"]);
            fx.g(&["config", "filter.lfs.required", "true"]);
        }
        // Commit before the hook exists so the setup commit never runs it.
        // The attribute `filter=lfs` runs no filter at `add` time without
        // config, and with config the missing git-lfs would fail `add`: the
        // pointer files are added with the filter config removed, then restored.
        let saved_cfg = shape == LfsShape::Full;
        if saved_cfg {
            fx.g(&["config", "--unset", "filter.lfs.required"]);
            fx.g(&["config", "--unset", "filter.lfs.clean"]);
            fx.g(&["config", "--unset", "filter.lfs.smudge"]);
            fx.g(&["config", "--unset", "filter.lfs.process"]);
        }
        fx.commit_all("base");
        if saved_cfg {
            fx.g(&["config", "filter.lfs.clean", "git-lfs clean -- %f"]);
            fx.g(&["config", "filter.lfs.smudge", "git-lfs smudge -- %f"]);
            fx.g(&["config", "filter.lfs.process", "git-lfs filter-process"]);
            fx.g(&["config", "filter.lfs.required", "true"]);
        }
        if shape != LfsShape::FilterOnly {
            let hook = fx.repo.join(".git/hooks/post-checkout");
            fs::create_dir_all(hook.parent().expect("hooks")).expect("hooks dir");
            fs::write(&hook, Self::lfs_hook(&marker)).expect("hook");
            fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).expect("chmod");
        }
        fx
    }

    /// 9 ordinary files and one LFS pointer.
    pub fn lfs(shape: LfsShape) -> Self {
        Self::lfs_in(None, shape, 9, 1)
    }

    /// A husky layout. The hook writes the marker so a test sees when Git ran it.
    pub fn husky(version: Husky) -> Self {
        Self::husky_in(None, version)
    }

    pub fn husky_in(base: Option<&Path>, version: Husky) -> Self {
        let fx = Self::empty_in(base, "husky");
        fx.init_repo();
        fx.fill_plain(5, 500);
        fx.write("package.json", "{\"scripts\":{\"prepare\":\"husky\"}}\n");
        let marker = fx.marker();
        fx.write_hook(".husky/pre-commit", &marker);
        match version {
            Husky::V8 => {
                fx.write_hook(".husky/post-checkout", &marker);
                fx.g(&["config", "core.hooksPath", ".husky"]);
            }
            Husky::V9 => {
                // The user's own hook is tracked in `.husky/`; hooksPath points at
                // `.husky/_`, a generated directory that its own `.gitignore`
                // (`*`) keeps out of Git.
                fx.write_hook(".husky/post-checkout", &marker);
                fx.write(".husky/_/.gitignore", "*\n");
                fx.write_hook(".husky/_/post-checkout", &marker);
                fx.g(&["config", "core.hooksPath", ".husky/_"]);
            }
        }
        fx.commit_all("base");
        fx
    }

    /// Plain repo with a synthetic smudge filter (`tr a-z A-Z`) on `*.dat`.
    pub fn smudge_in(base: Option<&Path>) -> Self {
        let fx = Self::empty_in(base, "smudge");
        fx.init_repo();
        fx.fill_plain(4, 500);
        fx.write(".gitattributes", "*.dat filter=up\n");
        fx.write("data.dat", "hello world\n");
        fx.commit_all("base");
        fx.g(&["config", "filter.up.smudge", "tr a-z A-Z"]);
        fx
    }
}
