#!/bin/bash
# Puts the release build and what it needs in one folder: packaging/appdir.sh <binary> <folder>
set -euo pipefail
bin=$(readlink -f "$1") dir=$2
cd "$(dirname "$0")/.."
[ ! -e "$dir" ] || { echo "$dir already exists" >&2; exit 1; }
install -Dm755 "$bin" "$dir/usr/bin/melven"
# the same file again, away from usr/lib (see AppRun); the AppImage stores it only once
install -Dm755 "$bin" "$dir/usr/system/bin/melven"
install -Dm755 packaging/AppRun "$dir/AppRun"
install -Dm644 packaging/melven.desktop "$dir/usr/share/applications/melven.desktop"
for size in 32 48 64 128 256 512; do
  install -Dm644 "assets/app/melven-$size.png" "$dir/usr/share/icons/hicolor/${size}x$size/apps/melven.png"
done
cp packaging/melven.desktop "$dir/melven.desktop"
cp assets/app/melven-256.png "$dir/melven.png"
ln -s melven.png "$dir/.DirIcon"
install -Dm644 -t "$dir/usr/share/doc/melven" LICENSE THIRD_PARTY.md

# Not every desktop has these. The program in usr/bin finds them in ../lib; the rest comes from the system.
for lib in libxkbcommon.so.0 libxkbcommon-x11.so.0 libxcb-xkb.so.1; do
  from=$(ldd "$bin" | awk -v l="$lib" '$1 == l { print $3 }')
  [ -f "$from" ] || { echo "$lib not found: was it built with --features x11?" >&2; exit 1; }
  install -Dm755 "$from" "$dir/usr/lib/$lib"
done
for pkg in libxkbcommon0 libxkbcommon-x11-0 libxcb-xkb1; do
  if [ -f "/usr/share/doc/$pkg/copyright" ]; then
    install -Dm644 "/usr/share/doc/$pkg/copyright" "$dir/usr/share/doc/$pkg/copyright"
  fi
done
