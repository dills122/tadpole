# Trust and provenance: how a user can verify that Tadpole is what it says it is

2026-12-09 · worker session treepool-205 (trust-1) · request: the owner's "we need to ensure we can show and provide proof the app is safe/legit" (relayed by the coordinating orchestrator, 2026-12-09, in a message kept outside Git; no source id assigned) · **Status: design proposal for the owner's decision. Nothing here is decided until a dated line in the [brief](../brief.md) says so.** No product code, workflow or setting is changed by this document. The user-facing draft is [../trust.md](../trust.md). The work is filed as issues under the tracker [#386](https://github.com/dills122/tadpole/issues/386).

Labels follow the [swarm charter](../swarm-charter.md): **[measured]** a command or test run on this host or a recorded run with raw data; **[inferred]** read from code or docs, not run; **[unverified]** not checked. A platform fact (Apple, GitHub, a tool) carries **[verified: URL]** with the page it was read on, on 2026-12-09. Where a fetch could not read a page in full, the line says so. Host: macOS 26.6.2, Apple Git 2.50.1, Rust 1.97.1 [measured: `sw_vers`, `git --version`, `cargo --version`].

## 1. Summary

Tadpole sits in front of `git` and can delete worktree folders, so "trust me" is not enough. A user needs four answers, each with a check they can run themselves:

1. **Is this the real thing?** (who made it, from which source)
2. **Is it unmodified?** (the bytes I have are the bytes the maintainers built)
3. **What does it do on my machine?** (what it reads, writes, runs, deletes, and that it never phones home)
4. **Why believe it is safe, and what is not proven?** (tests and measurements, stated honestly)

**Recommended proof set for the first public alpha** (all but the Apple membership cost nothing extra; the repository is public):

| # | Proof | Answers | Cost | Needs the owner | Issue |
|---|---|---|---|---|---|
| P1 | Developer ID signature and Apple notarization, stapled | 1, 2 | Apple membership (already held) | yes: certificate, key, secrets, Approve click | [#352](https://github.com/dills122/tadpole/issues/352), [#343](https://github.com/dills122/tadpole/issues/343), [#345](https://github.com/dills122/tadpole/issues/345) |
| P2 | GitHub build provenance attestation for every release file | 1, 2 | free (public repo) | approve the workflow | [#391](https://github.com/dills122/tadpole/issues/391) |
| P3 | `SHA256SUMS`, release notes with commit and run link | 2 | free | no | [#345](https://github.com/dills122/tadpole/issues/345) |
| P4 | SBOM (CycloneDX) attached and attested | 1 | free | format decision | [#390](https://github.com/dills122/tadpole/issues/390) |
| P5 | Dependency policy (`deny.toml`), local script, later a cheap CI job | 1 | free | CI job needs approval | [#389](https://github.com/dills122/tadpole/issues/389), [#396](https://github.com/dills122/tadpole/issues/396) |
| P6 | `scripts/audit-no-network.sh`: anyone can check "no network, no telemetry" | 3 | free | no | [#388](https://github.com/dills122/tadpole/issues/388) |
| P7 | `tadpole trust`: machine-checkable facts to paste into an issue | 1, 2, 3 | free | no | [#392](https://github.com/dills122/tadpole/issues/392) |
| P8 | `docs/safety-evidence.md`: each safety claim mapped to a test, with "not proven" | 4 | free | no | [#393](https://github.com/dills122/tadpole/issues/393) |
| P9 | Repository settings: private vulnerability reporting, secret scanning, branch protection, signed release tags | 1 | free | yes: settings | [#387](https://github.com/dills122/tadpole/issues/387), [#397](https://github.com/dills122/tadpole/issues/397) |
| P10 | `docs/trust.md` finalised against the real image | all | free | wording | [#394](https://github.com/dills122/tadpole/issues/394) |

**Three findings the owner should see now** [measured 2026-12-09, `gh api` read-only]:

- **`SECURITY.md` points to a route that does not work yet.** It tells reporters to use GitHub's private security advisory form, but private vulnerability reporting is `enabled: false` on the repository. Fix: [#387](https://github.com/dills122/tadpole/issues/387) (a setting only the owner can change) and [#397](https://github.com/dills122/tadpole/issues/397).
- **Secret scanning, push protection and Dependabot security updates are all `disabled`, and `main` is not protected** ("Branch not protected"). All are free for a public repository to turn on [inferred; GitHub's plan page was not fetched, so check the setting screen]. **Update 2026-12-09: the owner has since turned Dependabot security updates on** (their message to the orchestrator; the setting itself was not re-read with `gh api`). The measurement above is kept as the earlier state, superseded for Dependabot only.
- **The Cargo workspace license field says `UNLICENSED`** while `LICENSE` is Apache-2.0 [measured: `Cargo.toml` lines 11 and 16, [`LICENSE`](../../LICENSE)]. A user who checks the license of the SBOM or `cargo metadata` sees a contradiction. Already tracked in [#342](https://github.com/dills122/tadpole/issues/342).

## 2. What "proof" can and cannot mean here

No page can prove software is safe. What can be done is to make each claim **checkable by someone who does not trust the maintainers**, and to say plainly where checking stops. The structure of this document follows the four questions above. Each proof says **what it proves and what it does not**, because a badge nobody understands is not trust.

Principles (from the approved [core tenets](../standards/core-tenets.md)): tenet 7 (say what is measured, estimated, unknown), tenet 10 (no telemetry, no network calls without consent; confirmed as a rule 2026-12-09), tenet 13 (label every claim), tenet 4 (everything has an undo).

## 3. Provenance of the download

### 3.1 Developer ID signature and notarization (P1)

**Decided already (owner, 2026-12-08):** the first alpha is signed and notarized, with the owner's existing individual Apple Developer membership (option A, [brief](../brief.md#2026-12-08-owner-decisions-2026-12-08-cleanup-default-t2c-rust-vfs-ci-old-branches-design-record-e7-brand-signing-ui-wording)); the first alpha is **not published unsigned** ([install design](install-and-setup.md), [owner checklist](../release/owner-signing-checklist.md)). This document adds nothing to what the owner must do for signing; it explains what the result proves.

**What it proves.**
- Developer ID signing: Gatekeeper "verifies that the software is from an identified developer, is notarized by Apple to be free of known malicious content, and hasn't been altered" [verified: https://support.apple.com/guide/security/gatekeeper-and-runtime-protection-sec5599b66df/web]. So the signature ties the files to one Apple Developer account and shows they were not changed after signing.
- Notarization: Apple says it gives "users more confidence that the Developer ID-signed software you distribute has been checked by Apple for malicious components", and the notary service "is an automated system that scans your software for malicious content, checks for code-signing issues" [verified: https://developer.apple.com/documentation/security/notarizing-macos-software-before-distribution.md].
- Stapling lets Gatekeeper verify the app "including offline" [verified: https://support.apple.com/guide/platform-support/notarization-sup1bb3ceba8/web].

**What it does not prove.**
- "Notarization of macOS software is not App Review" [verified: the same Apple page]. It is an automated scan for known malicious content and signing problems, not a human or code review, and not a guarantee that the software does only what it says.
- The signature says **who** signed, not that the source is benign. The signer will be the account holder named on the certificate (individual membership, owner decision above); a user sees a personal name in `codesign -dvv` output, not an organisation. The owner may move to an organisation later and the Team ID would change (brief, 2026-12-08, item 10). [inferred: that the certificate's name field shows the holder's name is the standard Apple behaviour; not shown on any page fetched here.]
- Apple can revoke notarized software: "Apple issues a revocation ticket, a small record referencing the app's cryptographic hash" [verified: the platform-support page above]. This is a safety net for users, and also a dependency on Apple.

**How a user checks** (every command is a macOS tool; their local usage text was read on this Mac [measured: `codesign`, `spctl --assess`, `xcrun stapler` print usage, 2026-12-09]):

| Command | What it tells you |
|---|---|
| `codesign --verify --deep --strict --verbose=2 /Applications/Tadpole.app` | The signature is intact and every nested file matches it. Apple's technical note gives exactly this line and says it "mimics what Gatekeeper does" [verified: https://developer.apple.com/library/archive/technotes/tn2206/_index.html; an archived note, so wording may be dated]. |
| `codesign -dvv /Applications/Tadpole.app` | Shows the signing identity, team and the secure timestamp line. [inferred from the owner checklist, which cites Apple's notarization issues page for the Timestamp line] |
| `spctl --assess --type execute --verbose=4 /Applications/Tadpole.app` | Asks Gatekeeper's question: accepted or rejected, and from which source. TN2206 shows `spctl -a -t exec -vv` and "must only be run on top-level app bundles" [verified: TN2206]. The exact words printed for a notarized app (`source=Notarized Developer ID`) are [unverified] until a real signed build is run. |
| `xcrun stapler validate Tadpole-<version>.dmg` | A notarization ticket is attached. Usage line confirmed on this Mac, supported formats "UDIF disk images, code-signed executable bundles, and signed flat installer packages" [measured: `xcrun stapler` usage]. Apple's own documentation pages did not render in the fetch tool for `stapler validate`, so the only source for this command is the local tool. |
| `shasum -a 256 -c SHA256SUMS` | The file you downloaded has the bytes the maintainers listed (see 3.3). |

### 3.2 GitHub build provenance attestations (P2)

**What it is.** A signed statement, made by GitHub's workflow identity when the release job runs, that says: this file (by SHA-256) was built by this workflow, in this repository, at this commit. A user checks it with `gh attestation verify <file> --repo dills122/tadpole`.

**Verified facts.**
- Available for public repositories on all current plans; private and internal repositories need GitHub Enterprise Cloud [verified: https://github.com/actions/attest-build-provenance]. The repository is public [measured: `gh repo view`, `visibility: PUBLIC`], so there is no extra cost. The attest step runs inside the release job on the runner that job already uses; whether GitHub bills standard-runner minutes for public repositories at all is [unverified] here (GitHub's billing page was not fetched in this task; the [owner checklist](../release/owner-signing-checklist.md) cites it as G-bill).
- Permissions: `id-token: write`, `contents: read`, `attestations: write` for binaries [verified: https://docs.github.com/en/actions/how-tos/secure-your-work/use-artifact-attestations/use-artifact-attestations]. That page uses `actions/attest@v4`. `actions/attest-build-provenance` v4 "is simply a wrapper on top of `actions/attest`" and its README says to use `actions/attest` for new work [verified: https://github.com/actions/attest-build-provenance]. **Recommendation: use `actions/attest`, pinned by SHA.**
- What verify does: "Verify the integrity and provenance of an artifact using its associated cryptographically signed attestations"; it needs `--owner` or `--repo`; the default predicate is `https://slsa.dev/provenance/v1` [verified: https://cli.github.com/manual/gh_attestation_verify]. It assumes an online machine; an offline route exists with `gh attestation download` and a downloaded trusted root [verified: https://docs.github.com/en/actions/how-tos/secure-your-work/use-artifact-attestations/verify-attestations-offline].
- Level claimed: "Artifact attestations by itself provides SLSA v1.0 Build Level 2"; Level 3 needs reusable workflows [verified: https://docs.github.com/en/actions/concepts/security/artifact-attestations]. **We claim Level 2 at most, and only after the first attested release is verified.**
- Any file path works as a subject (the docs show a generic binary path). The pages say nothing specific about macOS runners or DMG files [not found on the pages read]. The attest step is platform independent in design, but the first real run on a macOS job is the proof [unverified].

**What it proves.** The bytes were produced by the named workflow at the named commit of this repository, and have not changed since. **What it does not prove.** That the source at that commit is harmless, that the workflow itself was not changed in a bad commit (a reviewer must read the workflow history), or anything about Apple's signature. It complements signing: signing answers "who", attestation answers "from which source and which build".

**Steps** for the lane that owns `release.yml` are in [#391](https://github.com/dills122/tadpole/issues/391). **Order matters:** attest the final bytes, after signing and stapling, or the checksum in the attestation will not match the published file.

### 3.3 Checksums and release notes (P3)

`SHA256SUMS` is already part of [#345](https://github.com/dills122/tadpole/issues/345). A checksum file hosted next to the file it checks only guards against corruption; its trust comes from being **inside an attested, signed release** and being repeated in the release notes (which the owner reads before clicking Publish, owner checklist section 7). The draft release notes carry: the tag, the full commit SHA, the workflow run URL, the checksum lines, and the three verify commands. A user can then check the commit exists and the run ran from it. [inferred design; the notes' contents are not yet in #345's acceptance, so [#391](https://github.com/dills122/tadpole/issues/391) adds them.]

### 3.4 SBOM (P4)

**What the SBOM would say, today** [measured 2026-12-09: `cargo tree -e normal --offline` per program; `cargo metadata`]: the three Rust programs depend only on `libc`, `serde_json`, `sha1`, `sha2` (all three) and, for the daemon, `rusqlite` with its bundled SQLite, plus their small transitive crates. The app had no third-party package **when this was written; superseded 2026-12-09 by Sparkle 2.10.1 ([design/updates.md](updates.md), section 7)**. Section 4 lists the Rust crates.

**Free tooling.** CycloneDX from Cargo: `cargo-cyclonedx`, Apache-2.0, "calls into Cargo internally" rather than parsing only `Cargo.lock` [verified: https://github.com/CycloneDX/cyclonedx-rust-cargo; its option names for JSON and spec version were not found on the page, so check `--help` when building it]. Alternative: Syft, Apache-2.0, writes CycloneDX and SPDX and "supports dozens of packaging ecosystems (e.g. ... Rust ...)" [verified: https://github.com/anchore/syft; whether it has a Swift `Package.resolved` cataloger was not found on the page, and it is moot because the app has no packages]. GitHub can also export an SPDX SBOM from the dependency graph in the UI or API [verified: https://docs.github.com/en/code-security/supply-chain-security/understanding-your-software-supply-chain/exporting-a-software-bill-of-materials-for-your-repository; that page does not state pricing or plan limits]. **Recommendation: CycloneDX JSON from the lockfile at release time, attached to the release and attested,** because it is a file the release itself carries and a user can read offline. SPDX is the alternative if the owner prefers it ([#387](https://github.com/dills122/tadpole/issues/387)).

**Swift.** `app/Package.swift` has no `.package(` line and the repository has no `Package.resolved` [measured: `grep`, `git ls-files`, 2026-12-09]. The SBOM script states that and fails if a `.package(` line ever appears unrecorded. (Whether SwiftPM writes `Package.resolved` for a package with no dependencies was not found in the docs fetched; the claim here is only that none is committed.)

### 3.5 Reproducibility stance

**Honest answer: not reproducible, and not yet tested.** [inferred]
- What helps: the toolchain is pinned (`rust-toolchain.toml`, channel 1.97.1 [measured]), `Cargo.lock` is committed [measured], CI builds from the lockfile.
- What prevents bit-for-bit reproduction: the Developer ID signature adds a secure timestamp and a unique CMS signature, and notarization adds a ticket, so the **signed DMG will differ on every run** by design; Rust builds can embed absolute paths and Xcode versions [inferred from how these tools work; not measured here].
- What we can offer instead and promise: (a) the attestation, which binds the file to a workflow run and commit; (b) a documented build-from-source path ([README](../../README.md#quick-start)); (c) later, a measured comparison: build the three Rust programs twice from the same commit in clean directories and compare hashes before signing, and publish whether they match. That measurement is not done; it is an optional follow-up and not a launch requirement. **Until it is done the page says "not reproducible" and does not imply otherwise.**

### 3.6 What a user does with all this (the verification recipe)

```sh
# 1. The file is the one the maintainers published
shasum -a 256 -c SHA256SUMS
# 2. It was built by this repository's release workflow, from the commit in the release notes
gh attestation verify Tadpole-<version>.dmg --repo dills122/tadpole
# 3. Apple signed and notarized it
xcrun stapler validate Tadpole-<version>.dmg
# (after dragging the app to Applications)
codesign --verify --deep --strict --verbose=2 /Applications/Tadpole.app
spctl --assess --type execute --verbose=4 /Applications/Tadpole.app
# 4. What the app itself reports (proposed, issue 392)
tadpole trust
```

[inferred: none of this has run against a real release; the first real run is part of [#394](https://github.com/dills122/tadpole/issues/394) and the clean-account walkthrough [#351](https://github.com/dills122/tadpole/issues/351).]

## 4. Supply chain (B)

### 4.1 The dependency list

[measured 2026-12-09: `cargo tree --offline -e normal --prefix none -p <crate>`; `cargo metadata`; `grep` of the manifests; `git ls-files`]

| Program | Third-party crates it links (normal dependencies, macOS) |
|---|---|
| `tadpole` (CLI) | `serde_json`; `libc` is a direct dependency of `tadpole-core`; `sha1`, `sha2` through `tadpole-core`. Transitive: `itoa`, `memchr`, `serde_core`, `zmij`, `digest`, `block-buffer`, `crypto-common`, `generic-array`, `typenum`, `cfg-if`, `cpufeatures`. |
| `git` (the shim) | The same set as the CLI (`libc`, `serde_json`, `sha1`, `sha2` and the transitive crates). |
| `tadpoled` (service) | The same set plus `rusqlite` 0.43.0 with `libsqlite3-sys` 0.40.0 (bundled SQLite compiled from C), `bitflags`, `fallible-iterator`, `fallible-streaming-iterator`, `hashlink`, `hashbrown`, `foldhash`, `smallvec`. |
| Test and harness only | `tempfile`, `jsonschema` (daemon tests only, `default-features = false`), `serde`, `toml` (the conformance harness). **Not shipped.** |
| App (`TadpoleMenuBar`) | **None.** No `.package(` in `app/Package.swift`; no `Package.resolved`. It uses Apple system frameworks only. |

Licenses of everything shipped: MIT, Apache-2.0, Unlicense (`memchr`, with MIT), Zlib (`foldhash`) and Unicode-3.0 (`unicode-ident`, build-time only) [measured: `cargo metadata`]. The `vfs/` experiment is a separate Cargo workspace with its own lockfile and a vendored `nfsserve`; it is parked (owner decision 2026-12-08), is not in the root workspace members and is not in any release [measured: `Cargo.toml` members list]. It is the only place in the repository with a network listener, and only on loopback.

**Build scripts and proc macros.** The Rust equivalent of "postinstall scripts" is `build.rs`, which runs on the builder's machine at compile time. Shipped crates with one: `libc`, `serde_json`, `serde_core`, `generic-array`, `libsqlite3-sys` (which compiles SQLite from C and so needs a C compiler) and, at build time only, `proc-macro2`, `quote`, `thiserror` [measured: `cargo metadata`, targets of kind `custom-build`]. These are widely used crates, but the claim "no build-time code runs" would be **false**; the true claim is "the tree is small, and every crate is from crates.io" (enforced by the sources check in 4.2). The app and the repository have no npm, pip or install scripts of their own [inferred: no `package.json`, `setup.py` or install hooks in the tracked files; not scanned by a script].

**Does Tadpole ever run a package manager?** Only with the opt-in dependency-sharing feature (`<repo>/.git/tadpole/deps-share` containing exactly `auto`; default off [inferred from `crates/git-shim/src/deps_hook.rs`]). Then it runs `npm ls --all --offline` in a throwaway environment: no network, `ignore_scripts` true, a temporary HOME, no user `.npmrc`, `COREPACK_ENABLE_NETWORK=0` [inferred from [`crates/core/src/deps/pm/mod.rs`](../../crates/core/src/deps/pm/mod.rs)].

### 4.2 Policy: cargo-deny, advisories, license

- **cargo-deny** lints the dependency graph with four checks: licenses, bans, advisories, sources; it is Apache-2.0 or MIT [verified: https://embarkstudios.github.io/cargo-deny/ and https://github.com/EmbarkStudios/cargo-deny]. The advisories check reads the RustSec advisory database [verified: the same site names https://github.com/RustSec/advisory-db]; whether it fetches it over the network and caches it was not stated on the pages read, so assume it needs the network at least once [unverified]. `cargo-audit` does the advisory check alone, same database [verified: https://github.com/rustsec/rustsec].
- **Proposal:** `deny.toml` in the repository plus `scripts/check-deps.sh` that anyone can run locally ([#389](https://github.com/dills122/tadpole/issues/389)); sources limited to crates.io (no git dependency); licenses limited to the set above; advisories reported without blocking a merge. A cheap Linux CI job is a second, separate step ([#396](https://github.com/dills122/tadpole/issues/396)) because a CI change needs the owner's word (charter, section 6).
- The `UNLICENSED` workspace field fails any license check; fix it first ([#342](https://github.com/dills122/tadpole/issues/342)).

### 4.3 Pinning

- **Toolchain:** pinned in `rust-toolchain.toml` (`1.97.1`) [measured]. Swift: `swift-tools-version:6.0` and macOS 14 minimum in `Package.swift`; the Xcode version is not pinned (an open recommendation in the [Swift guide](../standards/swift-macos-guide.md)) [inferred].
- **Actions:** every `uses:` line in the two workflows is pinned by a 40-character commit SHA with a version comment [measured 2026-12-09: 6 of 6]. `release.yml` ([#345](https://github.com/dills122/tadpole/issues/345)) says "No third-party actions; first-party actions pinned by SHA". A one-file check keeps it that way ([#395](https://github.com/dills122/tadpole/issues/395)). Repository default workflow permission is `read` [measured: `gh api .../actions/permissions/workflow`].
- **Dependabot or Renovate:** Dependabot supports `cargo` (v1), `swift` (v5, v6) and `github-actions` [verified: https://docs.github.com/en/enterprise-cloud@latest/code-security/dependabot/ecosystems-supported-by-dependabot/supported-ecosystems-and-repositories; the Cargo row was read verbatim, the Swift and GitHub Actions rows from a summary of the unread part of a long page, so re-check them]. **Stance proposed:** use Dependabot (free, no extra service); version updates weekly and grouped, security updates on; every update is a normal PR through the same review and CI; nothing auto-merges. Renovate is not proposed (a third-party app with repository access). The owner approved the config file (2026-12-09): [`.github/dependabot.yml`](../../.github/dependabot.yml) and the written policy in [dependency-updates.md](../dependency-updates.md) replace this proposal for Cargo (the root workspace only; `/vfs` and `/scripts/census` were dropped on 2026-12-09 to cap open PRs at 3) and GitHub Actions; Swift is left out until `app/` has a third-party package (**it has one since 2026-12-09, Sparkle, pinned `exact:`; adding the `swift` ecosystem is a separate owner decision, not made here**). The cargo-deny CI job still needs the owner ([#396](https://github.com/dills122/tadpole/issues/396)).
- **A reviewer can audit it** with: `cargo tree --offline -e normal`, `cargo metadata`, the SBOM, `scripts/check-deps.sh`, and the one-screen answer "the lockfile has N crates, M of which the shipped programs link" (counts to be printed by the script rather than hard-coded here).

## 5. Behaviour transparency (C)

### 5.1 No network calls, no telemetry

**Scope of the checks.** The measurements below predate the [opt-in update client](../trust.md#3-what-does-it-do-on-my-mac) in the app. The CLI, service and shim open no network connections themselves. When `tadpole trust` runs `spctl`, macOS may contact Apple to check notarization ([CLI help](../../crates/cli/src/help.rs)). The owner [approved this opt-in client](../brief.md#2026-12-09-design-decisions) under [tenet 10](../standards/core-tenets.md#10-no-telemetry-and-no-network-calls-without-consent).

**What was checked** [measured 2026-12-09 by `grep` and `cargo tree`; the results are reproducible with the commands below]:
1. No networking crate is in the dependency tree of the shipped programs (4.1). The only crates that could talk to a network (`reqwest`, `hyper`, `ureq`, TLS crates) do not appear.
2. A source search of `crates/` and `app/Sources` for `TcpStream`, `UdpSocket`, `TcpListener`, `std::net`, `URLSession`, `URLRequest`, `NWConnection`, `NSURLConnection`, `CFNetwork` finds **no use in shipped code**. The only hits are in `vfs/` (loopback NFS, parked, not shipped) and test fixtures. Local IPC uses a Unix domain socket only (`tadpole.sock`).
3. Tadpole starts Git, but no non-test code starts a Git subcommand that contacts a remote (`fetch`, `pull`, `push`, `clone`, `ls-remote`, `submodule update`) [measured: awk scan that skips `#[cfg(test)]` blocks found none]. What Tadpole does with remotes is read local remote-tracking refs and the local `FETCH_HEAD` time (to say how fresh the merge check is). **A user's own `git fetch` through the shim is plain Git and uses the network as Git does; Tadpole does not add to it.**
4. The app opens one documentation link with `NSWorkspace.shared.open` when the user clicks it (in the browser) [inferred: `app/Sources/App/Window/MainSectionContent.swift`]; that is the browser, not the app.
5. The app does not ask for network entitlements in its bundle script [inferred: no entitlements in `scripts/make-app-bundle.sh`; to be checked on the signed build].

**Commands anyone can run** (the first is proposed, issue [#388](https://github.com/dills122/tadpole/issues/388)):

```sh
scripts/audit-no-network.sh                         # proposed: all of the above, PASS/FAIL per rule
cargo tree --offline -e normal -p tadpole-daemon     # no networking crate in the tree
grep -rnE 'TcpStream|UdpSocket|TcpListener|std::net|URLSession|NWConnection' crates app/Sources
# watch a live run: no connection should appear for the Tadpole processes
lsof -nP -i -a -c tadpoled                            # lists internet sockets of the service; expect none
nettop -p $(pgrep tadpoled)                            # live per-process network use
# strongest: run it with the network off
sandbox-exec -p '(version 1)(allow default)(deny network*)' tadpole status
```

`lsof`, `nettop` and `sandbox-exec` are standard macOS tools; their use here is [inferred], not run for this document (`sandbox-exec` is deprecated by Apple but still present; whether it is on a given macOS is [unverified]). A user who prefers a firewall can allow nothing for these programs; Little Snitch or the built-in Application Firewall will show zero outgoing attempts if the claim holds.

### 5.2 What Tadpole reads, writes, runs and deletes

[inferred from code, originally checked 2026-12-09 and updated 2026-12-13] For a report on one Mac, run [`tadpole trust`](#53-tadpole-trust).

**Writes (creates or changes):**

| Where | What | When |
|---|---|---|
| `~/Library/Application Support/Tadpole/` | `tadpole.sock`, `registry.db` (SQLite, rebuildable), `tadpoled.log`, `tadpoled.pid`, `installed_at` | when the service runs (`service start`) |
| `~/Library/LaunchAgents/io.github.dills122.tadpole.service.plist` | starts the service at login and logs to `~/Library/Logs/Tadpole/service.log` | opt in during setup (`--login-service`) or with `tadpole service install`. Undo with `tadpole service uninstall`. |
| `~/Library/LaunchAgents/io.github.dills122.tadpole.app.plist` | opens the app at login | opt in during setup (`--login-app`) or with `tadpole app install-login`. Undo with `tadpole app uninstall-login`. |
| `~/.tadpole/bin`, `~/.tadpole/shimbin`, `~/.tadpole/install.json` | programs, shim and install record | `tadpole setup` places the programs and records its changes. A source build can put `Tadpole.app` in `~/.tadpole/`. A download stays in Applications. |
| `~/.tadpole/previous/<version>/` | previous programs and service records, plus `state-at-rollback/` if restoring older records | [upgrade and rollback](../install.md#8-update). Uninstall removes these backups. |
| App preferences and possible update caches | settings in `~/Library/Preferences/io.github.dills122.tadpole.plist`, possible caches in `~/Library/Caches` and `~/Library/HTTPStorages` [unverified] | [app use and update checks](../trust.md#3-what-does-it-do-on-my-mac). These persist after uninstall. |
| `<repo>/.git/tadpole/` | the `enabled` marker, `journal.log` and `ops/` (the journal), `spool/` (events from the shim, capped files), `deps/` (opt-in seeds and events), `conflicts/` and `swap/` (kept copies; never auto-deleted), a staging folder `.tadpole-stage-*` beside the new worktree during creation | for enrolled repositories only |
| `<repo>/.git/worktrees/<name>/tadpole-managed` | marker file that says a worktree was made by Tadpole's clone path (older ones carry the pre-rename name) | on creation |
| the new worktree's folder | files cloned (APFS `clonefile`) from a sibling worktree, then checked against the Git object they must equal | on `git worktree add` through the shim, in an enrolled, enabled repository |
| Your shell file | **one line, only on a yes.** `tadpole setup` adds `export PATH="$HOME/.tadpole/shimbin:$HOME/.tadpole/bin:$PATH" # added by Tadpole` (fish: a `fish_add_path` line) only after you answer yes or pass `--add-path-line`. It uses `~/.zprofile` for zsh and `~/.config/fish/config.fish` for fish. For bash it uses the first existing file among `~/.bash_profile`, `~/.bash_login` and `~/.profile`, creating `~/.bash_profile` only if none exists. `--dry-run` shows it, and `tadpole uninstall` removes exactly that line ([`setup/path_line.rs`](../../crates/cli/src/setup/path_line.rs); [install design](install-and-setup.md), section 5.3). Global Git config: never written. (Corrected 2026-12-09, [#552](https://github.com/dills122/tadpole/issues/552): this row used to say nothing is ever written to a profile.) | only after a yes |

**Reads:** the repositories it is enrolled in (through Git and the file system, including file contents to clone and compare them with SHA-1/SHA-256), the process table (`ps`, `pgrep`) to decide whether a worktree is in use and whether the service is alive, and the environment. The app reads only what the service tells it over the local socket (plus the app's own settings).

**Programs it starts** (non-test code; each is a fixed program or the pinned Git):

| Program | Why |
|---|---|
| The real `git` (the pin in `git-shim.conf`, else `/usr/bin/git`, resolved through `xcode-select -p`) | everything Tadpole needs from Git; the shim also hands every command it does not handle to it unchanged |
| `/usr/bin/xcode-select -p` | find the real Git behind Apple's launcher |
| `ps`, `pgrep`, `kill`, `id` | service management (checks a pid is a `tadpoled` before signalling it) |
| `/bin/launchctl` | load and unload the two login agents; only for the opt-in commands |
| a repository's `post-checkout` hook | the shim runs it itself in a repository that has one (owner decision D-H1, 2026-12-08, [git-hooks design](git-hooks.md)). **This is the user's own hook; Tadpole does not add code to it.** |
| `npm ls --all --offline` | only when dependency sharing is on (default off) |
| The app: `/usr/bin/env git -C <worktree> ls-files --others --ignored …` (read only, timeout 30 s) and the `tadpole` command for the login switch | the Space screen and the Start-at-login switch |

`hdiutil` is used by tests only (they make disposable disk images); it is not run by the shipped programs [measured: awk scan of non-test `Command::new` calls, 2026-12-09].

**Deletes** (this is what a user most needs to know):

1. **A worktree's folder, only through `git worktree remove` and only after a preview and a confirmation** (normal removal and cleanup without `--force`; force removal, item 2, with it). `tadpole remove <path>` does a dry run first, then asks you to type the folder name; the app's Remove screen does the same through the service [inferred from `crates/cli/src/args.rs`, `crates/daemon/src/remove.rs`]. The engine **re-reads everything just before acting**; the main checkout, locked worktrees, busy or recently changed ones, unmerged branches, detached HEADs, secret-looking ignored files and any check that could not run are all refusals, and Git's own refusal is a second guard (it runs without `--force`) ([`remove.rs` header](../../crates/daemon/src/remove.rs)). The branch is left. Ignored files in the folder are deleted with it; they are listed in the preview.
2. **Force removal** exists as a separate path for one worktree at a time, never bulk, only after the user types the **full path**. It runs `git worktree remove --force`: it deletes tracked changes, untracked and ignored files, nested repositories and an unfinished merge or rebase in that folder, and it works on a branch that is not merged or not confirmed merged (the branch itself stays). It never overrides the hard blocks: the main checkout, a locked worktree, a worktree in use, a missing or unreadable folder, and any check that could not run ([`force.rs` header](../../crates/daemon/src/force.rs)). (Corrected 2026-12-09, [#551](https://github.com/dills122/tadpole/issues/551): this item used to read as if force could not override an unmerged branch.)
3. **Cleanup** (the app's Cleanup screen) lists candidates under the rules the owner set (default 14 days, brief 2026-12-08) and removes only the ones you select and confirm; it uses the same engine per item [inferred: `crates/daemon/src/cleanup.rs` calls `Remover::remove` with the user's confirmation]. I found **no code path that removes an existing worktree without a confirmation coming from the client**; the one removal without a confirmation is the rollback in item 4, which only ever takes back a worktree Tadpole itself registered a moment earlier [inferred: callers of the removal engines are the `worktrees.remove`, `worktrees.forceRemove` and `cleanup.remove` handlers in `crates/daemon/src/server/removal.rs`; the rollback is `undo_registration` in `crates/core/src/clone/backend.rs`]. Not proven by a test that scans for it; see 7.
4. **Tadpole's own files, and the rollback of a failed creation:** staging folders and half-built worktrees of a failed creation (journaled, recovered or rolled back), spool rotation, the service's pid and socket, its login-agent plists, and, with `tadpole release <repo> --purge` after a question, the repo's `.git/tadpole/` folder, which refuses while kept copies (`conflicts/`, `swap/`) or unfinished operations are in it ([`args.rs` help text](../../crates/cli/src/args.rs)). **Registration rollback.** When a named start point moves during creation, [`undo_registration`](../../crates/core/src/clone/backend.rs) removes Git’s `.git` file only after checking it is the sole entry. It uses `rmdir` so a late write prevents removal. On failure it tries to restore `.git` and stops ([late-write test](../../crates/core/src/clone/backend/tests.rs)). Once the folder is gone it runs `git worktree remove` without `--force` to drop the registration. Before running `git branch -D` on a branch created for this worktree, it checks that the branch still points to the registered commit. A successful rollback hands the request back to plain Git [inferred from code].
5. **Never:** your repository's `.git` data beyond Git's own `worktree remove`, any branch other than the empty one the rollback in item 4 just created, the main checkout, files outside the managed worktrees. [inferred: the rollback is the only non-test `branch -D` in `crates/`, by `grep` on 2026-12-09.]

**Fail open.** If the shim cannot do its job (config missing, pinned Git gone, an odd flag), it runs the next real `git` unchanged and prints nothing extra; only with no Git at all does it exit 127 (SHIM-3, [alpha guide, gap 8](../alpha.md#known-gaps-what-does-not-work-or-is-not-in-the-alpha); [`fallback.rs`](../../crates/git-shim/src/fallback.rs)). The earlier "fail closed" finding (P4 in [passthrough check 1](../usability/passthrough-1.md)) is **superseded**; the text of that report is kept as measured. One known cost of the shim for every command: the `TREEPOOL_GIT_SHIM_ACTIVE=1` variable and about 3 ms per call (P1, P2 there).

**Undo.** Today: `tadpole pause` (next worktree goes to plain Git), `tadpole release [--purge]`, `tadpole service uninstall`, `tadpole app uninstall-login`, then delete the shim folder and the app (the [alpha guide](../alpha.md#turn-it-all-off)). **`tadpole uninstall`** (one command, driven by `install.json`, with `--dry-run`) is filed as [#339](https://github.com/dills122/tadpole/issues/339) and is **not built yet**; until it is, the trust page must say so [measured: `tadpole uninstall` is not in the usage text of `crates/cli/src/args.rs`]. Existing worktrees are ordinary files either way.

### 5.3 `tadpole trust`

The [read-only command](../../crates/cli/src/trust.rs) shipped in alpha.1 ([#392](https://github.com/dills122/tadpole/issues/392)). Run `tadpole trust` for a report you can paste into an issue or `tadpole --json trust` for structured output. See the [recorded output](../trust.md#3-what-does-it-do-on-my-mac).

**Original proposal, superseded.** The sample below illustrates the proposed layout. The [command parser](../../crates/cli/src/args.rs) supports `trust` and omits the proposed `doctor --report` alias.

```text
Tadpole 0.1.0-alpha.1 (commit 1a2b3c4d…, built 2026-12-20, from release run <url>)
programs
  tadpole   ~/.tadpole/bin/tadpole    sha256 9f…   (matches the bundle: yes)
  tadpoled  ~/.tadpole/bin/tadpoled   sha256 41…
  git shim  ~/.tadpole/shimbin/git    sha256 c3…   pinned real git: /usr/bin/git (2.50.1)
app         /Applications/Tadpole.app   codesign: valid   spctl: accepted   stapled: yes
service     running (launchd agent) since 2026-12-20 09:14
manages     ~/Library/Application Support/Tadpole  (registry, log, socket)
            ~/.tadpole/…  (from install.json)   2 repositories enrolled
network     none by design; check: scripts/audit-no-network.sh
last actions (kind, time, result; add --paths to include paths)
  worktree.create  09:20  clone path  ok
  worktree.remove  10:02  removed after confirmation
```

Original rules: no repository names or paths unless `--paths` is given (a pasted report must not leak private names); never writes; says SKIP with a reason when a tool (`codesign`, `spctl`, `xcrun`) is missing; `--json` stable. Needs the version number and commit from [#342](https://github.com/dills122/tadpole/issues/342), the manifest from [#335](https://github.com/dills122/tadpole/issues/335).

## 6. Process trust (E)

- **Open source, Apache-2.0** [measured: `gh repo view` license `apache-2.0`; [`LICENSE`](../../LICENSE); [`NOTICE`](../../NOTICE), "Copyright 2026 Tadpole contributors"]. Maintainers are named "Tadpole contributors" (owner decision, 2026-12-08, [brief](../brief.md)); the owner's personal name is not used for the notice. The Apple signing identity is the one place a personal name appears (3.1). The Tadpole name, logo and brand assets are not under the Apache license ([README](../../README.md#license)).
- **Public CI** ([`ci.yml`](../../.github/workflows/ci.yml)): cheap Linux checks on every pull request, the macOS suite on `main` and nightly ([ci.md](../ci.md)); `check` must be green on the exact head before merge (charter, section 4).
- **Vulnerability reporting.** [`SECURITY.md`](../../SECURITY.md) is **not current in one way**: it directs reporters to GitHub's private advisory form, which is disabled on the repository today [measured: `gh api repos/dills122/tadpole/private-vulnerability-reporting` returned `{"enabled":false}`, 2026-12-09]. It also says "no release exists yet", which stops being true at the first alpha. Fix in [#387](https://github.com/dills122/tadpole/issues/387) (setting) and [#397](https://github.com/dills122/tadpole/issues/397) (text). A contact address is not invented here; the owner decides whether to publish one.
- **No secrets in the repository.** [inferred: the standing rules ([AGENTS.md](../../AGENTS.md), [checklist](../standards/review-checklist.md), charter section 8) forbid them and the owner checklist keeps secret values out; **not machine-checked today**: secret scanning is off, [measured]. Turning on secret scanning and push protection is the free, automatic check ([#387](https://github.com/dills122/tadpole/issues/387)).] Signing secrets live only in the `release` GitHub environment, six names listed in the [owner checklist](../release/owner-signing-checklist.md#6-set-up-github-the-release-environment-and-the-secrets-the-ci-route-required); the signing job runs only after the owner approves.
- **Signed commits or tags: proposal, not a requirement.** Sign **release tags** (`git tag -s`) with a key the owner chooses; do not require signed commits (the swarm's workers push from automated sessions, and GitHub's own merge commits are signed by GitHub when merged in the web UI [unverified here]). Show the tag's verification in the release notes. The attestation (3.2) and Apple signature already bind the release files to a build, so a signed tag adds "the owner made this tag". Owner decision in [#387](https://github.com/dills122/tadpole/issues/387).
- **Branch protection.** `main` is not protected today [measured]. Proposal: require a pull request, the `check` status and no force pushes. Mind that the orchestrator merges under the charter's rule, so the setting must allow that account to merge.
- **AI-assisted development, said plainly.** Most of the code, tests and documents in this repository were written by AI coding agents (Claude Code and, in places, Codex) working in parallel under the [swarm charter](../swarm-charter.md) and the owner's direction. What gates a merge: each pull request touches one item's owned paths; tests come first and are never weakened; the project's checks must be green on the exact head; a separate reviewing agent approves the exact head (a human reads the gate reports, brief entries and the first release); the 16 [tenets](../standards/core-tenets.md) and the [review checklist](../standards/review-checklist.md) apply; the owner decides every safety-relevant rule change (tenet 5) and the gates. **What that does not give you:** an independent human security audit of the code. State this on the trust page and let the user weigh it. [inferred from the charter and the repository history; the first-person claim "a human reads" is the owner's to confirm, [#387](https://github.com/dills122/tadpole/issues/387).]
- **Credit.** The About screen, README and site credit Shrimpworks (owner decision, 2026-12-08, [#297](https://github.com/dills122/tadpole/issues/297)). **The URLs are still pending from the owner**, so the trust page does not name or link them yet.

## 7. Safety evidence (D)

The page [#393](https://github.com/dills122/tadpole/issues/393) will publish as `docs/safety-evidence.md` starts from this table. Each row says what the claim is, what backs it, and how it is labelled. "Reproduce" is a command from the repository; none was re-run for this document, so every row is a pointer to a recorded result, not a new measurement.

| Claim | Evidence | Label |
|---|---|---|
| The shim behaves like plain Git for every command it passes through | The [passthrough check](../usability/passthrough-1.md): 3,926 command pairs, plain Git against the shim, over five repository states; 3,851 identical, the other 75 accounted for (10 run-to-run noise, 9 `.git` dumps, 42 known clone-path differences, 14 from one interrupted clone). No BLOCKER. | [measured], Apple Git 2.50.1 only |
| Tadpole is tested against plain Git as the oracle | [`crates/conformance/src/oracle.rs`](../../crates/conformance/src/oracle.rs) runs each case against plain Git first; parity suites in [`crates/conformance/tests/parity.rs`](../../crates/conformance/tests/parity.rs) | [inferred: read; the suites run in CI] |
| The normal worker flow works end to end with the shim first on PATH | [Dogfood trial 1](../usability/dogfood-trial-1.md): every Git command in the worker flow matched plain Git; a worktree created through the clone path; the three accepted differences seen | [measured], one worktree, one machine |
| A failure while creating a worktree is recoverable and loses nothing | Journal Intent/Done per step ([`clone/journal.rs`](../../crates/core/src/clone/journal.rs)); recovery tests that kill a creation at every step ([`clone/recovery.rs`](../../crates/core/src/clone/recovery.rs), `kill_matrix` and `a_creation_killed_at_every_step_recovers_in_place`); [clone engine and journal](../architecture/04-clone-engine-and-journal.md). **A creation failed once in about 12 shim creations during the dogfood trial and left a half-built worktree ([#262](https://github.com/dills122/tadpole/issues/262), being diagnosed).** | [inferred] (tests exist; run in CI), and a known open failure |
| The shim fails open | `crates/git-shim/tests/shim.rs` table tests ([alpha guide gap 8](../alpha.md#known-gaps-what-does-not-work-or-is-not-in-the-alpha)); [`fallback.rs`](../../crates/git-shim/src/fallback.rs) | [measured: the guide cites the tests; not re-run here] |
| Normal removal never deletes work it cannot prove is safe; force removal deletes it after the user types the full path | Engine rules S12 in [`remove.rs`](../../crates/daemon/src/remove.rs) and [`force.rs`](../../crates/daemon/src/force.rs); tests in the same files; scenario S12 in [backlog v2](../superpowers/plans/2026-12-06-treepool-mvp-backlog-v2.md); normal removal runs Git without `--force`, force removal with it | [inferred] (code and its tests read), with the engines' own "known limits" |
| Space and "freed X" numbers are labelled estimates | [tenet 7](../standards/core-tenets.md), Time Machine caveat in the Space and Cleanup screens ([ui-6](../usability/ui-6/README.md)); [E7 evidence](../gates/evidence/e7.md): the real-snapshot test needs root and **never ran** ([#210](https://github.com/dills122/tadpole/issues/210)) | [inferred]; the gap is open |
| No telemetry or network calls without consent | 5.1 above; `scripts/audit-no-network.sh` ([#388](https://github.com/dills122/tadpole/issues/388)) | [measured] by `grep` and `cargo tree` once; the script makes it repeatable |
| Tests never touch a user's machine | [tenet 15](../standards/core-tenets.md) and guard tests ([`LoginItem.swift`](../../app/Sources/Settings/LoginItem.swift)) | [inferred] |
| What the measurements say about the saving | [Gates and evidence](../gates/README.md); [Gate 1](../gates/gate-1.md) (line 2, creation latency, is a miss and is documented) | [measured], honest misses kept |
| How CI and merges are gated | [ci.md](../ci.md), [swarm charter](../swarm-charter.md) section 4 | [inferred] process; CI runs are public on GitHub |

**What we have NOT proven** (the trust page must say each of these):
- **No third-party security audit or penetration test.** No human reviewer outside the project has read the code [unverified; the owner can say otherwise].
- **It is an alpha**, on Apple silicon macOS only; the first signed release does not exist yet.
- **Git coverage:** only Apple Git 2.50.1 was compared (one run on 2.54.0 for one message); interactive sessions (editors, `rebase -i`, `add -p`), real network remotes and the keychain were not compared ([passthrough, Not covered](../usability/passthrough-1.md#not-covered); [#174](https://github.com/dills122/tadpole/issues/174)). Repositories with submodules, LFS, filters or some hooks are handed to plain Git, so Tadpole neither helps nor harms there.
- **Time of check to time of use** in removal: a process that starts using a worktree between the last check and `git worktree remove` is only partly covered (the engine's own "known limits").
- **Idle disk does not shrink back** after edits (re-share is off, [#179](https://github.com/dills122/tadpole/issues/179)).
- **No Time Machine snapshot test** for "freed X" ([#210](https://github.com/dills122/tadpole/issues/210)).
- **No reproducible build** (3.5).
- **A scan that proves "no deletion without confirmation"** does not exist; the claim is read from code (5.2, item 3). A test that greps for callers of the removal engines would make it checkable; not filed because it is outside the MVP list unless the owner wants it.

## 8. Launch checklist: what must be true before the first public alpha (F)

Ordered. "Owner" means only the owner can do it. Signing secrets are GitHub environment secrets, **names only** in the repository ([owner checklist, section 6](../release/owner-signing-checklist.md#6-set-up-github-the-release-environment-and-the-secrets-the-ci-route-required)).

| # | Must be true | Who | Where |
|---|---|---|---|
| 1 | The owner's trust decisions are recorded: attestations yes/no, SBOM format, tag signing, branch protection, the AI-assisted disclosure wording, dependabot. | owner | [#387](https://github.com/dills122/tadpole/issues/387) |
| 2 | Repository settings are on: private vulnerability reporting, secret scanning with push protection, Dependabot security alerts, `main` protection. | owner | [#387](https://github.com/dills122/tadpole/issues/387) |
| 3 | The Cargo license field and one version number are right (`0.0.0` and `UNLICENSED` today). | worker | [#342](https://github.com/dills122/tadpole/issues/342) |
| 4 | The bundle carries the three programs and is signed with the hardened runtime and a secure timestamp. | worker | [#343](https://github.com/dills122/tadpole/issues/343) |
| 5 | Apple Developer ID Application certificate, App Store Connect API key, the `release` environment with a required reviewer, and the six secrets are in place. | owner | [#352](https://github.com/dills122/tadpole/issues/352), [owner checklist](../release/owner-signing-checklist.md) |
| 6 | `release.yml` exists, signs and notarizes in the protected environment, writes `SHA256SUMS` and drafts the release; actions pinned by SHA. | worker + owner approval | [#345](https://github.com/dills122/tadpole/issues/345), [#395](https://github.com/dills122/tadpole/issues/395) |
| 7 | Attestations are in the release job, and `gh attestation verify` passes on a real artifact. | worker, then owner or orchestrator | [#391](https://github.com/dills122/tadpole/issues/391) |
| 8 | The SBOM is generated, attached and attested. | worker | [#390](https://github.com/dills122/tadpole/issues/390) |
| 9 | `scripts/audit-no-network.sh` and `scripts/check-deps.sh` exist and pass on `main`. | worker | [#388](https://github.com/dills122/tadpole/issues/388), [#389](https://github.com/dills122/tadpole/issues/389) |
| 10 | `tadpole uninstall` exists and works, because "how to undo everything" is a trust claim. | worker | [#339](https://github.com/dills122/tadpole/issues/339) |
| 11 | `tadpole trust` exists. | worker | [#392](https://github.com/dills122/tadpole/issues/392) |
| 12 | `docs/safety-evidence.md` is published with its link check. | worker | [#393](https://github.com/dills122/tadpole/issues/393) |
| 13 | A clean-account walkthrough of the signed image passes, including every verify command in 3.6. | owner or tester | [#351](https://github.com/dills122/tadpole/issues/351) |
| 14 | `SECURITY.md` names the supported version and a route that works. | worker + owner | [#397](https://github.com/dills122/tadpole/issues/397) |
| 15 | `docs/trust.md` is final: every "planned" line is replaced by a command that was run, the README link works. The Shrimpworks credit is added only when the owner gives the URLs. | worker + owner | [#394](https://github.com/dills122/tadpole/issues/394), [#297](https://github.com/dills122/tadpole/issues/297) |
| 16 | The owner reads the draft release notes, then publishes (one click). Release tag signed if decided. | owner | owner checklist section 7 |

**Free versus needs the owner.** Everything except items 1, 2, 5, 13 (walkthrough on a real Mac), the Approve and Publish clicks, and wording approvals is free and can be built by workers now. The only recurring cost is the Apple membership the owner already holds.

## 9. Owner decisions, and the issue plan (G)

Decisions requested (each a yes/no in [#387](https://github.com/dills122/tadpole/issues/387)): attestations on; SBOM format (CycloneDX recommended); protect `main`; sign release tags (yes recommended) and commits (no recommended); turn on the three repository security settings; approve the AI-assisted disclosure wording; approve Dependabot and a cargo-deny CI job; whether to publish a security contact address.

Issues, in build order (all labelled `release`; tracker [#386](https://github.com/dills122/tadpole/issues/386)):

| Order | Issue | Priority | Owns |
|---|---|---|---|
| 1 | [#387](https://github.com/dills122/tadpole/issues/387) owner decisions and settings | P1 | `docs/brief.md` |
| 2 | [#388](https://github.com/dills122/tadpole/issues/388) `scripts/audit-no-network.sh` + test | P1 | the two scripts |
| 3 | [#389](https://github.com/dills122/tadpole/issues/389) `deny.toml` + `scripts/check-deps.sh` | P1 | `deny.toml` and scripts |
| 4 | [#390](https://github.com/dills122/tadpole/issues/390) SBOM script | P1 | `scripts/make-sbom.sh` and test |
| 5 | [#391](https://github.com/dills122/tadpole/issues/391) attestations, steps for the #345 lane | P1 | `.github/workflows/release.yml` and `docs/release.md`, owned by #345 |
| 6 | [#393](https://github.com/dills122/tadpole/issues/393) `docs/safety-evidence.md` + link check | P1 | the page, `scripts/test-docs-links.sh` |
| 7 | [#392](https://github.com/dills122/tadpole/issues/392) `tadpole trust` | P1 | `crates/cli/src/trust.rs` and tests |
| 8 | [#394](https://github.com/dills122/tadpole/issues/394) finalise `docs/trust.md` | P1 | `docs/trust.md` |
| 9 | [#395](https://github.com/dills122/tadpole/issues/395) actions-pinned check | P2 | one script and test |
| 10 | [#396](https://github.com/dills122/tadpole/issues/396) `dependabot.yml` and cargo-deny CI job | P2 | `.github/dependabot.yml` (done 2026-12-09, owner-approved); the cargo-deny CI job is still open and needs the owner |
| 11 | [#397](https://github.com/dills122/tadpole/issues/397) `SECURITY.md` | P2 | `SECURITY.md` |

This PR deliberately leaves workflows alone: attestation steps are written for the lane that owns `release.yml` in [#391](https://github.com/dills122/tadpole/issues/391).

## 10. What could not be verified, and open questions

- **Apple's own `stapler validate` and `notarytool` documentation was not readable** through the fetch tool (the two Apple documentation pages that did render were the notarization overview and the platform-support page). The usage and supported formats come from the local tool. The owner checklist's [verified] claims about the notarization workflow (A-notary) were checked on 2026-12-08 by an earlier worker and are not repeated here.
- **GitHub's pricing wording** for public repositories came from the action's README ("only available for public repositories"; private needs Enterprise Cloud), not from a pricing page. The docs page for attestations did not state plans. The SBOM export page states no pricing.
- **The Dependabot Swift and GitHub Actions table rows** were read from a summary of an unread part of a long page. The config file omits Swift for now; the Actions rows are covered by the file's first run [unverified until then].
- **`cargo-cyclonedx` option names** (JSON, spec version) and **whether `cargo-deny` needs the network for advisories** were not stated on the pages read.
- **`gh attestation verify` text output** and **`spctl` wording for a notarized build** are [unverified] until a real signed release runs.
- **`sandbox-exec`, `lsof` and `nettop` examples** in 5.1 were not run for this document.
- **Whether an attestation step works on a macOS runner and for a DMG** is [unverified] until the first run.
- **The owner's own statements** (that a human reads the gate reports; whether to publish a contact address) are the owner's to confirm.
- **Open question for the owner:** is an independent review (a paid audit, or an invited reviewer) wanted before or after the first alpha? This document assumes after, and says so on the trust page.
