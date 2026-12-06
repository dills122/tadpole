//! `git check-attr`.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use super::command::{check_rev, parse_err, path, split_nul, text, RunOpts};
use super::{Git, GitError};

/// Value of one attribute for one path, as `git check-attr` reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Attr {
    /// Plain `attr`.
    Set,
    /// `-attr`.
    Unset,
    /// No rule matches.
    Unspecified,
    /// `attr=value`.
    Value(String),
}

impl Attr {
    /// True for anything but `Unspecified`.
    pub fn is_specified(&self) -> bool {
        !matches!(self, Self::Unspecified)
    }
}

/// Where attributes are read from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttrSource {
    /// `.gitattributes` files as staged in the index (`--cached`), ignoring
    /// uncommitted working-tree edits.
    Index,
    /// `.gitattributes` files in this tree-ish (`--source`), for example the
    /// commit a new worktree will be created at.
    Tree(String),
}

/// One (path, attribute) answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttrEntry {
    pub path: PathBuf,
    pub attr: String,
    pub value: Attr,
}

impl Git {
    /// Attributes as staged in the index. Shorthand for
    /// [`check_attr`](Self::check_attr) with [`AttrSource::Index`].
    pub fn check_attr_cached(
        &self,
        cwd: &Path,
        attrs: &[&str],
        paths: &[PathBuf],
    ) -> Result<Vec<AttrEntry>, GitError> {
        self.check_attr(cwd, &AttrSource::Index, attrs, paths)
    }

    /// Asks Git for `attrs` of every path. One entry per (path, attribute), in
    /// path order then attribute order. Paths go over stdin NUL-separated, so
    /// any number of them and any bytes in them are fine.
    pub fn check_attr(
        &self,
        cwd: &Path,
        source: &AttrSource,
        attrs: &[&str],
        paths: &[PathBuf],
    ) -> Result<Vec<AttrEntry>, GitError> {
        if attrs.is_empty() {
            return Err(GitError::Refused("no attribute names"));
        }
        for a in attrs {
            if a.is_empty() || a.starts_with('-') || a.contains('\0') {
                return Err(GitError::Refused(
                    "attribute name is empty or starts with '-'",
                ));
            }
        }
        let mut args: Vec<&OsStr> = vec![
            OsStr::new("check-attr"),
            OsStr::new("-z"),
            OsStr::new("--stdin"),
        ];
        let source_arg;
        match source {
            AttrSource::Index => args.push(OsStr::new("--cached")),
            AttrSource::Tree(t) => {
                check_rev(t)?;
                source_arg = format!("--source={t}");
                args.push(OsStr::new(&source_arg));
            }
        }
        args.extend(attrs.iter().map(OsStr::new));
        if paths.is_empty() {
            return Ok(Vec::new());
        }
        let mut stdin = Vec::new();
        for p in paths {
            let b = p.as_os_str().as_bytes();
            if b.contains(&0) {
                return Err(GitError::Refused("path contains NUL"));
            }
            stdin.extend_from_slice(b);
            stdin.push(0);
        }
        let out = self.run_ok(
            cwd,
            &args,
            RunOpts {
                stdin: Some(&stdin),
                ..RunOpts::default()
            },
        )?;
        let fields = split_nul(&out);
        if !fields.len().is_multiple_of(3) {
            return Err(parse_err(
                "check-attr",
                "output is not path/attribute/value triples",
            ));
        }
        let mut entries = Vec::with_capacity(fields.len() / 3);
        for t in fields.chunks(3) {
            let value = match t[2] {
                b"set" => Attr::Set,
                b"unset" => Attr::Unset,
                b"unspecified" => Attr::Unspecified,
                v => Attr::Value(text(v)),
            };
            entries.push(AttrEntry {
                path: path(t[0]),
                attr: text(t[1]),
                value,
            });
        }
        Ok(entries)
    }
}

#[cfg(test)]
mod tests {
    use super::super::testutil::TestRepo;
    use super::*;

