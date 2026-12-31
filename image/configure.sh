#!/bin/bash
# Turns the plain Debian tree into eyahOS. Runs as root inside the tree, in the folder /root/stage made by scripts/build-image.sh.
set -euo pipefail
cd /root/stage; . ./settings; X=$PWD/system; P=$PWD/port; U=$TABLET_USER
apt="apt-get -y -qq -o Dpkg::Options::=--force-confold --no-install-recommends"
step() { echo "-- $*"; }
printf '#!/bin/sh\nexit 101\n' > /usr/sbin/policy-rc.d; chmod +x /usr/sbin/policy-rc.d   # nothing starts while packages are installed

step "names, language, time"
echo "$TABLET_NAME" > /etc/hostname
printf '127.0.0.1 localhost\n127.0.1.1 %s\n::1 localhost\n' "$TABLET_NAME" > /etc/hosts
sed -i "s/^# *\($LOCALE \)/\1/; s/^# *\(en_US.UTF-8 \)/\1/" /etc/locale.gen; locale-gen >/dev/null; echo "LANG=$LOCALE" > /etc/default/locale
ln -sfn "/usr/share/zoneinfo/$TIMEZONE" /etc/localtime; echo "$TIMEZONE" > /etc/timezone
bash "$X/name/name.sh"; bash "$X/name/logo.sh" "$PWD/logo"
# The file system grows to fill the partition at the first start.
echo "LABEL=DEBIAN_ROOT / ext4 defaults,noatime,x-systemd.growfs 0 1" > /etc/fstab

