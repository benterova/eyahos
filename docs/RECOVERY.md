# When something goes wrong

Start at the top. Each step loses more than the one before.

## The screen is frozen, black, or does not wake up

Hold **Power and Volume Down** for about 10 seconds and let go when the tablet restarts. Unsaved work is lost.

If it happens after sleeping, switch deep sleep off: `sudo touch /var/lib/tab-deepsleep/off`. After two failed deep sleeps in a row the tablet does that by itself.

## Touch does not work

Samsung built this model with screens of several makers, and each needs its own touch firmware. The tablet picks it from what the bootloader reports. Only the maker *xinxian* was tested.

Connect the cable, sign in with `ssh tablet@172.16.42.1`, and look:

```sh
journalctl -b -u tab-panel
grep -o 'dsi_display[^ ]*' /proc/cmdline
```

Try another one with `echo boe | sudo tee /etc/eyahos-panel` (or `dijin`, `hjr`, `txd`, `xinxian`) and restart. A wrong choice only means that touch does not work. Please open an issue with both lines above, so that the next person has it easier. If the command line names `ft8203`, the screen is another type that eyahOS does not support yet.

## The PC does not see the rescue shell

`ip address` on the PC must show a new network with an address in `172.16.42.x`. If the network is there without an address, add one: `sudo ip address add 172.16.42.2/24 dev NAME`. Some network managers need a moment, or the setting *Automatic (DHCP)*.

## Heimdall says that it has no permission

Do not run all of eyahOS as root. Allow your user to use the tablet instead:

```sh
echo 'SUBSYSTEM=="usb", ATTR{idVendor}=="04e8", ATTR{idProduct}=="685d", TAG+="uaccess"' | sudo tee /etc/udev/rules.d/60-heimdall.rules
sudo udevadm control --reload
```

Unplug the tablet and enter Download mode again.

## eyahOS does not start

After three failed starts the tablet stops and opens the rescue shell instead of trying again. The system is then mounted on `/newroot`. To save files or read the log:

```sh
./eyahos shell "ls /newroot/home"
./eyahos shell "tail -50 /newroot/var/log/dpkg.log"
```

## Write the boot files again

Enter Download mode and run `./eyahos flash`. This keeps your data.

## Install again from the beginning

To reach the rescue shell on purpose, run this on the tablet and restart it:

```sh
echo 3 | sudo tee /var/lib/tab-boot-tries
```

Then follow [INSTALL.md](INSTALL.md) from step 9. Everything on the tablet is lost.

## Back to Android

**Nobody has tried this with eyahOS yet.** The way is the usual one for Samsung tablets: write the complete stock firmware for the SM-X210, with the same bootloader revision, in Download mode, and choose a factory reset in the recovery menu. Everything on the tablet is lost. Knox stays tripped.

## Rules that protect the tablet

- Never write One UI 8 or later, not even a part of it.
- Never write firmware with a lower bootloader revision than the tablet has. A higher one cannot be taken back.
- Never lock the bootloader while eyahOS is installed.
- Use files for the SM-X210 only.
- Never erase or write `efs`, `sec_efs`, `persist`, `modemst1`, `modemst2` or `fsg`, except to restore your own backup.
- Never read `/sys/kernel/debug/regmap/5990000.clock-controller/registers`. It stops the tablet at once.
- One kernel driver controls the charging of a lithium battery. It can only stop charging, never raise a limit. Leave it like that.
- With no picture, no charging symbol and no Download mode, Heimdall cannot help any more.
