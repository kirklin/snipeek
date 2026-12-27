//! Going back to earlier captures, which take the place of the frozen screen for a while.

use std::cell::Cell;
use std::collections::HashMap;
use std::path::PathBuf;

use anyhow::Result;
use chrono::Local;

use super::*;
use crate::gallery;

/// How many captures can be gone back to.
const MOST: usize = 500;
/// How wide the bar is that tells which capture shows. It stays the same, so that its buttons do
/// not move away from the mouse.
const BAR: f32 = 320.;
/// The room for the size over a selection.
const SIZE: f32 = 100.;
/// The space between that bar and the edge of the display.
const EDGE: f32 = 12.;

#[derive(Default)]
pub(super) struct Past {
    /// The captures that fit on the display, the newest first. Nothing until they are listed.
    shots: Option<Vec<Shot>>,
    /// The one asked for, which may still be on its way. Nothing stands for the screen of now.
    at: Option<usize>,
    shown: Option<Shown>,
    /// What was changed about those that were left for others.
    changed: HashMap<i64, (Rect, Vec<Annotation>)>,
    /// The screen of now while another one shows.
    now: Option<Scene>,
    /// Whether a capture was opened from the history, and there is no screen of now.
    from_history: bool,
    /// Whether the bar was at the foot of the display last, where it stays while it can.
    at_foot: Cell<bool>,
    loading: Option<Task<()>>,
}

/// The capture on the display, as it is in the history.
struct Shown {
    index: usize,
    shot: Shot,
    selection: Rect,
    marks: Vec<Annotation>,
    /// Whether there is nothing around it, as its screen is no longer kept.
    is_alone: bool,
}

/// All that changes when another picture covers the display.
struct Scene {
    editor: Editor,
    surface: Surface,
    srgb: ToSrgb,
    phase: Phase,
    selection: Rect,
    ratio: Option<f32>,
    on_backdrop: bool,
    ahead: Option<Ahead>,
}

/// A capture that is ready to be shown on a display.
struct Loaded {
    screen: Bitmap,
    surface: Surface,
    selection: Rect,
    is_alone: bool,
}

/// Where the pictures of a capture are.
struct Files {
    image: PathBuf,
    screen: PathBuf,
}

impl Files {
    fn of(shot: &Shot, cx: &App) -> Self {
        let history = Snipeek::get(cx).history.lock().unwrap();
        Self {
            image: history.image_path(shot.id),
            screen: history.screen_path(shot.id),
        }
    }

    /// The screen a capture was cut out of, or the capture alone when there is none or it comes
    /// from a display of another size.
    fn load(&self, shot: &Shot, frame: &Rect) -> Result<Loaded> {
        let read = |path| Bitmap::decode(&std::fs::read(path)?, shot.scale);
        let whole = shot
            .selection
            .and_then(|selection| Some((read(&self.screen).ok()?, selection)))
            .filter(|(screen, _)| covers(screen, frame));
        let is_alone = whole.is_none();
        let (screen, selection) = match whole {
            Some(whole) => whole,
            None => {
                let (width, height) = (frame.width * shot.scale, frame.height * shot.scale);
                read(&self.image)?.in_middle_of(width.round() as u32, height.round() as u32)?
            }
        };
        Ok(Loaded {
            surface: Surface::new(&screen),
            screen,
            selection,
            is_alone,
        })
    }
}

fn covers(screen: &Bitmap, frame: &Rect) -> bool {
    let same = |pixels: u32, points: f32| (pixels as f32 / screen.scale - points).abs() < 1.;
    same(screen.width, frame.width) && same(screen.height, frame.height)
}

/// Whether a capture can be shown on a display in its own size. Long ones are higher.
fn fits(shot: &Shot, frame: &Rect) -> bool {
    shot.width as f32 / shot.scale <= frame.width && shot.height as f32 / shot.scale <= frame.height
}

fn listed(history: &std::sync::Mutex<snipeek_store::History>, frame: &Rect) -> Vec<Shot> {
    let shots = history.lock().unwrap().latest(MOST);
    let mut shots = shots.unwrap_or_else(|error| {
        eprintln!("the history cannot be read: {error:#}");
        Vec::new()
    });
    shots.retain(|shot| fits(shot, frame));
    shots
}

