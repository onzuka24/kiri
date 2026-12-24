#!/bin/sh
# kiri-draw (#261) をビルドする。Xcode の Command Line Tools の swiftc だけで足りる(macOS だけ)。
#   draw/build.sh                 draw/kiri-draw を作る
#   draw/build.sh --install [DIR] 作って DIR へ入れる(既定: PATH にある kiri の隣。'drawprg' の既定 kiri-draw が見つかる所)
set -e
cd "$(dirname "$0")"
swiftc -O -swift-version 5 -framework Cocoa main.swift -o kiri-draw
echo "built: $(pwd)/kiri-draw"
if [ "$1" = "--install" ]; then
    dir=$2
    if [ -z "$dir" ]; then
        kiri=$(command -v kiri || true)
        dir=${kiri:+$(dirname "$kiri")}
        dir=${dir:-$HOME/.local/bin}
    fi
    mkdir -p "$dir"
    cp kiri-draw "$dir/kiri-draw"
    echo "installed: $dir/kiri-draw"
fi
