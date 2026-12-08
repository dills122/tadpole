# Gate 1e (Swift and JVM): measurements S-1 and J-1

2026-12-08 · worker for the owner-approved task of 2026-12-08 (measurements S-1 and J-1 of [build-output-adapters.md](../design/build-output-adapters.md), sections 4.6, 4.7 and 6.2) · method: [Gate 1d](gate-1d.md), harness copied from [`g1d_space.rs`](../../crates/conformance/tests/g1d_space.rs) and never edited in place · harnesses: [`g1e_swift.rs`](../../crates/conformance/tests/g1e_swift.rs), [`g1e_jvm.rs`](../../crates/conformance/tests/g1e_jvm.rs) · data: [`data/g1e-swift-jvm/`](data/g1e-swift-jvm/).

Labels: **[measured]** (a committed raw record), **[modeled]** (arithmetic on measured numbers), **[inferred]**, **[unverified]**. Repositories are named here because both are public (this repository, and one public GitHub repository); no owner census name appears anywhere.

## Pre-registration

**Written and committed before any measurement ran.** Nothing below was changed after a run. If a run contradicts an assumption written here, the report says so and keeps the line.

### What is being asked

* **S-1** (design note 4.7, 6.2): how many bytes does a Swift package's build output cost per worktree, so the Space screen can decide whether showing it is worth a line of advice. The design note fixed **no** pass line ("a measurement"). **This registration adds one**, at the owner's order of 2026-12-08: *advice is worth showing if private bytes per worktree exceed 100 MiB.*
* **J-1** (design note 4.6, 6.2): does Gradle's local build cache, switched on, cut disk or time across 5 worktrees of one project. The line is **fixed in the design note and repeated, not softened**: *advice only if disk or time falls by at least 30%.*

### S-1: arms, repository, workload, line

