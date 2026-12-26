#!/bin/sh
# 构建安装包 target/Snipeek-<版本>.zip，供 Homebrew 使用。
set -e
cd "$(dirname "$0")/.."

./scripts/bundle.sh
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
package=target/Snipeek-$version.zip
rm -f "$package"
ditto -c -k --norsrc --keepParent target/Snipeek.app "$package"
shasum -a 256 "$package"
