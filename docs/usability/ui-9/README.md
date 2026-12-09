# UI-9: Settings form (2026-12-08)

Item UI-9 of [docs/design/app-ui.md](../../design/app-ui.md) (4.6.9), issues #243 and #287. No daemon or schema change.

- **A form in the design's order**: Cleanup (a stepper, "Flag a worktree as idle after N days"), Low free space (the segmented mode and the per-volume minimum with Clear), Paused repositories (a row per repository with **Resume…**, which opens the existing Resume sheet), **Startup**, Git shim (its text and the PATH caveat), and the service section only while the service is down. The attention list is no longer in Settings: it is on the Attention screen.
- **Saved**: a green "Saved" appears beside the control the service last accepted a change for, and goes with the next change. A refused change shows the existing error banner and no mark.
- **No number of our own**: the idle days shown are the service's, whatever they are (the default is being changed to 14 elsewhere). Before the service answers the stepper is replaced by a waiting line instead of a made-up 30.
- **Start Tadpole at login** (#287): a switch that does what the command line does, `tadpole app install-login` and `uninstall-login` (one launchd user agent file in `~/Library/LaunchAgents`, opt in, takes effect at the next login, nothing started or quit). Its state is read from that agent file. If `~/.tadpole/Tadpole.app` is missing the switch is disabled and says what is missing; if the `tadpole` command is not at `~/.tadpole/bin/tadpole`, or the command fails, the first line of its message is shown and nothing is changed. The service's `launch_at_login` setting is not used, because the service only stores it.

Safety: the real control (`CLILoginItem`) is built in one place, the app's entry point, and only does anything when the person flips the switch. No test constructs it (a guard test reads the test sources), so no test touches login items or `~/Library`; tests use a fake. [unverified] on a real Mac: the switch itself (it was not clicked), and the path of the `tadpole` command in a packaged install.

Pictures (offscreen): [light](window-1100-settings-light.png), [dark](window-1100-settings-dark.png). The offscreen app has no real login item, so the switch is drawn disabled with "not available here".
