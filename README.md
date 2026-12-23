# foreground: priority for the application in front

`foregroundd` is a small service that follows the focus of the COSMIC desktop and gives each application the priority it
needs at that moment, like Android's top-app, foreground and background groups. It uses the control groups that systemd
already makes for each application. It never touches the thermal limits, and it puts every value back when it stops.

| Who | CPU share | Speed | Memory |
|---|---|---|---|
| Desktop (compositor, panel, keyboard, home screen) | 1000 | at least 30 % while the screen is touched | 200 MB kept out of the swap |
| Application in front, or one that is just starting | 800 | at least 60 % while the screen is touched | 800 MB kept out of the swap |
| In view, or playing or recording sound | 100 | normal | normal |
| Hidden and silent | 10 | at most 40 %, which means the slow cores | normal |

While the screen is touched, and 0.8 s after that, the cores also may not go into their deepest sleep. Between events the
service sleeps. Hidden applications keep running, so messages arrive. All values can be changed in `/etc/foreground.conf`.

## What it gains

Five runs each, in turn, on 23 December 2026. Brave with an empty profile scrolls a long page by touch while two hidden Brave
windows are busy (80 % and 40 % of a core, plus an animation). Medians, with the lowest and highest run.

| | Off | On |
|---|---|---|
| Frames per second while scrolling | 62.5 (60.1 to 63.3) | 77.6 (70.8 to 78.8) |
| Frames later than 25 ms, % | 6.8 (5.7 to 7.6) | 3.7 (3.5 to 6) |
| Touch to page, 95th percentile, ms | 18.4 (17.5 to 23.5) | 12.6 (12.3 to 16.9) |
| Estimated CPU power, mW | 1840 (1671 to 1880) | 1060 (929 to 1228) |
| Files, start to window, ms | 570 (552 to 686) | 475 (462 to 505) |
| Terminal, start to window, ms | 588 (528 to 633) | 428 (404 to 440) |

Not measured yet: sound under load with a real call, a restart of the desktop while it runs, and long use.
`reclaim_after` is off because it showed no clear gain. `boost_gpu_mhz` helps once the boost lasts as long as a flick, see PERFORMANCE.md.

## Install

    ./build.sh                  # on the PC, needs the Docker image cosmic-tab-cross
    ./install.sh                # copies it to the tablet and starts it; safe to run again
    ./install.sh --uninstall

`systemctl stop foregroundd` turns it off until the next start. `journalctl -u foregroundd` shows problems.

## Parts

- `src/`: the service. `src/bin/fgbench.rs`: a test window that measures frame times, and helpers for the tests.
- `system/`: files that `install.sh` copies to the tablet.
- `test/`: the measurements. They need the screen lock `/run/screen.lock` and stop when a finger touches the screen.
- `kernel/`: a kernel configuration for the PC to build, with BORE and sched_ext. It has never run on the tablet.
