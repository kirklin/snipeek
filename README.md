# Snipeek

English | [简体中文](README.zh-CN.md)

Capture, pin, annotate and measure anything on the screen of your Mac.

![Where a capture goes](docs/images/flow.svg)

## Features

- **Capture**: Finds windows and the elements in them. Enter a size, lock the ratio or set a delay. Saves PNG, WebP, JPEG and HEIC, and can keep HDR highlights.
- **Pin**: Images, text and colors stay on the screen. Zoom, rotate, fade or click through them. They are back after a restart.
- **Annotate**: Twelve tools with colors, fonts, widths and line styles. Select several at once, align them and change their order.
- **Measure**: Shows spacing and sizes as you move, picks colors, checks contrast, and marks where a pinned design differs from what is below it.
- **Translate the screen**: Translations cover the original text and keep its layout. Copy, pin or annotate the result.
- **Recognize text**: Select and translate the text in a picture. Phone numbers, keys and other private details are redacted in one click.
- **Read QR codes**: Shows what a code in the selection says, to copy or to open.
- **History**: Step back through captures or search the text in them, and get the screen and the selection of that moment back to edit.
- **Scrolling captures and recordings**: Joins long pages automatically. Recordings can be paused, trimmed and turned into GIFs.

Text recognition and translation run on your Mac. Nothing you capture is uploaded.

## Getting started

Requires macOS 15 or later on a Mac with Apple silicon.

1. Download `Snipeek-<version>.zip` from the [latest release](https://github.com/kirklin/snipeek/releases/latest), unpack it and move Snipeek to the Applications folder.
2. Open Snipeek. It is not notarized by Apple, so macOS blocks it the first time. Go to **System Settings > Privacy & Security** and click **Open Anyway**.
3. Allow screen recording when asked. Snipeek runs in the menu bar, and `F1` captures the screen.

Snipeek looks for a new version once a day and installs it when you quit. You can turn this off in **Settings > About**.

To build it yourself, you need Xcode 26 and Rust 1.100:

```bash
./scripts/bundle.sh
open target/Snipeek.app
```

## Documentation

The app is in English and Chinese. The documentation is in Chinese for now.

- [User guide](docs/usage.md): shortcuts and everything you can do
- [Development](docs/development.md): structure, tests and packages

## License

[GPL-3.0](LICENSE)
