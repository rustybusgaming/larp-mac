#!/bin/bash
# Builds larp.exe on a Mac, from this repository: the Windows program the
# launchers beside this script run under Wine (docs/macos.md).
#
#   mac/build-larp-exe.sh [--install LARP_FOLDER] [--accept-license]
#
#   --install DIR       then copy larp.exe and the replacement shaders into
#                       DIR/bin (your Larp folder)
#   --accept-license    accept Microsoft's license for the Windows SDK and
#                       C runtime without asking (see below)
#
# How: Rust cross-compiles for Windows with cargo-xwin, which downloads
# Microsoft's Windows SDK and C runtime (under Microsoft's license, which it
# asks you to accept) and links with LLVM's Windows tools from Homebrew. The
# replacement shaders are compiled with dxc, Microsoft's shader compiler,
# which has no Mac release: the first run builds it from Microsoft's source
# (v1.8.2505.1), which takes a while; later runs reuse it. DXC=/path/to/dxc
# uses another.
#
# Needs Homebrew (https://brew.sh) and Rust (https://rustup.rs). It installs
# with brew what else it needs: llvm, lld, cmake, ninja.
#
# Written for the bash 3.2 that comes with macOS.

set -u

say() { printf '[build-larp-exe] %s\n' "$*"; }
fail() {
    printf '[build-larp-exe] error: %s\n' "$*" >&2
    exit 1
}

install_dir=""
accept=0
while [ $# -gt 0 ]; do
    case "$1" in
        --install) install_dir="${2:-}"; shift 2 ;;
        --install=*) install_dir="${1#*=}"; shift ;;
        --accept-license) accept=1; shift ;;
        -h|--help) sed -n '2,/^# Written for/p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) fail "unknown argument: $1 (see --help)" ;;
    esac
done

repo="$(cd "$(dirname "$0")/.." && pwd -P)"
[ -f "$repo/Cargo.toml" ] && [ -d "$repo/apps/larp" ] || fail "$repo is not the larp repository"
if [ -n "$install_dir" ]; then
    [ -d "$install_dir/bin" ] || fail "$install_dir has no bin folder: give your Larp folder (the base package, extracted)"
fi

# ---------------------------------------------------------------- tools

command -v brew >/dev/null 2>&1 || fail "Homebrew is needed: install it from https://brew.sh, then run this again"
if ! command -v cargo >/dev/null 2>&1; then
    [ -x "$HOME/.cargo/bin/cargo" ] && PATH="$HOME/.cargo/bin:$PATH"
fi
command -v rustup >/dev/null 2>&1 || fail "Rust is needed: install it from https://rustup.rs, open a new Terminal, then run this again"

need=""
for formula in llvm lld cmake ninja; do
    brew list --versions "$formula" >/dev/null 2>&1 || need="$need $formula"
done
if [ -n "$need" ]; then
    say "installing with Homebrew:$need"
    # shellcheck disable=SC2086
    brew install $need || fail "brew install$need failed"
fi
PATH="$(brew --prefix llvm)/bin:$(brew --prefix lld)/bin:$PATH"
export PATH
for tool in clang-cl lld-link llvm-lib; do
    command -v "$tool" >/dev/null 2>&1 || fail "$tool is missing after brew install llvm lld"
done

if ! cargo xwin --version >/dev/null 2>&1; then
    say "installing cargo-xwin"
    cargo install --locked cargo-xwin || fail "cargo install cargo-xwin failed"
fi

# ---------------------------------------------------------------- dxc

dxc_version="v1.8.2505.1"
cache="${XDG_CACHE_HOME:-$HOME/Library/Caches}/larp"
if [ -n "${DXC:-}" ]; then
    [ -x "$DXC" ] || fail "DXC=$DXC is not a program"
elif command -v dxc >/dev/null 2>&1; then
    DXC="$(command -v dxc)"
