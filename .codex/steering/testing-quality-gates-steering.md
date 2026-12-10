# Testing And Quality Gates

Adapted from AI Central; project standards and owner decisions take precedence.
Read the [required review checklist](../../docs/standards/review-checklist.md).

## Default expectations

- Test behavior first against plain Git or the written contract.
- Cover the normal path and safety refusals with small, deterministic fixtures.
- Use disposable directories and fake services; never the real HOME, live daemon,
  login items, real repositories or credentials.
- Keep deletion, cleanup, journal, recovery and clone-isolation protections intact.
- No wall-clock assertions, benchmark loops, exotic edge cases or CI side quests.
- Do not add tests merely to pin prose, implementation details or this import's file list.

## Before finishing

Run `scripts/check.sh fast` and focused checks for the changed area, with hard timeouts.
Use existing gates; do not add CI jobs, toolchains, dependencies or installs to satisfy a
shared template. Run a heavy suite at most once, at the end, only when the paths need it.
For documentation/config-only work also check links, placeholders and the complete diff.

Report exact commands, outcomes, failures and what did not run. An unavailable check is
not a pass. Follow [CI policy](../../docs/ci.md): cheap PR checks, report-only macOS on
main, strict release gate; a starved/cancelled runner is INFRA, never a release pass.

No unrelated formatting churn. Update documentation when an authorized change alters setup,
commands or contracts. Frozen contracts still require owner approval before editing.
