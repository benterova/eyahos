# foreground: speed and priority for what is on the screen

`foregroundd` is a small service for this tablet. It does two things:

1. **Priority.** It follows the focus of the COSMIC desktop and gives each application the share of the processor it needs at that
   moment, like Android's top-app, foreground and background groups. It uses the control groups that systemd already makes.
2. **Speed (new in 0.2).** While something moves on the screen, it counts the pictures that really arrive and gives just enough
   help for them, one step at a time. It remembers for each application what was needed.

It never touches voltages, charging or the kernel's thermal limits, and it puts every value back when it stops.

**State: version 0.4.2 runs on one tablet since 26 December 2026.** The measurements below were made with earlier versions on kernel 7.3.8 and were not repeated since. See "Not verified".

| Who | CPU share | Speed | Memory |
|---|---|---|---|
| Desktop (compositor, panel, keyboard, home screen) | 1000 | at least 30 % while the screen is touched | 200 MB kept out of the swap |
| Application in front, or one that is just starting | 800 | at least 60 % while the screen is touched | 800 MB kept out of the swap |
| In view, or playing or recording sound | 100 | normal | normal |
| Hidden and silent | 10 | at most 40 %, which means the slow cores | normal |

While the screen is touched, the cores also may not go into their deepest sleep. Hidden applications keep running, so messages
arrive. All values can be changed in `/etc/foreground.conf`.

## While a call lasts (new in 0.4)

An application in a call comes before all others, wherever its window is, also behind the lock screen. `src/call.rs`.

- **Who is in a call:** a program that opens `/run/foregroundd/control`, sends the line `call` and keeps the connection (ZapFast does), or one
  that records and plays at the same time (browsers, other messengers). Recording alone, such as a voice message, does not count.
- **What it gets:** a share of 3000, at least 30 % speed, 400 MB kept out of the swap. It is the last one to be ended when memory runs out,
  together with the sound server. It is never slowed down, compressed or frozen.
- **Around it:** the desktop and the user's programs come before system services such as an update (500 to 100), but the
  programs do not come nearer to the desktop, so touching stays as quick. The kernel thread that takes packets from the
  radio runs at -15, and the tablet does not go to sleep. The screen still goes off and locks as usual.
- **The end:** the kernel closes the connection when the program ends in any way, so a crash ends the call here too. Every value from before
  is noted in `/run/foregroundd/call` before it is changed and is put back, also by `foregroundd --reset` after a crash of this service.
- `foregroundctl status` shows `call:` with the application. `call = 0` in the settings turns it off.

## Why videos stuttered at 90 Hz

The processor was fast enough. It slept too deeply between two pictures. The kernel's default rule for idle cores (`menu`) often
chose a sleep state that takes about 2 ms to leave, on each hop from the display to the desktop to the browser and back. At 90 Hz there
are only 11 ms for all of that. That `performance` for the processor also helped earlier fits this, because the work itself then ends sooner; that part is a guess.

Measured on 23 December 2026, 13:32 to 13:35, kernel 7.3.8, on battery, Brave with an empty profile, 90 Hz, windows of 4 seconds in turn. The first window after the start of the browser is marked with *.

| | Kernel default `menu` | Other idle rule `teo` | At most 100 us to wake up |
|---|---|---|---|
| Animation at 90 Hz, late pictures of about 360 | 134*, 163 | 16, 28 | 32, 24 |
| H.264 video 60 fps, dropped of about 245 | 11, 26 | 13*, 0, 0 | 1, 1 |
| VP9 video 60 fps, decoded in software, dropped of about 245 | 12, 13 | 11*, 3 | 3, 1 |
| Battery power, H.264 video, mW | 829, 909 | 1101*, 850, 889 | 930, 893 |

Two or three windows for each cell, so take the direction, not the decimals. The battery reading varies by 50 to 100 mW by itself, so a cost
below that cannot be seen. With nothing going on and the screen on, `menu` read 760 and 788 mW, `teo` 725 and 715, the limit 788 and 788; other
programs were running, so this only says that `teo` is not clearly worse.

A higher floor for the graphics processor (490 MHz) also hid the problem for H.264. Higher floors for the processor alone did not.
YouTube, decoded in software, needs a little more on top: with `teo` and the limit it dropped 16, 10, 11 and 5 of 300, with 45 % for the application
and 30 % for the desktop 1 and 0 (of 300 and 327). By the energy model that costs about 300 mW of processor power; the battery showed a smaller, unclear difference.

## How it decides

| Situation | What is set |
|---|---|
| Always | Idle rule `teo` |
| Finger on the screen, and until the picture stands still (at most 3 s) | The boost from the settings. Before 0.2 it always lasted the full 3 s |
| An application starts | The same boost for 3 s |
| Something moves without a finger: video, animation, long glide | The control loop below |
| Nothing moves, or the screen is off | Nothing, and the service sleeps |