| | |
|---|---|
| Repository | **this repository** at `dd14ce1` (origin/main when this was written), the Swift package in `app/` (`app/Package.swift`, 11 library and executable targets, tests not built, **no external package dependency**: no `.package(url:)` line). Cloned with `git clone --local --no-hardlinks` into the image, then the source checkout is detached at `dd14ce1` so both arms create worktrees from the same commit. Whole-repository worktrees (1,253 tracked files, 20.5 MiB), as a user's would be |
| Arms | **plain Git** (`git worktree add`) and **Tadpole clone arm** (`CloneBackend::create` through `CloneArm`), 5 worktrees, **3 pairs**, one fresh isolated `hdiutil` APFS image per arm per pair, arm order alternating with the pair index |
| Workflow per worktree | `swift build` (the default **debug** configuration) in `app/`, 3 worktrees at a time; then one tracked Swift source file under `app/Sources/` is edited (the first by path that is not a test, a mock or a fixture; one appended newline; even worktrees in place, odd ones by atomic rename) and `swift build` is run again; then the edit is reverted with Git and the tracked diff is checked empty (no rebuild) |
| What is recorded | free-space delta of the image after creation, after the first build, after edit and rebuild (read until two readings agree); extent accounting of tracked and untracked files (items 0.8 and E24); the bytes of every `.build` directory; the bytes of any `DerivedData` folder (the throwaway `HOME`'s `Library/Developer/Xcode/DerivedData` and any directory named `DerivedData` in the image); the growth of the throwaway `HOME`, the temporary folder and the package and module caches (shared by all worktrees of the image) |
| What is shared | **tracked files only** (the clone arm). Build output is not shared by either arm. Reported as measured, not assumed |
| **Headline number** | **private bytes per worktree = (clone-arm free-space delta after edit and rebuild − the clone-arm delta after creation) ÷ 5**, median of the 3 pairs. It includes any growth of the shared caches in the image (conservative: it can only raise the number). The split (bytes of `.build` by extents, cache growth) is reported beside it |
| **Line (fixed now)** | **PASS (advice is worth showing) if the headline is more than 100 MiB (104,857,600 bytes) per worktree; FAIL (not worth showing on this package) if it is at most 100 MiB.** If the split puts the `.build` bytes on the other side of 100 MiB from the headline, the report says so in the verdict sentence, and the verdict still follows the headline |
| What PASS means | a plain-words line of advice on the Space screen ("a Swift build keeps about N MiB in each worktree") is justified for packages of this size. It does **not** justify an adapter and says nothing about large Xcode projects |
| What FAIL means | no advice for packages of this size; the design note's "measure before any claim; no adapter" stands |
| DerivedData | **`swift build` does not write a DerivedData folder** (that folder belongs to Xcode and `xcodebuild`) [unverified, background knowledge; the run records it]. `xcodebuild` is **not run**: the order names `swift build` only. A DerivedData folder of an Xcode build is therefore **not measured** and the report says so; what the run records is whether `swift build` created one |
| Not decided here | timing (no latency claim), Release builds, Xcode builds, packages with external dependencies, packages larger than this one |

### J-1: arms, repository, workload, line

| | |
|---|---|
| Repository | public GitHub repository `junit-team/junit5-samples`, commit `e60bff5a8da2ef56e670c7b1717e287c992265ef`, project `junit-jupiter-starter-gradle` (one Gradle build, one Java source file and one test). Cloned once from GitHub, then the image's copy is a local clone of that. Whole-repository worktrees |
| Why this one | its `build.gradle` is 15 lines of Groovy: plugins `java`, `eclipse` and `idea` (all built into Gradle), `mavenCentral()`, a JUnit bill of materials and two test dependencies, `useJUnitPlatform()`. `settings.gradle` is empty. **No third-party plugin, no `exec` or `Exec` task, no `apply from`, no Kotlin script, no Java toolchain request (no JDK download), no network access in the script itself.** I judged it safe from reading it (the file was read in full before anything ran). The repository also tracks a Gradle wrapper (`gradlew`, `gradle-wrapper.jar`); **it is never run**: the build uses the Gradle already installed on this machine |
| Toolchain | Gradle **9.4.0** at `/opt/homebrew/bin/gradle` (installed before this task) and JDK **21** at `/Library/Java/JavaVirtualMachines/jdk-21.jdk` (absolute path, installed before this task). **Nothing is installed.** If either is missing or fails to run, J-1 is skipped and the reason is the result |
| Network | **ONE preflight fetch per image set**, under the sandbox with the network allowed and writes allowed only to a throwaway seed directory: `gradle build` of a disposable clone with a throwaway `GRADLE_USER_HOME` (this resolves the dependencies and runs the project's one test; the build script is the one read above). Every measured command is **offline** (`--offline`, no outbound network in the sandbox) from a copy of that seed placed inside each image before the baseline reading. If the fetch fails, J-1 is skipped; there is no second fetch |
| Arms | **cache off** (`--no-build-cache`) and **cache on** (`--build-cache`, the local cache in the image's `GRADLE_USER_HOME`, empty at the start of each image), **both on plain Git worktrees**: the design note's mechanism needs no clone. 5 worktrees, **3 pairs**, one fresh image per arm per pair, arm order alternating with the pair index |
| Workflow | in each worktree **in order, one at a time** (so a later worktree can find an earlier one's outputs): `gradle build --offline --no-daemon --no-watch-fs` in the project directory (compile, test, jar); then one appended newline to the project's one main source file in every worktree and the same build again; then the edit is reverted with Git and the tracked diff is checked empty (no rebuild) |
| Disk metric | **free-space delta of the image from the baseline (after the seed copy, before creation) to the end of the edit-and-rebuild stage**, median of 3 pairs. It includes the build-cache entries the cache-on arm writes to the shared Gradle home. Also reported: the bytes of every `build/` and `.gradle/` directory and of the build cache by themselves |
| Time metric | **sum of the wall-clock seconds of all 10 Gradle invocations** (5 builds and 5 rebuilds), median of 3 pairs. Load is high on this machine and shared with other sessions; time is noisy and the report states the load. The line is applied as written anyway |
| **Line (fixed in the design note, repeated)** | **PASS (advice is worth showing) only if the cache-on arm's disk or time is lower than the cache-off arm's by at least 30%** (`1 − on ÷ off ≥ 0.30`) **in the median of the 3 pairs and in at least 2 of the 3 pairs individually.** Either metric may pass; both are reported. Otherwise **FAIL** (no Gradle build-cache advice from this measurement) |
| What PASS means | the advice in design note 4.6 ("enable `org.gradle.caching=true`; say plainly that disk may not fall, time will") is supported for a build of this kind. It does not mean an adapter |
| What FAIL means | the advice is not shown on this evidence. A FAIL on a project this small is weak evidence about large builds, and the report says so; the line is not moved |
| Expected, written now so a surprise is visible | disk will **rise** with the cache on (the cache stores outputs next to the unpacked `build/` outputs) [inferred]; time will fall only if the compile and test tasks are expensive next to Gradle's start-up, which for one Java file they are not [inferred]. A FAIL is the expected result; the run is made to replace this guess with a measurement |
| Not decided here | Maven, the configuration cache, Gradle's remote cache, projects with real compile times, and any Gradle version other than 9.4.0 |

### Safety (as Gate 1d)

* Disposable `hdiutil` APFS images; one per arm per pair; the backing files are deleted.
* Every measured command runs under `sandbox-exec` with no outbound network except loopback (the one Gradle fetch has the network and nothing else), **no file write outside the image** (the fetch: outside its seed directory) except `/dev` and the per-user temporary folders, and **no file read of the owner's real caches**: `~/.gradle`, `~/.m2`, `~/Library/Developer`, `~/.cache` and `~/.swiftpm` are denied for reading, not only for writing.
* `env_clear` plus a short list; a throwaway `HOME` and `TMPDIR` in the image; `GRADLE_USER_HOME`, the SwiftPM and module caches by explicit variable and flag, all inside the image; `JAVA_TOOL_OPTIONS=-Duser.home=<throwaway home>` so the JVM does not take the real home from the user database.
* No `sudo`, no installs, no global or system setting, no global Git config (`GIT_CONFIG_GLOBAL=/dev/null`). Each command has a hard timeout and its process group is killed at the limit. No build server or Gradle daemon is left running.
* 3 pairs, **one run, no retries** of a measured arm. A 2-worktree plain-arm preflight per project checks that the workload runs inside the sandbox at all, as in Gate 1d; it is recorded and does not count as a measurement.
* Raw records carry the label, the class and aggregates (counts, bytes, seconds, exit codes). Command output goes to a private directory outside Git and is not committed.

### Amendments, all made before any measured arm ran

Dated 2026-12-08, written while the preflights were being made. No line, arm, metric, repository or count above was changed.

1. **A1, J-1 network rule (weaker than registered).** The registration says every measured command has no outbound network except loopback. Under that rule Gradle fails with "Could not connect to the Gradle daemon": the build forks a single-use daemon and its client could not reach it. Six stricter profiles were tried locally against `gradle build --offline` with no network use (loopback only by host name, TCP only, a Bazel-style set, with Unix sockets, by address, and a wildcard); each failed the same way. The J-1 measured runs therefore use `--offline` (Gradle refuses to touch a remote repository) **plus** a sandbox deny of outbound traffic to ports 22, 53, 80, 443, 3128, 8080, 8443 and 9418. That is a weaker guarantee than Gate 1d's and is recorded as weaker. S-1 keeps the strict rule (it ran under it).
2. **A2, J-1 fetch, first attempt.** The first run of the fetch step cloned the public repository (the one network clone) and then failed to start Gradle (0.8 s, "Could not initialize native services"): the private directory was written as `/tmp/...`, a symlink, and the sandbox matches real paths, so every write was denied. No dependency was downloaded. The harness now resolves the private directory to its real path and reuses the clone; the dependency fetch then ran once and succeeded. The failed attempt's record is kept as `jvm/fetch-attempt-0-failed-to-start.jsonl`.
3. **A3, J-1 preflight, first attempt.** The first 2-worktree preflight failed on the daemon problem of A1 (both builds exit 1, no measurement made). Its record is kept as `jvm/preflight-attempt-0-daemon-unreachable.jsonl`. It is a preflight, not a measured arm.

### What this does not do

It does not change a Gate 1 line, the design note, or any frozen file, and it adds no product code.