/// Opens a capture of the history over the display with the mouse, to go on with it there.
/// Returns whether it fits on that.
pub fn edit(shot: &Shot, cx: &mut App) -> bool {
    let mouse = touch::pointer();
    let displays = snipeek_platform::capture::display_frames();
    let display = displays
        .iter()
        .find(|(_, frame)| frame.contains(mouse))
        .or(displays.first());
    let Some((display_id, frame)) = display.copied().filter(|(_, frame)| fits(shot, frame)) else {
        return false;
    };
    edit_on(shot.clone(), display_id, frame, cx);
    true
}

/// The same on a display of choice.
pub fn edit_on(shot: Shot, display_id: u32, frame: Rect, cx: &mut App) {
    if !Snipeek::get(cx).overlays.is_empty() {
        return;
    }
    let files = Files::of(&shot, cx);
    let history = Snipeek::get(cx).history.clone();
    cx.spawn(async move |cx| {
        let work = shot.clone();
        let loaded = cx
            .background_spawn(async move {
                anyhow::Ok((files.load(&work, &frame)?, listed(&history, &frame)))
            })
            .await;
        cx.update(|cx| {
            let (loaded, shots) = match loaded {
                Ok(loaded) => loaded,
                Err(error) => {
                    let what = tr("未能读取图片", "Couldn’t read the image");
                    return output::failed(what, &error, cx);
                }
            };
            if !Snipeek::get(cx).overlays.is_empty() {
                return;
            }
            let display = DisplayShot {
                display_id,
                frame,
                image: loaded.screen.clone(),
            };
            open(Mode::Capture, vec![display], Vec::new(), cx);
            for overlay in Snipeek::get(cx).overlays.clone() {
                let (loaded, shots, shot) = (&loaded, shots.clone(), shot.clone());
                let _ = overlay.update(cx, |overlay, window, cx| {
                    let index = shots.iter().position(|other| other.id == shot.id);
                    let index = index.unwrap_or(0);
                    let past = &mut overlay.past;
                    (past.shots, past.at) = (Some(shots), Some(index));
                    past.from_history = true;
                    overlay.show_past(index, shot, loaded, window, cx);
                    if let Some(now) = overlay.past.now.take() {
                        now.release(window, cx);
                    }
                });
            }
        });
    })
    .detach();
}

impl Scene {
    fn release(mut self, window: &mut Window, cx: &mut App) {
        self.editor.release(window, cx);
        self.surface.release(window, cx);
    }
}

impl Past {
    pub(super) fn is_shown(&self) -> bool {
        self.shown.is_some()
    }

    pub(super) fn is_alone(&self) -> bool {
        self.shown.as_ref().is_some_and(|shown| shown.is_alone)
    }

    /// Whether there is anything to go back to, as far as that is known.
    pub(super) fn is_empty(&self) -> bool {
        self.shots.as_ref().is_none_or(Vec::is_empty)
    }

    pub(super) fn release(&mut self, window: &mut Window, cx: &mut App) {
        if let Some(now) = self.now.take() {
            now.release(window, cx);
        }
    }
}

