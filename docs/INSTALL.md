# Installing eyahOS

Take an evening. Read the whole page once before you begin. If something looks different from what is written here, stop and look at [RECOVERY.md](RECOVERY.md); nothing here is urgent.

## 1. Is it the right tablet?

On the tablet, open **Settings > About tablet**.

- **Model number** must be exactly **SM-X210**.
- **Software information > One UI version** must be 7 or older. With One UI 8 or later the bootloader cannot be unlocked, and eyahOS cannot be installed. Do not accept updates any more.
- Write down the **build number**, for example `X210XXU2CXE6`. The digit after the `U` (here 2) is the bootloader revision. eyahOS was tested on revision 2 only.

Copy everything you want to keep from the tablet to another place. **Unlocking and installing both erase it.**

## 2. Prepare the PC

You need 64-bit Linux with kernel 6.7 or newer, 40 GB of free space (120 GB if you build everything), and:

| | Debian, Ubuntu | Arch |
|---|---|---|
| Tools | `sudo apt install git curl python3 uidmap docker.io heimdall-flash` | `sudo pacman -S git curl python docker heimdall` |
| Docker without root | `sudo usermod -aG docker $USER`, then log out and in | the same, and `sudo systemctl enable --now docker` |

Membership in the `docker` group gives a user root rights on the PC. Use an account you trust with that.

Heimdall must be version 2. If your system has version 1.4, build it from <https://git.sr.ht/~grimler/Heimdall>.

```sh
git clone https://github.com/benterova/eyahos
cd eyahos
./eyahos doctor
```

Every line must say `ok`. A `note` is only advice.

## 3. Your settings

```sh
./eyahos setup
```

It asks for the name of the account, a passcode, the name in the network, a public SSH key, time zone and language, and writes `eyahos.conf`. The passcode must consist of digits, because the lock screen shows a number pad. It is also the password for root rights, so take six digits or more.

## 4. Firmware

The Wi-Fi, sound, graphics and sensor chips need files that belong to Samsung and Qualcomm. They cannot be part of this repository. You take them from the stock firmware for your own tablet.

Get the full firmware for the **SM-X210**, with **the same bootloader revision** as your tablet, as a zip file with parts called `AP_`, `BL_` and so on. Tools such as [samloader](https://github.com/samloader/samloader) load it from Samsung's own server. **Do not write this firmware to the tablet.** Keep it: it is also your way back to Android.

```sh
./eyahos firmware ~/Downloads/your-firmware.zip
```

At the end it must say that the firmware is in the folder `firmware`, and count about 140 files.

## 5. The software

If the [release page](https://github.com/benterova/eyahos/releases) has files for this version:

```sh
./eyahos download
```

This gets about 400 MB that GitHub built from the public source, and checks it. If there are no files for your version, build it yourself. That takes several hours, and can be interrupted and started again:

```sh
./eyahos build
```

Then make the system for your tablet. The first time takes about 20 minutes, later about 5:

```sh
./eyahos image
```

Nothing has touched the tablet so far.

## 6. Unlock the bootloader

**This erases the tablet and trips Knox permanently.** It cannot be undone, not even by locking it again.

1. In Settings > About tablet > Software information, tap **Build number** seven times.
2. In Settings > Developer options, switch on **OEM unlocking**. If the entry is missing, connect to Wi-Fi, wait a while and look again.
3. Switch the tablet off. Hold **both volume buttons** and plug in the cable to the PC. A blue-green warning appears.
4. Hold **Volume Up** until the screen asks about unlocking, and confirm with **Volume Up**.
5. The tablet erases itself and starts Android. Go through the setup quickly, connect it to Wi-Fi once, and check that **OEM unlocking** is still on and greyed out.

**From now on, never lock the bootloader again while eyahOS is installed.** The tablet would refuse to start.

## 7. Write the boot files

Charge the tablet to at least 50 %. Switch it off, hold both volume buttons, plug in the cable, and press **Volume Up** once at the warning. The screen now says *Downloading*.

```sh
./eyahos flash
```

It checks the files, looks for the tablet and asks you to type `FLASH`. From then on Android does not start any more. If Heimdall cannot reach the tablet, use another cable or a USB 2 port, enter Download mode again and repeat. If it reports a missing permission, install its udev rules or see [RECOVERY.md](RECOVERY.md).

The tablet restarts. After some seconds you see text with a list of partitions and the words *No Debian rootfs found*. That is right: this is the **rescue shell**. It has no password. Use a PC that you trust, and unplug other people's cables.

## 8. Back up what is unique

```sh
./eyahos check
./eyahos backup
```

`check` shows the model and the target. `backup` copies small partitions with the calibration and serial numbers of your tablet (`efs`, `persist` and others) to `backup/`. If they are ever lost, nobody can replace them. **Put a second copy in another place, and show it to nobody.**

## 9. Install

```sh
./eyahos install
```

It checks the image and your backup, shows the target, and asks you to type `ERASE`. It writes about 5 GB, reads it all back and compares. The last line must be *the tablet holds exactly the image*.

Then hold **Power and Volume Down** for about 10 seconds. The boot animation appears, then the lock screen. The first start takes longer than later ones.

## 10. First steps

1. Swipe up and enter your passcode.
2. Pull down from the top edge and connect to Wi-Fi.
3. Turn the tablet around: the picture must follow. Touch, sound and brightness must work.
4. Read [USING.md](USING.md) for the gestures.

**Touch does not work?** The tablet probably has a screen of another maker than the one that was tested. See [RECOVERY.md](RECOVERY.md#touch-does-not-work).
