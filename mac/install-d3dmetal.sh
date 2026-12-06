#!/bin/bash
# Puts D3DMetal 4 (from Apple's Game Porting Toolkit 4 download) into a free
# Wine, by default the Game Porting Toolkit app from Homebrew:
#
#   brew install --cask gcenx/wine/game-porting-toolkit
#
# larp needs D3DMetal 4 for D3D12 enhanced barriers; that app comes with an
# older D3DMetal. Download "Game Porting Toolkit 4" from
# https://developer.apple.com/games/game-porting-toolkit/ (a free Apple
# developer sign-in), open the .dmg, then run this. See docs/macos.md.
#
# Usage: install-d3dmetal.sh [TOOLKIT] [--wine PATH]
#   TOOLKIT       the opened toolkit (default: the /Volumes/... it mounted),
#                 or its redist folder
#   --wine PATH   the wine/wine64 to put it in (default: $LARP_WINE, else
#                 the Game Porting Toolkit app)
#   --restore     put back what the last install replaced
#
# What it does, as Apple's toolkit README describes: copies the toolkit's
# redist/lib over the Wine's lib (with ditto), after saving every file it
# replaces in lib.before-d3dmetal-<date>/ beside it.
#
# Written for the bash 3.2 that comes with macOS.

say() { printf '[install-d3dmetal] %s\n' "$*"; }
fail() {
    printf '[install-d3dmetal] error: %s\n' "$*" >&2
    exit 1
}

source_dir=""
wine="${LARP_WINE:-}"
restore=0
while [ $# -gt 0 ]; do
    case "$1" in
        --wine) wine="$2"; shift 2 ;;
        --wine=*) wine="${1#*=}"; shift ;;
        --restore) restore=1; shift ;;
        -h|--help) sed -n '2,/^# Written for/p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) source_dir="$1"; shift ;;
    esac
done

# ---------------------------------------------------------------- the Wine

if [ -z "$wine" ]; then
    for candidate in \
        "/Applications/Game Porting Toolkit.app/Contents/Resources/wine/bin/wine64" \
        "$HOME/Applications/Game Porting Toolkit.app/Contents/Resources/wine/bin/wine64"; do
        if [ -x "$candidate" ]; then
            wine="$candidate"
            break
        fi
    done
fi
[ -n "$wine" ] || fail "no Game Porting Toolkit app found. Install it with: brew install --cask gcenx/wine/game-porting-toolkit (or name another wine with --wine)"
[ -x "$wine" ] || fail "$wine is not a program"
case "$wine" in
    */CrossOver.app/*) fail "this is for a free Wine; CrossOver keeps D3DMetal elsewhere (docs/macos.md)" ;;
esac
root="$(cd "$(dirname "$wine")/.." && pwd -P)"
lib="$root/lib"
[ -d "$lib" ] || fail "$lib does not exist: $wine is not in a usual Wine layout (bin/ and lib/ side by side)"

d3dmetal_version() {
    plist="$(find "$1/external/D3DMetal.framework" -name Info.plist 2>/dev/null | head -n 1)"
    [ -n "$plist" ] || return 1
    /usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$plist" 2>/dev/null \
        || /usr/libexec/PlistBuddy -c 'Print :CFBundleVersion' "$plist" 2>/dev/null
}

say "Wine: $root"
say "D3DMetal there now: $(d3dmetal_version "$lib" || echo 'none found')"

# ---------------------------------------------------------------- restore

if [ "$restore" = 1 ]; then
    last="$(ls -d "$root"/lib.before-d3dmetal-* 2>/dev/null | sort | tail -n 1)"
    [ -n "$last" ] || fail "nothing to restore: no lib.before-d3dmetal-* beside $lib"
    say "putting back $last"
    [ -f "$last/.added" ] && while IFS= read -r f; do rm -rf "$lib/$f"; done < "$last/.added"
    rm -rf "$lib/external" || fail "cannot remove $lib/external"
    ditto "$last" "$lib" || fail "ditto failed"
    rm -f "$lib/.added"
    say "D3DMetal there now: $(d3dmetal_version "$lib" || echo 'none found')"
    exit 0
fi

# ---------------------------------------------------------------- the toolkit

if [ -z "$source_dir" ]; then
    for volume in /Volumes/*; do
        if [ -d "$volume/redist/lib/external" ]; then
            source_dir="$volume"
            break
        fi
    done
fi
[ -n "$source_dir" ] || fail "no opened Game Porting Toolkit found in /Volumes: download Game Porting Toolkit 4 from developer.apple.com, open the .dmg, and run this again (or give its folder)"
if [ -d "$source_dir/redist/lib" ]; then
    redist="$source_dir/redist/lib"
elif [ -d "$source_dir/lib/external" ]; then
    redist="$source_dir/lib"
else
    fail "$source_dir has no redist/lib: give the opened Game Porting Toolkit (its .dmg's volume)"
fi
[ -d "$redist/external/D3DMetal.framework" ] || fail "$redist/external has no D3DMetal.framework"
new_version="$(d3dmetal_version "$redist" || echo unknown)"
say "toolkit: $redist (D3DMetal $new_version)"
case "$new_version" in
    4*|5*|6*|7*|8*|9*) ;;
    *) say "warning: larp needs D3DMetal 4 or later (enhanced barriers); this is $new_version" ;;
esac

# ---------------------------------------------------------------- save, then copy

backup="$root/lib.before-d3dmetal-$(date +%Y%m%d-%H%M%S)"
mkdir -p "$backup" || fail "cannot make $backup (is the app in /Applications writable? try with sudo)"
: > "$backup/.added"
(cd "$redist" && find . \( -type f -o -type l \) -print) | while IFS= read -r f; do
    f="${f#./}"
    if [ -e "$lib/$f" ] || [ -L "$lib/$f" ]; then
        mkdir -p "$backup/$(dirname "$f")" && ditto "$lib/$f" "$backup/$f"
    else
        printf '%s\n' "$f" >> "$backup/.added"
    fi
done
# The old D3DMetal.framework whole, so a restore leaves none of the new one's
# files in it.
if [ -d "$lib/external" ]; then
    rm -rf "$backup/external"
    ditto "$lib/external" "$backup/external" || fail "cannot save $lib/external"
fi
say "saved what is replaced in $backup"

rm -rf "$lib/external/D3DMetal.framework" || fail "cannot remove the old D3DMetal.framework"
ditto "$redist" "$lib" || fail "ditto $redist -> $lib failed"
# Downloaded files carry a quarantine mark that stops their libraries loading.
xattr -dr com.apple.quarantine "$lib" 2>/dev/null

say "D3DMetal there now: $(d3dmetal_version "$lib" || echo 'none found')"
say "done. To undo: $0 --restore"
