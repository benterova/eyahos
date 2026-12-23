#!/bin/sh
# From the PC: copies the measuring files to the tablet and runs knob.sh there.  usage: [PY=file.py] run.sh <arguments of knob.py>
H="$(cd "$(dirname "$0")" && pwd)"; R="$H/../../../.."; cd "$R"
tar cz -C "$H" knob.py knob.sh svc.sh pages $(cd "$H"; ls loop.py 2>/dev/null) -C "$H/.." foreground.conf -C "$H/../out/bin" foregroundd -C "$H/../out/pw" vp60.webm -C "$R/work" tp.py v60.mp4 v30.mp4 | work/t 'mkdir -p /tmp/pw && tar xz -C /tmp/pw && mv -f /tmp/pw/pages/* /tmp/pw/'
{ echo "ARGS='$*'; PY=${PY:-knob.py}; MAX=${MAX:-56}; export TOUCH=$TOUCH GLIDE=${GLIDE:-2}"; cat "$H/knob.sh"; } | work/tr
