# AI Central Import Record

Imported 2026-12-10 using the owner's `bootstrap-ai-central` skill and AI Central's
`setup-ai-context.sh` in copy mode, with a reviewed dry run and disposable staging.
Source: [dills122/ai-central](https://github.com/dills122/ai-central), version **0.2.0**,
revision **e08d63e874f39264ed36f31812476f0816b9e49e**, catalog version 1; clean at import.
All source paths below are relative to that revision. No live source links or refresh hooks.

## Layout and scope

The current installer uses `.agents/skills/` for real skill directories and relative
`.codex/skills/` compatibility symlinks. Steering is in `.codex/steering/`.
`AGENTS.md` remains a real file with its previous content preserved and new entry points merged.
No `.claude/`, `.cursor/`, custom agent, plugin, hook, workflow or executable helper is installed.
Guidance is trackable, portable and subordinate to project instructions and dated owner decisions.

Selected profiles: `base,rust,shell-scripting,frontend-design,infrastructure-opentofu`.
The frontend profile also selects JavaScript steering. Bundles: `none`; exact skills only.
The site inventory at import is HTML/CSS/SVG/XML with no JS file or package manifest;
JavaScript advice is scoped to browser behavior if needed later, not a new runtime or build.

## Imported files and sources

Every row is pinned to the AI Central revision above. "Adapted" means a project-specific
selection, condensation or conflict resolution, not an unchanged upstream file.

| Destination | AI Central source | Treatment |
| --- | --- | --- |
| [AGENTS.md](../AGENTS.md) (appended section only) | `templates/agents/AGENTS.md` | Merged scope/conventions/feature-branch guidance; no placeholder scaffold |
| [steering/repository-steering.md](steering/repository-steering.md) | `templates/steering/repository-steering.md` | Adapted boundaries and routing |
| [steering/testing-quality-gates-steering.md](steering/testing-quality-gates-steering.md) | `templates/steering/testing-quality-gates-steering.md` | Adapted existing gates and owner limits |
| [steering/rust-steering.md](steering/rust-steering.md) | `templates/steering/rust-steering.md` | Adapted scope, unsafe policy, CI/testing and verification |
| [steering/shell-scripting-steering.md](steering/shell-scripting-steering.md) | `templates/steering/shell-scripting-steering.md` | Adapted platform/dialect, checks and verification |
| [steering/frontend-design-steering.md](steering/frontend-design-steering.md) | `templates/steering/frontend-design-steering.md` | Unchanged |
| [steering/javascript-typescript-steering.md](steering/javascript-typescript-steering.md) | `templates/steering/javascript-typescript-steering.md` | Browser-only excerpts; no Node/TS toolchain |
| [steering/infrastructure-opentofu-steering.md](steering/infrastructure-opentofu-steering.md) | `templates/steering/infrastructure-opentofu-steering.md` | Adapted to code-only X1/X2 scope |
| [independent-review/SKILL.md](../.agents/skills/independent-review/SKILL.md) | `templates/skills/first-party/independent-review/SKILL.md` | Unchanged |
| [independent-review/agents/openai.yaml](../.agents/skills/independent-review/agents/openai.yaml) | `templates/skills/first-party/independent-review/agents/openai.yaml` | Unchanged display metadata; no tools or model selection |
| [claude-ui-design-system/SKILL.md](../.agents/skills/claude-ui-design-system/SKILL.md) | `templates/skills/imported/claude-skills/product-team/skills/ui-design-system/SKILL.md` | Condensed, text-only, existing tokens/fonts |
| [frontend-design-review/SKILL.md](../.agents/skills/frontend-design-review/SKILL.md) | `templates/skills/adapted/frontend-design-review/SKILL.md` | Unchanged |
| [hallmark-design/SKILL.md](../.agents/skills/hallmark-design/SKILL.md) | `templates/skills/adapted/hallmark-design/SKILL.md` | Unchanged, opt-in creative direction |
| [web-accessibility/SKILL.md](../.agents/skills/web-accessibility/SKILL.md) | `templates/skills/imported/web-quality-skills/accessibility/SKILL.md` | Condensed v1.1 to `1.1-tadpole.1`; contrast-unit correction |
| [LICENSE-ai-central](LICENSE-ai-central) | `LICENSE` | AI Central MIT notice |
| [independent-review/LICENSE](../.agents/skills/independent-review/LICENSE) | `LICENSE` | First-party MIT notice |
| [claude-ui-design-system/LICENSE](../.agents/skills/claude-ui-design-system/LICENSE) | `templates/skills/imported/licenses/claude-skills-LICENSE` | Upstream MIT notice |
| [frontend-design-review/LICENSE](../.agents/skills/frontend-design-review/LICENSE) | `templates/skills/imported/licenses/impeccable-LICENSE` | Upstream Apache-2.0 notice |
| [hallmark-design/LICENSE](../.agents/skills/hallmark-design/LICENSE) | `templates/skills/imported/licenses/hallmark-MIT.txt` | Upstream MIT notice |
| [web-accessibility/LICENSE](../.agents/skills/web-accessibility/LICENSE) | `templates/skills/imported/licenses/web-quality-skills-LICENSE` | Upstream MIT notice |

The five installer-generated compatibility paths are `.codex/skills/independent-review`,
`.codex/skills/claude-ui-design-system`, `.codex/skills/frontend-design-review`,
`.codex/skills/hallmark-design` and `.codex/skills/web-accessibility`. Each symlink targets
`../../.agents/skills/<same-name>`; these are aliases, not duplicate skill implementations.
This record itself is project-authored provenance, using the source catalog, installer and
AI Central’s upstream attribution document, not another imported policy.

## Upstream skill provenance

| Skill | Upstream revision recorded by AI Central | License |
| --- | --- | --- |
| independent-review | First-party; AI Central revision above | MIT |
| claude-ui-design-system | `alirezarezvani/claude-skills` `fcd4fa1b203a9a0dc44d2482af21adfb53b7a727` | MIT |
| frontend-design-review | `pbakaus/impeccable` `1d5d745823aae7019044e8b0a621af4366dae224` | Apache-2.0 |
| hallmark-design | `Nutlope/hallmark` `aeb42fb354ff4efa36ab475773a082315a3af2ce` | MIT |
| web-accessibility | `addyosmani/web-quality-skills` `7b59d48aaf1f793935002f4998dfccc656f40839` (v1.1) | MIT |

## Conflicts resolved in favor of project rules

- Generic contract-first updates do not authorize edits to frozen contracts. Keep the
  [charter's change-request rule](../docs/swarm-charter.md#4-merge-rule).
- Generic CI gates, MSRV/feature matrices, shell containers and scanners do not create new PR CI
  jobs or tooling. Keep existing cheap checks, report-only macOS on main and the strict release gate.
- Generic benchmarks/fuzzing/edge-case expansion do not override MVP-only work and compute limits.
  Keep normal-path and safety-refusal tests, deterministic fixtures and scoped existing checks.
- Generic POSIX/BusyBox defaults do not migrate existing Bash/Zsh/Fish or macOS/BSD scripts.
- Generic unsafe-by-default prohibitions do not replace the existing audited Rust APFS/FFI policy.
- Generic infrastructure plan/apply workflows do not authorize workers to run them. X1/X2 stand;
  X3's one-task waiver is not inherited. No new state/version/backend assumptions are imposed.
- Generic web examples, preset palettes, custom fonts, framework setup, Figma sync and generated
  tokens do not replace approved system fonts, native app accent or existing tokens. Web work stays
  on `site`; the later redesign needs its own task. No analytics or new network calls are authorized.
- Generic review methods do not add reviewers or replace the project's review/merge rule.
  Workers do not dispatch subagents; Orchestrator coordinates independent review.

## Left out

- Swift/SwiftUI, standalone GitHub Actions YAML and Markdown profiles: absent from this source
  catalog. Routing uses existing project standards, CI policy and documentation decisions instead;
  no substitute source or invented profile was imported.
- Other languages/frameworks (Angular, .NET, Kotlin, Payload, Vue), frontend tooling, PM, delivery,
  broad engineering/orchestration bundles, Rust specialists and infra helper skills: unnecessary
  to this focused import, redundant with existing project guidance, or too broad for this task.
- UI token generator, Python helpers, scripts, framework samples, long skill reference trees,
  install commands and automatic audit downloads: omitted to keep text small and avoid executable
  or dependency setup. Relevant design/accessibility guidance is retained in the condensed skills.
- Accessibility sibling audit links were omitted with their unselected targets. Large text units
  are corrected to pt, and 44px is identified as a recommendation rather than the AA minimum.
- Root template placeholders and dependency-install commands: not merged. No private paths,
  account IDs, secrets, credential helpers, model/harness selection or external checkout links.
- No local exclusion changes: all imported copies and relative links are intentional team files.

## Refresh

Use `bootstrap-ai-central` again with a reviewed source revision and these exact selectors.
The installer is non-overwriting; a refresh must review diffs against these local adaptations,
not delete them to bypass that protection. Recheck licenses, links, project precedence and scope.
Do not install additional bundles, tooling or scripts implicitly.

## Swift text skills added 2026-12-11

Owner-approved direct upstream text import for [issue #694](https://github.com/dills122/tadpole/issues/694),
following PR #620's real-directory, relative-alias and per-skill-license layout. These are
separate pinned sources, not additions to the AI Central revision recorded above.
Both entries are subordinate to [the owner-approved Swift guide](../docs/standards/swift-macos-guide.md),
[AGENTS.md](../AGENTS.md) and [the swarm charter](../docs/swarm-charter.md); our rules win on every conflict.

| Skill | Upstream / author / exact commit | Imported text and provenance |
| --- | --- | --- |
| [swiftui-pro](../.agents/skills/swiftui-pro/SKILL.md) | [twostraws/SwiftUI-Agent-Skill](https://github.com/twostraws/SwiftUI-Agent-Skill/tree/f2920b63995263f57b3e198674e89a602efba6d2), Paul Hudson; `f2920b63995263f57b3e198674e89a602efba6d2` | Adapted SKILL.md + 12 references, unchanged MIT LICENSE; [file hashes, exclusions and edit ledger](../.agents/skills/swiftui-pro/PROVENANCE.md) |
| [swift-concurrency](../.agents/skills/swift-concurrency/SKILL.md) | [AvdLee/Swift-Concurrency-Agent-Skill](https://github.com/AvdLee/Swift-Concurrency-Agent-Skill/tree/3b1580d8398e0b5408b3bf0bada0e941a1cfc642), Antoine van der Lee; `3b1580d8398e0b5408b3bf0bada0e941a1cfc642` | Adapted SKILL.md + 13 topic references and `_index.md` (2 topic files excluded), unchanged MIT LICENSE; [file hashes, exclusions and edit ledger](../.agents/skills/swift-concurrency/PROVENANCE.md) |

Fetch date: 2026-12-11. GitHub API text only, exact commit refs, into a new empty temporary
directory. Every imported source was read end to end as untrusted data; nothing downloaded
was executed, and no interpreter or script ran inside the download directory.
The compatibility aliases `.codex/skills/swiftui-pro` and `.codex/skills/swift-concurrency`
each target `../../.agents/skills/<same-name>`. No YAML, assets, plugin/command registration,
MCP configuration, scripts, hooks or binaries are installed.

See [where the imported skills differ from our guide](../docs/standards/imported-swift-skills.md).
The 2026-12-10 "Left out" section remains the historical AI Central selection; it does not
describe these separately authorized additions. Refresh these skills only by reviewing a new
explicit pin and preserving our adaptations; do not run an upstream installer or self-update.