else
    dxc_dir="$cache/dxc-$dxc_version"
    # What is kept of the build: dxc and the library it loads from ../lib.
    DXC="$dxc_dir/bin/dxc"
    if [ ! -x "$DXC" ]; then
        say "building dxc $dxc_version from Microsoft's source, once (about 15-30 minutes)"
        mkdir -p "$dxc_dir" || fail "cannot make $dxc_dir"
        if [ ! -d "$dxc_dir/src/.git" ]; then
            rm -rf "$dxc_dir/src"
            git clone --depth 1 --branch "$dxc_version" --recurse-submodules --shallow-submodules \
                https://github.com/microsoft/DirectXShaderCompiler.git "$dxc_dir/src" \
                || fail "cannot download dxc's source"
        fi
        # Apple's compilers, not Homebrew's LLVM, for a program of the Mac.
        # dxc's LLVM specializes std::is_nothrow_constructible, which the
        # libc++ of Xcode 26 forbids: an error by default, but a warning
        # that can be turned off. HLSL_DISABLE_SOURCE_GENERATION: dxc
        # regenerates some of its own sources and compares them with the
        # ones it ships, formatted by whatever clang-format is installed,
        # which fails with any other version than dxc's.
        PATH="/usr/bin:$PATH" cmake -S "$dxc_dir/src" -B "$dxc_dir/build" -G Ninja \
            -C "$dxc_dir/src/cmake/caches/PredefinedParams.cmake" \
            -DCMAKE_BUILD_TYPE=Release \
            -DCMAKE_C_COMPILER=/usr/bin/clang -DCMAKE_CXX_COMPILER=/usr/bin/clang++ \
            "-DCMAKE_CXX_FLAGS=-Wno-unknown-warning-option -Wno-invalid-specialization" \
            -DHLSL_DISABLE_SOURCE_GENERATION=ON \
            -DSPIRV_BUILD_TESTS=OFF \
            -DLLVM_INCLUDE_TESTS=OFF -DCLANG_INCLUDE_TESTS=OFF -DHLSL_INCLUDE_TESTS=OFF \
            >"$dxc_dir/configure.log" 2>&1 \
            || fail "configuring dxc failed: see $dxc_dir/configure.log"
        PATH="/usr/bin:$PATH" ninja -C "$dxc_dir/build" dxc \
            || fail "building dxc failed (the output above says where)"
        rm -rf "$dxc_dir/bin" "$dxc_dir/lib"
        mkdir -p "$dxc_dir/bin" "$dxc_dir/lib" || fail "cannot make $dxc_dir/bin"
        # cp follows the build's symlinks (bin/dxc is one).
        cp "$dxc_dir/build/bin/dxc" "$dxc_dir/bin/dxc" \
            && cp "$dxc_dir/build/lib/"libdxcompiler.* "$dxc_dir/lib/" \
            || fail "cannot copy dxc out of $dxc_dir/build"
        "$DXC" --version >/dev/null 2>&1 || fail "the dxc just built does not run: $DXC"
        # The source and the build are no longer needed.
        rm -rf "$dxc_dir/src" "$dxc_dir/build" "$dxc_dir/configure.log"
    fi
fi
"$DXC" --version >/dev/null 2>&1 || fail "$DXC does not run"
export DXC
say "dxc: $DXC"

# ---------------------------------------------------------------- license

if [ "$accept" != 1 ] && [ -z "${XWIN_ACCEPT_LICENSE:-}" ]; then
    xwin_cache="${XDG_CACHE_HOME:-$HOME/Library/Caches}/cargo-xwin"
    if [ ! -d "$xwin_cache/xwin" ]; then
        say "cargo-xwin now downloads Microsoft's Windows SDK and C runtime, which"
        say "are under Microsoft's license: https://go.microsoft.com/fwlink/?LinkId=2086102"
        printf '[build-larp-exe] Accept it? [y/N] '
        read -r answer
        case "$answer" in
            y|Y|yes|YES) ;;
            *) fail "not accepted; nothing was downloaded" ;;
        esac
    fi
fi
export XWIN_ACCEPT_LICENSE=1

# ---------------------------------------------------------------- build

say "building larp.exe (the first build takes a while)"
cd "$repo" || fail "cannot enter $repo"
cargo xwin build --release --target x86_64-pc-windows-msvc -p larp || fail "the build failed (the output above says why)"

exe="$repo/target/x86_64-pc-windows-msvc/release/larp.exe"
shaders="$repo/target/shader-replace"
[ -f "$exe" ] || fail "the build made no $exe"
say "built $exe"
say "replacement shaders: $shaders"

if [ -n "$install_dir" ]; then
    cp "$exe" "$install_dir/bin/larp.exe" || fail "cannot copy larp.exe into $install_dir/bin"
    mkdir -p "$install_dir/bin/shader-replace"
    cp -R "$shaders/." "$install_dir/bin/shader-replace/" || fail "cannot copy the shaders into $install_dir/bin/shader-replace"
    say "installed into $install_dir/bin"
fi
