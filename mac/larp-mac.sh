#!/bin/bash
# larp on macOS: runs Larp/bin/larp.exe under Wine (the free Game Porting
# Toolkit app, CrossOver, Whisky or any other Wine) with D3D12 from D3DMetal.
#
# The macOS counterpart of series-s.cmd / series-x.cmd. Put this file (and
# configure.command, series-s.command, series-x.command from the repository's
# mac/ folder) in your Larp folder, beside series-s.cmd. See docs/macos.md.
#
# Usage: larp-mac.sh [options] [-- extra arguments for larp.exe run]
#   --console series-s|series-x   which console to be (default: by the Mac's
#                                 memory: series-x from 32 GB, else series-s)
#   --configure                   choose the game folder again
#   --check                       show what would run, and run nothing
#   --bottle NAME                 CrossOver bottle (default: Larp, or $LARP_BOTTLE)
#   --wine PATH                   the wine to use (default: found, or $LARP_WINE)
#   --larp ARGS...                run larp.exe with ARGS instead of the game,
#                                 e.g. --larp zip-logs, --larp config
#   -h, --help                    this text
#
# Written for the bash 3.2 that comes with macOS.

LARP_MAC_VERSION=1

say() { printf '[larp-mac] %s\n' "$*"; }
fail() {
    printf '[larp-mac] error: %s\n' "$*" >&2
    exit 1
}

usage() {
    sed -n '2,/^# Written for/p' "$0" | sed 's/^# \{0,1\}//'
    exit 0
}

# ---------------------------------------------------------------- options

console=""
configure=0
check=0
bottle="${LARP_BOTTLE:-Larp}"
wine="${LARP_WINE:-}"
raw=0
while [ $# -gt 0 ]; do
    case "$1" in
        --console) console="$2"; shift 2 ;;
        --console=*) console="${1#*=}"; shift ;;
        --configure) configure=1; shift ;;
        --check) check=1; shift ;;
        --bottle) bottle="$2"; shift 2 ;;
        --bottle=*) bottle="${1#*=}"; shift ;;
        --wine) wine="$2"; shift 2 ;;
        --wine=*) wine="${1#*=}"; shift ;;
        --larp) raw=1; shift; break ;;
        -h|--help) usage ;;
        --) shift; break ;;
        *) break ;;
    esac
done
case "$console" in
    ""|series-s|series-x) ;;
    *) fail "--console takes series-s or series-x, not '$console'" ;;
esac

# ---------------------------------------------------------------- the Larp folder

# The folder with bin/larp.exe: $LARP_HOME, else this script's folder, else
# its parent (the script run from a copy of the repository's mac/ folder).
here="$(cd "$(dirname "$0")" && pwd -P)"
if [ -n "$LARP_HOME" ]; then
    home="$(cd "$LARP_HOME" 2>/dev/null && pwd -P)" || fail "LARP_HOME=$LARP_HOME is no folder"
elif [ -f "$here/bin/larp.exe" ]; then
    home="$here"
elif [ -f "$here/../bin/larp.exe" ]; then
    home="$(cd "$here/.." && pwd -P)"
else
    fail "no bin/larp.exe beside this script. Put larp-mac.sh and the .command files in your Larp folder (the one with series-s.cmd and bin/), or set LARP_HOME to it."
fi
exe="$home/bin/larp.exe"
[ -f "$exe" ] || fail "$exe is missing"
[ -d "$home/bin/shader-replace" ] || say "warning: $home/bin/shader-replace is missing; larp.exe refuses to start without the full Larp package"

# ---------------------------------------------------------------- the game folder

game_file="$home/mac-game-dir.txt"
game_dir=""

choose_game_dir() {
    command -v osascript >/dev/null 2>&1 || fail "no osascript to ask with: write the game folder's path into $game_file"
    osascript \
        -e 'try' \
        -e 'POSIX path of (choose folder with prompt "Choose your unpacked game folder: the one with game_scarlett_master.exe")' \
        -e 'end try' 2>/dev/null
}

# The game folder: $LARP_GAME_DIR_MAC, else the one chosen before, else asked
# for (--larp needs none).
if [ "$raw" = 0 ]; then
    game_dir="${LARP_GAME_DIR_MAC:-}"
    if [ -z "$game_dir" ] && [ "$configure" = 0 ] && [ -f "$game_file" ]; then
        game_dir="$(head -n 1 "$game_file")"
    fi
    if [ -z "$game_dir" ]; then
        game_dir="$(choose_game_dir)"
        [ -n "$game_dir" ] || fail "no game folder chosen"
    fi
    game_dir="${game_dir%/}"
    [ -d "$game_dir" ] || fail "the game folder $game_dir does not exist (run configure.command to choose it again)"
    game_exe="$game_dir/game_scarlett_master.exe"
    [ -f "$game_exe" ] || fail "$game_dir has no game_scarlett_master.exe: choose the unpacked game folder (run configure.command)"
    game_dir="$(cd "$game_dir" && pwd -P)"
    game_exe="$game_dir/game_scarlett_master.exe"
    if [ -z "$LARP_GAME_DIR_MAC" ]; then
        printf '%s\n' "$game_dir" > "$game_file" || fail "cannot write $game_file"
    fi
    if [ ! -f "$game_dir/data/ttdb/graphics/ttdb_graphics.ttpf" ]; then
        say "warning: $game_dir/data/ttdb/graphics/ttdb_graphics.ttpf is missing (exit -2147483645 after the title screen; see docs/troubleshooting-and-crashes.md)"
    fi
