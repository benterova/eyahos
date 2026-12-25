# Real graphics clock

`gta9pwifi_gpuclk.c` in [gta9pwifi-linux](https://github.com/benterova/gta9pwifi-linux/tree/eyahos/kernel/drivers) explains the fault: every rate was halved, so 900 MHz were 450. Found with the chip's own clock meter and with the driver's cycle counter, which agreed.

- Limit: speed grade 177 = 840 MHz. 900 MHz hangs on this chip.
- VDD_CX is raised together with VDD_GX, as in Samsung's driver.
- `tab-gpuclk.service` loads it before the desktop. After a crash within 100 s of a start it stays off; `tab-gpuclk retry` tries again.
- Turn off: `systemctl disable tab-gpuclk`, then restart.
- The module is tied to the kernel version it was built for; `scripts/build-kernel.sh` builds both.
- Heat: 5.5 minutes of full load ended at 45 degrees. `foregroundd` lowers the limit from 68 degrees.
