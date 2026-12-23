#!/bin/sh
# Makes the short tones in tests/data. Runs in a container with ffmpeg, and with fdkaac (Debian contrib) for HE-AAC:
#   docker run --rm -v "$PWD/tests:/t" debian:trixie sh /t/make-data.sh
# Each file is a plain tone, so a test can check pitch, length and position. Nothing here is a recording.
set -eu; cd "$(dirname "$0")/data"
grep -rqs non-free /etc/apt/sources.list.d || sed -i 's/^Components: .*/Components: main contrib non-free/' /etc/apt/sources.list.d/*.sources
apt-get update -q; apt-get install -y -q --no-install-recommends ffmpeg fdkaac
F="ffmpeg -hide_banner -loglevel error -y"
tone() { echo "-f lavfi -i sine=frequency=$1:sample_rate=$2:duration=$3"; }
cat > /tmp/chapters <<C
;FFMETADATA1
title=The Tone Garden
artist=Ada Example
album=The Tone Garden
composer=Nora Reader
[CHAPTER]
TIMEBASE=1/1000
START=0
END=2000
title=Opening
[CHAPTER]
TIMEBASE=1/1000
START=2000
END=5000
title=The Gärden
[CHAPTER]
TIMEBASE=1/1000
START=5000
END=8000
title=Closing
C
$F -f lavfi -i color=c=0x2a6f5e:s=600x600 -frames:v 1 cover.jpg
$F $(tone 440 44100 8) -i /tmp/chapters -i cover.jpg -map 0:a -map 2:v -map_metadata 1 -map_chapters 1 -c:a aac -b:a 48k -c:v copy -disposition:v attached_pic -f ipod chapters.m4b
$F $(tone 440 44100 4) -ac 1 -b:a 48k -metadata title="Chapter 1" -metadata album="Loose Tones" -metadata artist="Ada Example" -metadata track=1 cbr.mp3
$F $(tone 440 44100 4) -ac 1 -q:a 6 vbr.mp3
$F $(tone 440 44100 4) -b:a 48k vorbis.ogg
$F $(tone 440 48000 4) -c:a libopus -b:a 24k opus.opus
$F $(tone 440 48000 4) -c:a libopus -b:a 12k -application voip speech.opus
$F $(tone 440 22050 4) flac.flac
$F $(tone 440 44100 4) -ac 2 /tmp/s.wav
fdkaac -S -p 5 -b 32000 -o he.m4a /tmp/s.wav
fdkaac -S -p 29 -b 24000 -o hev2.m4a /tmp/s.wav
fdkaac -S -p 2 -b 64000 -o lc.m4a /tmp/s.wav
chown "$(stat -c %u:%g .)" ./*; ls -la
