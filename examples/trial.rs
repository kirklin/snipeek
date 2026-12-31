//! Runs the app on a made-up screen and drives it with a script, so that it can be looked at
//! without showing or touching what is really on the screen.
//!
//! `cargo run --example trial -- script.txt folder` writes the pictures asked for to `folder`.

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use gpui::{
    AnyWindowHandle, AppContext, AsyncApp, Context, IntoElement, KeyDownEvent, KeyUpEvent,
    Keystroke, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PinchEvent,
    PlatformInput, Render, ScrollDelta, ScrollEvent, Styled, Task, Window, canvas, point, px,
};
use snipeek::app::{self, Snipeek};
use snipeek::output::Product;
use snipeek::overlay::{self, Mode};
use snipeek::preferences;
use snipeek::surface::Surface;
use snipeek::theme::Theme;
use snipeek::update::{self, Ready, Source, State};
use snipeek::{countdown, float, gallery, long, pin, recorder, thumbnail, touch, trim};
use snipeek_core::annotation::{Annotation, Form, Shape, Style, USUAL_SHADE};
use snipeek_core::glow::Glow;
use snipeek_core::ocr::{TextLine, Unit, split_units};
use snipeek_core::text::Font;
use snipeek_core::{Bitmap, Point, Rect, render};
use snipeek_platform::capture::{self, DisplayShot};
use snipeek_platform::front;
use snipeek_platform::hotkeys::Conflict;
use snipeek_platform::input;
use snipeek_platform::panel;
use snipeek_platform::pasteboard;
use snipeek_platform::system_keys;
use snipeek_platform::touch::{Phase, Touch};
use snipeek_platform::windows::WindowInfo;
use snipeek_store::NewShot;

const FRAME: Rect = Rect {
    x: 1735.,
    y: 120.,
    width: 1240.,
    height: 780.,
};

fn main() {
    let mut arguments = std::env::args().skip(1);
    // Those that were taken after all are given back like in the app.
    if std::env::args().nth(1).as_deref() == Some(system_keys::GIVE_BACK) {
        return system_keys::give_back_named(arguments.skip(1));
    }
    let script = std::fs::read_to_string(arguments.next().expect("a script")).unwrap();
    let folder = PathBuf::from(arguments.next().expect("a folder"));
    // What the script copies must not end up on the clipboard of whoever runs it.
    pasteboard::use_own("com.snipeek.trial");
    // Nor must the keys of the Mac do something else meanwhile, unless that is what is tried.
    if std::env::var_os("TRIAL_SYSTEM_KEYS").is_none() {
        system_keys::leave_alone();
    }
    gpui_platform::application().run(move |cx| {
        app::start(cx).unwrap();
        cx.spawn(async move |cx| {
            for (number, line) in script.lines().enumerate() {
                if line.trim().is_empty() || line.starts_with('#') {
                    continue;
                }
                if let Err(error) = step(line, &folder, cx).await {
                    println!("line {}: {line}: {error:#}", number + 1);
                    std::process::exit(1);
                }
            }
            println!("done");
            std::process::exit(0);
        })
        .detach();
    });
}

/// The window the next steps are meant for.
fn target(cx: &mut AsyncApp) -> Result<AnyWindowHandle> {
    cx.update(|cx| {
        let name = std::env::var("TRIAL_TARGET").unwrap_or_default();
        let snipeek = Snipeek::get(cx);
        let window = match name.as_str() {
            "pin" => snipeek.pins.last().map(|(_, pin)| (*pin).into()),
            "history" => snipeek.gallery.map(Into::into),
            "settings" => snipeek.preferences.map(Into::into),
            "notice" => snipeek.notice,
            "recorder" => snipeek.recorder.map(Into::into),
            "long" => cx
                .windows()
                .into_iter()
                .find(|window| window.downcast::<long::LongCapture>().is_some()),
            "last" | "" => match snipeek.overlays.first() {
                Some(overlay) if name.is_empty() => Some((*overlay).into()),
                _ => cx.windows().last().copied(),
            },
            other => bail!("no such target: {other}"),
        };
        window.context("no window is open")
    })
}

