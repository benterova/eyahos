# Building and changing eyahOS

Everything is built in a container, as your own user, without root rights. The results are in `out/`, everything in between is in `work/`; both can be deleted at any time.

| Script | Makes | Result |
|---|---|---|
| `scripts/container.sh` | the build container | Docker image `eyahos-build` |
| `scripts/build-kernel.sh` | kernel, modules, boot animation, boot images | `out/kernel`, `out/boot` |
| `scripts/build-rust.sh desktop own` | COSMIC programs, home screen, services | `work/target` |
| `scripts/build-native.sh` | sensor packages, cover watcher, video driver | `out/debs`, `out/native` |
| `scripts/package-desktop.sh` | the desktop as Debian packages | `out/debs` |
| `scripts/build-image.sh` | the complete system from `eyahos.conf` | `out/eyahos-rootfs.ext4` |

`./eyahos build` runs all of them but the last; `./eyahos image` runs the last.

## Settings for a build

| Variable | Meaning |
|---|---|
| `JOBS` | Processor cores to use. The default leaves about 2.5 GB of memory for each |
| `EYAHOS_WORK`, `EYAHOS_OUT` | Other places for `work/` and `out/` |
| `EYAHOS_CONF`, `EYAHOS_FIRMWARE` | Other places for the settings and the firmware |

## How the image is made

`build-image.sh` unpacks Debian 13 for arm64 and installs the packages of `image/packages.txt`. It runs the ARM programs with QEMU inside a private user namespace (`image/ns.sh`), so nothing is registered on the PC. Then `image/configure.sh` runs inside that tree. It is the best place to read what eyahOS changes in Debian.

## Change one program

1. Clone its fork, branch `eyahos`, and make the change.
2. Push it, and put the new commit into `components.tsv`.
3. `scripts/build-rust.sh cosmic-osk && scripts/package-desktop.sh`
4. Raise `VERSION`, copy `out/debs/eyahos-desktop_*.deb` to the tablet and run `sudo apt install ./eyahos-desktop_*.deb` there.

Always go through the package. Files copied by hand are gone after the next update.

## A new kernel on a running tablet

The modules belong to one exact kernel. Copy `out/kernel/modules/lib/modules/*` to `/usr/lib/modules/` on the tablet first and run `sudo depmod -a` for the new version, then run `./eyahos flash`. Keep the old boot images: with them you can go back.

## From 0.3.0 to 0.3.1

Only the charger driver and its switch are new, so three files are enough. On the PC, after `./eyahos download`:

```sh
tar cz -C out/kernel/modules/lib/modules/7.3.11-gta9pwifi-tab3/updates cx25890h_charger.ko -C ../../../../../../../system/charge-guard tab-charge-guard.service tab-fastcharge \
  | ssh tablet@172.16.42.1 'mkdir -p up && tar xz -C up'
```

Then on the tablet:

```sh
cd ~/up
sudo install -m644 cx25890h_charger.ko /lib/modules/7.3.11-gta9pwifi-tab3/updates/
sudo install -m644 tab-charge-guard.service /etc/systemd/system/
sudo install -m755 tab-fastcharge /usr/local/bin/
sudo depmod 7.3.11-gta9pwifi-tab3
sudo reboot
```

## From 0.2.0 to 0.3.0

This installs the packages of 0.3.1, which are the same but for the number. Afterwards also do the steps for 0.3.1 above.

The packages hold the desktop. The voice typing service and `foregroundd` are part of the image only, so on a tablet that is already installed they need a copy of their own. The microphone key of the new keyboard does not work without the first one. On the PC, after `./eyahos download`:

```sh
tar cz -C out/debs eyahos-desktop_0.3.1_arm64.deb eyahos-audiobooks_0.3.1_arm64.deb -C ../native tablet-dictate foregroundd -C ../../services/tablet-dictate/system . \
  | ssh tablet@172.16.42.1 'mkdir -p up && tar xz -C up'
```

Then on the tablet:

```sh
cd ~/up
sudo apt install ./eyahos-desktop_0.3.1_arm64.deb ./eyahos-audiobooks_0.3.1_arm64.deb
sudo install -m755 tablet-dictate /usr/local/bin/
sudo install -Dm644 -t /etc/systemd/user tablet-dictate.socket tablet-dictate.service
sudo install -m644 -t /usr/share/applications tablet-dictate*.desktop
sudo systemctl --global enable tablet-dictate.socket
sudo install -m755 foregroundd "$(systemctl show -P ExecStart foregroundd | sed 's/.*path=\([^ ;]*\).*/\1/')"
sudo reboot
```

## Tests

```sh
tests/rescue.sh /path/to/static/busybox      # backup and install, against a simulated tablet
(cd services/foregroundd && cargo test)      # the same in every folder of apps/ and services/
```

## Other tablets

The desktop part is not tied to this tablet: the packages should run on any arm64 device with Debian 13 and a working graphics driver. `system/` and the kernel are for the SM-X210. Look at each folder before you use it elsewhere, above all at `charge-guard`, `gpuclk` and `deepsleep`.

## GitHub builds it too

`.github/workflows/build.yml` builds the kernel, the desktop and the packages after every push to `main` that changes more than documentation. Parts that did not change are reused. A changed program takes minutes, a new kernel one to two hours, and none of it runs on your PC.

To update a tablet this way:

1. Put the new commit into `components.tsv`, raise `VERSION`, commit and push `main`.
2. Wait until that build is green (`gh run watch`). A tag pushed at the same moment builds everything new a second time.
3. Push a tag with the same number as `VERSION`. GitHub then makes the release:

   ```sh
   git tag v0.1.1 && git push origin v0.1.1
   ```

4. `./eyahos download` puts the finished files into `out/`. Copy `out/debs/eyahos-desktop_*.deb` to the tablet and install it there with `sudo apt install ./eyahos-desktop_*.deb`. For a new kernel, follow the section above.

The image for a new installation is always made on your own PC, because it contains Samsung's firmware and your passcode.
