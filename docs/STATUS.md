# What is tested, and what is not

As of 24 December 2026, version 0.1.0. "The first tablet" is one SM-X210 with bootloader revision 2, One UI firmware `X210XXU2CXE6` and a Chipone ICNL9951R screen made by Xinxian.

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

## Changes not yet tried on a tablet

The larger panel buttons, the warm start recording, the smaller Noto set, opening the launcher and overview through D-Bus, stopping them when desktop mode ends, automatic sleep that waits for the sound to end and starts again when the tablet wakes by itself, Files built apart from its desktop applet, packed relocations, one codegen unit and fat LTO, System Monitor without the NVIDIA library, and the package without the greeter daemon and some launcher plugins. No package or image has been built with them.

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
