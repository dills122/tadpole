//! The launcher catalog: one row per program that can make a worktree.
//!
//! It is data, so a new harness is a row, not a feature (`docs/design/launcher-setup.md`
//! section 3.1). Detection, `list` and `verify` read it and nothing else decides what a
//! program is. `supported` is the owner's answer L8 (2026-12-09): the set Tadpole offers to
//! set up at launch. A row that is not supported is still found, and listed apart as "found,
//! not supported yet".
//!
//! Bundle ids marked [unverified] were not read from an installed copy on the Mac this was
//! written on; each such row also carries an `app_names` fallback, so a wrong id cannot hide
//! an installed app.

/// How a program is started, which decides what "needs a relaunch" means for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wiring {
    /// A desktop app started from the Dock: it reads the login shell's environment at launch.
    App,
    /// A program started from a shell: it gets that shell's environment.
    Shell,
}

/// Which running processes show the environment that matters: the ones that run `git`.
#[derive(Debug, Clone, Copy)]
pub struct Inspect {
    /// The last path component equals one of these.
    pub exe_names: &'static [&'static str],
    /// The last path component starts with one of these.
    pub exe_prefixes: &'static [&'static str],
    /// The path ends `<dir>/versions/<version>`: Claude Code's own layout, where the running
    /// process is the resolved symlink and carries no `claude` in its name.
    pub versions_dir: Option<&'static str>,
    /// Every process inside the app bundle except its main executable (`Contents/MacOS`).
    pub in_bundle: bool,
    /// The path must contain this.
    pub path_contains: Option<&'static str>,
    /// The path must not contain this.
    pub path_excludes: Option<&'static str>,
}

impl Inspect {
    const NONE: Inspect = Inspect {
        exe_names: &[],
        exe_prefixes: &[],
        versions_dir: None,
        in_bundle: false,
        path_contains: None,
        path_excludes: None,
    };
}

/// One program.
#[derive(Debug, Clone, Copy)]
pub struct Entry {
    /// The wire name: what the daemon calls this launcher.
    pub id: &'static str,
    pub display: &'static str,
    /// Installed when an app with one of these bundle ids is found. A trailing `*` matches a prefix.
    pub bundle_ids: &'static [&'static str],
    /// The fallback for a bundle id that is not verified: the app's folder name.
    pub app_names: &'static [&'static str],
    /// Installed when one of these is on the login PATH or in a usual folder.
    pub cli_names: &'static [&'static str],
    /// A copy of the command-line program inside an app, which is not on the user's PATH:
    /// `(bundle id, path inside the bundle)`. Reported as "used through the app".
    pub bundled_cli: Option<(&'static str, &'static str)>,
    pub wiring: Wiring,
    pub inspect: Inspect,
    /// L8: offered at launch. `false` is "found, not supported yet".
    pub supported: bool,
    /// The terminal row is always present and has nothing to install.
    pub always_installed: bool,
}

const BASE: Entry = Entry {
    id: "",
    display: "",
    bundle_ids: &[],
    app_names: &[],
    cli_names: &[],
    bundled_cli: None,
    wiring: Wiring::App,
    inspect: Inspect::NONE,
    supported: true,
    always_installed: false,
};

