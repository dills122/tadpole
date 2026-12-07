//! Command line for `treepool-demo`. No dependencies: the surface is tiny.

use std::ffi::OsString;

use crate::{DemoError, Options, DEFAULT_WORKTREES, MAX_WORKTREES};

/// What the command line asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Help,
    Run { opts: Options, json: bool },
}

pub const USAGE: &str = "\
Tadpole savings demo

USAGE
    treepool-demo <source-repo> [--worktrees N] [--keep] [--json]
                  [--allow-dirty] [--no-image]

Makes a disposable copy of <source-repo>, creates N worktrees with plain Git
and N with Tadpole's shared storage, and prints creation time, disk used and
savings. Your repository is only read. Everything the demo makes is removed
when it finishes, unless you pass --keep.

OPTIONS
    --worktrees N   worktrees per comparison (default 5, at most 25)
    --keep          leave the worktrees for inspection (prints how to remove them)
    --json          print the result as JSON
    --allow-dirty   copy HEAD even if tracked files have uncommitted changes
    --no-image      do not make isolated disk images; measure physical extents
    -h, --help      show this help
";

pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Command, DemoError> {
    let usage = |m: String| DemoError::Usage(format!("{m}\n\n{USAGE}"));
    let mut source = None;
    let mut worktrees = DEFAULT_WORKTREES;
    let mut keep = false;
    let mut allow_dirty = false;
    let mut no_image = false;
    let mut json = false;
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        let s = a.to_string_lossy().into_owned();
        match s.as_str() {
            "-h" | "--help" => return Ok(Command::Help),
            "--keep" => keep = true,
            "--json" => json = true,
            "--allow-dirty" => allow_dirty = true,
            "--no-image" => no_image = true,
            "--worktrees" => {
                let v = it
                    .next()
                    .ok_or_else(|| usage("--worktrees needs a number".into()))?;
                worktrees = parse_count(&v.to_string_lossy()).map_err(usage)?;
            }
            _ if s.starts_with("--worktrees=") => {
                worktrees = parse_count(&s["--worktrees=".len()..]).map_err(usage)?;
            }
            _ if s.starts_with('-') && s.len() > 1 => {
                return Err(usage(format!("unknown option {s}")));
            }
            _ => {
                if source.replace(a).is_some() {
                    return Err(usage("give one source repository".into()));
                }
            }
        }
    }
    let source = source.ok_or_else(|| usage("a source repository is required".into()))?;
    Ok(Command::Run {
        opts: Options {
            source: source.into(),
            worktrees,
            keep,
            allow_dirty,
            no_image,
        },
        json,
    })
}

fn parse_count(v: &str) -> Result<usize, String> {
    match v.trim().parse::<usize>() {
        Ok(n) if (1..=MAX_WORKTREES).contains(&n) => Ok(n),
        _ => Err(format!(
            "--worktrees must be a whole number from 1 to {MAX_WORKTREES}, not \"{v}\""
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(args: &[&str]) -> Result<Command, DemoError> {
        parse(args.iter().map(OsString::from))
    }

    #[test]
    fn defaults() {
        let Command::Run { opts, json } = p(&["/some/repo"]).unwrap() else {
            panic!("run")
        };
        assert_eq!(opts.worktrees, 5);
        assert!(!opts.keep && !opts.allow_dirty && !opts.no_image && !json);
    }

    #[test]
    fn flags_and_both_count_spellings() {
        let Command::Run { opts, json } =
            p(&["--keep", "r", "--worktrees", "7", "--json", "--allow-dirty"]).unwrap()
        else {
            panic!("run")
        };
        assert_eq!(opts.worktrees, 7);
        assert!(opts.keep && opts.allow_dirty && json);
        let Command::Run { opts, .. } = p(&["r", "--worktrees=25"]).unwrap() else {
            panic!("run")
        };
        assert_eq!(opts.worktrees, 25);
    }

    #[test]
    fn rejects_bad_input_with_usage_exit_code() {
        for bad in [
            vec![],
            vec!["a", "b"],
            vec!["r", "--worktrees", "0"],
            vec!["r", "--worktrees", "26"],
            vec!["r", "--worktrees", "x"],
            vec!["r", "--worktrees"],
            vec!["r", "--bogus"],
        ] {
            let e = p(&bad).unwrap_err();
            assert_eq!(e.exit_code(), 2, "{bad:?}");
        }
    }

    #[test]
    fn help() {
        assert_eq!(p(&["-h"]).unwrap(), Command::Help);
    }
}
