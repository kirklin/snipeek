#!/bin/sh
# 检查并签名安装包，在旁边生成 newest，供已安装的 Snipeek 更新。用法：sign-release.sh <安装包>
# 由 GitHub Actions 运行，私钥取自环境变量 SNIPEEK_UPDATE_SECRET。
set -e
cd "$(dirname "$0")/.."

stop() {
	echo "$1" >&2
	exit 1
}
read_plist() {
	plutil -extract "$2" raw "$1"
}
[ -n "$1" ] || stop "用法：sign-release.sh <安装包>"
[ -n "$SNIPEEK_UPDATE_SECRET" ] || stop "没有私钥，已安装的 Snipeek 会无法更新到这个版本"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
feed=$(read_plist assets/Info.plist SnipeekUpdateFeed)
key=$(read_plist assets/Info.plist SnipeekUpdateKey)

folder=$(mktemp -d)
trap 'rm -rf "$folder"' EXIT
ditto -x -k "$1" "$folder"
app=$folder/Snipeek.app
codesign --verify --deep --strict "$app"

# 装上这个版本后，还要能继续更新。
plist=$app/Contents/Info.plist
[ "$(read_plist "$plist" CFBundleShortVersionString)" = "$version" ] || stop "安装包不是 $version"
[ "$(read_plist "$plist" SnipeekUpdateFeed)" = "$feed" ] || stop "安装包中的更新地址不同"
[ "$(read_plist "$plist" SnipeekUpdateKey)" = "$key" ] || stop "安装包中的公钥不同"

swift scripts/sign.swift sign "$1" "$version" "$(read_plist "$plist" LSMinimumSystemVersion)" "$key"
