//! What becomes of a finished capture: the clipboard, a file, the history.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use chrono::{DateTime, Local};
use gpui::{App, AppContext};
use snipeek_core::annotation::Annotation;
use snipeek_core::{Bitmap, Rect, backdrop, render};
use snipeek_platform::{glow, heic, ocr, pasteboard};
use snipeek_store::{FILE_NAME, FileType, NewShot, Settings};

use crate::app::Snipeek;
use crate::lang::tr;
use crate::{notice, thumbnail};

/// The longest name of a file in bytes. The system takes 255, and a number may follow.
const LONGEST: usize = 200;

/// A capture as it was made, before the marks are drawn into it.
#[derive(Clone)]
pub struct Product {
    pub image: Bitmap,
    pub marks: Vec<Annotation>,
    pub app: String,
    pub title: String,
    /// The whole screen and where in it the image was cut out.
    pub screen: Option<(Bitmap, Rect)>,
    pub on_backdrop: bool,
    /// Whether the history has it already, just as it is.
    pub is_kept: bool,
}

impl Product {
    /// Cuts a selection out of a screen and moves its marks along.
    pub fn cut(screen: &Bitmap, selection: Rect, marks: &[Annotation]) -> Result<Self> {
        let marks = marks
            .iter()
            .cloned()
            .map(|mut mark| {
                mark.rebase(-selection.x, -selection.y);
                mark
            })
            .collect();
        Ok(Self {
            image: screen.crop(selection)?,
            marks,
            app: String::new(),
            title: String::new(),
            screen: Some((screen.clone(), selection)),
            on_backdrop: false,
            is_kept: false,
        })
    }

    pub fn finished(&self, style: &backdrop::Backdrop) -> Result<Bitmap> {
        let image = render::flatten(&self.image, &self.marks)?;
        if self.on_backdrop {
            backdrop::apply(&image, style)
        } else {
            Ok(image)
        }
    }

    /// The name a file of it has, without the ending.
    pub fn name(&self, image: &Bitmap, settings: &Settings) -> String {
        let about = About {
            app: &self.app,
            title: &self.title,
            size: (image.width, image.height),
        };
        name(&settings.file_name, &about, &Local::now())
    }
}

/// What the name of a file can tell.
pub struct About<'a> {
    pub app: &'a str,
    pub title: &'a str,
    pub size: (u32, u32),
}

/// Fills in the places of a name, such as `{date}`, and leaves out what files cannot be called.
pub fn name(pattern: &str, about: &About, now: &DateTime<Local>) -> String {
    let (width, height) = about.size;
    let mut rest = pattern;
    let mut name = String::new();
    while let Some(start) = rest.find('{') {
        name.push_str(&rest[..start]);
        rest = &rest[start..];
        let end = rest.find('}').map_or(rest.len(), |end| end + 1);
        match &rest[..end] {
            "{date}" => name.push_str(&now.format("%Y-%m-%d").to_string()),
            "{time}" => name.push_str(&now.format("%H.%M.%S").to_string()),
            "{app}" => name.push_str(about.app),
            "{title}" => name.push_str(about.title),
            "{width}" => name.push_str(&width.to_string()),
            "{height}" => name.push_str(&height.to_string()),
            other => name.push_str(other),
        }
        rest = &rest[end..];
    }
    name.push_str(rest);
    let name: String = name
        .chars()
        .filter(|letter| !letter.is_control())
        .map(|letter| if "/:".contains(letter) { '-' } else { letter })
        .collect();
    // What was not known leaves two spaces behind.
    let mut name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut end = LONGEST.min(name.len());
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    name.truncate(end);
    match name.trim_start_matches('.').trim() {
        "" => "Snipeek".into(),
        name => name.into(),
    }
}

pub fn copy(product: Product, cx: &mut App) {
    let then = |product: Product, image, cx: &mut App| {
        if Snipeek::get(cx).settings.show_thumbnail {
            thumbnail::show(product.clone(), image, None, cx);
        } else {
            notice::show(tr("已复制", "Copied"), cx);
        }
        keep(product, cx);
    };
    copy_and(product, then, cx);
}

/// Copies a picture that stays in sight.
pub fn copy_pin(product: Product, cx: &mut App) {
    let then = |product, _, cx: &mut App| {
        notice::show(tr("已复制", "Copied"), cx);
        keep(product, cx);
    };
    copy_and(product, then, cx);
}

/// Copies a capture that is in the history already.
pub fn copy_again(product: Product, cx: &mut App) {
    let then = |_, _, cx: &mut App| notice::show(tr("已复制", "Copied"), cx);
    copy_and(product, then, cx);
}

