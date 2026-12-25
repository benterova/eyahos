#!/usr/bin/env bash
# Removes foregroundd from the tablet and puts all values back. The same as install.sh --here --uninstall.
exec "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/install.sh" --here --uninstall
