//! Runs against the real system. Tests that need screen recording pass without it, and say so.
#![cfg(target_os = "macos")]

use std::time::Duration;

use snipeek_core::annotation::{Annotation, Shape, Style};
use snipeek_core::text::Font;
use snipeek_core::{Bitmap, Point, Rect, ocr, render};
use snipeek_platform::{capture, color, elements, input, record, video};

fn page(lines: &[&str]) -> Bitmap {
    let base = Bitmap::new(900, 400, 2., vec![255; 900 * 400 * 4]).unwrap();
    let style = Style {
        color: [20, 20, 20, 255],
        width: 2.,
        ..Style::default()
    };
    let items: Vec<Annotation> = lines
        .iter()
        .enumerate()
        .map(|(index, text)| {
            let at = Point::new(40., 40. + index as f32 * 90.);
            let shape = Shape::Text {
                at,
                text: (*text).into(),
                size: 40.,
                background: false,
                font: Font::default(),
            };
            Annotation {
                id: index as u64,
                shape,
                style,
            }
        })
        .collect();
    render::flatten(&base, &items).unwrap()
}

#[test]
fn chinese_and_english_text_is_read_in_place() {
    let image = page(&["截图工具 Snipeek", "Call 13800138000 now"]);
    let start = std::time::Instant::now();
    let lines = snipeek_platform::ocr::recognize(&image).unwrap();
    println!(
        "read in {:?}: {:?}",
        start.elapsed(),
        ocr::full_text(&lines)
    );
    assert_eq!(lines.len(), 2);
    assert!(lines[0].text.contains("截图工具"), "{:?}", lines[0].text);
    let first = lines[0].units[0].rect;
    assert!(Rect::new(20., 30., 70., 80.).contains(Point::new(first.x + 20., first.y + 20.)));
    let hidden = ocr::sensitive_rects(&lines);
    println!("private part at {hidden:?}");
    assert_eq!(hidden.len(), 1);
    assert!(hidden[0].x > 90. && hidden[0].right() < 480.);
}

#[test]
fn private_parts_next_to_chinese_are_found() {
    let image = page(&[
        "收件人电话 13812345678，请送到。",
        "Write to hello@example.com",
    ]);
    let lines = snipeek_platform::ocr::recognize(&image).unwrap();
    let hidden = ocr::sensitive_rects(&lines);
    assert_eq!(hidden.len(), 2, "{:?}", ocr::full_text(&lines));
}

#[test]
fn codes_are_found_and_read_in_place() {
    let picture = Bitmap::decode(include_bytes!("codes.png"), 2.).unwrap();
    let codes = snipeek_platform::codes::find(&picture).unwrap();
    let texts: Vec<_> = codes.iter().map(|code| code.text.as_str()).collect();
    assert_eq!(
        texts,
        ["https://example.com/snipeek?from=code", "你好，Snipeek"]
    );
    // The first one is drawn from 30, 33 on and 217 wide.
    let place = codes[0].rect;
    let off = [
        place.x - 30.,
        place.y - 33.,
        place.right() - 247.,
        place.bottom() - 250.,
    ];
    assert!(off.iter().all(|off| off.abs() < 12.), "{place:?}");
    // Plain paper has none.
    snipeek_platform::codes::prepare().unwrap();
    let half = picture.crop(Rect::new(0., 0., 120., 280.)).unwrap();
    assert_eq!(snipeek_platform::codes::find(&half).unwrap(), []);
}

#[test]
fn small_text_on_a_full_screen_is_read_right() {
    let base = Bitmap::new(3472, 2266, 2., vec![255; 3472 * 2266 * 4]).unwrap();
    let style = Style {
        color: [20, 20, 20, 255],
        width: 2.,
        ..Style::default()
    };
    let text = "打开设置，检查快捷键 passed 45 of 45 checks";
    // The second column lies across the middle of the display, where tiles meet.
    let items: Vec<Annotation> = (0..100)
        .map(|index| Annotation {
            id: index,
            shape: Shape::Text {
                at: Point::new(100. + (index % 2) as f32 * 1400., (index / 2) as f32 * 44.),
                text: text.into(),
                size: 18.,
                background: false,
                font: Font::default(),
            },
            style,
        })
        .collect();
    let lines = snipeek_platform::ocr::recognize(&render::flatten(&base, &items).unwrap()).unwrap();
    let plain = |text: &str| text.replace(char::is_whitespace, "").replace(',', "，");
    let right = lines.iter().filter(|line| plain(&line.text) == plain(text));
    let right = right.count();
    let some: Vec<_> = lines
        .iter()
        .take(6)
        .map(|line| (&line.text, line.rect))
        .collect();
    assert!(
        right >= 90,
        "{right} of {} lines, such as {some:?}",
        lines.len()
    );
}

