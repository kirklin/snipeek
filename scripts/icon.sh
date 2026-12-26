#!/bin/sh
# 按标志的公式重新生成 assets/Snipeek.icns。
set -e
cd "$(dirname "$0")/.."
cargo run --quiet --example icon -- target/Snipeek.iconset
iconutil --convert icns --output assets/Snipeek.icns target/Snipeek.iconset
