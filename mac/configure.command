#!/bin/bash
# Chooses the unpacked game folder for larp on macOS (the counterpart of
# configure.cmd) and shows what series-s.command / series-x.command will run.
# Double-click it in Finder. See docs/macos.md.
cd "$(dirname "$0")" || exit 1
./larp-mac.sh --configure --check "$@"
status=$?
echo
read -r -p "Press Return to close this window. " _
exit "$status"
