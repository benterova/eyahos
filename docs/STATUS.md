# What is tested, and what is not

As of 30 December 2026, version 0.3.1. "The first tablet" is one SM-X210 with bootloader revision 2, One UI firmware `X210XXU2CXE6` and a Chipone ICNL9951R screen made by Xinxian.

## The way it gets onto a tablet

| | |
|---|---|
| Writing the boot files, the rescue shell, writing the system | Done once on the first tablet, on 22 December 2026, with the scripts that came before these |
| `./eyahos backup` and `./eyahos install` | Tested against a simulated tablet (`tests/rescue.sh`), including the cases where they must refuse. **Not on a real tablet** |
| `./eyahos flash` | **Not run on a real tablet.** It runs the same Heimdall command that was used by hand |
| `./eyahos firmware` | Tested with `X210XXU2CXE6`. All files are identical to the ones that the first tablet uses |
| A system made by `./eyahos image` | 0.3.1 starts in an emulated ARM computer with the kernel and start-up files that GitHub built: login, SSH keys, firewall, growing to the full disk. The emulator has no tablet hardware, so the desktop, modem and battery parts could not run there. **Never started on a tablet** |
| Other bootloader revisions, other regions | Not tested |
| Going back to Android | Not tested |

If you are the first to try one of these, please open an issue and say how it went.

## New in 0.3.1: fast charging, off until you switch it on

With `tab-fastcharge on`, the tablet asks a USB-C charger for 9 V over USB Power Delivery and draws at most 1650 mA from it, about 15 W. The driver goes back to 5 V when the voltage, a temperature or the chip is not as expected, when the cable is pulled, and before sleep. The voltage limit of the battery stays the same, and there is no option to raise it.

| | |
|---|---|
| First tablet, one USB-C laptop charger, 30 December 2026 | Passed: 9 V after 11 seconds, pulling the cable at 9 V, plugging in again, pulling and plugging quickly, pulling with the screen off, unloading the driver at 9 V. That was a local build of the same charging code |
| The driver built by GitHub | Loads in the emulated ARM computer, and the switch works there. **It has not charged a tablet** |
| Simulated chips, chargers and battery | 106,290 checks passed. The simulation rests on our own assumptions about the chips |
| Pulling the cable while the tablet really sleeps | **Not tested** |
| Other chargers, other tablets, months of use | **Not tested** |
| The kernel hangs at 9 V | The charger then stays at 9 V until the cable is pulled. The chip lowers its currents by itself after 40 seconds. Not tested |

Stay near the tablet the first few times, and switch it off with `tab-fastcharge off` if anything looks wrong.

## New in 0.3.0, and how far it is tested

These changes run on the first tablet, installed there one by one from local builds between 25 and 30 December 2026. **The package of this release, put together and built by GitHub, has not run on a tablet.** "Tested on a PC" means unit tests and a simulated tablet.

| | |
|---|---|
| Keyboard: corrections, three suggestions, better swipe typing, English only | Tested on a PC with recorded swipes of many people. Installed and running, not judged by hand |
| Voice typing of any length, typed while you speak | The service was tested on the tablet with recorded speech. Not with a live voice or a headset. You have to add the model yourself, see [USING.md](USING.md#voice-typing) |
| Hold an app: a card with its volume, notifications and *Quit* | Tested on a PC. Installed, not tried by hand |
| Time left on battery, and until full while charging | Compared with six days of records from one tablet. Not checked against a full discharge |
| Lock screen: pauses films and browser videos, lets music and audiobooks go on | An earlier build was unlocked by hand. The one here passed a scripted test on the tablet, but the pausing was only tested on a PC |
| Split screen with the keyboard, changing places, smoother drawing | Tested on a PC. Installed, not tried by hand |
| No sleep in the gap between two songs, more priority for apps in a call | Installed. A real call was not tested |
| Heart for Spotify in the media controls | Tested on a PC with a stand-in. Needs Spotifast from its fork |
| Upgrade from 0.2.0 with `apt install` | Works in the emulated ARM computer. Not tried on a tablet. Two services are not in the packages, see [BUILDING.md](BUILDING.md#from-020-to-030) |

The apps YouTFast, Spotifast, ZapFast, Teams and RustCord have newer versions in their forks. They are not part of the image or the release.

From 0.2.0, with their state unchanged: sleep worked twice when started by hand, and deep sleep was not tested with the new desktop; launcher search and the switches for tablet mode and rotation were not tried.

Known faults and surprises:

- **Video decoding on the chip can fail until the next restart.** It happened repeatedly on the first tablet on 28 December 2026, in two cases after a sleep. The cause is not known. Videos then use the processor, which costs battery. Restart the tablet to clear it.
- A browser counts as one player: when the lock screen pauses a video there, sound in another tab may go on or stop with it.
- Back does not close the Color schemes panel in the terminal, and Escape does not close the replace question in the save dialog.

## Hardware

"Works" means that it worked on the first tablet with the same sources. That tablet was set up step by step, not from the image of this repository.

| Part | State |
|---|---|
| Screen, brightness, touch | Works. Screens of the makers BOE, Dijin, HJR and TXD: firmware is chosen automatically, not tested |
| FocalTech FT8203 screen (some SM-X210R) | Drivers exist in the kernel, the image does not set them up |
| Himax screen (other SM-X210R) | No driver, see [issue 1](https://github.com/benterova/eyahos/issues/1) |
| Graphics (Adreno 619) | Works, at the real clock rate up to 840 MHz |
| Wi-Fi | Works |
| Bluetooth | Sound works. Microphones of headsets: not confirmed |
| Speakers, microphones | Work |
| Headphone jack | Not confirmed |
| Auto-rotate, light sensor, magnetic cover | Work, with the calibration from the tablet's own `persist` partition |
| Video decoding | H.264, VP9 and 8-bit HEVC up to 1920x1200. No AV1, no 10-bit HEVC |
| Video encoding | Blocked on purpose |
| Battery, charging | Work. A driver stops charging when the battery is too cold or too hot. Fast charging at 9 V is off until you switch it on, see [above](#new-in-031-fast-charging-off-until-you-switch-it-on) |
| Deep sleep | Works. Turns itself off after two failures in a row |
| Video calls | Not confirmed |
| Cameras | Not included, see [COMPONENTS.md](COMPONENTS.md#left-out-on-purpose) |
| Android apps | Not included |