async fn step(line: &str, folder: &std::path::Path, cx: &mut AsyncApp) -> Result<()> {
    let mut parts = line.split_whitespace();
    let name = parts.next().unwrap_or_default();
    let rest: Vec<&str> = parts.collect();
    let number = |index: usize| -> Result<f32> {
        Ok(rest.get(index).context("a number is missing")?.parse()?)
    };
    let at = || -> Result<gpui::Point<gpui::Pixels>> { Ok(point(px(number(0)?), px(number(1)?))) };
    let modifiers = Modifiers {
        shift: rest.contains(&"shift"),
        platform: rest.contains(&"cmd"),
        alt: rest.contains(&"alt"),
        ..Default::default()
    };
    let clicks = match () {
        _ if rest.contains(&"triple") => 3,
        _ if rest.contains(&"double") => 2,
        _ => 1,
    };

    let event = match name {
        "open" => {
            let mode = match rest[0] {
                "capture" => Mode::Capture,
                "text" => Mode::Text,
                "translate" => Mode::Translate,
                "measure" => Mode::Measure,
                other => bail!("no such mode: {other}"),
            };
            let shot = DisplayShot {
                display_id: 1,
                frame: FRAME,
                image: page()?,
            };
            cx.update(|cx| overlay::open(mode, vec![shot], windows(), cx));
            None
        }
        // A picture on the screen, or with `pin spotlight` one that is dark around a round part.
        "pin" => {
            let at = Point::new(FRAME.x, FRAME.y + 200.);
            let spotlight = Annotation {
                id: 0,
                shape: Shape::Spotlight {
                    rect: Rect::new(60., 60., 401., 241.),
                    form: Form::Ellipse,
                    shade: USUAL_SHADE,
                },
                style: Style::default(),
            };
            let marks = rest.contains(&"spotlight").then_some(spotlight);
            let marks = marks.into_iter().collect();
            cx.update(|cx| pin::open_at(card().unwrap(), marks, at, cx));
            None
        }
        // What shows after a capture, without anything being copied: `thumbnail` or, for a file
        // that was saved, `thumbnail saved`.
        "thumbnail" => {
            let image = card()?;
            let product = Product {
                image: image.clone(),
                marks: Vec::new(),
                app: "Browser".into(),
                title: "Prices".into(),
                screen: None,
                on_backdrop: false,
                is_kept: false,
            };
            let file = rest.contains(&"saved").then(|| folder.join("saved.png"));
            cx.update(|cx| thumbnail::show(product, image, file, cx));
            None
        }
        // Beside the screen, as everything here, without taking the keyboard.
        "settings" => {
            let page = preferences::Page::ALL[number(0)? as usize];
            cx.update(|cx| {
                preferences::show(page, cx);
                let window = Snipeek::get(cx).preferences.context("no settings")?;
                window.update(cx, |_, window, cx| {
                    let size = window.viewport_size();
                    let (width, height) = (size.width.as_f32(), size.height.as_f32());
                    float::place(window, Rect::new(FRAME.x, FRAME.y, width, height), cx);
                    // A window that is covered is not drawn.
                    let _ = panel::lower_for_typing(window, true);
                })
            })?;
            None
        }
        // Some captures of the made-up screen, as if they had been made before.
        "remember" => {
            let screen = page()?;
            let part = |x: f32, y: f32, width: f32, height: f32| -> Result<_> {
                let area = Rect::new(x * 2., y * 2., width * 2., height * 2.);
                Ok((screen.crop(area)?, Some(area)))
            };
            let shots = [
                (
                    (long_page()?, None),
                    "Browser",
                    "Release notes",
                    "第 1 行，编号 0",
                    400_000,
                ),
                (
                    part(660., 120., 500., 560.)?,
                    "Browser",
                    "Prices",
                    "Prices",
                    90_000,
                ),
                ((card()?, None), "", "", "", 9_000),
                (part(84., 210., 504., 120.)?, "微信", "", "本月 128 单", 700),
                (
                    part(60., 60., 560., 420.)?,
                    "Mail",
                    "Orders",
                    "订单已经发出",
                    20,
                ),
            ];
            let history = cx.update(|cx| Snipeek::get(cx).history.clone());
            for ((image, area), app, title, text, age) in shots {
                let mut history = history.lock().unwrap();
                let id = history.add(&NewShot {
                    image: &image,
                    marks: &[],
                    app,
                    title,
                    screen: area.map(|area| (&screen, area)),
                    created_at: chrono::Utc::now().timestamp() - age,
                })?;
                // About where the text is in the smallest of them.
                let (rect, step) = (Rect::new(41., 43., 142., 31.), 142. / text.len() as f32);
                let units = split_units(text).into_iter().map(|(start, end)| {
                    let (from, long) = (start as f32 * step, (end - start) as f32 * step);
                    let rect = Rect::new(rect.x + from, rect.y, long, rect.height);
                    Unit { start, end, rect }
                });
                let line = TextLine {
                    text: text.into(),
                    rect,
                    units: units.collect(),
                };
                let lines: Vec<TextLine> = (!text.is_empty()).then_some(line).into_iter().collect();
                history.set_lines(id, &lines)?;
            }
            None
        }
        // Beside the screen like the settings: `history`, or `history 720 420`.
        "history" => {
            let (width, height) = (number(0).unwrap_or(1040.), number(1).unwrap_or(680.));
            cx.update(|cx| {
                gallery::show(cx);
                let window = Snipeek::get(cx).gallery.context("no history")?;
                window.update(cx, |_, window, cx| {
                    float::place(window, Rect::new(FRAME.x, FRAME.y, width, height), cx);
                    // A window that is covered is not drawn.
                    let _ = panel::lower_for_typing(window, true);
                })
            })?;
            None
        }
        // Goes on with a capture of the history, the newest of which is 0: `edit 2`.
        "edit" => {
            cx.update(|cx| {
                let shots = Snipeek::get(cx).history.lock().unwrap().latest(9)?;
                let shot = shots.into_iter().nth(number(0)? as usize);
                overlay::edit_on(shot.context("no such capture")?, 1, FRAME, cx);
                anyhow::Ok(())
            })?;
            None
        }
        // How many captures the history has, and which windows are open.
        "count" => {
            cx.update(|cx| {
                let snipeek = Snipeek::get(cx);
                let shots = snipeek.history.lock().unwrap().latest(99)?;
                println!(
                    "{} captures, {} overlays, {} pins, history {}",
                    shots.len(),
                    snipeek.overlays.len(),
                    snipeek.pins.len(),
                    match snipeek.gallery {
                        Some(window) if window.read(cx).is_ok() => "open",
                        _ => "closed",
                    }
                );
                anyhow::Ok(())
            })?;
            None
        }
        // Opens the history as the menu does, with the keyboard, and copies from it. Tells whether
        // the app that had the keyboard has it again.
        "borrow" => {
            let before = front::other_app();
            cx.update(|cx| {
                gallery::open(cx);
                let window = Snipeek::get(cx).gallery.context("no history")?;
                window.update(cx, |_, window, cx| {
                    float::place(window, Rect::new(FRAME.x, FRAME.y, 800., 420.), cx);
                })
            })?;
            let wait = |time| cx.background_executor().timer(Duration::from_millis(time));
            wait(300).await;
            let during = front::other_app();
            cx.update(|cx| {
                let window = Snipeek::get(cx).gallery.context("no history")?;
                window.update(cx, |gallery, window, cx| gallery.act("copy", window, cx))
            })?;
            wait(500).await;
            let after = front::other_app();
            println!(
                "own while open: {}, back: {}",
                during.is_none(),
                after == before
            );
            None
        }
        // Looks for a new version where the app this runs in says, tells what came of it, and with
        // `renew now` puts it in place.
        "renew" => {
            cx.update(|cx| update::look(true, cx));
            while cx.update(|cx| Snipeek::get(cx).updates.is_at_work()) {
                let pause = Duration::from_millis(20);
                cx.background_executor().timer(pause).await;
            }
            cx.update(|cx| {
                let updates = &Snipeek::get(cx).updates;
                let ready = updates.ready.as_ref().map(|ready| ready.version.clone());
                println!("{:?}, ready: {ready:?}", updates.state);
                if rest.contains(&"now") {
                    update::update_now(cx);
                }
            });
            None
        }
        // As if a new version were at some point: `update quiet`, `update loading 42`,
        // `update ready notice`.
        "update" => {
            let version = semver::Version::new(9, 8, 7);
            let state = match rest[0] {
                "looking" => State::Looking,
                "loading" => State::Loading(version.clone(), number(1)? as u8),
                "latest" => State::Latest,
                "system" => State::NeedsSystem(version.clone(), "27.0".into()),
                "offline" => State::LookingFailed,
                "failed" => State::LoadingFailed(version.clone()),
                _ => State::Quiet,
            };
            let ready = rest[0] == "ready";
            cx.update(|cx| {
                Snipeek::update(cx, |snipeek| {
                    snipeek.updates.source = Some(Source {
                        feed: String::new(),
                        key: [0; 32],
                    });
                    snipeek.updates.state = state;
                    snipeek.updates.is_fixed = rest[0] == "fixed";
                    snipeek.updates.ready = ready.then(|| Ready {
                        version,
                        app: PathBuf::new(),
                    });
                });
                if rest.contains(&"notice") {
                    update::announce(cx);
                }
                app::refresh_menu(cx);
                cx.refresh_windows();
            });
            None
        }
        // As if another app had these keys.
        "conflict" => {
            cx.update(|cx| {
                Snipeek::update(cx, |snipeek| {
                    snipeek.settings.shortcuts = snipeek_store::default_shortcuts();
                    let conflicts = [
                        (snipeek_store::Command::Capture, Conflict::OtherApp),
                        (snipeek_store::Command::Pin, Conflict::System),
                    ];
                    snipeek.conflicts.extend(conflicts);
                });
                cx.refresh_windows();
            });
            None
        }
        // Turns a setting on, such as `prefer hdr`.
        "prefer" => {
            cx.update(|cx| match rest[0] {
                "hdr" => Snipeek::update_settings(cx, |settings| settings.hdr = true),
                "system-keys" => snipeek::system_keys::set(true, cx),
                "jpeg" => Snipeek::update_settings(cx, |settings| {
                    settings.file_type = snipeek_store::FileType::Jpeg;
                }),
                other => panic!("no such setting: {other}"),
            });
            None
        }
        // Makes a part of the made-up screen brighter than white, from left to right.
        "shine" => {
            let area = Rect::new(number(0)?, number(1)?, number(2)?, number(3)?);
            *SHINING.lock().unwrap() = Some(area.scale(2.));
            None
        }
        "theme" => {
            let choice = match rest[0] {
                "dark" => snipeek_store::ThemeChoice::Dark,
                _ => snipeek_store::ThemeChoice::Light,
            };
            cx.update(|cx| Theme::apply(choice, cx));
            None
        }
        "language" => {
            snipeek::lang::set(match rest[0] {
                "en" => snipeek_store::Language::English,
                _ => snipeek_store::Language::Chinese,
            });
            None
        }
        // One finger: `finger down 10 20`. Two, and how much they spread: `fingers move 10 20 1.1`.
        "finger" | "fingers" => {
            let phase = match rest[0] {
                "down" => Phase::Started,
                "move" => Phase::Moved,
                "up" => Phase::Ended,
                other => bail!("no such phase: {other}"),
            };
            let at = Point::new(number(1)?, number(2)?);
            let touch = match name {
                "finger" => Touch::One { id: 1, phase, at },
                _ => Touch::Two {
                    phase,
                    at,
                    spread: number(3)?,
                },
            };
            target(cx)?.update(cx, |_, window, cx| {
                let frame = panel::frame(window).unwrap();
                let on_screen = Point::new(frame.x + at.x, frame.y + at.y);
                touch::dispatch(touch, on_screen, window, cx);
            })?;
            None
        }
        // A window with a long page that moves at a speed as if scrolled by hand, and a long capture
        // of it: `long 900`. With `long turned`, the capture scrolls the page with a mouse of its
        // own, and with `long turned ignored` the window only takes the wheel of that mouse.
        "long" => {
            let speed = rest[0].parse::<f32>().ok();
            if speed.is_none() {
                input::use_own(Point::new(20., 1000.));
            }
            if rest.contains(&"ignored") {
                input::ignore_own();
            }
            cx.update(|cx| {
                let page = Rect::new(500., 250., 600., 500.);
                float::floating(page, false, cx, |_, cx| {
                    cx.new(|cx| Page {
                        surface: Surface::new(&long_page().unwrap()),
                        top: 0.,
                        _moving: cx.spawn(async move |this, cx| {
                            let clock = cx.background_executor().clone();
                            let wait = |time| clock.timer(Duration::from_millis(time));
                            if speed.is_some() {
                                wait(900).await;
                            }
                            let start = std::time::Instant::now();
                            loop {
                                wait(8).await;
                                let top = match speed {
                                    Some(speed) => start.elapsed().as_secs_f32() * speed,
                                    None => input::own_turned() as f32,
                                };
                                let moved = this.update(cx, |page: &mut Page, cx| {
                                    page.top = top.clamp(0., 1500.);
                                    cx.notify();
                                });
                                if moved.is_err() {
                                    return;
                                }
                            }
                        }),
                    })
                })
                .unwrap();
                let display = Rect::new(0., 0., 1736., 1133.);
                long::start(1, page, display, cx);
            });
            None
        }
        // Puts the mouse of `long turned` somewhere on the screen: `mouse 800 500`.
        "mouse" => {
            input::use_own(Point::new(number(0)?, number(1)?));
            None
        }
        // Where that mouse is, how far it scrolled, and whether the target has the keyboard.
        "wheel" => {
            let has_keys = target(cx)?.update(cx, |_, window, _| panel::is_key(window))??;
            let (at, turned) = (input::mouse(), input::own_turned());
            println!(
                "mouse {} {}, turned {turned}, keyboard {has_keys}",
                at.x, at.y
            );
            None
        }
        "record" => {
            cx.update(|cx| {
                let area = Rect::new(500., 250., 600., 500.);
                float::floating(area, false, cx, |_, cx| {
                    let surface = Surface::new(&long_page().unwrap());
                    cx.new(|_| Page {
                        surface,
                        top: 0.,
                        _moving: Task::ready(()),
                    })
                })
                .unwrap();
                recorder::prepare(1, area, Rect::new(0., 0., 1736., 1133.), cx);
            });
            None
        }
        // Chooses an area of the screen, as after a delayed capture: `area 100 100 400 300`.
        "area" => {
            let area = Rect::new(number(0)?, number(1)?, number(2)?, number(3)?);
            cx.update(|cx| overlay::select(1, area, cx));
            None
        }
        // The seconds before a delayed capture, without the capture: `countdown 2`. A second one
        // calls the first off.
        "countdown" => {
            let seconds = number(0)? as u32;
            cx.update(|cx| {
                if countdown::cancel(cx) {
                    println!("called off");
                } else {
                    countdown::start(seconds, |_| println!("counted"), cx);
                }
            });
            None
        }
        // The window that cuts the video of a path.
        "trim" => {
            let video = PathBuf::from(rest[0]);
            cx.update(|cx| trim::open(video, cx));
            None
        }
        // A pinned design over a page that differs from it a little.
        "compare" => {
            cx.update(|cx| {
                let area = Rect::new(700., 400., 320., 200.);
                float::floating(area, false, cx, |_, cx| {
                    let shapes = vec![
                        words(24., 24., 20., "设计稿"),
                        block(24., 80., 250., 96., 220),
                        block(240., 26., 40., 20., 120),
                    ];
                    let surface = Surface::new(&paint(320., 200., 250, shapes).unwrap());
                    cx.new(|_| Page {
                        surface,
                        top: 0.,
                        _moving: Task::ready(()),
                    })
                })
                .unwrap();
                pin::open_at(card().unwrap(), Vec::new(), Point::new(700., 400.), cx);
            });
            None
        }
        "act" => {
            let window = cx.update(|cx| Snipeek::get(cx).pins.last().map(|(_, pin)| *pin));
            let what = rest[0].to_owned();
            window
                .context("no pin")?
                .update(cx, |pin, window, cx| pin.act(&what, window, cx))?;
            None
        }
        // Clicks something by its place, as seen in a picture taken before.
        "click" => {
            for event in ["down", "up"] {
                Box::pin(step(&line.replace("click", event), folder, cx)).await?;
            }
            None
        }
        "run" => {
            let command = snipeek_store::Command::from_id(rest[0]).context("no such command")?;
            cx.update(|cx| app::run(command, cx));
            None
        }
        "target" => {
            // SAFETY: Only this thread reads it.
            unsafe { std::env::set_var("TRIAL_TARGET", rest.first().unwrap_or(&"")) };
            None
        }
        // Until text is read and translated.
        "ready" => {
            let start = std::time::Instant::now();
            let is_busy = |cx: &mut AsyncApp| {
                cx.update(|cx| {
                    let overlays = &Snipeek::get(cx).overlays;
                    let mut read = overlays.iter().map(|window| window.read(cx));
                    read.any(|overlay| overlay.is_ok_and(overlay::Overlay::is_busy))
                })
            };
            while is_busy(cx) && start.elapsed() < Duration::from_secs(40) {
                cx.background_executor()
                    .timer(Duration::from_millis(20))
                    .await;
            }
            println!("ready after {} ms", start.elapsed().as_millis());
            None
        }
        "wait" => {
            let time = Duration::from_millis(number(0)? as u64);
            cx.background_executor().timer(time).await;
            None
        }
        // How long the real screen takes to freeze. The overlay goes away at once.
        "speed" => {
            for _ in 0..3 {
                let start = std::time::Instant::now();
                cx.update(|cx| app::run(snipeek_store::Command::Capture, cx));
                while cx.update(|cx| Snipeek::get(cx).overlays.is_empty()) {
                    cx.background_executor()
                        .timer(Duration::from_millis(2))
                        .await;
                }
                println!("{} ms", start.elapsed().as_millis());
                cx.update(overlay::close_all);
                cx.background_executor()
                    .timer(Duration::from_millis(400))
                    .await;
            }
            None
        }
        "windows" => {
            println!("{} windows", cx.update(|cx| cx.windows().len()));
            let pins = cx.update(|cx| Snipeek::get(cx).pins.clone());
            for (id, pin) in pins {
                let frame = pin.update(cx, |_, window, _| {
                    (panel::frame(window), window.viewport_size())
                })?;
                println!("pin {id}: {frame:?}");
            }
            None
        }
        "shot" => {
            cx.background_executor()
                .timer(Duration::from_millis(250))
                .await;
            let id = target(cx)?.update(cx, |_, window, _| panel::window_id(window))??;
            let png = cx
                .background_spawn(async move { capture::window(id, false)?.to_png() })
                .await?;
            std::fs::write(folder.join(rest[0]), png)?;
            None
        }
        "type" => {
            let text = line["type ".len()..].to_owned();
            target(cx)?.update(cx, |_, window, cx| {
                for letter in text.chars() {
                    let key = Keystroke {
                        key: letter.to_string(),
                        key_char: Some(letter.to_string()),
                        ..Default::default()
                    };
                    window.dispatch_keystroke(key, cx);
                }
            })?;
            None
        }
        // As long as a key is held: `hold space`, then `free space`.
        "hold" | "free" => {
            let keystroke = Keystroke::parse(String::leak(rest[0].to_owned()))?;
            let event = match name {
                "hold" => PlatformInput::KeyDown(KeyDownEvent {
                    keystroke,
                    is_held: false,
                    prefer_character_input: false,
                }),
                _ => PlatformInput::KeyUp(KeyUpEvent { keystroke }),
            };
            Some(event)
        }
        "key" => {
            let key = Keystroke::parse(String::leak(rest[0].to_owned()))?;
            target(cx)?.update(cx, |_, window, cx| window.dispatch_keystroke(key, cx))?;
            None
        }
        "move" | "drag" => Some(PlatformInput::MouseMove(MouseMoveEvent {
            position: at()?,
            pressed_button: (name == "drag").then_some(MouseButton::Left),
            modifiers,
        })),
        "down" => Some(PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position: at()?,
            modifiers,
            click_count: clicks,
            first_mouse: false,
        })),
        "up" => Some(PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position: at()?,
            modifiers,
            click_count: clicks,
        })),
        "scroll" => Some(PlatformInput::Scroll(ScrollEvent {
            position: at()?,
            delta: ScrollDelta::Lines(point(0., number(2)?)),
            modifiers,
            ..Default::default()
        })),
        "pinch" => Some(PlatformInput::Pinch(PinchEvent {
            position: at()?,
            delta: number(2)?,
            ..Default::default()
        })),
        other => bail!("no such step: {other}"),
    };
    if let Some(event) = event {
        target(cx)?.update(cx, |_, window, cx| {
            window.dispatch_event(event, cx);
        })?;
    }
    cx.background_executor()
        .timer(Duration::from_millis(60))
        .await;
    Ok(())
}

