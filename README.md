# eyahOS

Linux for the **Samsung Galaxy Tab A9+ Wi-Fi (SM-X210)**, made to be used with fingers.

It is Debian 13 with a current mainline kernel and the [COSMIC](https://github.com/pop-os/cosmic-epoch) desktop, changed for a tablet: a home screen, gestures, a pull-down panel, an on-screen keyboard, a lock screen with a number pad, and a set of small services that make the hardware behave.

![Home screen with a large clock, a list of apps and a music player](docs/images/home.png)

| | |
|---|---|
| ![Pull-down panel with quick settings and notifications](docs/images/panel.png) | ![On-screen keyboard](docs/images/keyboard.png) |
| ![Audiobook player](docs/images/audiobooks.png) | ![YouTFast, a YouTube app](docs/images/youtfast.png) |

![The boot animation: an egg that hatches](docs/images/boot.png)

The pictures come from the test setup on a PC and show made-up data.

## Read this first

- **Only for the SM-X210.** Not for the 5G models SM-X216 and SM-X218. The SM-X210R has another screen in some units and is untested.
- **Unlocking the bootloader erases the tablet and trips Samsung Knox for good.** Samsung Pay, Secure Folder and the warranty may be gone forever, also after going back to Android.
- **Never install One UI 8 or later before or after this.** It removes the possibility to unlock.
- **This is young.** It runs on one tablet, since 22 December 2026. That installation, done by hand, worked. The installer in this repository was tested against a simulated tablet, **not yet on a real one**. See [what is tested](docs/STATUS.md).
- You can lose your data or, at worst, the tablet. There is no warranty.

## Install

You need a PC with 64-bit Linux, Docker, a USB cable that carries data, and Samsung's stock firmware for your tablet.

```sh
git clone https://github.com/benterova/eyahos && cd eyahos
./eyahos doctor              # is this PC ready?
./eyahos setup               # name, passcode, SSH key
./eyahos firmware stock.zip  # take the device firmware out of Samsung's files
./eyahos download            # finished packages from GitHub; or ./eyahos build, which takes hours
./eyahos image

./eyahos flash               # tablet in Download mode
./eyahos backup              # the parts that exist only on your tablet
./eyahos install             # erases the user data and writes eyahOS
```

**Do not start with these lines alone.** The [installation guide](docs/INSTALL.md) explains each step, how to unlock, and what to do when something looks different.

**With an agent:** open this folder in Claude Code or a similar tool and say *"Install eyahOS on my tablet. Follow AGENTS.md."* The agent does the work on the PC, tells you which buttons to hold, and asks you before anything is erased.

## What works

| | |
|---|---|
| Works | Screen, touch, graphics, Wi-Fi, Bluetooth sound, the four speakers, microphones, auto-rotate, light sensor, magnetic cover, battery and charging, deep sleep, video decoding in hardware (H.264, VP9, 8-bit HEVC) |
| Not confirmed | Bluetooth microphones, video calls, headphone jack |
| Not included | Cameras. The drivers contain tables taken from Samsung's files, so they are not published here |
| Does not work | Hardware decoding of AV1 and 10-bit HEVC, hardware video encoding, fingerprint and phone functions (the tablet has none) |

Details: [docs/STATUS.md](docs/STATUS.md).

## The parts

| Folder | What it is |
|---|---|
| `apps/` | Home screen, pull-down panel, call button, Tailscale switch, audiobook player |
| `services/` | `foregroundd` gives the app in front priority; `warmstart` loads apps ahead of time; `tablet-dictate` is voice typing |
| `system/` | Settings and small scripts for this tablet: sleep, sound, sensors, cover, memory, firewall |
| `drivers/vaapi/` | Hardware video for Brave |
| `branding/` | Boot animation, logo, wallpaper |
| `scripts/`, `image/`, `container/` | Building and installing |
| `components.tsv` | The 32 other repositories that belong to it, each at a fixed commit |

The changed COSMIC programs, libraries, the kernel and the apps live in forks of their own. [docs/COMPONENTS.md](docs/COMPONENTS.md) lists them all and says what was changed. Many of them are useful on other COSMIC tablets too.

## More

[Installing](docs/INSTALL.md) · [Using it](docs/USING.md) · [When something goes wrong](docs/RECOVERY.md) · [Building and changing it](docs/BUILDING.md) · [Status](docs/STATUS.md) · [Credits](CREDITS.md)

## Licence

GPL-3.0-only, except where a folder has its own `LICENSE`: see [CREDITS.md](CREDITS.md). Firmware of Samsung, Qualcomm and others is not in this repository, and must not be added to it.

eyahOS is a private project. It is not made or supported by Samsung, System76, Debian or anybody else named here. Their names and marks belong to them.
