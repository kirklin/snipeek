#!/bin/sh
# 生成更新用的签名密钥，只需运行一次。私钥存入 GitHub 仓库的 secrets，公钥写入 assets/Info.plist。
set -e
cd "$(dirname "$0")/.."

name=SNIPEEK_UPDATE_SECRET
feed=$(plutil -extract SnipeekUpdateFeed raw assets/Info.plist)
repository=$(echo "$feed" | sed -n 's|^https://github.com/\([^/]*/[^/]*\)/releases/latest/download/newest$|\1|p')
if [ -z "$repository" ]; then
	echo "assets/Info.plist 中没有更新地址" >&2
	exit 1
fi
# 已有的私钥不能替换，否则已安装的 Snipeek 无法再更新。
secrets=$(gh secret list --repo "$repository" --json name --jq '.[].name')
if echo "$secrets" | grep -qx "$name"; then
	echo "$repository 中已有 $name" >&2
	exit 1
fi
swift scripts/sign.swift new | {
	read -r secret
	read -r public
	# 经由标准输入，私钥不会出现在进程列表中，也不会留在这台电脑上。
	printf %s "$secret" | gh secret set "$name" --repo "$repository"
	sed -i '' "/SnipeekUpdateKey/{n;s|<string>.*</string>|<string>$public</string>|;}" assets/Info.plist
	echo "公钥 $public"
}
