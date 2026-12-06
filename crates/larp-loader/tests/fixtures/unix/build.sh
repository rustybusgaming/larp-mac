#!/bin/sh
# Rebuilds fixture.dll from fixture.c with clang and lld-link: no Windows
# SDK or C runtime needed. The DLL is checked in, so the tests need none of
# this; run it after changing fixture.c (from this folder or anywhere).
set -eu
cd "$(dirname "$0")"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
clang --target=x86_64-pc-windows-msvc -O2 -ffreestanding -fno-stack-protector \
    -fno-builtin -Wall -Wextra -Werror -c fixture.c -o "$tmp/fixture.obj"
llvm-dlltool -m i386:x86-64 -d larphost.def -l "$tmp/larphost.lib"
lld-link /dll /nodefaultlib /entry:DllMain /base:0x180000000 /dynamicbase \
    /brepro /out:"$tmp/fixture.dll" "$tmp/fixture.obj" "$tmp/larphost.lib"
cp "$tmp/fixture.dll" fixture.dll
echo "built $(pwd)/fixture.dll"
