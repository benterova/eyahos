# Hardware video decoding for Brave

Brave can only use a hardware decoder through VA-API. The tablet's Venus decoder speaks V4L2. `venus_drv_video.so` is a
small VA-API driver between the two. It handles H.264, VP9 and HEVC, 8 bit, from 128x128 to 1920x1200.

## Install, switch off, remove (as root on the tablet, from this folder)

    bash install.sh
    touch /etc/brave-video.off     # back to software decoding; delete the file to switch on again
    bash uninstall.sh

Each change counts from the next full start of Brave: close all its windows, web apps too.

## Parts

- `src/`: the driver. `scripts/build-native.sh` builds it on the PC; the result, `venus_drv_video.so`, belongs next to `install.sh`.
- `brave-browser`: takes the place of Brave's start script (`dpkg-divert`, so Brave updates keep it). It adds
  `--render-node-override`, without which Brave ignores a GPU that is not on PCI, and loads the extension below. Web
  apps start through the same script. The driver is in its own folder, so other programs do not see it.
- `no-av1/`: an extension of a few lines for YouTube pages. YouTube prefers AV1, which the tablet cannot decode in
  hardware. The extension makes the page ask for VP9 or H.264.

## How the driver works

Venus on this chip keeps its reference pictures in memory of its own and writes finished pictures to separate linear
NV12 buffers. The driver gives it Brave's own surfaces as those buffers, so no picture is copied. The hardware is set to
return pictures in decode order. For an invisible VP9 picture the driver appends an order to show it. The firmware then
returns one buffer unused, and the driver queues it again.

At most three videos use the hardware at the same time; further ones get "busy" and Brave decodes them in software.
`VENUS_VAAPI_DEBUG=1` prints every picture.

## Known limits

- Brave shows BT.709 video as BT.601 when it comes from a hardware decoder. This is a decision in Chromium
  (`native_pixmap_egl_binding.cc`), not in the driver. Greys are right; strong greens are brighter.
- Brave has no software decoder for HEVC, so a fourth HEVC video does not play.
- Protected video (Netflix and others) is still decoded in software.
- The driver runs in Brave's GPU process. On this tablet that process has no seccomp sandbox, with or without the
  driver. If a later Brave version closes it, the decoder cannot be opened and video falls back to software.
