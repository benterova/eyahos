# Credits and licences

eyahOS stands on the work of many others.

- **[AIharthi](https://github.com/AIharthi/gta9pwifi-linux)** brought the mainline kernel to this tablet: device tree, display, speakers, touch, Wi-Fi. GPL-2.0.
- **[System76](https://github.com/pop-os)** and the contributors of COSMIC: the desktop. Mostly GPL-3.0, libraries MPL-2.0. COSMIC is a trademark of System76. This is not an official COSMIC release.
- **[krakotay](https://github.com/krakotay)**: the versions of the compositor, greeter and image viewer that ours start from.
- **[Smithay](https://github.com/Smithay)**, **[iced](https://github.com/iced-rs/iced)**, **[egui](https://github.com/emilk/egui)**, **[winit](https://github.com/rust-windowing/winit)**: the libraries underneath.
- **[crmne](https://github.com/crmne)** (Spotifast, ZapFast), **[bcosta19](https://github.com/bcosta19)** (YouTFast), **[gutopardini](https://github.com/gutopardini)** (Teams), **[VRonGitHub](https://github.com/VRonGitHub)** (RustCord), **[cosmic-utils](https://github.com/cosmic-utils)** (Camera): the apps.
- **[scx110a/qcom-va-driver-venus](https://github.com/scx110a/qcom-va-driver-venus)**: `drivers/vaapi/` is derived from it. MIT.
- **[libssc](https://codeberg.org/DylanVanAssche/libssc)**, **[hexagonrpc](https://github.com/linux-msm/hexagonrpc)** and **[iio-sensor-proxy](https://gitlab.freedesktop.org/hadess/iio-sensor-proxy)**: the sensors. GPL-3.0.
- **[Debian](https://www.debian.org)**: the system.
- **[Heimdall](https://git.sr.ht/~grimler/Heimdall)**: writes the boot files.

## Licences in this repository

| Part | Licence |
|---|---|
| Everything without a licence of its own | GPL-3.0-only, `LICENSE` |
| `branding/boot/splash/panic`, `branding/boot/patches` | GPL-2.0-only, like the kernel and the port that they belong to |
| `drivers/vaapi` | MIT, its own `LICENSE` |
| `system/sensors/*.patch` | The licence of the program that each one changes, GPL-3.0-or-later |

The Debian packages contain the licences of their parts in `/usr/share/doc/eyahos-desktop/`, and `SOURCES.tsv` there names the source and commit of every program.

Large parts of the changes were written with the help of AI agents and tested by a person on the tablet.