**The control loop** (`src/control.rs`) looks every 2 seconds at the number of pictures.

- It starts with the cheapest help, the short wake-up. A video with sound also starts with 45 % for the processor. A known application starts with what it needed last time.
- Fewer pictures than expected: it raises the processor or the graphics floor by one step, and keeps the step only if more pictures arrive. A graphics clock that is high by itself is not raised.
- A rate between the usual ones (24, 25, 30, 60, 90) is either late or irregular by nature. It tries help once. If that changes nothing, it accepts the rate and waits 30 s before the next try, then 60 s, up to 30 minutes.
- After 20 quiet seconds it tries one step less. If pictures go missing, it goes back and waits twice as long before trying again. These doubling waits are what prevents swinging.
- 30 pictures per second or fewer need no help at all, so the wake-up limit goes away too.

**Limits.** From 68 degrees (chip) or 41 (battery) it gives at most 45 % and 650 MHz, from 78 or 45 degrees nothing. The kernel does not slow anything down: our device tree has no cooling-maps, so its 90 degree trip points have no effect and only the 110 degree shutdown remains (found 2026-12-24). The processor also has its own limiter in hardware. Below 15 % charge it works like Saver.

**When something breaks.** A missing or senseless sensor changes nothing: then only the boosts work, as in 0.1. systemd runs `foregroundd --reset` after
every end, also a crash. What was learned is one short file, `/var/lib/foregroundd/learned`: at most 64 lines with the application's identifier, two step numbers, the rate and the day.
No titles or addresses. A web application's identifier contains its website, as its window does. Lines older than 30 days, broken lines, and everything from another kernel version are dropped.

**Cost of the service.** No timer runs at rest. The kernel wakes it after the compositor used 30 ms of processor time, and only two such events within 1.5 s start the counting. While something moves it wakes once a second,
for 3 s after a touch four times a second. The goal is below 0.3 % of one core; this has not been measured yet.

## Modes and state

    foregroundctl status
    foregroundctl mode automatic|saver|performance      # kept over a restart
    foregroundctl forget                                # start learning again

A tile can use the same socket, `/run/foregroundd/control`: one line in, text back. Only the user of the desktop and root may use it.

- **Automatic**: as above. **Saver**: at most one step of help, also under the finger. **Performance**: at least 45 % and 650 MHz whenever something moves, no tries with less. Heat limits all three.
- `video_refresh = 60` in the settings switches the screen to 60 Hz during a steady 60 or 30 fps video with sound. It is off, has never run, and may flicker.

## What the priorities gain (0.1)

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
`reclaim_after` is off because it showed no clear gain. `boost_gpu_mhz` helps once the boost lasts as long as a flick.

## Memory of background tabs and hidden applications

`src/memory.rs`. Tabs are on by default (`tabs_after = 60`), `reclaim_after` and `reclaim_graphics` are off.

- A browser lowers the priority of the page processes that nobody sees or hears, if it may raise it again. Those are compressed once after `tabs_after` seconds, and are the first to end when memory runs out.
- Left alone: the page in front, pages in view or heard (the browser keeps their priority), all pages while the browser records sound, pages with a call or sound of their own even if it is silent (seen in the names of their threads), and pages that use more than 3 % of a core.
- It looks at most every 20 seconds and only after a touch. One timer per tab runs while memory is short, none at rest.
- Hidden applications (`reclaim_after`, `src/hide.rs`): a visit to the overview, up to 20 s, does not restart the clock and does not compress anything again. An application that comes back to the front within 5 minutes after it was compressed waits twice as long the next time, up to 8 times, unless less than half of `reclaim_below` is available. What stays hidden is compressed again after 10 minutes at the earliest.
- `reclaim_graphics` asks the graphics driver, through its debugging file `shrink`, to give up the buffers that were not used for the longest time. The kernel does the same by itself when memory is short, but not for a single group.

## Install

The eyahOS image contains it. To install it by hand, build it with `scripts/build-rust.sh own`, put `foregroundd` next to `install.sh`, copy the folder to the tablet and run there as root:

    ./install.sh --here         # safe to run again; keeps /etc/foreground.conf
    ./uninstall.sh              # also forgets what was learned

`adapt = 0` and an empty `idle_governor =` in the settings give the behaviour of 0.1.
The program from before is kept. To go back, as root on the tablet:

    systemctl stop foregroundd; cp /usr/local/libexec/foregroundd.before /usr/local/libexec/foregroundd; systemctl start foregroundd

`systemctl stop foregroundd` turns everything off until the next start. `journalctl -u foregroundd` shows problems; `foregroundd -v` prints each decision.

## Not verified

