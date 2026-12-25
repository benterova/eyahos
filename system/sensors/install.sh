#!/bin/bash
# Auto-rotate, light sensor and magnetic cover. Usage: install.sh <folder with the packages> <folder with the sensor files of the stock firmware>
set -euo pipefail
X="$(cd "$(dirname "$0")" && pwd)"; F=/usr/share/qcom/sm6375/Samsung/gta9pwifi
# Built from Debian unstable. Held, so that upgrades stay deliberate.
apt-get -y -qq --no-install-recommends --allow-downgrades install "$1"/{hexagonrpcd,libhexagonrpc0.4,iio-sensor-proxy,libssc2,libssc-bin}_*_arm64.deb
apt-mark hold hexagonrpcd libhexagonrpc0.4 iio-sensor-proxy libssc2 libssc-bin >/dev/null
# libssc polls without sleeping while it waits, which keeps one processor core at 100 %.
L=/usr/lib/aarch64-linux-gnu/libssc.so.2; python3 "$X/fix-libssc-wait.py" "$L" "$L.new"; chmod 644 "$L.new"; mv "$L.new" "$(realpath "$L")"
rm -rf "$F"; mkdir -p "$F"; cp -r "$2/." "$F/"; mkdir -p "$F/sensors/config" "$F/sensors/registry" "$F/socinfo"
( cd "$F/socinfo"; echo QRD > hw_platform; echo QRD > platform_subtype; echo 0 > platform_subtype_id; echo 65536 > platform_version; echo 1.0 > revision; echo 507 > soc_id )
chown -R 0:0 "$F"; chmod -R u=rwX,go=rX "$F"
install -Dm755 "$X/tab-sensor-registry" -t /usr/local/libexec
mkdir -p /etc/systemd/system/hexagonrpcd.service.d /etc/systemd/system/iio-sensor-proxy.service.d
printf '[Unit]\nAfter=pd-mapper.service\n[Service]\nEnvironment=hexagonrpcd_fw_dir=%s\nExecStartPre=+/usr/local/libexec/tab-sensor-registry\nRestart=always\nRestartSec=3\nExecStartPost=-+/usr/bin/systemctl --no-block try-restart iio-sensor-proxy.service\n' "$F" > /etc/systemd/system/hexagonrpcd.service.d/tablet.conf
# It can hang while stopping, which would hold up every shutdown.
printf '[Unit]\nAfter=hexagonrpcd.service\n[Service]\nTimeoutStopSec=3\n' > /etc/systemd/system/iio-sensor-proxy.service.d/tablet.conf
# The packaged rule leaves out the motion sensor.
echo 'ACTION!="remove", SUBSYSTEM=="misc", KERNEL=="fastrpc-adsp", ENV{IIO_SENSOR_PROXY_TYPE}+="ssc-accel", ENV{ACCEL_MOUNT_MATRIX}="1,0,0;0,1,0;0,0,1"' > /etc/udev/rules.d/79-tablet-sensors.rules
systemctl enable hexagonrpcd; echo SENSORS_DONE
