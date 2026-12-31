# The other repositories

eyahOS is built from the repositories below. Every changed one has a branch called `eyahos` on top of the original history, so `git log` shows exactly what was done. `components.tsv` in this repository names the commit that is used.

## Desktop

From the [COSMIC desktop](https://github.com/pop-os/cosmic-epoch) by System76. Two of the forks start from [krakotay](https://github.com/krakotay)'s versions.

| Repository | Role |
|---|---|
| [cosmic-comp](https://github.com/benterova/cosmic-comp/tree/eyahos) | Compositor. Edge gestures, open apps, split screen, rotation, smoother frames |
| [cosmic-osk](https://github.com/benterova/cosmic-osk/tree/eyahos) | On-screen keyboard. Swipe typing, corrections, symbols, voice button |
| [cosmic-greeter](https://github.com/benterova/cosmic-greeter/tree/eyahos) | Lock screen with a number pad |
| [cosmic-panel](https://github.com/benterova/cosmic-panel/tree/eyahos), [cosmic-applets](https://github.com/benterova/cosmic-applets/tree/eyahos) | Status bar |
| [cosmic-applibrary](https://github.com/benterova/cosmic-applibrary/tree/eyahos), [cosmic-workspaces-epoch](https://github.com/benterova/cosmic-workspaces-epoch/tree/eyahos) | App list and overview |
| [cosmic-settings](https://github.com/benterova/cosmic-settings/tree/eyahos), [cosmic-settings-daemon](https://github.com/benterova/cosmic-settings-daemon/tree/eyahos) | Settings, with tablet pages; speakers that follow the rotation |
| [cosmic-session](https://github.com/benterova/cosmic-session/tree/eyahos), [cosmic-idle](https://github.com/benterova/cosmic-idle/tree/eyahos), [cosmic-osd](https://github.com/benterova/cosmic-osd/tree/eyahos) | Session, sleep, volume and power display |
| [xdg-desktop-portal-cosmic](https://github.com/benterova/xdg-desktop-portal-cosmic/tree/eyahos), [cosmic-screenshot](https://github.com/benterova/cosmic-screenshot/tree/eyahos) | File chooser, screenshots, screen sharing |
| [cosmic-files](https://github.com/benterova/cosmic-files/tree/eyahos), [-term](https://github.com/benterova/cosmic-term/tree/eyahos), [-edit](https://github.com/benterova/cosmic-edit/tree/eyahos), [-store](https://github.com/benterova/cosmic-store/tree/eyahos), [-player](https://github.com/benterova/cosmic-player/tree/eyahos), [-viewer](https://github.com/benterova/cosmic-viewer/tree/eyahos), [-monitor](https://github.com/benterova/cosmic-monitor/tree/eyahos) | The programs, for fingers |
| [cosmic-notifications](https://github.com/benterova/cosmic-notifications/tree/eyahos), [cosmic-bg](https://github.com/benterova/cosmic-bg/tree/eyahos) | Shorter notifications that do not hang, and quiet apps; wallpaper that needs less work when the screen turns |

The launcher, display settings (`cosmic-randr`), `pop-launcher` and the icons come from System76 without changes.

## Libraries

[libcosmic](https://github.com/benterova/libcosmic/tree/eyahos) and [iced](https://github.com/benterova/iced/tree/eyahos) (touch scrolling, menus, dragging with a finger), [smithay](https://github.com/benterova/smithay/tree/eyahos), [smithay-clipboard](https://github.com/benterova/smithay-clipboard/tree/eyahos), [egui](https://github.com/benterova/egui/tree/eyahos), [winit](https://github.com/benterova/winit/tree/eyahos), [cpal](https://github.com/benterova/cpal/tree/eyahos), [iced_video_player](https://github.com/benterova/iced_video_player/tree/eyahos), [blocking](https://github.com/benterova/blocking/tree/eyahos) (idle helper threads end again, a fix by [Nacl-HCl](https://github.com/Nacl-HCl)). For ZapFast and Spotifast also [whatsapp-rust](https://github.com/benterova/whatsapp-rust/tree/eyahos), [fastframe](https://github.com/benterova/fastframe/tree/eyahos) and [mpris-server](https://github.com/benterova/mpris-server/tree/eyahos).

## Kernel

[gta9pwifi-linux](https://github.com/benterova/gta9pwifi-linux/tree/eyahos), from [AIharthi/gta9pwifi-linux](https://github.com/AIharthi/gta9pwifi-linux). Without that work this project would not exist.

## Apps

Not part of the image. `scripts/fetch.sh NAME` and `scripts/build-rust.sh NAME` build the first four. They are unofficial and use services whose owners may not like that; an account can be limited. Read each README.

| Repository | What | Original |
|---|---|---|
| [youtfast](https://github.com/benterova/youtfast/tree/eyahos) | YouTube | [bcosta19](https://github.com/bcosta19/youtfast) |
| [spotifast](https://github.com/benterova/spotifast/tree/eyahos) | Spotify | [crmne](https://github.com/crmne/spotifast) |
| [zapfast](https://github.com/benterova/zapfast/tree/eyahos) | WhatsApp | [crmne](https://github.com/crmne/zapfast) |
| [teams](https://github.com/benterova/teams-linux-rs/tree/eyahos) | Microsoft Teams | [gutopardini](https://github.com/gutopardini/teams-linux-rs) |
| [RustCord](https://github.com/benterova/RustCord/tree/eyahos) | Discord. **Not open source**: PolyForm Noncommercial, no commercial use | [VRonGitHub](https://github.com/VRonGitHub/RustCord) |
| [camera](https://github.com/benterova/camera/tree/eyahos) | Camera app. Of no use on this tablet until there are camera drivers | [cosmic-utils](https://github.com/cosmic-utils/camera) |

## Left out on purpose

- **Camera drivers** and the picture tuning. Their tables were taken from Samsung's files, and it is not clear that they may be published.
- **Firmware** of Samsung, Qualcomm, Chipone and FourSemi. `./eyahos firmware` takes it from your own copy.
- **The speech model** for voice typing.
- **Brand icons.**