struct Page {
    surface: Surface,
    top: f32,
    _moving: Task<()>,
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let (surface, top) = (self.surface.clone(), self.top);
        canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                surface.paint(point(px(0.), px(-top)), 0.5, window);
            },
        )
        .size_full()
    }
}

/// 600 by 2000 points, with something different everywhere.
fn long_page() -> Result<Bitmap> {
    let mut shapes = Vec::new();
    for index in 0..40 {
        let y = index as f32 * 50. + 10.;
        shapes.push(words(
            24.,
            y,
            16.,
            &format!("第 {} 行，编号 {}", index + 1, index * 7919 % 1000),
        ));
        shapes.push(block(300., y, 40. + (index * 37 % 230) as f32, 24., 200));
    }
    paint(600., 2000., 255, shapes)
}

fn windows() -> Vec<WindowInfo> {
    let window = |id, app: &str, title: &str, x, y, width, height| WindowInfo {
        id,
        pid: 0,
        app: app.into(),
        title: title.into(),
        layer: 0,
        frame: Rect::new(FRAME.x + x, FRAME.y + y, width, height),
    };
    vec![
        window(1, "Mail", "Orders", 60., 60., 560., 420.),
        window(2, "Browser", "Prices", 660., 120., 500., 560.),
    ]
}