    fn repo() -> TestRepo {
        let r = TestRepo::unborn("attr");
        r.write(
            ".gitattributes",
            "*.sh text eol=lf\n*.bin -text\n*.rot filter=rot13\nsp??ce/* ident\n",
        );
        r.write("a.sh", "x\n");
        r.write("b.bin", "x\n");
        r.write("c.rot", "x\n");
        r.write("plain.txt", "x\n");
        r.write("sp ace/f.txt", "x\n");
        r.commit_all("attrs");
        r
    }

    fn get<'a>(v: &'a [AttrEntry], path: &str, attr: &str) -> &'a Attr {
        &v.iter()
            .find(|e| e.path == Path::new(path) && e.attr == attr)
            .unwrap_or_else(|| panic!("no entry for {path} {attr}"))
            .value
    }

    #[test]
    fn reports_set_unset_value_and_unspecified() {
        let r = repo();
        let paths: Vec<PathBuf> = ["a.sh", "b.bin", "c.rot", "plain.txt", "sp ace/f.txt"]
            .iter()
            .map(PathBuf::from)
            .collect();
        let out = r
            .git()
            .check_attr_cached(&r.dir, &["text", "eol", "filter", "ident"], &paths)
            .unwrap();
        assert_eq!(out.len(), paths.len() * 4);
        assert_eq!(get(&out, "a.sh", "text"), &Attr::Set);
        assert_eq!(get(&out, "a.sh", "eol"), &Attr::Value("lf".into()));
        assert_eq!(get(&out, "b.bin", "text"), &Attr::Unset);
        assert_eq!(get(&out, "c.rot", "filter"), &Attr::Value("rot13".into()));
        assert_eq!(get(&out, "plain.txt", "text"), &Attr::Unspecified);
        assert!(!get(&out, "plain.txt", "text").is_specified());
        assert_eq!(get(&out, "sp ace/f.txt", "ident"), &Attr::Set);
    }

    #[test]
    fn cached_ignores_unstaged_working_tree_edits() {
        let r = repo();
        r.write(".gitattributes", "*.txt text eol=crlf\n");
        let out = r
            .git()
            .check_attr_cached(&r.dir, &["eol"], &[PathBuf::from("plain.txt")])
            .unwrap();
        assert_eq!(get(&out, "plain.txt", "eol"), &Attr::Unspecified);
    }

    #[test]
    fn tree_source_reads_the_given_commit() {
        let r = repo();
        let old = r.head();
        r.write(".gitattributes", "*.txt text eol=crlf\n");
        r.commit_all("change attrs");
        let g = r.git();
        let p = [PathBuf::from("plain.txt")];
        let now = g.check_attr_cached(&r.dir, &["eol"], &p).unwrap();
        assert_eq!(get(&now, "plain.txt", "eol"), &Attr::Value("crlf".into()));
        let then = g
            .check_attr(&r.dir, &AttrSource::Tree(old), &["eol"], &p)
            .unwrap();
        assert_eq!(get(&then, "plain.txt", "eol"), &Attr::Unspecified);
    }

    #[test]
    fn many_paths_do_not_deadlock_the_pipes() {
        let r = repo();
        let paths: Vec<PathBuf> = (0..20_000)
            .map(|i| PathBuf::from(format!("dir/file-{i}.sh")))
            .collect();
        let out = r
            .git()
            .check_attr_cached(&r.dir, &["text"], &paths)
            .unwrap();
        assert_eq!(out.len(), 20_000);
        assert!(out.iter().all(|e| e.value == Attr::Set));
    }

    #[test]
    fn empty_input_runs_nothing_and_option_like_source_is_refused() {
        let r = repo();
        // A program that cannot start proves nothing was spawned.
        let g = r.git().program("/nonexistent/git");
        assert_eq!(g.check_attr_cached(&r.dir, &["text"], &[]).unwrap(), vec![]);
        assert!(matches!(
            r.git().check_attr(
                &r.dir,
                &AttrSource::Tree("--all".into()),
                &["text"],
                &[PathBuf::from("a")]
            ),
            Err(GitError::Refused(_))
        ));
        assert!(matches!(
            r.git()
                .check_attr_cached(&r.dir, &["-a"], &[PathBuf::from("a")]),
            Err(GitError::Refused(_))
        ));
    }
}
