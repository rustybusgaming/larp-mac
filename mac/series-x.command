#!/bin/bash
# Runs larp on macOS as an Xbox Series X: the macOS counterpart of series-x.cmd.
# Double-click it in Finder. See docs/macos.md.
cd "$(dirname "$0")" || exit 1
./larp-mac.sh --console series-x "$@"
status=$?
echo
read -r -p "Press Return to close this window. " _
exit "$status"