fn copy_and(
    product: Product,
    then: impl FnOnce(Product, Bitmap, &mut App) + 'static,
    cx: &mut App,
) {
    let style = Snipeek::get(cx).settings.backdrop;
    cx.spawn(async move |cx| {
        let work = product.clone();
        let made = cx
            .background_spawn(async move {
                let image = work.finished(&style)?;
                anyhow::Ok((image.to_png()?, image))
            })
            .await;
        cx.update(|cx| {
            let copied = made.and_then(|(png, image)| {
                pasteboard::copy_png(&png)?;
                Ok(image)
            });
            match copied {
                Ok(image) => then(product, image, cx),
                Err(error) => failed(tr("未能复制图片", "Couldn’t copy the image"), &error, cx),
            }
        });
    })
    .detach();
}

pub fn save(product: Product, cx: &mut App) {
    let then = |product: Product, image: Bitmap, path: PathBuf, cx: &mut App| {
        let settings = &Snipeek::get(cx).settings;
        let has_light = settings.hdr && image.glow.is_some();
        if settings.show_thumbnail {
            thumbnail::show(product.clone(), image, Some(path), cx);
        } else {
            notice::show_file(saved_label(has_light), path, cx);
        }
        remember(product, cx);
    };
    save_and(product, None, then, cx);
}

/// Saves a capture that is in the history already, or a picture that stays in sight.
pub fn save_again(product: Product, cx: &mut App) {
    save_and(
        product,
        None,
        |_, image, path, cx| saved(&image, path, cx),
        cx,
    );
}

/// Saves a picture that stays in sight and is not in the history yet.
pub fn save_pin(product: Product, cx: &mut App) {
    let then = |product, image: Bitmap, path, cx: &mut App| {
        saved(&image, path, cx);
        remember(product, cx);
    };
    save_and(product, None, then, cx);
}

/// What is said of a file, with or without the light above white.
pub fn saved_label(has_light: bool) -> &'static str {
    match has_light {
        true => tr("已保存，含 HDR", "Saved with HDR"),
        false => tr("已保存", "Saved"),
    }
}

fn saved(image: &Bitmap, path: PathBuf, cx: &mut App) {
    let has_light = Snipeek::get(cx).settings.hdr && image.glow.is_some();
    notice::show_file(saved_label(has_light), path, cx);
}

/// Asks where to save a capture and what to call it. The end of the name says of which type it is.
pub fn save_as(product: Product, cx: &mut App) {
    let settings = &Snipeek::get(cx).settings;
    let folder = settings.save_folder.clone();
    let name = product.name(&product.image, settings);
    let name = format!("{name}.{}", settings.file_type.extension());
    // The panel opens in a folder that is there.
    let _ = std::fs::create_dir_all(&folder);
    cx.activate(true);
    let chosen = cx.prompt_for_new_path(&folder, Some(&name));
    cx.spawn(async move |cx| {
        let chosen = chosen.await;
        cx.update(|cx| match chosen {
            Ok(Ok(Some(path))) => {
                let then = |product, image: Bitmap, path: PathBuf, cx: &mut App| {
                    let can = FileType::of(&path).is_some_and(FileType::has_light);
                    saved(&if can { image } else { image.with_glow(None) }, path, cx);
                    remember(product, cx);
                };
                save_and(product, Some(path), then, cx);
            }
            Ok(Err(error)) => failed(tr("未能保存图片", "Couldn’t save the image"), &error, cx),
            Ok(Ok(None)) | Err(_) => {}
        });
    })
    .detach();
}

fn save_and(
    product: Product,
    path: Option<PathBuf>,
    then: impl FnOnce(Product, Bitmap, PathBuf, &mut App) + 'static,
    cx: &mut App,
) {
    let settings = Snipeek::get(cx).settings.clone();
    cx.spawn(async move |cx| {
        let work = product.clone();
        let saved = cx
            .background_spawn(async move {
                let image = work.finished(&settings.backdrop)?;
                let path = match path {
                    Some(path) => write_to(path, &image, &settings)?,
                    None => write_all(&work, &image, &settings)?,
                };
                anyhow::Ok((image, path))
            })
            .await;
        cx.update(|cx| match saved {
            Ok((image, path)) => then(product, image, path, cx),
            Err(error) => failed(tr("未能保存图片", "Couldn’t save the image"), &error, cx),
        });
    })
    .detach();
}

