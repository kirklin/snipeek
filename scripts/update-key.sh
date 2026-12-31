#!/bin/sh
# 生成更新用的签名密钥，只需运行一次。私钥存入钥匙串，公钥写入 assets/Info.plist。
set -e
cd "$(dirname "$0")/.."

name=snipeek-update-key
# 已有的私钥不能替换，否则已安装的 Snipeek 无法再更新。
if security find-generic-password -s "$name" >/dev/null 2>&1; then
	echo "钥匙串中已有 $name" >&2
	exit 1
fi
swift scripts/sign.swift new | {
	read -r secret
	read -r public
	# 经由标准输入，私钥不会出现在进程列表中。
	printf 'add-generic-password -s %s -a snipeek -w %s\n' "$name" "$secret" | security -i
	sed -i '' "/SnipeekUpdateKey/{n;s|<string>.*</string>|<string>$public</string>|;}" assets/Info.plist
	echo "公钥 $public"
}
