import Foundation

/// The names of the programs the service reports by id (issue #599): "claude_cli" is "Claude Code (terminal)", as the Set up
/// rows above the coverage block say it. The Set up rows take their names from `tadpole launchers`
/// (crates/cli/src/launchers/catalog.rs); this table repeats them for the coverage block, which only has the service's
/// ids, and `LauncherNamesTests` reads that catalog so the two cannot drift. A program not in the table keeps its id.
public enum LauncherNames {
    static let table: [String: String] = [
        "orchestrator": "Orchestrator",
        "claude_cli": "Claude Code (terminal)",
        "claude_desktop": "Claude (desktop)",
        "codex_cli": "Codex (terminal)",
        "codex_desktop": "Codex (ChatGPT app)",
        "opencode": "OpenCode",
        "cursor": "Cursor",
        "vscode": "VS Code",
        "plain_terminal": "Terminal",
        "jetbrains": "JetBrains IDEs",
        "zed": "Zed",
        "windsurf": "Windsurf",
        "gemini": "Gemini CLI",
        "aider": "aider",
        "xcode": "Xcode",
    ]

    public static func name(for id: String) -> String { table[id] ?? id }
}
