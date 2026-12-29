# 开发说明

## 结构

| 位置 | 内容 |
|-|-|
| `crates/core` | 图片、标注、测量、对比、拼接和取色，不依赖系统接口 |
| `crates/platform` | macOS 系统接口：截屏、录屏、视频剪辑、HEIC、快捷键、文字识别、翻译、剪贴板 |
| `crates/store` | 设置和历史记录 |
| `src` | 界面和应用本身，使用 GPUI |

翻译框架只提供 Swift 接口，因此 `crates/platform/swift` 中有一小段 Swift 代码，由 `build.rs` 编译。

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
| `captures/` | 截图原图，最近 50 次另存整个屏幕 |
| `pins/` | 当前的贴图 |

标注和原图分开保存，因此历史记录中的标注仍可修改。

## 签名

没有开发者证书时使用临时签名。`scripts/bundle.sh` 固定了签名要求，使重新构建后不必再次开启权限。

## 检查和发布

推送到 `main` 后，GitHub Actions 会在 macOS 15 上检查格式和代码并运行测试，只改文档时不运行。

最低支持 macOS 15，由 `.cargo/config.toml` 和 `assets/Info.plist` 指定。使用更新的系统接口前，先判断系统版本。安装包在 macOS 26 上构建，发布前会在 macOS 15 上运行一次。

发布新版本时，先更改 `Cargo.toml` 中的版本号并提交，再推送同名标签，安装包会放进仓库的 Releases：

```bash
git tag v0.1.0
git push origin v0.1.0
```

不发布也可以构建安装包：在 Actions 页面手动运行 Release，安装包随这次运行保留 14 天。

仓库私有，只有能访问仓库的账号可以下载。安装包没有经过 Apple 公证，用浏览器下载后系统会拦截，用 `gh` 下载则不会：

```bash
gh release download --repo kirklin/snipeek --pattern '*.zip'
```

## 第三方许可

打包时，`scripts/licenses.py` 会把用到的第三方代码和许可证写入 `Snipeek.app/Contents/Resources/Licenses.txt`。没有写明许可证的依赖会使打包失败。