/// Every program the first release knows, in the order a report lists them.
pub const CATALOG: &[Entry] = &[
    Entry {
        id: "orchestrator",
        display: "Orchestrator",
        bundle_ids: &["dev.agent-orchestrator.desktop"],
        // The `ao` daemon the app starts runs `git`; the app's own process has a system PATH.
        inspect: Inspect {
            exe_names: &["ao"],
            exe_prefixes: &["ao-"],
            ..Inspect::NONE
        },
        ..BASE
    },
    Entry {
        id: "claude_cli",
        display: "Claude Code (terminal)",
        cli_names: &["claude"],
        wiring: Wiring::Shell,
        inspect: Inspect {
            exe_names: &["claude"],
            versions_dir: Some("claude"),
            path_excludes: Some("/Application Support/Claude/"),
            ..Inspect::NONE
        },
        ..BASE
    },
    Entry {
        id: "claude_desktop",
        display: "Claude (desktop)",
        bundle_ids: &["com.anthropic.claudefordesktop"],
        // The `claude` processes the app starts keep Claude Code under its own folder [unverified:
        // none was running when this was read].
        inspect: Inspect {
            exe_names: &["claude"],
            versions_dir: Some("claude"),
            path_contains: Some("/Application Support/Claude/"),
            ..Inspect::NONE
        },
        ..BASE
    },
    Entry {
        id: "codex_cli",
        display: "Codex (terminal)",
        cli_names: &["codex"],
        bundled_cli: Some(("com.openai.codex", "Contents/Resources/codex-cli/bin/codex")),
        wiring: Wiring::Shell,
        inspect: Inspect {
            exe_names: &["codex"],
            path_excludes: Some(".app/"),
            ..Inspect::NONE
        },
        ..BASE
    },
    Entry {
        id: "codex_desktop",
        display: "Codex (ChatGPT app)",
        bundle_ids: &["com.openai.codex"],
        inspect: Inspect {
            in_bundle: true,
            ..Inspect::NONE
        },
        ..BASE
    },
    Entry {
        id: "opencode",
        display: "OpenCode",
        bundle_ids: &["ai.opencode.desktop"],
        cli_names: &["opencode"],
        inspect: Inspect {
            in_bundle: true,
            ..Inspect::NONE
        },
        ..BASE
    },
    Entry {
        id: "cursor",
        display: "Cursor",
        // [unverified] The bundle id is the one Cursor is known to ship; the folder name backs it up.
        bundle_ids: &["com.todesktop.230313mzl4w4u92"],
        app_names: &["Cursor.app"],
        inspect: Inspect {
            in_bundle: true,
            ..Inspect::NONE
        },
        ..BASE
    },
    Entry {
        id: "vscode",
        display: "VS Code",
        bundle_ids: &["com.microsoft.VSCode"],
        inspect: Inspect {
            in_bundle: true,
            ..Inspect::NONE
        },
        ..BASE
    },
    Entry {
        id: "plain_terminal",
        display: "Terminal",
        wiring: Wiring::Shell,
        always_installed: true,
        ..BASE
    },
    // L8: found, not supported yet.
    Entry {
        id: "jetbrains",
        display: "JetBrains IDEs",
        bundle_ids: &["com.jetbrains.*"],
        supported: false,
        ..BASE
    },
    Entry {
        id: "zed",
        display: "Zed",
        bundle_ids: &["dev.zed.Zed"],
        supported: false,
        ..BASE
    },
    Entry {
        id: "windsurf",
        display: "Windsurf",
        // [unverified]
        bundle_ids: &["com.exafunction.windsurf"],
        app_names: &["Windsurf.app"],
        supported: false,
        ..BASE
    },
    Entry {
        id: "gemini",
        display: "Gemini CLI",
        cli_names: &["gemini"],
        wiring: Wiring::Shell,
        supported: false,
        ..BASE
    },
    Entry {
        id: "aider",
        display: "aider",
        cli_names: &["aider"],
        wiring: Wiring::Shell,
        supported: false,
        ..BASE
    },
    Entry {
        id: "xcode",
        display: "Xcode",
        bundle_ids: &["com.apple.dt.Xcode"],
        supported: false,
        ..BASE
    },
];

/// The row with this wire name.
pub fn find(id: &str) -> Option<&'static Entry> {
    CATALOG.iter().find(|e| e.id == id)
}

/// Whether `bundle_id` is one of the entry's ids (a trailing `*` matches a prefix).
pub fn bundle_matches(entry: &Entry, bundle_id: &str) -> bool {
    entry
        .bundle_ids
        .iter()
        .any(|want| match want.strip_suffix('*') {
            Some(prefix) => bundle_id.starts_with(prefix),
            None => *want == bundle_id,
        })
}