step "kernel modules and firmware"
mkdir -p /usr/lib/modules /usr/lib/firmware
cp -r modules/. /usr/lib/modules/; cp -r firmware/. /usr/lib/firmware/; chown -R 0:0 /usr/lib/modules /usr/lib/firmware
for k in /usr/lib/modules/*-gta9pwifi*; do K=$(basename "$k"); rm -f "$k/build" "$k/source"; depmod -a "$K"; done
printf 'dispcc-sm6375\npanel_icnl9951r\nmsm\nchipone_tddi\n' > /etc/modules-load.d/gta9p-display.conf
install -Dm755 "$X/panel/tab-panel" /usr/local/libexec/tab-panel; install -Dm644 "$X/panel/tab-panel.service" -t /etc/systemd/system; systemctl enable tab-panel.service
printf '# Adds the microphones to the device tree before the sound card starts.\nsoftdep snd_soc_sm8250 pre: gta9pwifi_mics\n' > /etc/modprobe.d/gta9pwifi-mics.conf
printf '# The video codec clock needs this first.\nsoftdep venus_core pre: sm6375_gpll11\n' > /etc/modprobe.d/sm6375-video.conf
install -m644 "$X"/no-hw-encoder/*.conf /etc/modprobe.d/

step "screen, sound, USB"
install -Dm755 "$P/desktop/bin/gta9p-brightness" -t /usr/local/bin; install -Dm755 "$P/scripts/gta9p-diag.sh" /usr/local/sbin/gta9p-diag
install -Dm644 -t /etc/udev/rules.d "$P"/desktop/udev/*.rules "$X"/udev/*.rules
install -Dm644 "$P/desktop/wireplumber/51-gta9pwifi-audio.conf" -t /etc/wireplumber/wireplumber.conf.d
install -Dm644 "$P/desktop/pipewire/51-gta9pwifi-upmix.conf" -t /etc/pipewire/pipewire-pulse.conf.d
install -Dm644 "$P/desktop/pipewire/51-gta9pwifi-upmix.conf" -t /etc/pipewire/client.conf.d
G=/usr/share/alsa/ucm2/Samsung/gta9pwifi; C="$P/desktop/ucm2/Samsung/gta9pwifi"
install -Dm644 "$C/HiFi.conf" "$C/Jack.conf" -t "$G"; install -Dm644 "$C/gta9pwifi-jack.conf" "$G/gta9pwifi.conf"
install -Dm644 "$C/gta9pwifi-jack.conf" "/usr/share/alsa/ucm2/conf.d/sm6375/Samsung Galaxy Tab A9+.conf"
install -Dm644 "$X/jack/52-tablet-headphones.conf" -t /etc/wireplumber/wireplumber.conf.d; install -Dm644 "$X/jack/tablet-headphones.lua" -t /usr/share/wireplumber/scripts
install -Dm644 -t /etc/pipewire/pipewire.conf.d "$X/easyeffects/51-tablet-speakers-tuned.conf" "$X"/mic-tuning/*.conf
sh "$X/bt-default/install.sh"
# The sound profile sets every switch itself. Saved mixer states can bring back wrong values and mute the microphones.
systemctl mask alsa-restore.service alsa-state.service; rm -f /var/lib/alsa/asound.state
mkdir -p /etc/systemd/system/user@.service.d
printf '[Service]\n# Lets PipeWire run its audio thread in real time.\nLimitRTPRIO=95\nLimitNICE=-19\n' > /etc/systemd/system/user@.service.d/50-audio-priority.conf
install -Dm755 "$P/boot/setup-usb-gadget.sh" -t /usr/local/sbin; install -Dm644 "$P/boot/usb-gadget.service" "$P/boot/tab-boot-ok.service" -t /etc/systemd/system
install -dm700 /etc/NetworkManager/system-connections
printf '[connection]\nid=usb0\ntype=ethernet\ninterface-name=usb0\nautoconnect=true\n\n[ipv4]\nmethod=shared\naddress1=172.16.42.1/24\n\n[ipv6]\nmethod=link-local\n' > /etc/NetworkManager/system-connections/usb0.nmconnection
chmod 600 /etc/NetworkManager/system-connections/usb0.nmconnection
echo 'ACTION=="add|change|move", SUBSYSTEM=="net", KERNEL=="usb0", ENV{NM_UNMANAGED}="0"' > /etc/udev/rules.d/99-usb0-managed.rules

step "memory and sleep"
printf '[zram0]\nzram-size = min(ram, 4096)\ncompression-algorithm = zstd\n' > /etc/systemd/zram-generator.conf
printf 'vm.swappiness = 150\nvm.page-cluster = 0\n' > /etc/sysctl.d/90-zram.conf
mkdir -p /etc/systemd/journald.conf.d /etc/systemd/oomd.conf.d /etc/systemd/sleep.conf.d /var/log/journal
printf '[Journal]\nStorage=persistent\nSystemMaxUse=200M\n' > /etc/systemd/journald.conf.d/size.conf
printf '[OOM]\nDefaultMemoryPressureDurationSec=20s\n' > /etc/systemd/oomd.conf.d/tablet.conf
printf '[Service]\nManagedOOMMemoryPressure=kill\nManagedOOMMemoryPressureLimit=60%%\n' > /etc/systemd/system/user@.service.d/oomd.conf
systemctl mask hibernate.target hybrid-sleep.target
# The firmware refuses the usual deep sleep, so use s2idle. tab-deepsleep reaches the deep state from there.
printf '[Sleep]\nAllowHibernation=no\nAllowSuspendThenHibernate=no\nAllowHybridSleep=no\nMemorySleepMode=s2idle\n' > /etc/systemd/sleep.conf.d/tablet.conf
install -Dm755 "$X/deepsleep/tab-deepsleep" -t /usr/lib/systemd/system-sleep; mkdir -p /var/lib/tab-deepsleep
install -Dm755 "$X/sleep/tab-battery-log" -t /usr/lib/systemd/system-sleep; echo qcom_stats > /etc/modules-load.d/tab-qcom-stats.conf
cp -r --no-preserve=ownership "$X/speed/etc/." /etc/; install -Dm755 bin/warmstart -t /usr/local/libexec
cp -r --no-preserve=ownership "$X/gpuclk/etc/." /etc/; install -Dm755 "$X/gpuclk/usr/local/libexec/tab-gpuclk" -t /usr/local/libexec
install -Dm644 "$X/charge-guard/tab-charge-guard.service" -t /etc/systemd/system; install -Dm755 "$X/charge-guard/tab-fastcharge" -t /usr/local/bin

step "Bluetooth, Wi-Fi, cover, sensors"
install -Dm755 "$X/bluetooth/tab-bt-address" -t /usr/local/sbin; install -Dm644 "$X/bluetooth/tab-bt-address.service" -t /etc/systemd/system
install -Dm644 "$X/ssh/tab-ssh-keys.service" -t /etc/systemd/system; bash "$X/wifi-retry/install.sh"
install -m755 bin/tab-cover "$X/cover/tab-cover"; bash "$X/cover/install.sh"
bash "$X/sensors/install.sh" "$PWD/debs" "$PWD/sensors"
sh "$X/travel/install.sh"

step "desktop"
$apt install "$PWD"/debs/eyahos-desktop_*_arm64.deb "$PWD"/debs/eyahos-audiobooks_*_arm64.deb
systemctl enable cosmic-tablet.service; systemctl set-default graphical.target
install -m755 bin/foregroundd foreground/foregroundd; bash foreground/install.sh --here; bash "$X/memory/install.sh"
bash "$PWD/boot/install.sh"
printf 'hwdec=v4l2m2m-copy,auto-safe\nvo=gpu\nprofile=fast\nsave-position-on-quit=yes\nframedrop=decoder\n' | install -Dm644 /dev/stdin /etc/mpv/mpv.conf
printf 'MOZ_ENABLE_WAYLAND=1\nMOZ_USE_XINPUT2=1\n' | install -Dm644 /dev/stdin /etc/environment.d/60-tablet.conf
install -Dm644 "$X/media/pause-at-lock.lua" -t /etc/mpv/scripts
install -Dm755 bin/tablet-dictate -t /usr/local/bin; install -Dm644 voice-typing/*.desktop -t /usr/share/applications
install -Dm644 voice-typing/tablet-dictate.{socket,service} -t /etc/systemd/user; systemctl --global enable tablet-dictate.socket
flatpak remote-add --system --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
mkdir -p /etc/dconf/profile; printf 'user-db:user\nsystem-db:local\n' > /etc/dconf/profile/user

step "extras: ${EXTRAS:-none}"
B=firefox-esr
case " $EXTRAS " in *" brave "*) B=brave-browser; bash image/extra-brave.sh ;; *) $apt install firefox-esr ;; esac
case " $EXTRAS " in *" tailscale "*) bash image/extra-tailscale.sh ;; *) rm -f /etc/NetworkManager/dispatcher.d/50-tab-dns /usr/local/sbin/tab-dns ;; esac
printf '[Default Applications]\nx-scheme-handler/http=%s.desktop\nx-scheme-handler/https=%s.desktop\ntext/html=%s.desktop\napplication/pdf=com.system76.CosmicViewer.desktop\nimage/png=com.system76.CosmicViewer.desktop\nimage/jpeg=com.system76.CosmicViewer.desktop\nimage/webp=com.system76.CosmicViewer.desktop\ninode/directory=com.system76.CosmicFiles.desktop\n' $B $B $B > /etc/xdg/mimeapps.list

step "account"
install -d /etc/skel/.config/easyeffects/output; install -m644 "$X"/easyeffects/*.json /etc/skel/.config/easyeffects/output/
useradd -m -u 1000 -s /bin/bash -G sudo,video,render,audio,input,netdev "$U"
printf '%s:%s\n' "$U" "$(cat pin)" | chpasswd; passwd -l root >/dev/null
# The desktop asks this store before it shows a Wi-Fi password prompt; without a store there is no prompt. It has no password of
# its own, because the tablet starts the session without one and could not unlock it.
K=/home/$U/.local/share/keyrings; install -d -m700 -o "$U" -g "$U" "/home/$U/.local" "/home/$U/.local/share" "$K"
printf '[keyring]\ndisplay-name=Default keyring\nctime=0\nmtime=0\nlock-on-idle=false\nlock-after=false\n' > "$K/Default_keyring.keyring"; printf Default_keyring > "$K/default"
chown "$U:$U" "$K"/*; chmod 600 "$K"/*
printf 'PasswordAuthentication no\nKbdInteractiveAuthentication no\nPermitRootLogin no\n' > /etc/ssh/sshd_config.d/10-keys-only.conf
rm -f /etc/ssh/ssh_host_*   # every tablet makes its own keys at the first start
if [ -s key.pub ]; then install -d -m700 -o "$U" -g "$U" "/home/$U/.ssh"; install -m600 -o "$U" -g "$U" key.pub "/home/$U/.ssh/authorized_keys"; systemctl enable ssh tab-ssh-keys
else systemctl disable ssh; systemctl mask ssh.socket; fi

step "services"
systemctl enable usb-gadget NetworkManager bluetooth systemd-timesyncd systemd-oomd unattended-upgrades rmtfs tqftpserv pd-mapper tab-boot-ok tab-charge-guard tab-bt-address \
  tab-gpuclk tab-gpuclk-proven.timer tab-warmstart tab-warmstart-record.timer
# This login prompt shares the console with the desktop and stops it.
systemctl mask console-getty.service
# File indexing and phone, camera and online-account watchers: no use here, and they cost memory.
systemctl --global mask localsearch-3.service gvfs-afc-volume-monitor.service gvfs-goa-volume-monitor.service gvfs-gphoto2-volume-monitor.service

step "check"
# -r keeps the modem storage partitions read-only.
grep -q '^ExecStart=/usr/bin/rmtfs -r' /usr/lib/systemd/system/rmtfs.service || { echo "ERROR: rmtfs is not read-only"; exit 1; }
for b in /usr/bin/cosmic-* /usr/bin/audiobooks* /usr/lib/cosmic-tablet/bin/* /usr/libexec/xdg-desktop-portal-cosmic /usr/libexec/iio-sensor-proxy /usr/libexec/hexagonrpc/hexagonrpcd \
  /usr/local/libexec/tab-cover /usr/local/libexec/foregroundd /usr/bin/pop-launcher; do
  if ldd "$b" 2>/dev/null | grep 'not found'; then echo "ERROR: $b misses a library"; exit 1; fi
done
for u in usb-gadget NetworkManager cosmic-tablet bluetooth rmtfs tqftpserv pd-mapper tab-panel tab-firewall foregroundd tab-cover hexagonrpcd; do
  [ "$(systemctl is-enabled $u 2>/dev/null)" = enabled ] || { echo "ERROR: $u is not enabled"; exit 1; }
done
[ -z "$(dpkg --audit)" ]
apt-get clean; rm -rf /var/lib/apt/lists/* /usr/sbin/policy-rc.d /.dockerenv; rm -f /etc/machine-id; : > /etc/machine-id
rm -rf /root/stage; echo CONFIGURE_DONE
