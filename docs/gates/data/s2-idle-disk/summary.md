| rep | order | arm | work grew disk (MiB) | remaining above baseline, free space (MiB) | remaining, physical (MiB) | returned (free) | files shared / candidates | skips | idle probe | load start, settled | line met |
|---|---|---|---|---|---|---|---|---|---|---|---|
| 0 | off-lenient-strict | reshare-off | 320.0 | 320.0 | 320.0 | 0.0% | n/a | n/a | n/a | 4.08 **no (noisy)** | no |
| 0 | off-lenient-strict | experiment-reshare-lenient | 320.0 | 320.0 | 320.0 | 0.0% | 0 / 220 | AlreadyShared 180, IdleUnknown 40 | Unknown(Permission) x10 | 4.92 yes | no |
| 0 | off-lenient-strict | experiment-reshare-strict | 320.0 | 320.0 | 320.0 | 0.0% | 0 / 220 | AlreadyShared 180, IdleUnknown 40 | Unknown(Permission) x10 | 3.68 yes | no |
| 1 | strict-lenient-off | experiment-reshare-strict | 320.0 | 320.0 | 320.0 | 0.0% | 0 / 220 | AlreadyShared 180, IdleUnknown 40 | Unknown(Permission) x10 | 4.06 yes | no |
| 1 | strict-lenient-off | experiment-reshare-lenient | 320.0 | 320.0 | 320.0 | 0.0% | 0 / 220 | AlreadyShared 180, IdleUnknown 40 | Unknown(Permission) x10 | 5.4 yes | no |
| 1 | strict-lenient-off | reshare-off | 320.0 | 320.0 | 320.0 | 0.0% | n/a | n/a | n/a | 4.33 **no (noisy)** | no |
| 2 | off-lenient-strict | reshare-off | 320.0 | 320.0 | 320.0 | 0.0% | n/a | n/a | n/a | 4.57 yes | no |
| 2 | off-lenient-strict | experiment-reshare-lenient | 320.0 | 320.0 | 320.0 | 0.0% | 0 / 220 | AlreadyShared 180, IdleUnknown 40 | Unknown(Permission) x10 | 4.23 yes | no |
| 2 | off-lenient-strict | experiment-reshare-strict | 320.0 | 320.0 | 320.0 | 0.0% | 0 / 220 | AlreadyShared 180, IdleUnknown 40 | Unknown(Permission) x10 | 3.78 **no (noisy)** | no |
| 0 | experiment-reshare-idle-gate-overridden | experiment-reshare-idle-gate-overridden | 320.0 | 0.0 | 0.0 | 100.0% | 40 / 220 | AlreadyShared 180 | Unknown(Permission) x10 | 5.61 yes | yes |
| 1 | experiment-reshare-idle-gate-overridden | experiment-reshare-idle-gate-overridden | 320.0 | -0.0 | 0.0 | 100.0% | 40 / 220 | AlreadyShared 180 | Unknown(Permission) x10 | 6.64 yes | yes |
| 2 | experiment-reshare-idle-gate-overridden | experiment-reshare-idle-gate-overridden | 320.0 | 0.0 | 0.0 | 100.0% | 40 / 220 | AlreadyShared 180 | Unknown(Permission) x10 | 4.77 yes | yes |
