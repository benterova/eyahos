#!/bin/bash
# Names the system eyahOS where people see it (Settings, the console). ID stays debian, because packages and scripts look at it.
# Undo: ln -sfn ../usr/lib/os-release /etc/os-release
set -e; . /usr/lib/os-release; rm -f /etc/os-release.new
sed -e 's/^PRETTY_NAME=.*/PRETTY_NAME="eyahOS"/' -e 's/^NAME=.*/NAME="eyahOS"/' -e '/_URL=/d' /usr/lib/os-release > /etc/os-release.new
chmod 644 /etc/os-release.new; mv -f /etc/os-release.new /etc/os-release
printf 'eyahOS \\n \\l\n\n' > /etc/issue; echo eyahOS > /etc/issue.net