/// Writes the finished image of a capture where the user wants them, and beside it one that shows
/// its light if that is wanted and the first one cannot.
fn write_all(product: &Product, image: &Bitmap, settings: &Settings) -> Result<PathBuf> {
    let path = write(product, image, &settings.save_folder, settings)?;
    if settings.hdr && image.glow.is_some() && !settings.file_type.has_light() {
        let kind = FileType::Heic;
        let name = path.file_stem().context("the file has no name")?;
        let beside = free_path(
            &settings.save_folder,
            &name.to_string_lossy(),
            kind.extension(),
        )?;
        std::fs::write(&beside, encode(image, kind, settings)?)
            .with_context(|| format!("cannot write {}", beside.display()))?;
    }
    Ok(path)
}

/// Writes the finished image of a capture into a folder.
pub fn write(
    product: &Product,
    image: &Bitmap,
    folder: &Path,
    settings: &Settings,
) -> Result<PathBuf> {
    let kind = settings.file_type;
    let bytes = encode(image, kind, settings)?;
    let name = product.name(image, settings);
    let path = free_path(folder, &name, kind.extension())?;
    std::fs::write(&path, bytes).with_context(|| format!("cannot write {}", path.display()))?;
    Ok(path)
}

/// Writes an image to a file that was asked for by name.
fn write_to(mut path: PathBuf, image: &Bitmap, settings: &Settings) -> Result<PathBuf> {
    let kind = FileType::of(&path).unwrap_or_else(|| {
        // The name may have points in it, so the ending is added and not put in its place.
        let mut whole = path.clone().into_os_string();
        whole.push(format!(".{}", settings.file_type.extension()));
        path = whole.into();
        settings.file_type
    });
    let bytes = encode(image, kind, settings)?;
    std::fs::write(&path, bytes).with_context(|| format!("cannot write {}", path.display()))?;
    Ok(path)
}

fn encode(image: &Bitmap, kind: FileType, settings: &Settings) -> Result<Vec<u8>> {
    let quality = settings.quality;
    let has_light = settings.hdr && image.glow.is_some();
    match kind {
        FileType::Jpeg if has_light => glow::encode(image, glow::Kind::Jpeg, quality),
        FileType::Heic if has_light => glow::encode(image, glow::Kind::Heic, quality),
        FileType::Png => image.to_png(),
        FileType::Jpeg => image.to_jpeg(quality),
        FileType::Webp => image.to_webp(),
        FileType::Heic => heic::encode(image, quality),
    }
}

/// Adds a capture that was copied or pinned to the history, and saves a file of it when that is
/// asked for in the settings.
pub fn keep(product: Product, cx: &mut App) {
    if product.is_kept {
        return;
    }
    let settings = Snipeek::get(cx).settings.clone();
    if settings.save_all {
        let work = product.clone();
        cx.spawn(async move |cx| {
            let saved = cx
                .background_spawn(async move {
                    let image = work.finished(&settings.backdrop)?;
                    write_all(&work, &image, &settings)
                })
                .await;
            if let Err(error) = saved {
                let what = tr("未能自动保存图片", "Couldn’t save the image");
                cx.update(|cx| failed(what, &error, cx));
            }
        })
        .detach();
    }
    remember(product, cx);
}

/// Adds a capture to the history and reads its text for the search.
fn remember(product: Product, cx: &mut App) {
    if product.is_kept {
        return;
    }
    let history = Snipeek::get(cx).history.clone();
    cx.spawn(async move |cx| {
        let added = cx
            .background_spawn(async move {
                let id = history.lock().unwrap().add(&NewShot {
                    image: &product.image,
                    marks: &product.marks,
                    app: &product.app,
                    title: &product.title,
                    screen: product
                        .screen
                        .as_ref()
                        .map(|(screen, area)| (screen, *area)),
                    created_at: chrono::Utc::now().timestamp(),
                })?;
                // Without its text a capture is still worth keeping.
                if let Ok(lines) = ocr::recognize(&product.image) {
                    history.lock().unwrap().set_lines(id, &lines)?;
                }
                anyhow::Ok(())
            })
            .await;
        cx.update(|cx| match added {
            Ok(()) => crate::app::history_changed(cx),
            Err(error) => failed(
                tr("未能存入历史记录", "Couldn’t add to history"),
                &error,
                cx,
            ),
        });
    })
    .detach();
}

/// A path for a new file, with a number when there is one of that name already.
pub fn free_path(folder: &Path, name: &str, extension: &str) -> Result<PathBuf> {
    std::fs::create_dir_all(folder).with_context(|| format!("cannot use {}", folder.display()))?;
    let path = (1..)
        .map(|n| match n {
            1 => folder.join(format!("{name}.{extension}")),
            _ => folder.join(format!("{name} {n}.{extension}")),
        })
        .find(|path| !path.exists());
    path.context("there is no free name")
}