impl Overlay {
    /// Lists the captures there are, off the main thread.
    pub(super) fn list_past(&self, cx: &mut Context<Self>) {
        let (history, frame) = (Snipeek::get(cx).history.clone(), self.frame);
        cx.spawn(async move |this, cx| {
            let shots = cx
                .background_spawn(async move { listed(&history, &frame) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.past.shots.get_or_insert(shots);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn has_past(&self) -> bool {
        matches!(self.mode, Mode::Capture | Mode::Text) && !self.past.is_empty()
    }

    /// Goes to the capture before the one that shows, or to the one after it. After the newest
    /// comes the screen of now.
    pub(super) fn go_through_past(
        &mut self,
        older: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_drawing = matches!(self.phase, Phase::Drawing { .. });
        if !matches!(self.mode, Mode::Capture | Mode::Text) || is_drawing || self.drag.is_some() {
            return;
        }
        if self.past.shots.is_none() {
            let shots = listed(&Snipeek::get(cx).history, &self.frame);
            self.past.shots = Some(shots);
        }
        let count = self.past.shots.as_ref().map_or(0, Vec::len);
        let to = next(self.past.at, older, count, self.past.from_history);
        if to != self.past.at {
            self.past.at = to;
            self.catch_up(window, cx);
        }
    }

    /// Leaves the past at once, or the capture that was opened from the history.
    pub(super) fn end_past(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.past.from_history {
            leave(cx);
        } else {
            self.past.at = None;
            self.catch_up(window, cx);
        }
    }

    /// Shows what was asked for last. One picture is loaded at a time, so that all of them are
    /// seen while a key is held down.
    fn catch_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.past.shown.as_ref().map(|shown| shown.index);
        if self.past.loading.is_some() || self.past.at == shown {
            return;
        }
        let Some(index) = self.past.at else {
            return self.return_to_now(window, cx);
        };
        let shots = self.past.shots.as_ref();
        let Some(shot) = shots.and_then(|shots| shots.get(index)).cloned() else {
            return;
        };
        let (files, frame) = (Files::of(&shot, cx), self.frame);
        self.past.loading = Some(cx.spawn_in(window, async move |this, cx| {
            let work = shot.clone();
            let loaded = cx
                .background_spawn(async move { files.load(&work, &frame) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.past.loading = None;
                match loaded {
                    // It was left before it came.
                    Ok(_) if this.past.at.is_none() => {}
                    Ok(loaded) => this.show_past(index, shot, &loaded, window, cx),
                    Err(error) => {
                        eprintln!("a capture cannot be shown: {error:#}");
                        this.past.pass_over(index);
                    }
                }
                this.catch_up(window, cx);
            });
        }));
    }

    fn show_past(
        &mut self,
        index: usize,
        shot: Shot,
        loaded: &Loaded,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let selection = loaded.selection;
        let marks: Vec<Annotation> = shot
            .marks
            .iter()
            .cloned()
            .map(|mut mark| {
                mark.rebase(selection.x, selection.y);
                mark
            })
            .collect();
        let changed = self.past.changed.remove(&shot.id);
        let (area, items) = changed.unwrap_or((selection, marks.clone()));
        let settings = &Snipeek::get(cx).settings;
        let scene = Scene {
            editor: Editor::new(loaded.screen.clone(), items, settings),
            surface: loaded.surface.clone(),
            srgb: ToSrgb::new(&loaded.screen),
            phase: Phase::Selected,
            selection: area,
            ratio: None,
            on_backdrop: false,
            ahead: None,
        };
        let before = self.put_on(scene, window, cx);
        let shown = Shown {
            index,
            shot,
            selection,
            marks,
            is_alone: loaded.is_alone,
        };
        match self.past.shown.replace(shown) {
            Some(shown) => self.put_away(&shown, before, window, cx),
            None => self.past.now = Some(before),
        }
        self.make_roomy(touch::is_recent(), window);
        if self.mode == Mode::Text {
            self.read(cx);
        }
    }

    fn return_to_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(shown), Some(mut now)) = (self.past.shown.take(), self.past.now.take()) else {
            return;
        };
        if now.phase != Phase::Selected {
            now.phase = Phase::Picking;
        }
        let before = self.put_on(now, window, cx);
        self.put_away(&shown, before, window, cx);
        // What was being read ahead was not waited for.
        if matches!(self.ahead, Some(Ahead::Reading)) {
            self.read_ahead(cx);
        }
        match self.phase {
            Phase::Selected if self.mode == Mode::Text => self.read(cx),
            Phase::Selected => {}
            _ => self.look_for_targets(cx),
        }
    }

    /// Covers the display with another picture and returns what was there.
    fn put_on(&mut self, scene: Scene, window: &mut Window, cx: &mut Context<Self>) -> Scene {
        self.editor.finish_typing(window, cx);
        self.editor.close_panels(cx);
        self.close_sizing(window, cx);
        (self.menu, self.drag, self.reading) = (false, None, None);
        self.targets.clear();
        self.glide.forget();
        cx.notify();
        Scene {
            editor: std::mem::replace(&mut self.editor, scene.editor),
            surface: std::mem::replace(&mut self.surface, scene.surface),
            srgb: std::mem::replace(&mut self.srgb, scene.srgb),
            phase: std::mem::replace(&mut self.phase, scene.phase),
            selection: std::mem::replace(&mut self.selection, scene.selection),
            ratio: std::mem::replace(&mut self.ratio, scene.ratio),
            on_backdrop: std::mem::replace(&mut self.on_backdrop, scene.on_backdrop),
            ahead: std::mem::replace(&mut self.ahead, scene.ahead),
        }
    }

    /// Keeps what was changed about a capture for when it comes back.
    fn put_away(
        &mut self,
        shown: &Shown,
        scene: Scene,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let marks = scene.editor.document.items();
        if !shown.is_as_kept(&scene.selection, marks) {
            let changed = (scene.selection, marks.to_vec());
            self.past.changed.insert(shown.shot.id, changed);
        }
        scene.release(window, cx);
    }

    /// Tells a capture that is copied or saved again where it comes from. Returns whether it is
    /// an earlier one.
    pub(super) fn tell_past(&self, product: &mut Product) -> bool {
        let Some(shown) = &self.past.shown else {
            return false;
        };
        (product.app, product.title) = (shown.shot.app.clone(), shown.shot.title.clone());
        product.is_kept = shown.is_as_kept(&self.selection, self.editor.document.items());
        true
    }

    /// Closes the history as well when the capture was only taken out of it to be used.
    pub(super) fn end_history(&self, cx: &mut App) {
        if self.past.from_history {
            gallery::finish(cx);
        }
    }

    /// Which capture shows, with the ways to the others.
    pub(super) fn past_bar(&self, roomy: bool, cx: &mut Context<Self>) -> Option<Div> {
        let shown = self.past.shown.as_ref()?;
        let count = self.past.shots.as_ref().map_or(0, Vec::len);
        let theme = Theme::get(cx);
        let step = |id, picture, hint: &'static str, keys: &'static str, older: bool| {
            IconButton::new(id, picture, hint)
                .keys(keys)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.go_through_past(older, window, cx);
                }))
        };
        let is_oldest = shown.index + 1 >= count;
        let is_last = shown.index == 0 && self.past.from_history;
        let older = step(
            "older",
            IconName::ChevronLeft,
            tr("上一张", "Previous"),
            ",",
            true,
        );
        let newer = match shown.index {
            0 => tr("回到当前屏幕", "Back to current screen"),
            _ => tr("下一张", "Next"),
        };
        let newer = step("newer", IconName::ChevronRight, newer, ".", false);
        let about = |text: SharedString| div().text_color(theme.muted).child(text);
        let bar = ui::panel(cx)
            .w(px(BAR))
            .p(px(3.))
            .flex()
            .items_center()
            .child(older.disabled(is_oldest))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(8.))
                    .child(format!("{}/{count}", shown.index + 1))
                    .child(
                        about(gallery::name_of(&shown.shot))
                            .max_w(px(120.))
                            .truncate(),
                    )
                    .child(about(
                        gallery::ago(shown.shot.created_at, Local::now()).into(),
                    )),
            )
            .child(newer.disabled(is_last));
        let place = div()
            .absolute()
            .left_0()
            .top(px(self.past_bar_top(roomy)))
            .w_full()
            .flex()
            .justify_center();
        Some(place.child(over(bar, true)))
    }

    /// At the top of the display, or at its foot when the selection or its toolbar is up there.
    fn past_bar_top(&self, roomy: bool) -> f32 {
        let height = ui::bar_height(roomy);
        let left = (self.frame.width - BAR) / 2.;
        let place = self.bar_place(roomy);
        let second = ui::second_row(roomy);
        let above = if place.second_above { second } else { 0. };
        let (right, width) = (self.area().right(), bar_width(roomy));
        let rows = Rect::new(
            (right - width).max(0.),
            place.y - above,
            width,
            height + second,
        );
        let area = self.area();
        let size = Rect::new(area.x, area.y - LABEL, SIZE, LABEL);
        // The handles reach over the edges.
        let area = Rect::new(
            area.x - FRAME.1,
            area.y - FRAME.1,
            area.width + FRAME.1 * 2.,
            area.height + FRAME.1 * 2.,
        );
        let is_free = |at_foot: &bool| {
            let bar = Rect::new(left, self.past_bar_edge(*at_foot, height), BAR, height);
            [area, size, rows]
                .iter()
                .all(|taken| bar.intersect(taken).is_empty())
        };
        let last = self.past.at_foot.get();
        let at_foot = [last, !last].into_iter().find(is_free).unwrap_or(false);
        self.past.at_foot.set(at_foot);
        self.past_bar_edge(at_foot, height)
    }

    fn past_bar_edge(&self, at_foot: bool, height: f32) -> f32 {
        match at_foot {
            true => self.frame.height - height - EDGE,
            false => self.top + EDGE,
        }
    }
}

