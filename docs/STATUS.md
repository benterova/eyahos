# What is tested, and what is not

As of 25 December 2026, version 0.2.0. "The first tablet" is one SM-X210 with bootloader revision 2, One UI firmware `X210XXU2CXE6` and a Chipone ICNL9951R screen made by Xinxian.

## The way it gets onto a tablet

| | |
|---|---|
| Writing the boot files, the rescue shell, writing the system | Done once on the first tablet, on 22 December 2026, with the scripts that came before these |
| `./eyahos backup` and `./eyahos install` | Tested against a simulated tablet (`tests/rescue.sh`), including the cases where they must refuse. **Not on a real tablet** |
| `./eyahos flash` | **Not run on a real tablet.** It runs the same Heimdall command that was used by hand |
| `./eyahos firmware` | Tested with `X210XXU2CXE6`. All files are identical to the ones that the first tablet uses |
| A system made by `./eyahos image` | Starts in an emulated ARM computer with the kernel and start-up files that GitHub built: login, SSH keys, firewall, growing to the full disk. The emulator has no tablet hardware, so the desktop, modem and battery parts could not run there. **Never started on a tablet** |
| Other bootloader revisions, other regions | Not tested |
| Going back to Android | Not tested |

If you are the first to try one of these, please open an issue and say how it went.

## New in 0.2.0, and how far it is tested

The 0.2.0 desktop has been installed on the first tablet since 25 December 2026, from a local build of the same sources, and it starts. **Most of the changes below have not been tried by hand.** No package that GitHub built has been installed on a tablet yet.

| | |
|---|---|
| Services, compositor, lock screen, panel, home, pull-down, notifications | Start without a crash. The lock screen draws and its keypad takes a digit |
| Packed relocations, one codegen unit, fat LTO for the compositor | Run. No gain in speed, memory or battery was measured |
| Package without the greeter daemon and five launcher plugins | Desktop and lock screen start without them. Launcher search not tried |
| Settings | Opens on Displays. The switches for tablet mode and rotation were not tried |
| Sleep | Two ordinary sleeps with wake worked, started by hand while charging. Automatic sleep that waits for the sound to end, sleeping again after an unwanted wake, and deep sleep with this desktop: not tested |
| Menus and file dialogs for fingers, both orientations | Tested in a simulated tablet on a PC only |
| Larger panel buttons, launcher and overview through D-Bus, Files built apart from its applet, System Monitor without the NVIDIA library | Installed, not checked |
| Warm start recording, smaller Noto set | Not installed on a tablet |
| Upgrade from 0.1.0 with the published packages and `apt install` | Works in the emulated ARM computer. Not tried on a tablet |

Known faults and surprises:

- The lock screen pauses every player that gives no album name. That includes YouTube with the screen off.
- YouTFast: tapping a search suggestion probably does nothing. A newer version that fixes it is not published yet.
- Back does not close the Color schemes panel in the terminal, and Escape does not close the replace question in the save dialog.

## Hardware

"Works" means that it worked on the first tablet with the same sources. That tablet was set up step by step, not from the image of this repository.

| Part | State |
|---|---|
| Screen, brightness, touch | Works. Screens of the makers BOE, Dijin, HJR and TXD: firmware is chosen automatically, not tested |
| FocalTech FT8203 screen (some SM-X210R) | Drivers exist in the kernel, the image does not set them up |
| Graphics (Adreno 619) | Works, at the real clock rate up to 840 MHz |
| Wi-Fi | Works |
| Bluetooth | Sound works. Microphones of headsets: not confirmed |
| Speakers, microphones | Work |
| Headphone jack | Not confirmed |
| Auto-rotate, light sensor, magnetic cover | Work, with the calibration from the tablet's own `persist` partition |
| Video decoding | H.264, VP9 and 8-bit HEVC up to 1920x1200. No AV1, no 10-bit HEVC |
| Video encoding | Blocked on purpose |
| Battery, charging | Work. A driver stops charging when the battery is too cold or too hot. It cannot raise a limit |
| Deep sleep | Works. Turns itself off after two failures in a row |
| Video calls | Not confirmed |
| Cameras | Not included, see [COMPONENTS.md](COMPONENTS.md#left-out-on-purpose) |
| Android apps | Not included |