fn plain(color: [u8; 4], width: f32, filled: bool) -> Style {
    Style {
        color,
        width,
        filled,
        ..Style::default()
    }
}

fn paint(width: f32, height: f32, back: u8, shapes: Vec<(Shape, Style)>) -> Result<Bitmap> {
    let scale = 2.;
    let (columns, rows) = ((width * scale) as u32, (height * scale) as u32);
    let pixels = [back, back, back, 255].repeat((columns * rows) as usize);
    let marks: Vec<Annotation> = shapes
        .into_iter()
        .enumerate()
        .map(|(id, (shape, style))| Annotation {
            id: id as u64,
            shape,
            style,
        })
        .collect();
    render::flatten(&Bitmap::new(columns, rows, scale, pixels)?, &marks)
}

fn block(x: f32, y: f32, width: f32, height: f32, gray: u8) -> (Shape, Style) {
    let rect = Rect::new(x * 2., y * 2., width * 2., height * 2.);
    (
        Shape::Rectangle { rect, radius: 16. },
        plain([gray, gray, gray, 255], 0., true),
    )
}

fn words(x: f32, y: f32, size: f32, text: &str) -> (Shape, Style) {
    let at = Point::new(x * 2., y * 2.);
    let shape = Shape::Text {
        at,
        text: text.into(),
        size: size * 2.,
        background: false,
        font: Font::default(),
    };
    (shape, plain([38, 38, 42, 255], 0., false))
}

