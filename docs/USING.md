# Using eyahOS

## Gestures

| Do this | It does |
|---|---|
| Swipe up from the bottom edge | Home screen |
| Swipe up from the bottom edge and hold | Open apps, side by side. Swipe one up to close it |
| Swipe in from the left or right edge | Back |
| Swipe down from the top edge | Panel with quick settings, notifications and music |
| Hold an app on the home screen | Card: volume, notifications, rename, reorder, hide, remove, quit |
| Slide along the letters on the right | Jump to an app |
| *Split screen* below the open apps | Two apps side by side. Tap the bar between them twice to change places |
| Slide over the letters of the keyboard | Types the word. The row above the keys has other choices |

**Desktop mode**, a tile in the panel, gives you a dock and movable windows, for use with a keyboard and mouse.

## Programs

- *Store* installs programs from Flathub. In *Terminal*, `sudo apt install name` installs them from Debian.
- Other apps with changes for this tablet, such as YouTFast, ZapFast and Spotifast, are in [COMPONENTS.md](COMPONENTS.md). Build one with `scripts/build-rust.sh youtfast`.
- Security updates of Debian install by themselves. The kernel and the desktop come from this repository and do not.

## Voice typing

The program is there, the recognizer and the speech model are not. Put these into `/opt/parakeet`, owned by root:

| | |
|---|---|
| `lib/libonnxruntime.so`, `lib/libsherpa-onnx-c-api.so` | From the shared arm64 build of [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx/releases) **2.0.4**. Other versions are refused |
| `silero_vad.onnx` | From the [same project](https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/silero_vad.onnx) |
| `small/encoder.int8.onnx`, `decoder.int8.onnx`, `joiner.int8.onnx`, `tokens.txt` | A Parakeet model of your choice in the format of sherpa-onnx. Check its licence |

Tap the microphone key, speak, tap *Done*. Or hold the key while you speak. Each finished sentence is typed at once. It works without the internet, and the service has no access to the network.

## From the PC

With an SSH key in `eyahos.conf`: `ssh tablet@172.16.42.1` over the USB cable. A firewall blocks connections from Wi-Fi networks. With Tailscale on both devices, SSH also works through that.

## Settings worth knowing

| | |
|---|---|
| Deep sleep off | `sudo touch /var/lib/tab-deepsleep/off` |
| Hardware video in Brave off | `sudo touch /etc/brave-video.off` |
| Fast charging at 9 V | `tab-fastcharge on`, `off` or `status`. Off at first. Read [what was tested](STATUS.md#new-in-031-fast-charging-off-until-you-switch-it-on) before |
| Power and speed | `foregroundctl mode automatic`, `saver` or `performance` |
| The lock screen's passcode | `passwd`, digits only |
| Restart the desktop | `sudo systemctl restart cosmic-tablet` (closes all apps) |