- The measurements above are from 0.1 and 0.2. Later versions were not measured again in the same way.
- Never measured: the service's own load, its wake-ups with the screen off, and power over a long time.
- The number of pictures comes from a debugging file of the display driver (`/sys/kernel/debug/dri/*/crtc-*/status`). Reading it briefly takes the lock for changing the screen. No late pictures were seen from that, but it was not measured by itself. A counter in the compositor would be cleaner.
- Pictures that the application itself never draws can only be noticed as a rate below a usual one. A steady loss under about 1 % is not seen.
- Learning covers videos and animations. The boost under the finger is the same for every application.
- The battery reading is too coarse to choose steps by, so the order of the steps is fixed from cheap to expensive, and power is only shown, not used.
- Kernel 7.3.11 changes how the graphics clock follows the load. The findings above are for 7.3.8.

## What others do

What the sources say, and what was taken from it. No code was copied.

| Who | Documented | Used here |
|---|---|---|
| Android, Pixel | Applications report how long each frame took against a target. A controller with separate gains for "too slow" and "too fast" moves the lower clamp of those threads, within bounds, and drops it when the reports stop [1] | A closed loop on the lower clamp with bounds, faster up than down, and an end when nothing arrives. No application here reports frames, so the pictures are counted instead |
| Android, SurfaceFlinger | Layers vote for a refresh rate, or it is estimated from their buffers. A touch raises the rate for some time, an idle timer lowers it [2] | Usual rates as targets, the boost under the finger, and the 60 Hz switch (off) |
| Qualcomm | Kernel modules that raise the minimum clocks for a fixed time after a touch or on request of a service [3] | The fixed time is what this replaces: the boost ends when the picture stands still |
| MediaTek | FPSGO balances frame rate against power; its target rate can follow the temperature [4]. With Android's reports it works out the processor capacity for the target time [5] | Less help when it gets warm. How FPSGO decides inside was not found in documents |
| Samsung | GOS limits the processor and graphics of games against heat; since 2022 users can choose performance [6]. That is from press reports of Samsung's statements | Its opposite as a rule: `foregroundctl status` shows every limit |
| Apple | The published kernel names a performance controller (CLPC) that follows groups of threads [7]. How it decides is not published; patents describe a "control effort" for each group | Only the idea of one controller for all parts of an application, which control groups give |
| Linux | `schedutil` follows an average with a half-life of 32 ms [8]. The documentation of the clamps recommends exactly such a feedback loop [9]. `menu` and `teo` choose the sleep depth, within a limit that programs can set [10] | All of them |
| Linux tools | power-profiles-daemon offers profiles that somebody chooses [11]. auto-cpufreq follows load, temperature and charger [12]. scx_lavd replaces the scheduler and looks for threads that others wait for [13] | None of the first two looks at pictures. A scheduler like scx_lavd needs another kernel configuration |

"Better than Samsung" cannot be claimed: Samsung's software was not measured on this tablet and cannot run beside this one. What can be compared is late pictures and battery power for the same local video, on a second tablet with Samsung's Android.

1. https://android.googlesource.com/platform/hardware/google/pixel/+/4db6d26b/power-libperfmgr/aidl/PowerHintSession.cpp
2. https://source.android.com/docs/core/graphics/multiple-refresh-rate
3. https://android.googlesource.com/kernel/msm/+/android-8.1.0_r0.36/drivers/cpufreq/cpu-boost.c and https://gitlab.e.foundation/e/devices/android_kernel_xiaomi_nabu/-/commit/81db37daf7b7ff9be1ccd2199e1878974f0d358d (read as search extracts only)
4. https://nest-open-source.googlesource.com/manifest_repos/kernel_device_modules-5.15/+/2a7b7a943264c70fb22ff25a9eaa19c7af798a91/drivers/misc/mediatek/performance/Kconfig (search extract only)
5. https://developer.android.com/stories/games/mediatek-adpf
6. https://www.androidauthority.com/samsung-gos-faq-3130847/
7. https://git.saurik.com/apple/xnu.git/blob/HEAD:/osfmk/arm/machine_routines_common.c and https://patents.justia.com/inventor/john-g-dorsey (search extracts only)
8. https://docs.kernel.org/scheduler/schedutil.html
9. https://docs.kernel.org/scheduler/sched-util-clamp.html
10. https://docs.kernel.org/admin-guide/pm/cpuidle.html
11. https://upower.pages.freedesktop.org/power-profiles-daemon/
12. https://github.com/AdnanHodzic/auto-cpufreq
13. https://github.com/sched-ext/scx/tree/main/scheds/rust/scx_lavd

## Parts

- `src/`: the service. `control.rs` decides and has the simulated tests, `engine.rs` connects it to the system, `sense.rs` observes, `store.rs` remembers, `ctl.rs` is the socket, `screen.rs` the refresh rate. `src/bin/fgbench.rs`: a test window that measures frame times, and helpers for the tests.
- `system/`: files that `install.sh` copies to the tablet.