impl Shown {
    fn is_as_kept(&self, selection: &Rect, marks: &[Annotation]) -> bool {
        self.selection == *selection && self.marks == marks
    }
}

impl Past {
    /// Takes a capture off the list that cannot be shown. The next one takes its place, or the
    /// one that shows stays when there is none.
    fn pass_over(&mut self, index: usize) {
        let Some(shots) = &mut self.shots else { return };
        shots.remove(index);
        if let Some(shown) = &mut self.shown
            && shown.index > index
        {
            shown.index -= 1;
        }
        if index >= shots.len() {
            self.at = self.shown.as_ref().map(|shown| shown.index);
        }
    }
}

/// The place after a step through `count` captures, the newest of which is the first. Without
/// one it is the screen of now, which a capture that was opened from the history does not have.
fn next(at: Option<usize>, older: bool, count: usize, from_history: bool) -> Option<usize> {
    match (at, older) {
        (None, true) => (count > 0).then_some(0),
        (None, false) => None,
        (Some(index), true) => Some((index + 1).min(count.saturating_sub(1))),
        (Some(0), false) if !from_history => None,
        (Some(index), false) => Some(index.saturating_sub(1)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_go_from_now_to_the_oldest_and_back() {
        let walk = |steps: &str, from_history: bool| {
            let start = from_history.then_some(1);
            steps
                .chars()
                .fold(start, |at, step| next(at, step == ',', 3, from_history))
        };
        assert_eq!(walk(",", false), Some(0));
        assert_eq!(walk(",,,,,", false), Some(2));
        assert_eq!(walk(",,,.", false), Some(1));
        assert_eq!(walk(",.", false), None);
        assert_eq!(walk(".", false), None);
        assert_eq!(walk("...", true), Some(0));
        assert_eq!(next(None, true, 0, false), None);
    }

    fn shot(width: u32, height: u32) -> Shot {
        Shot {
            id: 1,
            created_at: 0,
            width,
            height,
            scale: 2.,
            app: String::new(),
            title: String::new(),
            marks: Vec::new(),
            selection: Some(Rect::new(2., 1., 4., 2.)),
            lines: None,
        }
    }

    #[test]
    fn a_capture_stands_alone_when_its_screen_is_gone_or_of_another_size() {
        let folder = std::env::temp_dir().join(format!("snipeek-past-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let files = Files {
            image: folder.join("1.png"),
            screen: folder.join("1.screen.png"),
        };
        let screen = Bitmap::new(20, 10, 2., vec![255; 800]).unwrap();
        let shot = shot(4, 2);
        let selection = shot.selection.unwrap();
        let image = screen.crop(selection).unwrap();
        std::fs::write(&files.image, image.to_png().unwrap()).unwrap();
        std::fs::write(&files.screen, screen.to_png().unwrap()).unwrap();

        let own = files.load(&shot, &Rect::new(0., 0., 10., 5.)).unwrap();
        assert_eq!((own.is_alone, own.selection), (false, selection));
        let other = files.load(&shot, &Rect::new(0., 0., 12., 7.)).unwrap();
        assert_eq!((other.screen.width, other.screen.height), (24, 14));
        assert_eq!(
            (other.is_alone, other.selection),
            (true, Rect::new(10., 6., 4., 2.))
        );
        std::fs::remove_file(&files.screen).unwrap();
        assert!(
            files
                .load(&shot, &Rect::new(0., 0., 10., 5.))
                .unwrap()
                .is_alone
        );
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn long_captures_do_not_fit_on_a_display() {
        let display = Rect::new(0., 0., 1000., 700.);
        assert!(fits(&shot(2000, 1400), &display));
        assert!(!fits(&shot(800, 1402), &display));
    }

    #[test]
    fn a_capture_that_cannot_be_read_gives_its_place_to_the_next() {
        let shown = |index| Shown {
            index,
            shot: shot(4, 2),
            selection: Rect::default(),
            marks: Vec::new(),
            is_alone: false,
        };
        let past = |at, index: Option<usize>| Past {
            shots: Some(vec![shot(4, 2); 3]),
            at: Some(at),
            shown: index.map(shown),
            ..Past::default()
        };
        let mut going_back = past(1, Some(0));
        going_back.pass_over(1);
        assert_eq!(going_back.at, Some(1));
        let mut at_the_end = past(2, Some(1));
        at_the_end.pass_over(2);
        assert_eq!(at_the_end.at, Some(1));
        let mut coming_back = past(0, Some(1));
        coming_back.pass_over(0);
        assert_eq!(coming_back.at, coming_back.shown.map(|shown| shown.index));
        let mut only = Past {
            shots: Some(vec![shot(4, 2)]),
            at: Some(0),
            ..Past::default()
        };
        only.pass_over(0);
        assert_eq!(only.at, None);
    }
}