/// The name of a recording, which tells less than that of a capture.
pub fn recording_name(size: (u32, u32), settings: &Settings) -> String {
    let about = About {
        app: "",
        title: "",
        size,
    };
    let now = Local::now();
    match name(&settings.file_name, &about, &now) {
        // A name of nothing but the app or the title.
        plain if plain == "Snipeek" => name(FILE_NAME, &about, &now),
        name => name,
    }
}

pub fn failed(what: &str, error: &anyhow::Error, cx: &mut App) {
    eprintln!("{what}: {error:#}");
    notice::show(
        tr(format!("{what}，请稍后再试"), format!("{what}. Try again.")),
        cx,
    );
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;

    #[test]
    fn names_tell_what_was_captured_and_when() {
        let now = Local.with_ymd_and_hms(2026, 3, 9, 8, 5, 7).unwrap();
        let about = About {
            app: "Safari",
            title: "a/b: c",
            size: (640, 480),
        };
        let name = |pattern: &str| super::name(pattern, &about, &now);
        assert_eq!(name(FILE_NAME), "Snipeek 2026-03-09 08.05.07");
        assert_eq!(name("{app} {title}"), "Safari a-b- c");
        assert_eq!(name("{width}x{height}"), "640x480");
        assert_eq!(name("{what} {"), "{what} {");
        assert_eq!(name("../x"), "-x");
        let nothing = About {
            app: "",
            title: "",
            size: (1, 1),
        };
        let name = |pattern: &str| super::name(pattern, &nothing, &now);
        assert_eq!(name("{app} at {date}"), "at 2026-03-09");
        assert_eq!(name("{app}"), "Snipeek");
        assert!(name(&"长".repeat(300)).len() <= LONGEST);
    }

    #[test]
    fn a_picture_with_light_has_it_in_its_file_or_in_one_beside_it() {
        let folder = std::env::temp_dir().join(format!("snipeek-light-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let white = Bitmap::new(16, 16, 2., vec![255; 1024]).unwrap();
        let light = snipeek_core::glow::Glow::new(white.clone(), 2.).unwrap();
        let image = white.clone().with_glow(Some(light));
        let whole = Rect::new(0., 0., 16., 16.);
        let product = Product::cut(&image, whole, &[]).unwrap();
        let mut settings = Settings {
            save_folder: folder.clone(),
            file_name: "a".into(),
            hdr: true,
            ..Settings::default()
        };
        let made = |image: &Bitmap, settings: &Settings| {
            write_all(&product, image, settings).unwrap();
            let files = std::fs::read_dir(&folder).unwrap().flatten();
            let names = files.map(|file| file.file_name().into_string().unwrap());
            let mut names: Vec<String> = names.collect();
            names.sort();
            std::fs::remove_dir_all(&folder).unwrap();
            names
        };
        assert_eq!(made(&image, &settings), ["a.heic", "a.png"]);
        assert_eq!(made(&white, &settings), ["a.png"]);
        settings.file_type = FileType::Jpeg;
        assert_eq!(made(&image, &settings), ["a.jpg"]);
        let size = |settings: &Settings| encode(&image, FileType::Jpeg, settings).unwrap().len();
        let with_light = size(&settings);
        settings.hdr = false;
        assert!(size(&settings) < with_light);
        settings.file_type = FileType::Png;
        assert_eq!(made(&image, &settings), ["a.png"]);
    }

    #[test]
    fn files_are_of_the_type_their_name_ends_with() {
        let folder = std::env::temp_dir().join(format!("snipeek-output-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let image = Bitmap::new(8, 8, 2., vec![200; 256]).unwrap();
        let settings = Settings::default();
        let start = |name: &str| {
            let path = write_to(folder.join(name), &image, &settings).unwrap();
            let bytes = std::fs::read(&path).unwrap();
            (path.file_name().unwrap().to_owned(), bytes[..12].to_vec())
        };
        assert_eq!(start("a.jpg").1[..3], [0xff, 0xd8, 0xff]);
        assert_eq!(&start("a.webp").1[8..12], b"WEBP");
        assert_eq!(&start("a.HEIC").1[4..8], b"ftyp");
        let (name, bytes) = start("v1.2 of it");
        assert_eq!(name, "v1.2 of it.png");
        assert_eq!(&bytes[1..4], b"PNG");
        assert_eq!(
            free_path(&folder, "a", "jpg").unwrap(),
            folder.join("a 2.jpg")
        );
        let _ = std::fs::remove_dir_all(&folder);
    }
}
