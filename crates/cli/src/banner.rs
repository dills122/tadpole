//! The Tadpole banner on the top-level help screen: plain ASCII, shown only on a real terminal.
//!
//! Rules are in `docs/brand/cli-banner.md` (sections 2 and 3). The owner answered brand
//! question 7 on 2026-12-08: ASCII only, no light or dark setting, so there is no colour here
//! and `NO_COLOR` changes nothing: the art has no escape sequences to turn off. The compact
//! art is the only size; the large art is for a welcome screen the CLI does not have (a bare
//! `tadpole` is still a usage error).
//!
//! The decision is a pure function of [`Env`], so tests cover every rule without a terminal.

/// The compact ASCII art, 24 columns by 11 lines. The source files stay in `docs/brand/cli/`.
const COMPACT: &str = include_str!("../../../docs/brand/cli/undercurrent-compact.ascii.txt");

/// What the art needs: its width and height, from `docs/brand/cli-banner.md` section 1.
const MIN_COLS: u16 = 24;
/// Leaves room for the help text under the 11 lines of art (spec section 3, rule 1).
const MIN_ROWS: u16 = 14;

/// What the banner decision looks at.
#[derive(Debug, Clone, Copy, Default)]
pub struct Env<'a> {
    pub stdout_is_terminal: bool,
    pub term: Option<&'a str>,
    /// (columns, lines) of the terminal, `None` when it cannot be read.
    pub size: Option<(u16, u16)>,
}

impl<'a> Env<'a> {
    /// The real terminal behind standard output; `term` is the value of `$TERM`.
    pub fn real(term: Option<&'a str>) -> Env<'a> {
        use std::io::IsTerminal;
        let stdout_is_terminal = std::io::stdout().is_terminal();
        Env {
            stdout_is_terminal,
            term,
            size: if stdout_is_terminal {
                terminal_size()
            } else {
                None
            },
        }
    }
}

/// Columns and lines of the terminal on standard output, `None` when it will not say.
fn terminal_size() -> Option<(u16, u16)> {
    let mut ws = libc::winsize {
        ws_row: 0,
        ws_col: 0,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    // SAFETY: TIOCGWINSZ only writes a `winsize` into the struct we pass, which lives
    // through the call; the file descriptor is standard output.
    let ok = unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut ws) } == 0;
    (ok && ws.ws_col > 0 && ws.ws_row > 0).then_some((ws.ws_col, ws.ws_row))
}

/// The art to print above the top-level help, or `None` when it must stay out: output that is
/// not a terminal, `--json`, `TERM` unset, empty or `dumb`, a terminal narrower than 24
/// columns or shorter than 14 lines, or one whose size cannot be read.
pub fn for_help(env: &Env, json: bool) -> Option<&'static str> {
    if json || !env.stdout_is_terminal {
        return None;
    }
    if matches!(env.term, None | Some("") | Some("dumb")) {
        return None;
    }
    match env.size {
        Some((cols, rows)) if cols >= MIN_COLS && rows >= MIN_ROWS => Some(COMPACT),
        _ => None,
    }
}

/// The top-level help as printed: the banner, a blank line, then the text; or the text alone.
pub fn help_screen(env: &Env, json: bool, usage: &str) -> String {
    match for_help(env, json) {
        Some(art) => format!("{}\n\n{usage}", art.trim_end_matches('\n')),
        None => usage.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const USAGE: &str = "usage text";

    fn tty(cols: u16, rows: u16) -> Env<'static> {
        Env {
            stdout_is_terminal: true,
            term: Some("xterm-256color"),
            size: Some((cols, rows)),
        }
    }

    #[test]
    fn the_embedded_art_is_the_compact_ascii_file_of_the_spec() {
        // Guards against embedding a wrong file: 24 columns by 11 lines, plain ASCII.
        let lines: Vec<&str> = COMPACT.lines().collect();
        assert_eq!(lines.len(), 11);
        assert!(lines.iter().all(|l| l.chars().count() <= 24), "{lines:?}");
        assert_eq!(lines.iter().map(|l| l.chars().count()).max(), Some(24));
        assert!(COMPACT.is_ascii());
        assert!(!COMPACT.contains('\u{1b}'), "no escape sequence");
    }

    #[test]
    fn a_terminal_gets_the_art_above_the_help() {
        let screen = help_screen(&tty(100, 40), false, USAGE);
        assert!(screen.ends_with(&format!("\n\n{USAGE}")), "{screen}");
        assert!(screen.starts_with(COMPACT.lines().next().unwrap()));
        assert_eq!(screen.lines().count(), 11 + 1 + 1);
        assert!(!screen.contains('\u{1b}'));
    }

    #[test]
    fn output_that_is_not_a_terminal_is_the_plain_text_byte_for_byte() {
        let piped = Env {
            stdout_is_terminal: false,
            ..tty(100, 40)
        };
        assert_eq!(help_screen(&piped, false, USAGE), USAGE);
    }

    #[test]
    fn json_never_gets_the_art() {
        assert_eq!(help_screen(&tty(100, 40), true, USAGE), USAGE);
    }

    #[test]
    fn a_dumb_or_unknown_terminal_gets_no_art() {
        for term in [None, Some(""), Some("dumb")] {
            let env = Env {
                term,
                ..tty(100, 40)
            };
            assert_eq!(for_help(&env, false), None, "{term:?}");
        }
    }

    #[test]
    fn size_decides_and_an_unreadable_size_counts_as_too_small() {
        assert_eq!(for_help(&tty(20, 40), false), None, "narrower than 24");
        assert_eq!(for_help(&tty(23, 40), false), None);
        assert_eq!(for_help(&tty(24, 40), false), Some(COMPACT));
        assert_eq!(for_help(&tty(79, 40), false), Some(COMPACT));
        assert_eq!(for_help(&tty(200, 13), false), None, "shorter than 14");
        assert_eq!(for_help(&tty(200, 14), false), Some(COMPACT));
        let unknown = Env {
            size: None,
            ..tty(100, 40)
        };
        assert_eq!(for_help(&unknown, false), None);
    }
}
