#!/bin/sh
# 公开发布当前版本。取 GitHub Actions 构建的安装包，签名后放进公开的仓库，已安装的 Snipeek 会从那里更新。
set -e
cd "$(dirname "$0")/.."

stop() {
	echo "$1" >&2
	exit 1
}
read_plist() {
	plutil -extract "$2" raw "$1"
}
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
feed=$(read_plist assets/Info.plist SnipeekUpdateFeed)
key=$(read_plist assets/Info.plist SnipeekUpdateKey)
repository=$(echo "$feed" | sed -n 's|^https://github.com/\([^/]*/[^/]*\)/releases/latest/download/newest$|\1|p')
[ -n "$repository" ] || stop "assets/Info.plist 中没有更新地址"
[ -n "$key" ] || stop "assets/Info.plist 中没有公钥，请先运行 scripts/update-key.sh"

folder=$(mktemp -d)
trap 'rm -rf "$folder"' EXIT
gh release download "v$version" --repo kirklin/snipeek --pattern '*.zip' --dir "$folder"
package=$folder/Snipeek-$version.zip
ditto -x -k "$package" "$folder/unpacked"
app=$folder/unpacked/Snipeek.app
codesign --verify --deep --strict "$app"

# 装上这个版本后，还要能继续更新。
plist=$app/Contents/Info.plist
[ "$(read_plist "$plist" CFBundleShortVersionString)" = "$version" ] || stop "安装包不是 $version"
[ "$(read_plist "$plist" SnipeekUpdateFeed)" = "$feed" ] || stop "安装包中的更新地址不同"
[ "$(read_plist "$plist" SnipeekUpdateKey)" = "$key" ] || stop "安装包中的公钥不同"

system=$(read_plist "$plist" LSMinimumSystemVersion)
SNIPEEK_UPDATE_SECRET=$(security find-generic-password -s snipeek-update-key -w)
export SNIPEEK_UPDATE_SECRET
swift scripts/sign.swift sign "$package" "$version" "$system" "$key"
unset SNIPEEK_UPDATE_SECRET
gh release create "v$version" "$package" "$folder/newest" --repo "$repository" --title "Snipeek $version" --notes ""
