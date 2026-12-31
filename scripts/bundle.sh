#!/bin/sh
# 构建 target/Snipeek.app。
set -e
cd "$(dirname "$0")/.."

# 程序中不留下本机的路径。
RUSTFLAGS="--remap-path-prefix=$HOME=~ --remap-path-prefix=$PWD=snipeek" cargo build --release --locked
app=target/Snipeek.app
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp target/release/snipeek "$app/Contents/MacOS/snipeek"
cp assets/Snipeek.icns "$app/Contents/Resources/Snipeek.icns"
cp LICENSE "$app/Contents/Resources/LICENSE"
python3 scripts/licenses.py "$app/Contents/Resources/Licenses.txt"
sed "s/VERSION/$version/" assets/Info.plist > "$app/Contents/Info.plist"

# 没有开发者证书时，系统按程序内容记住权限，每次构建后都要重新开启。
# 固定签名要求，让系统只按标识符辨认 Snipeek。
codesign --force --sign - --identifier com.kirklin.snipeek \
	-r='designated => identifier "com.kirklin.snipeek"' "$app"

# 新版本第一次识别文字时，系统要花十几秒准备，放在这里完成。
"$app/Contents/MacOS/snipeek" --prepare
echo "$app"