#[test]
fn display_colors_become_srgb() {
    let plain = Bitmap::new(1, 1, 1., vec![1, 2, 3, 255]).unwrap();
    assert_eq!(
        color::ToSrgb::new(&plain).convert([12, 200, 99, 255]),
        [12, 200, 99]
    );
    if capture::has_permission() {
        let shot = capture::displays(Default::default())
            .unwrap()
            .remove(0)
            .image;
        let convert = color::ToSrgb::new(&shot);
        println!(
            "display red is sRGB {:?}",
            convert.convert([255, 0, 0, 255])
        );
        assert_eq!(convert.convert([255; 4]), [255; 3]);
        assert_eq!(convert.convert([0, 0, 0, 255]), [0; 3]);
    }
}

#[test]
fn display_colors_stay_with_hdr() {
    if !capture::has_permission() {
        return println!("skipped: screen recording is not allowed");
    }
    let take = |hdr| {
        let start = std::time::Instant::now();
        let options = capture::Options {
            pointer: false,
            hdr,
        };
        let image = capture::displays(options).unwrap().remove(0).image;
        println!("hdr {hdr}: {:?}", start.elapsed());
        image
    };
    let (plain, bright) = (take(false), take(true));
    assert_eq!((plain.width, plain.height), (bright.width, bright.height));
    assert_eq!(plain.icc.as_deref(), bright.icc.as_deref());
    println!("light: {:?}", bright.glow.as_ref().map(|glow| glow.stops));
    // Much can move on a screen in between, but not all of it.
    let pixels = plain.pixels.as_chunks::<4>().0.iter();
    let same = pixels.zip(bright.pixels.as_chunks::<4>().0);
    let same = same.filter(|(a, b)| a == b).count();
    assert!(same * 4 > plain.pixels.len() / 4, "{same} pixels");
}

#[test]
fn scrolling_does_not_take_the_mouse_away() {
    // The page under the mouse of whoever works here is not for tests to scroll.
    if std::env::var_os("CI").is_none() || !elements::has_permission() {
        return println!("skipped: only where nobody works, with accessibility access");
    }
    let wait = || std::thread::sleep(Duration::from_millis(100));
    let is_at = |to: Point| {
        let at = input::mouse();
        assert!(
            (at.x - to.x).abs() < 2. && (at.y - to.y).abs() < 2.,
            "{at:?}"
        );
    };
    for to in [Point::new(300., 300.), Point::new(420., 360.)] {
        input::move_mouse(to);
        wait();
        is_at(to);
        input::scroll(40);
        wait();
        is_at(to);
    }
}

#[test]
fn a_recording_becomes_a_video_and_a_gif() {
    if !capture::has_permission() {
        return println!("skipped: screen recording is not allowed");
    }
    let folder = std::env::temp_dir().join(format!("snipeek-test-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let (clip, gif) = (folder.join("clip.mp4"), folder.join("clip.gif"));
    let mut recording = record::start(record::Options {
        display_id: capture::displays(Default::default()).unwrap()[0].display_id,
        area: Rect::new(10., 60., 161., 90.),
        hidden_windows: Vec::new(),
        frames_per_second: 30,
        sharp: true,
        system_audio: false,
        microphone: false,
        show_cursor: true,
        show_clicks: true,
        path: clip.clone(),
    })
    .unwrap();
    std::thread::sleep(Duration::from_millis(900));
    recording.pause().unwrap();
    let before = recording.seconds();
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(recording.seconds(), before);
    recording.resume().unwrap();
    std::thread::sleep(Duration::from_millis(900));
    println!("recorded {before:.2}s, then {:.2}s", recording.seconds());
    assert_eq!(recording.stop().unwrap(), clip);
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);
    let mut last = 0.;
    video::to_gif(&clip, &gif, 10, 160, |done| last = done).unwrap();
    let size = |path| std::fs::metadata(path).unwrap().len();
    println!("video {} bytes, gif {} bytes", size(&clip), size(&gif));
    let mut options = gif::DecodeOptions::new();
    options.set_color_output(gif::ColorOutput::RGBA);
    let mut decoder = options
        .read_info(std::fs::File::open(&gif).unwrap())
        .unwrap();
    println!("gif is {}x{}", decoder.width(), decoder.height());
    assert!(decoder.width() <= 160 && decoder.height() > 50);
    assert!(decoder.read_next_frame().unwrap().is_some());
    assert_eq!(last, 1.);
    std::fs::remove_dir_all(&folder).unwrap();
}