/// The screen, with two QR codes at the lower left.
/// The part of the made-up screen that is brighter than white, in pixels.
static SHINING: Mutex<Option<Rect>> = Mutex::new(None);

fn page() -> Result<Bitmap> {
    let page = plain_page()?;
    let Some(area) = *SHINING.lock().unwrap() else {
        return Ok(page);
    };
    let (width, height) = (page.width, page.height);
    let light = (0..width * height).flat_map(|at| {
        let at = Point::new((at % width) as f32, (at / width) as f32);
        let light = match area.contains(at) {
            true => (at.x - area.x) / area.width * 255.,
            false => 0.,
        };
        [light as u8, light as u8, light as u8, 255]
    });
    let map = Bitmap::new(width, height, page.scale, light.collect())?;
    Ok(page.with_glow(Some(Glow::new(map, 2.)?)))
}

fn plain_page() -> Result<Bitmap> {
    // Any picture of the size of the made-up screen can stand in for it.
    if let Some(path) = std::env::var_os("TRIAL_SCREEN") {
        return Bitmap::decode(&std::fs::read(path)?, 2.);
    }
    let mut page = text_page()?;
    let codes = Bitmap::decode(include_bytes!("../crates/platform/tests/codes.png"), 2.)?;
    let mut pixels = page.pixels.to_vec();
    for (row, line) in codes
        .pixels
        .chunks_exact(codes.width as usize * 4)
        .enumerate()
    {
        let start = ((1000 + row) * page.width as usize + 120) * 4;
        pixels[start..start + line.len()].copy_from_slice(line);
    }
    page.pixels = pixels.into();
    Ok(page)
}

fn text_page() -> Result<Bitmap> {
    paint(
        FRAME.width,
        FRAME.height,
        205,
        vec![
            block(60., 60., 560., 420., 255),
            words(84., 84., 20., "订单已经发出"),
            words(84., 130., 14., "收件人电话 13812345678，请在周五前送到。"),
            words(
                84.,
                158.,
                14.,
                "Questions? Write to hello@example.com today.",
            ),
            block(84., 210., 240., 120., 236),
            block(348., 210., 240., 120., 236),
            words(104., 230., 14., "本月 128 单"),
            words(368., 230., 14., "退回 3 单"),
            block(660., 120., 500., 560., 250),
            words(690., 150., 24., "Prices"),
            words(690., 200., 14., "Everything you need to get started."),
            block(690., 250., 440., 80., 230),
            block(690., 346., 440., 80., 230),
            block(690., 442., 440., 80., 230),
        ],
    )
}

fn card() -> Result<Bitmap> {
    paint(
        320.,
        200.,
        250,
        vec![
            words(24., 24., 20., "设计稿"),
            block(24., 80., 272., 96., 220),
        ],
    )
}
