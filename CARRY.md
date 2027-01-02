# Changes to bring over

Work from PascalVODKA 0.9.17 and from other forks that is not in PascalVice yet. What the move to the new base lost is in [PARITY.md](PARITY.md).

Each change comes in its own pull request with its own switch, names its author and commit, and gets an off/on comparison in the same scene before it becomes a default. Results reported by another project are its own until we repeat them.

## Open

| # | Change | From | State |
| --- | --- | --- | --- |
| 1 | Both halves of a console wave wait equally often (`LARP_EVEN_WAITS`); lamp shadow memory in order (`LARP_LAMP_SHADOW_FENCE`) | PascalVODKA 0.9.17 (`bfa2e591`), adapted from Coroq 1.5.1, GPL-3.0-or-later | Adapted to this base on a maintainer branch. Not yet run in the game. It gave no visible change on 0.9.17. |
| 2 | Launcher defaults that F10 can still change; a VSync row | Requested in [#1](https://github.com/CheatoOfficial/PascalVice/issues/1) | To do. |
| 3 | Limit on the light that dust and other see-through particles receive | deVIant-2 0.4.6, DanShag, [`0871080a`](https://github.com/DanShag/deVIant-2/commit/0871080a04ed244fd18d46c1577dd4b3d691f801), GPL-3.0 | First choice for the glowing specks indoors, which we can reproduce. Not ported. Our `LARP_AMBIENT_AIR` limits a different light volume and did not remove them. |
| 6 | Mesh programs run as native vertex shaders, so that fewer draws take the emulated indirect path | deVIant-2 0.4.5 and later | To study, against the `0x887A0006` hang. Our hang reports stop in that path. deVIant-2 reports five hours without a hang on a GTX 1070; that does not prove a fix. Large. |

## Done

| # | Change | From | Where |
| --- | --- | --- | --- |
| 4 | Phone brightness in daylight (`LARP_PHONE_FLOOR=1`) | deVIant-2 0.4.6, [`73131f82`](https://github.com/DanShag/deVIant-2/commit/73131f8261d5) | [#64](https://github.com/CheatoOfficial/PascalVice/pull/64); off by default, day/indoor/night checks with it on still to do. |
| 5 | Keys F7, F8 and F9 left to mods (`LARP_RESERVE_F7`, `_F8`, `_F9`) | PascalVODKA 0.9.17 | [#37](https://github.com/CheatoOfficial/PascalVice/pull/37); off by default, not yet run with FasterMP. |

## Waiting for a reason

| Change | From | Why it waits |
| --- | --- | --- |
| Dropping group barriers that order nothing (`idle_meets`) | RUM, after LarpCity pull request 772 | Gain unknown. The heaviest programs here are replaced files, which it never sees. |
| Script rate above 60 | RUM | The launcher runs the game at 60 by default. |

## Turned down

| Change | From | Reason |
| --- | --- | --- |
| A move to deVIant-2 as the base | deVIant-2 0.4.6 | Slower in our test: 19.95 against 22.50 fps for BudgetVice 1.0.0, the base of this engine (GTX 1080 Ti, 3440x1440, two runs each, no frame generation). PascalVice itself was not in that test. |
| `LARP_FAST_MULTIPLY` | RUM | Off by default there, with a risk of black and green spots. |

When an item lands, move it to [CHANGELOG.md](CHANGELOG.md) and [CREDITS.md](CREDITS.md) and delete its row here.