fi

# ---------------------------------------------------------------- the console

if [ -z "$console" ]; then
    bytes="$(sysctl -n hw.memsize 2>/dev/null)"
    case "$bytes" in
        ''|*[!0-9]*) console=series-s ;;
        *) if [ "$bytes" -ge $((32 * 1024 * 1024 * 1024)) ]; then console=series-x; else console=series-s; fi ;;
    esac
fi

# ---------------------------------------------------------------- Wine

crossover_app() {
    for app in "/Applications/CrossOver.app" "$HOME/Applications/CrossOver.app"; do
        if [ -x "$app/Contents/SharedSupport/CrossOver/bin/wine" ]; then
            printf '%s\n' "$app"
            return 0
        fi
    done
    return 1
}

# How Wine is run: `kind` (crossover or wine), `wine` (its program) and,
# for plain Wine, `prefix` (WINEPREFIX).
kind=""
prefix=""
if [ -n "$wine" ]; then
    [ -x "$wine" ] || fail "LARP_WINE / --wine: $wine is not a program"
    case "$wine" in
        */CrossOver.app/*) kind=crossover ;;
        *) kind=wine ;;
    esac
elif app="$(crossover_app)"; then
    kind=crossover
    wine="$app/Contents/SharedSupport/CrossOver/bin/wine"
else
    for candidate in \
        "/Applications/Game Porting Toolkit.app/Contents/Resources/wine/bin/wine64" \
        "/usr/local/opt/game-porting-toolkit/bin/wine64" \
        "$HOME/Library/Application Support/com.isaacmarovitz.Whisky/Libraries/Wine/bin/wine64" \
        "$(command -v wine64 2>/dev/null)" \
        "$(command -v wine 2>/dev/null)"; do
        if [ -n "$candidate" ] && [ -x "$candidate" ]; then
            wine="$candidate"
            kind=wine
            break
        fi
    done
fi
[ -n "$kind" ] || fail "no Wine found. Install the free Game Porting Toolkit app (brew install --cask gcenx/wine/game-porting-toolkit), then put D3DMetal 4 in it with install-d3dmetal.sh; or name a wine with LARP_WINE=/path/to/wine64. See docs/macos.md."

if [ "$kind" = crossover ]; then
    bottles="${CX_BOTTLE_PATH:-$HOME/Library/Application Support/CrossOver/Bottles}"
    prefix="$bottles/$bottle"
    wine_cmd=("$wine" --bottle "$bottle")
else
    prefix="${LARP_WINEPREFIX:-${WINEPREFIX:-$HOME/Library/Application Support/larp/wineprefix}}"
    wine_cmd=("$wine")
fi

# The D3DMetal in a plain Wine (lib/external beside its bin/), as its
# Info.plist gives it; empty if there is none or it cannot be read.
d3dmetal_version() {
    plist="$(find "$(dirname "$wine")/../lib/external/D3DMetal.framework" -name Info.plist 2>/dev/null | head -n 1)"
    [ -n "$plist" ] || return 0
    /usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$plist" 2>/dev/null \
        || /usr/libexec/PlistBuddy -c 'Print :CFBundleVersion' "$plist" 2>/dev/null
}

# ---------------------------------------------------------------- paths for Windows

# A macOS path as Wine's Z: drive shows it (Z: is the Mac's /).
win_path() {
    printf 'Z:%s' "$(printf '%s' "$1" | tr '/' '\\')"
}

# ---------------------------------------------------------------- environment

# Rosetta 2 runs AVX and AVX2 (macOS 15 and later), and with this says so
# to CPUID: the title's code is built for a Zen 2 CPU.
export ROSETTA_ADVERTISE_AVX="${ROSETTA_ADVERTISE_AVX:-1}"
# Fewer trips to wineserver for the title's many waits.
export WINEMSYNC="${WINEMSYNC:-1}"
export WINEESYNC="${WINEESYNC:-1}"
export WINEDEBUG="${WINEDEBUG:--all}"
# D3D12 from D3DMetal (CrossOver's graphics backend; the bottle's own setting
# in CrossOver's Advanced Settings does the same).
if [ "$kind" = crossover ]; then
    export CX_GRAPHICS_BACKEND="${LARP_MAC_BACKEND:-${CX_GRAPHICS_BACKEND:-d3dmetal}}"
fi
# Ray tracing in D3DMetal (M3 and later): off unless asked for.
if [ "${LARP_MAC_RAYTRACING:-0}" = 1 ]; then
    export D3DM_SUPPORT_DXR=1
fi
# Apple's Metal performance HUD.
if [ "${LARP_MAC_HUD:-0}" = 1 ]; then
    export MTL_HUD_ENABLED=1
fi

# What series-s.cmd / series-x.cmd set, as Windows paths. NVIDIA's DLSS has
# no GPU to run on in a Mac, so LARP_DLSS_PATH is left unset.
mkdir -p "$home/cache" "$home/data" "$home/logs" || fail "cannot make cache/, data/ and logs/ in $home"
export LARP_CACHE_DIR="${LARP_CACHE_DIR:-$(win_path "$home/cache")}"
export LARP_DATA_DIR="${LARP_DATA_DIR:-$(win_path "$home/data")}"
export LARP_SHADER_REPLACE="${LARP_SHADER_REPLACE:-$(win_path "$home/bin/shader-replace")}"
if [ -d "$home/bin/fsr" ]; then
    export LARP_FSR_PATH="${LARP_FSR_PATH:-$(win_path "$home/bin/fsr")}"
fi
export LARP_DS_TRIGGERS="${LARP_DS_TRIGGERS:-1}"

# ---------------------------------------------------------------- show, or run

if [ "$raw" = 1 ]; then
    [ $# -gt 0 ] || fail "--larp needs the arguments for larp.exe, e.g. --larp zip-logs"
    run_args=()
else
    run_args=(run "$(win_path "$game_exe")" --execute --console "$console")
fi

say "larp-mac $LARP_MAC_VERSION on $(sw_vers -productName 2>/dev/null || uname -s) $(sw_vers -productVersion 2>/dev/null || uname -r) ($(uname -m))"
say "Larp folder  : $home"
if [ "$raw" = 0 ]; then
    say "game folder  : $game_dir"
    say "console      : $console"
fi
if [ "$kind" = crossover ]; then
    say "Wine         : CrossOver, bottle '$bottle' ($wine)"
else
    say "Wine         : $wine ($("$wine" --version 2>/dev/null | head -n 1))"
    say "WINEPREFIX   : $prefix"
    d3dmetal="$(d3dmetal_version)"
    case "$d3dmetal" in
        "") say "D3DMetal     : none found in this Wine's lib/external (larp needs D3DMetal 4 for D3D12; see install-d3dmetal.sh)" ;;
        [0-3].*|[0-3]) say "D3DMetal     : $d3dmetal. warning: larp needs D3DMetal 4 or later; put it in with install-d3dmetal.sh (docs/macos.md)" ;;
        *) say "D3DMetal     : $d3dmetal" ;;
    esac
fi
say "larp.exe     : ${run_args[*]:+${run_args[*]} }$*"

if [ "$(uname -m)" = arm64 ] && ! arch -x86_64 /usr/bin/true 2>/dev/null; then
    say "warning: Rosetta 2 is not installed; install it with: softwareupdate --install-rosetta --agree-to-license"
fi
major="$(sw_vers -productVersion 2>/dev/null | cut -d. -f1)"
case "$major" in
    ''|*[!0-9]*) ;;
    *) if [ "$major" -lt 27 ]; then
           say "warning: macOS $major: larp needs D3D12 enhanced barriers, which D3DMetal 4 (macOS 27 or later) is the first to offer. See docs/macos.md."
       fi ;;
esac

if [ "$check" = 1 ]; then
    say "--check: nothing run"
    exit 0
fi

if [ "$kind" = crossover ] && [ ! -d "$prefix" ]; then
    cxbottle="$(dirname "$wine")/cxbottle"
    say "making the CrossOver bottle '$bottle' (Windows 10, 64-bit)"
    "$cxbottle" --bottle "$bottle" --create --template win10_64 \
        || fail "could not make the bottle '$bottle': make it in CrossOver (Windows 10 64-bit, graphics backend D3DMetal) and run this again"
fi
if [ "$kind" = wine ]; then
    export WINEPREFIX="$prefix"
    if [ ! -d "$prefix" ]; then
        say "making the Wine prefix $prefix"
        mkdir -p "$prefix" || fail "cannot make $prefix"
        "$wine" wineboot --init || fail "wineboot failed in $prefix"
    fi
fi
# The paths above go through drive Z:, which Wine points at /; put it back if
# the prefix lost it.
if [ -d "$prefix/dosdevices" ] && [ ! -e "$prefix/dosdevices/z:" ]; then
    say "pointing drive Z: of $prefix at /"
    ln -s / "$prefix/dosdevices/z:" || fail "cannot make $prefix/dosdevices/z:"
fi

cd "$home/bin" || fail "cannot enter $home/bin"
log="$home/logs/mac-launch.log"
say "starting (Wine's output also goes to $log)"
if [ "$raw" = 1 ]; then
    "${wine_cmd[@]}" "$exe" "$@" 2>&1 | tee "$log"
else
    "${wine_cmd[@]}" "$exe" "${run_args[@]}" "$@" 2>&1 | tee "$log"
fi
status="${PIPESTATUS[0]}"
say "larp.exe ended with exit code $status"
exit "$status"
