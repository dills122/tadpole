# Tadpole name availability check (R1b evidence)

Checked 2026-12-07 (UTC, between 16:55 and 17:20; 11:55 to 12:20 in Toronto) by a swarm worker. This is **evidence for the owner's R1b decision**, not the decision. It is not legal advice. Nothing was signed up for, bought, downloaded, installed, registered or sent to anyone. Every check was a read-only lookup of a public registry page, a public API, a public RDAP (WHOIS replacement) record or a public web search.

Context: the owner adopted the name Tadpole on 2026-12-06 without an availability check ([naming.md](naming.md), [backlog R1b](superpowers/plans/2026-12-06-treepool-mvp-backlog-v2.md#r1b-name-availability-check-owner-task-not-a-worker-item)). R1 (the rename) and any public artifact wait on the R1b answer.

Labels: **FOUND** means a thing with that name exists. **NOT FOUND** means the lookup returned a clear "does not exist" (this is a point-in-time signal, not a reservation). **COULD NOT CHECK** means the source was unreachable or gave no usable answer.

## 1. Verdict

**Conflicts.** The name is not blocked by any registry that matters for the MVP, but a same-name product already sits in this product's market.

1. **Same name, platform and audience (FOUND; originally worded "direct conflict", corrected 2026-12-07, see section 9):** a macOS app called **Tadpole** for Claude Code users, "a quiet switchboard for Claude Code sessions", with Apple-silicon DMG releases v0.1.1 to v0.1.5 published 2026-11-17 to 2026-11-19 on GitHub (`Tadpole-App/tadpole`, organisation created 2026-11-15). Same name, same platform, same audience (developers running AI coding agents), same distribution form as the planned menu bar app and DMG. The function differs: it is a Claude Code session switchboard, not a worktree or disk tool (read by the owner and orchestrator, section 9). Section 3.1.
2. **Smaller conflicts (FOUND):** a worktree manager (`Ebonsignori/bufo`) that calls each worktree a "tadpole" (0 stars); a browser-automation DSL named Tadpole (`tadpolehq/tadpole`, 95 stars); and older stale packages named `tadpole` on npm and PyPI. `tadpole` and `tadpole-cli` on npm and `tadpole` on PyPI are taken; the crates.io and Homebrew names are free.
3. **Trademark: COULD NOT CHECK** the official registers (USPTO, EUIPO, WIPO, TMview are script-driven pages a plain read cannot query; mirrors refused automated reads). Search-engine snippets suggest a live US "TADPOLE" mark in class 42 held by an individual. Unverified. Section 5.
4. **Domains (FOUND, registered):** `tadpole.com`, `.dev`, `.app`, `.ai`, `.cloud`, `.org`, `.net`. Nothing short and obvious is free. Section 6.
5. **Fallbacks are weak:** Pond, Silt and Hatchery each collide with registries and domains too, and are generic words. None is clearly clear. Section 7.

**Owner decision needed:** (a) keep Tadpole and accept the risk in writing, knowing a same-category Tadpole app already ships; (b) pick a different name and check it before R1 uses it; or (c) ask for a proper trademark search through the owner's own account or an attorney. Nothing public should use the name until then (existing rule in [naming.md](naming.md)).

## 2. Package registries

| Registry | Name | Result | What it is | Source (checked 2026-12-07) |
|---|---|---|---|---|
| crates.io | `tadpole` | NOT FOUND | API: "crate `tadpole` does not exist" | <https://crates.io/api/v1/crates/tadpole> |
| crates.io | `tadpole-cli`, `tadpole-core`, `tadpole-daemon`, `tadpole-sdk`, `tadpole-rs`, `tadpoled`, `tadpolectl` | NOT FOUND (all 404) | free as of this check | `https://crates.io/api/v1/crates/<name>` |
| crates.io | search `tadpole` | NOT FOUND | 1 unrelated result (`grust-graph`, keyword match only) | <https://crates.io/api/v1/crates?q=tadpole> |
| npm | `tadpole` | FOUND | "Node's child_process made easy", v0.0.7, last modified 2022-06-27, repo `bportnoy/tadpole`. Stale. | <https://registry.npmjs.org/tadpole> |
| npm | `tadpole-cli` | FOUND | description "tadpole", v1.0.4, last modified 2022-05-19, repo `WebUnion-core/tadpole-cli`. Stale. | <https://registry.npmjs.org/tadpole-cli> |
| npm | `tadpole-core` | NOT FOUND | free | <https://registry.npmjs.org/tadpole-core> |
| PyPI | `tadpole` | FOUND | Flask starter, v1.0.10, latest upload 2017-12-03. Stale. | <https://pypi.org/pypi/tadpole/json> |
| PyPI | `tadpole-cli`, `tadpole-core` | NOT FOUND | free | `https://pypi.org/pypi/<name>/json` |
| Homebrew | formula `tadpole`, `tadpole-cli` | NOT FOUND | 404 | <https://formulae.brew.sh/api/formula/tadpole.json> |
| Homebrew | cask `tadpole`, `tadpole-cli` | NOT FOUND | 404 | <https://formulae.brew.sh/api/cask/tadpole.json> |

Reading: the **crates.io and Homebrew** names are free today, but a later cask `tadpole` would sit next to the existing Mac app of the same name once that app is added to a tap. The npm and PyPI names are taken by abandoned projects; neither matters unless the product publishes there. The three Rust crate names the proposal listed (`tadpole-core`, `tadpole-silt`, `tadpole-cli`) would be free, but [naming.md section 3](naming.md#3-what-is-not-adopted) already declines `tadpole-core`-style names before R1.

## 3. GitHub and existing products

### 3.1 Same-name product: Tadpole for Mac (FOUND; same name, platform and audience, not the same function)

- Organisation `Tadpole-App` (created 2026-11-15), repository `Tadpole-App/tadpole`, created 2026-11-15, last push 2026-11-19, 0 stars, no licence, no topics, no homepage set.
- Description: "Tadpole for Mac: download and release notes. A quiet switchboard for Claude Code sessions." The README says it "shows all your Claude Code sessions in one window, sorted by what each one is doing, so you can see at a glance which ones are waiting on you", needs Apple silicon and macOS 15, installs from a DMG and "checks for updates once a day". The source is not public.
- Releases v0.1.1 to v0.1.5, 2026-11-17 to 2026-11-19.
- Why it matters (the worker's reading at the time): it is a macOS developer-tool app for people who run Claude Code, which is the audience of this product's agent use case. A user or search engine seeing "Tadpole" plus "Claude Code" plus "Mac app" would find that app first. Whether it is a likelihood-of-confusion issue in law is for an attorney; as a practical overlap of name, platform and audience it was the strongest signal in this check. **Corrected 2026-12-07:** the worker called this a same-market product; the owner and the orchestrator read its README and it is a Claude Code session switchboard with PR review, not a worktree or disk tool, so the overlap is the name, the platform and the audience, not the function (section 9).
- Sources: <https://github.com/Tadpole-App/tadpole>, <https://api.github.com/orgs/Tadpole-App/repos>, <https://api.github.com/repos/Tadpole-App/tadpole/releases>.
- The owner of that organisation is not identified by the public profile fields read here. No one was contacted.

### 3.2 Other GitHub hits (all FOUND)

| Hit | What | Size and activity | Source |
|---|---|---|---|
| `Ebonsignori/bufo` | "MacOS iTerm2 workspace (tadpole) manager using git worktrees and agents". Each workspace is called a "tadpole" and is a git worktree. Closest in concept (worktree vocabulary). | 0 stars, created 2026-03-27, pushed 2026-06-05 | <https://github.com/Ebonsignori/bufo> |
| `tadpolehq/tadpole` (org `tadpolehq`, created 2024-01-14) | "Tadpole is a DSL designed specifically for browser automation and data extraction", built on KDL; site tadpolehq.com | 95 stars, TypeScript, pushed 2026-02-21 | <https://github.com/tadpolehq/tadpole> |
| `hangum/TadpoleForDBTools` | Database tooling ("Tadpole for DB Tools"), Java, site tadpolehub.com. The best-starred repository with tadpole in the name. | 544 stars, created 2012, last push 2020-05-28 | <https://github.com/hangum/TadpoleForDBTools> |
| `shakewingo/Tadpole`, `proximasan/tadpole-studio`, `tum-pbs/tadpole`, others | An LLM-agent project, an AI music UI and a science model; not developer storage tooling | 37 to 97 stars each | search below |

- GitHub search `tadpole in:name`: 686 repositories. Source: <https://api.github.com/search/repositories?q=tadpole+in:name&sort=stars>.
- User and organisation handles: `tadpole` (a personal account, created 2013, 11 repositories), `tadpole-dev` (personal, 0 repositories), `tadpoledev` (personal, 1 repository), `Tadpole-App` (organisation, see 3.1), `tadpolehq` (organisation) are all **FOUND**. `tadpole-io` and `usetadpole` are **NOT FOUND**. Source: `https://api.github.com/users/<name>`.
- Web search for "Tadpole developer tool software git" found no well-known Git tool by that name. Source: web search, 2026-12-07.

### 3.3 Older companies and products named Tadpole (FOUND, historical or unrelated)

From public trademark-owner listings (search results; the pages themselves refused automated reads, see section 5): Tadpole Technology plc and Tadpole Technology, Inc. (Tadpole Computer), whose marks are mostly listed as dead; Tadpole Cartesia, Inc. (GIS software marks); Tadpole Cottage Limited (a software-for-records mark, cancelled); and a small pool-service software product called Tadpole (site tadpolepool.com, reached through `usetadpole.com`, "Pool Service Route & Billing Software", $50 a month). None is developer storage tooling. Sources: <https://trademarks.justia.com/owners/tadpole-technology-plc-1371425>, <https://trademarks.justia.com/owners/tadpole-technology-group-dba-tadpole-cartesia-inc-2017729>, <https://tadpolepool.com/> (as reached from `usetadpole.com`).

## 4. Companies and brand notes

- No "Tadpole" storage or cloud-storage product was found in web search 2026-12-07 (query "Tadpole Cloud storage OR Tadpole Technology OR Tadpole software company trademark"). NOT FOUND, with the caveat that web search is not an exhaustive product survey.
- The word is common across unrelated fields (Alzheimer's research challenge named TADPOLE, wall decals, pool software). A common-word name is hard to own in search results even when no legal conflict exists.

## 5. Trademark: what was and was not checked

Not legal advice. A real clearance search covers the owner's jurisdictions, classes (software is usually classes 9 and 42), phonetic variants and common-law use, and is best done by the owner or an attorney.

| Source | Result |
|---|---|
| USPTO Trademark Search (<https://tmsearch.uspto.gov/>) | COULD NOT CHECK. The page loads but the search is a script-driven application; a plain read cannot run a query, and no workaround was attempted. |
| EUIPO eSearch (<https://euipo.europa.eu/eSearch/>) | COULD NOT CHECK. The connection failed (no HTTP response). |
| WIPO Global Brand Database (<https://branddb.wipo.int/>) | COULD NOT CHECK. Page is a script shell (1.7 kB); search not runnable by a plain read. |
| TMview (<https://www.tmdn.org/tmview/>) | COULD NOT CHECK. Same: script shell. |
| Justia and other mirrors | COULD NOT CHECK. Returned HTTP 403 (bot challenge) or did not resolve. Not bypassed. |
| Web-search snippets about mirrors | FOUND, **unverified**: (1) a US "TADPOLE" mark, serial 97720747, registration 7075320, listed "live", registered June 2023, class 42, held by an individual (a SaaS-for-tutoring use is reported in one snippet); (2) a US "TADPOLE" mark, serial 98254223, class 9, registered 2025-07-15, for webcams (Opal Camera, Inc.); (3) older Tadpole marks reported dead or cancelled (Tadpole Technology, Tadpole Cartesia GIS, Tadpole Cottage). Goods text, status and ownership were not read from an official record. |
| UK, Canada, China, other registers | COULD NOT CHECK (not attempted beyond the search above). |

What this means: a live US class 42 word mark exactly "TADPOLE" may exist; if it covers general software services it could matter for a software product. This is a flag to verify at the USPTO, not a conclusion.

## 6. Domain names (public RDAP records)

RDAP is the public registry replacement for WHOIS. "Registered" is the registry's own creation date. A 404 from the RDAP lookup is **not** proof a domain is free (some registries are not covered by the lookup service); no registrar availability or purchase page was used.

| Domain | Result | Registered | Notes |
|---|---|---|---|
| tadpole.com | FOUND | 1992-04-22 | expires 2027-04-23 |
| tadpole.dev | FOUND | 2020-05-31 | expires 2027-05-31; page did not load |
| tadpole.app | FOUND | 2023-12-03 | web request redirects to a domain-sales page (`domaineasy.com`, behind a bot check) |
| tadpole.ai | FOUND | 2025-06-03 | serves a page with no title |
| tadpole.cloud | FOUND | 2019-02-20 | |
| tadpole.org | FOUND | 1998-09-11 | |
| tadpole.net | FOUND | 2003-10-12 | |
| usetadpole.com | FOUND | 2026-07-22 | redirects to `tadpolepool.com` (pool-service software, section 3.3) |
| gettadpole.com | FOUND | 2026-07-18 | redirects to a domain-sales page (`hugedomains.com`) |
| tadpole.io, tadpole.sh, tadpole.co, tadpole.tools, tadpole.build | COULD NOT CHECK | n/a | RDAP lookup returned 404. That may mean unregistered, but it was not confirmed. |

Source: `https://rdap.verisign.com/com/v1/domain/<domain>` and `https://rdap.org/domain/<domain>`, 2026-12-07.

## 7. Fallbacks (checked because Tadpole is conflicted)

The owner's brainstorm doc (`tadpole-naming-proposal.md`, section 2 and [design/tadpole-naming-proposal.md](design/tadpole-naming-proposal.md)) proposes no alternative product names. It names **Pond, Silt, Hatchery, Ripple, Clutch, Skimmer** as subsystem and vocabulary words ([naming.md section 2](naming.md#2-vocabulary-what-it-means-here)). These three were run through the same quick checks only because the task asked for fallbacks. They were chosen as subsystem-sounding, not because the owner proposed them as product names. Ripple (a well-known financial-technology brand) and Clutch, Skimmer (loaded meanings) were not checked.

| Check (2026-12-07) | Pond | Silt | Hatchery |
|---|---|---|---|
| crates.io (<https://crates.io/api/v1/crates/pond>, `/silt`, `/hatchery`) | FOUND (threadpool library, 10.8k downloads) | FOUND (OpenAI batching proxy, 154 downloads) | NOT FOUND |
| npm | FOUND (stream buffer, v2.1.2, 2025) | FOUND (v0.0.0, 2022) | FOUND (v0.0.3, 2022) |
| PyPI | FOUND (v0.1) | FOUND (Terra SDK) | FOUND (CD helpers, v0.4.2) |
| Homebrew formula and cask | NOT FOUND | NOT FOUND | NOT FOUND |
| GitHub handle | FOUND (personal, 2010) | FOUND (personal, 2011) | FOUND (organisation, 2020, 0 public repositories) |
| GitHub top repository named so | `alitto/pond` 2.2k stars (Go worker pool) | `silt-lang/silt` 244 stars | `GenDeathrow/Hatchery` 21 stars |
| `.com`, `.dev`, `.app` (RDAP) | all registered | all registered | all registered |
| `.io` (RDAP) | COULD NOT CHECK (404) | COULD NOT CHECK (404) | COULD NOT CHECK (404) |
| Trademark | COULD NOT CHECK | COULD NOT CHECK | COULD NOT CHECK |

Reading: all three are common English words with no clean registry slate. **Hatchery** shows the least activity (crate free, no dominant project) but its `.com`, `.dev` and `.app` and its GitHub handle are taken; **Pond** and **Silt** are taken on crates.io, npm and PyPI and Pond has a 2.2k-star project in the same "pool" space. None is a better bet than Tadpole without a fresh candidate list. A new name should be checked with this same procedure before it is adopted.

## 8. Method and limits

- Tools: `curl` GET of public API endpoints (crates.io, npm, PyPI, formulae.brew.sh, RDAP), read-only GitHub REST API calls, and web search. A generic client name was used; no account identifiers or project details were sent.
- Not checked: Docker Hub, Maven Central, NuGet, Go module paths, VS Code marketplace, App Store, social handles, non-US trademark registers, common-law use, non-English meanings.
- Checks are a snapshot on 2026-12-07; the Tadpole for Mac repository is days old and moving fast, so re-read section 3.1 before any decision.
- Source IDs: none assigned (this file is not yet in [sources.md](sources.md)); the orchestrator or owner can assign one.

## 9. Owner decision (2026-12-07)

The owner reviewed this report and **keeps the name Tadpole**. This section records the answer; the findings above are unchanged except for the wording correction below. The dated record is the [brief entry](brief.md#2026-12-07-r1b-answered-the-owner-keeps-the-name-tadpole-and-accepts-the-remaining-risk); the decision was relayed by the coordinating orchestrator (session treepool-1) and no source id is assigned yet.

- **Same-name Mac app judged a non-issue.** The owner and the orchestrator read the `Tadpole-App/tadpole` README. It is a Claude Code session switchboard with PR review, not a worktree or disk tool. The overlap with this product is the name, the platform and the audience, not the function.
- **Wording corrected.** Section 1 item 1 and section 3.1 originally said "direct conflict" and "same-category product". That was the worker's claim that the app is in the same market. It is replaced above by "same name, platform and audience". No finding, date or source was changed or removed.
- **Risk accepted in writing.** No official trademark register was checked (section 5). An unverified signal of a live US class 42 TADPOLE mark exists. The owner may still commission a real trademark search and that result could change this decision.
- **Effect.** R1b is answered by "accept risk in writing", which satisfies R1's precondition. R1 stays slotted alone just before packaging 6.1a and still needs its own owner-approved change request. Nothing here authorizes publishing or registering a crate, tap, domain or release asset.

Back to [naming.md](naming.md).
