# 开发说明

## 结构

| 位置 | 内容 |
|-|-|
| `crates/core` | 图片、标注、测量、对比、拼接和取色，不依赖系统接口 |
| `crates/platform` | macOS 系统接口：截屏、录屏、视频剪辑、HEIC、HDR、快捷键、文字识别、翻译、剪贴板、更新 |
| `crates/store` | 设置和历史记录 |
| `src` | 界面和应用本身，使用 GPUI |

翻译和验证签名的框架只提供 Swift 接口，因此 `crates/platform/swift` 中有少量 Swift 代码，由 `build.rs` 编译。

## 命令

```bash
cargo run                      # 运行
cargo run -- --run capture     # 运行后立即截图
cargo test --workspace         # 测试
cargo clippy --workspace --all-targets
./scripts/bundle.sh            # 生成 target/Snipeek.app
./scripts/release.sh           # 生成安装包 target/Snipeek-<版本>.zip
./scripts/icon.sh              # 重新生成图标
```

`crates/platform` 的测试会截屏和录屏一秒，运行测试的终端需要有录屏权限。文字识别在新构建的程序中首次运行时，系统需要十几秒准备，`scripts/bundle.sh` 会在打包时完成。

## 试跑界面

`examples/trial.rs` 在一张虚构的屏幕上按脚本操作界面并保存画面，不会拍到真实屏幕，复制的内容放在单独的剪贴板中。例外是 `record`，它会录下试跑窗口所在的屏幕区域。

```bash
SNIPEEK_HOME=/tmp/snipeek cargo run --example trial -- script.txt pictures
```

```text
open capture
down 90 215
drag 640 440
up 640 440
key r
shot selected.png
```

多个脚本请依次运行，同时运行时系统截屏会超时。被其他窗口盖住的窗口不会重画。

## 数据位置

默认为 `~/Library/Application Support/Snipeek`，可用环境变量 `SNIPEEK_HOME` 更改。

| 文件 | 内容 |
|-|-|
| `settings.json` | 设置 |
| `history.db` | 截图信息和识别出的文字 |
| `captures/` | 截图原图，最近 50 次另存整个屏幕。HDR 高光存在 PNG 的 `glOW` 块中，其他程序会忽略 |
| `pins/` | 当前的贴图 |
| `update/` | 已下载、还没有更新的新版本 |

标注和原图分开保存，因此历史记录中的标注仍可修改。

## 接管系统截图键

macOS 没有公开的方法关闭系统快捷键。`crates/platform/src/system_keys.rs` 在运行时查找 `CGSSetSymbolicHotKeyEnabled`，找不到时不显示这个设置。它只对当前登录会话有效，不改动系统设置，注销后自动恢复。使用了非公开接口，因此不能上架 App Store。

接管期间有一个等待中的 `sh` 进程。Snipeek 以任何方式结束时，包括崩溃和强制退出，它会以 `--give-keys-back` 启动一次 Snipeek，把键还给系统。

## HDR 截图

系统的普通截图会截掉超过白色的亮度。开启 HDR 后，同一时刻再截一张 HDR 图，`crates/platform/src/glow.rs` 从中取出超过白色的部分，作为 `Glow` 附在 `Bitmap` 上。绘制、测量和识别只使用普通图片，裁剪、旋转和翻转时 `Glow` 一起变化。

标注后，只有没有改变的像素保留 `Glow`，马赛克和模糊的范围内全部清除，否则被遮住的内容可能从亮度中透出来。新增会改变像素的操作时，需要用 `Bitmap::lit_like` 处理。

导出时由 Core Image 写成带增益图的 HEIC 或 JPEG。macOS 15 写不出彩色的增益图，也不报错，因此写完要检查，没有时改写单色的。

## 签名

没有开发者证书时使用临时签名。`scripts/bundle.sh` 固定了签名要求，使重新构建后不必再次开启权限。

## 检查和发布

推送到 `main` 后，GitHub Actions 会在 macOS 15 上检查格式和代码并运行测试，只改文档时不运行。

最低支持 macOS 15，由 `.cargo/config.toml` 和 `assets/Info.plist` 指定。使用更新的系统接口前，先判断系统版本。安装包在 macOS 26 上构建，发布前会在 macOS 15 上运行一次。

发布新版本时，先更改各个 `Cargo.toml` 中的版本号并提交，再推送同名标签。GitHub Actions 构建安装包并放进 Releases 的草稿，此时还不会公开：

```bash
git tag v0.1.0
git push origin v0.1.0
```

构建完成后，在保存更新私钥的 Mac 上签名并公开。这一步会检查安装包的版本、更新地址和公钥，公开后已安装的 Snipeek 开始更新：

```bash
./scripts/publish.sh
```

不发布也可以构建安装包：在 Actions 页面手动运行 Release，安装包随这次运行保留 14 天。

安装包没有经过 Apple 公证，用浏览器下载后，第一次打开时系统会拦截。用 `gh` 下载和自动更新则不会：

```bash
gh release download --repo kirklin/snipeek --pattern '*.zip'
```

## 自动更新

更新地址和公钥写在 `assets/Info.plist` 的 `SnipeekUpdateFeed` 和 `SnipeekUpdateKey` 中，其中一项为空时没有更新功能，也不显示相关设置。直接用 `cargo run` 运行时同样没有。

更新地址指向最新一次发布中的 `newest`，安装包和它放在一起。`newest` 的第一行是 Ed25519 签名，其余是被签名的内容：

```json
{
  "digest" : "安装包的 SHA-256",
  "package" : "Snipeek-0.1.7.zip",
  "size" : 7730120,
  "system" : "15.0",
  "version" : "0.1.7"
}
```

Snipeek 启动 10 秒后检查一次，之后每天检查一次。签名、大小、SHA-256、应用标识符和版本号都正确才会安装，先复制到同一磁盘再整体替换，中途失败时保留原来的版本。

签名密钥只生成过一次，私钥在钥匙串中，公钥在 `assets/Info.plist` 中。要发布自己修改的版本时，先更改更新地址，再生成自己的密钥：

```bash
./scripts/update-key.sh
```

私钥要另外备份，丢失后已安装的 Snipeek 无法再自动更新。查看私钥：

```bash
security find-generic-password -s snipeek-update-key -w
```

## 许可证

Snipeek 使用 [GPL-3.0](../LICENSE)，安装包中附有许可证和源代码的地址。

打包时，`scripts/licenses.py` 会把用到的第三方代码和许可证写入 `Snipeek.app/Contents/Resources/Licenses.txt`。没有写明许可证的依赖会使打包失败。
