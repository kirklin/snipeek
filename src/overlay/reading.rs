//! The text in the selection: how it is found, chosen, copied and translated.

use snipeek_core::blocks::{Page, tidy, without_dot};
use snipeek_core::labels;
use snipeek_core::ocr::{Place, TextLine, nearest, rects_between, sensitive_rects, within};

use super::translated::{Trouble, has_labels, wanted};
use super::*;

/// The text of the whole display, read while the area is still being chosen.
pub(super) enum Ahead {
    Reading,
    Ready(Vec<TextLine>),
}

/// Where the lines of an area come from.
pub(super) enum Lines {
    Here(Vec<TextLine>),
    /// They come with those of the whole display.
    Later,
    Coming(Task<Vec<TextLine>>),
}

/// The recognized text of the selection.
#[derive(Default)]
pub(super) struct Reading {
    /// Tells the answers for this selection from those for earlier ones.
    pub(super) round: u32,
    /// Whether it takes longer than reading alone does.
    pub(super) slow: bool,
    /// Nothing while the text is still being read.
    pub(super) page: Option<Page>,
    chosen: Option<(Place, Place)>,
    /// What the choice began with, to which it always reaches.
    began: Option<Began>,
    /// Whether the panel shows the translation.
    pub(super) translates: bool,
    translation: Option<Result<String, Trouble>>,
    /// Tells the answer for this text from those for other parts of it.
    asked: u32,
}

#[derive(Clone, Copy)]
struct Began {
    with: (Place, Place),
    at: At,
    clicks: usize,
}

impl Reading {
    pub(super) fn is_empty(&self) -> bool {
        self.page.as_ref().is_none_or(|page| page.lines.is_empty())
    }

    pub(super) fn is_busy(&self) -> bool {
        self.page.is_none() || (self.translates && self.translation.is_none())
    }

    /// The first and the last piece of what will be copied.
    fn range(&self) -> Option<(Place, Place)> {
        self.chosen.or_else(|| self.page.as_ref()?.all())
    }

    fn text(&self, keeps_breaks: bool) -> String {
        let page = self.page.as_ref();
        page.zip(self.range())
            .map(|(page, (from, to))| page.text(from, to, keeps_breaks))
            .unwrap_or_default()
    }

    /// What is chosen when something begins and goes on to a place: whole words after a double
    /// click, whole paragraphs after a triple one.
    fn reach(page: &Page, began: &Began, to: Place) -> (Place, Place) {
        let around = |place| match began.clicks {
            0 | 1 => (place, place),
            2 => page.word(place),
            _ => page.paragraph(place),
        };
        let (first, last) = around(to);
        (began.with.0.min(first), began.with.1.max(last))
    }

    pub(super) fn choose_all(&mut self) {
        self.chosen = self.page.as_ref().and_then(Page::all);
    }

    /// The areas of what is chosen, and of all lines.
    pub(super) fn marked(&self) -> (Vec<Rect>, Vec<Rect>) {
        let Some(page) = &self.page else {
            return Default::default();
        };
        let chosen = self.chosen;
        let chosen = chosen.map(|(from, to)| rects_between(&page.lines, from, to));
        let lines = page.lines.iter().map(|line| line.rect).collect();
        (chosen.unwrap_or_default(), lines)
    }

    /// Whether there is text at a place, or so near to it that it is meant.
    pub(super) fn is_text(&self, at: At) -> bool {
        let lines = self.page.iter().flat_map(|page| &page.lines);
        lines.map(|line| line.rect).any(|rect| {
            let near = rect.height * 0.3;
            let (width, height) = (rect.width + near * 2., rect.height + near * 2.);
            Rect::new(rect.x - near, rect.y - near, width, height).contains(at)
        })
    }
}

impl Overlay {
    /// Reads the whole display, which takes a second and is mostly done when an area is chosen.
    pub(super) fn read_ahead(&mut self, cx: &mut Context<Self>) {
        self.ahead = Some(Ahead::Reading);
        let image = self.editor.base.clone();
        cx.spawn(async move |this, cx| {
            let lines = cx
                .background_spawn(async move { ocr::recognize(&image) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.ahead.is_none() {
                    return;
                }
                match lines {
                    Ok(lines) => this.ahead = Some(Ahead::Ready(lines)),
                    Err(error) => {
                        eprintln!("the display cannot be read: {error:#}");
                        this.ahead = None;
                    }
                }
                if this.reading.as_ref().is_some_and(|it| it.page.is_none()) {
                    this.read(cx);
                }
                this.go_on_translating(cx);
            });
        })
        .detach();
    }

    /// Finds the text of an area.
    pub(super) fn lines_in(&self, area: Rect, cx: &mut Context<Self>) -> Lines {
        if let Some(Ahead::Ready(lines)) = &self.ahead {
            return Lines::Here(within(lines, &area));
        }
        // A small area is read sooner than the rest of the display, a large one is not.
        let whole = self.whole();
        let share = area.width * area.height / (whole.width * whole.height);
        if self.ahead.is_some() && share > 0.25 {
            return Lines::Later;
        }
        let Ok(image) = self.editor.base.crop(area) else {
            return Lines::Here(Vec::new());
        };
        Lines::Coming(cx.background_spawn(async move {
            let mut lines = ocr::recognize(&image).unwrap_or_else(|error| {
                eprintln!("the text cannot be read: {error:#}");
                Vec::new()
            });
            for line in &mut lines {
                line.rect = line.rect.translate(area.x, area.y);
                for unit in &mut line.units {
                    unit.rect = unit.rect.translate(area.x, area.y);
                }
            }
            lines
        }))
    }

    /// Tells after a while that the system is still getting ready.
    pub(super) fn say_if_slow(&self, round: u32, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(3)).await;
            let _ = this.update(cx, |this, cx| {
                if let Some(reading) = &mut this.reading {
                    reading.slow |= reading.round == round;
                }
                if let Some(translated) = &mut this.translated {
                    translated.slow |= translated.round == round;
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Reads the text of the selection.
    pub(super) fn read(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        self.rounds += 1;
        let round = self.rounds;
        let translates = self.reading.as_ref().is_some_and(|it| it.translates);
        self.reading = Some(Reading {
            round,
            translates,
            ..Reading::default()
        });
        match self.lines_in(self.selection, cx) {
            Lines::Here(lines) => self.has_read(round, lines, cx),
            Lines::Later => self.say_if_slow(round, cx),
            Lines::Coming(lines) => {
                self.say_if_slow(round, cx);
                cx.spawn(async move |this, cx| {
                    let lines = lines.await;
                    let _ = this.update(cx, |this, cx| this.has_read(round, lines, cx));
                })
                .detach();
            }
        }
    }

    fn has_read(&mut self, round: u32, lines: Vec<TextLine>, cx: &mut Context<Self>) {
        let Some(reading) = &mut self.reading else {
            return;
        };
        if reading.round != round || reading.page.is_some() {
            return;
        }
        reading.page = Some(Page::new(lines));
        if reading.translates {
            self.translate_text(cx);
        }
        cx.notify();
    }

    /// Begins to choose text, or takes back what was chosen when there is none at that place.
    pub(super) fn press_text(&mut self, at: At, clicks: usize, extends: bool) {
        let Some(reading) = &mut self.reading else {
            return;
        };
        let is_text = reading.is_text(at);
        let Some(page) = &reading.page else { return };
        let Some(place) = nearest(&page.lines, at) else {
            return;
        };
        if let Some(began) = reading
            .began
            .filter(|_| extends && reading.chosen.is_some())
        {
            reading.chosen = Some(Reading::reach(page, &began, place));
            return;
        }
        let mut began = Began {
            with: (place, place),
            at,
            clicks: if is_text { clicks } else { 1 },
        };
        began.with = Reading::reach(page, &began, place);
        reading.began = Some(began);
        reading.chosen = (began.clicks > 1).then_some(began.with);
    }

    pub(super) fn drag_text(&mut self, at: At) {
        let least = 4. * self.scale();
        if let Some(reading) = &mut self.reading
            && let (Some(page), Some(began)) = (&reading.page, reading.began)
            && (reading.chosen.is_some() || began.at.distance(at) >= least)
            && let Some(to) = nearest(&page.lines, at)
        {
            reading.chosen = Some(Reading::reach(page, &began, to));
        }
    }

    /// The text that is copied.
    pub(super) fn read_text(&self, cx: &App) -> Option<String> {
        let reading = self.reading.as_ref()?;
        let text = reading.text(Snipeek::get(cx).settings.keep_breaks);
        (!text.is_empty()).then_some(text)
    }

    fn toggle_translation(&mut self, cx: &mut Context<Self>) {
        if let Some(reading) = &mut self.reading {
            reading.translates = !reading.translates;
            if reading.translates {
                self.translate_text(cx);
            }
            cx.notify();
        }
    }

    /// Translates what is chosen, paragraph by paragraph, for the panel.
    pub(super) fn translate_text(&mut self, cx: &mut Context<Self>) {
        let Some(reading) = &mut self.reading else {
            return;
        };
        if !reading.translates || reading.is_empty() {
            return;
        }
        reading.asked += 1;
        reading.translation = None;
        let (round, asked) = (reading.round, reading.asked);
        let text = reading.text(false);
        // The cells of a table are translated one by one and stay where they are.
        const ENDS: [char; 2] = ['\n', '\t'];
        let ends: Vec<String> = text.matches(ENDS).map(str::to_owned).collect();
        let (dots, mut lines): (Vec<String>, Vec<String>) = text
            .split(ENDS)
            .map(|line| {
                let (dot, line) = line.split_at(line.len() - without_dot(line).len());
                (dot.to_owned(), line.to_owned())
            })
            .unzip();
        let (target, reads) = wanted(cx);
        cx.spawn(async move |this, cx| {
            let answers = translate_all(&lines, target.as_deref(), reads);
            let (mut trouble, mut is_done, mut names_labels) = (None, false, false);
            while let Ok(answer) = answers.recv().await {
                let (index, outcome) = match answer {
                    Answer::Text(index, outcome) => (index, outcome),
                    Answer::Languages(from, to) => {
                        names_labels = has_labels(&from, &to);
                        continue;
                    }
                };
                match outcome {
                    Outcome::Translated(text) => {
                        let label = labels::in_chinese(&lines[index]).filter(|_| names_labels);
                        lines[index] = label.map_or_else(|| tidy(&text), str::to_owned);
                        is_done = true;
                    }
                    outcome => trouble = trouble.or(Trouble::of(outcome)),
                }
            }
            let translation = match trouble {
                Some(trouble) if !is_done => Err(trouble),
                _ => {
                    let ends = ends.into_iter().chain(std::iter::once(String::new()));
                    let whole = dots.into_iter().zip(lines).zip(ends);
                    Ok(whole.map(|((dot, line), end)| dot + &line + &end).collect())
                }
            };
            let _ = this.update(cx, |this, cx| {
                if let Some(reading) = &mut this.reading
                    && (reading.round, reading.asked) == (round, asked)
                {
                    reading.translation = Some(translation);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Puts a mosaic over phone numbers, keys and the like.
    fn hide_private_parts(&mut self, cx: &mut Context<Self>) {
        let page = self.reading.as_ref().and_then(|it| it.page.as_ref());
        let Some(page) = page else { return };
        let scale = self.scale();
        let rects = sensitive_rects(&page.lines);
        if rects.is_empty() {
            notice::show(tr("没有找到隐私信息", "Nothing private found"), cx);
            return;
        }
        self.reading = None;
        self.mode = Mode::Capture;
        for rect in rects {
            let pad = 2. * scale;
            let rect = Rect::new(
                rect.x - pad,
                rect.y - pad,
                rect.width + pad * 2.,
                rect.height + pad * 2.,
            );
            let style = snipeek_core::annotation::Style::default();
            let shape = snipeek_core::annotation::Shape::Mosaic {
                rect,
                block: 10. * scale,
            };
            self.editor.document.add(shape, style);
        }
        cx.notify();
    }

    /// What was read and what can be done with it.
    pub(super) fn reading_bar(
        &self,
        reading: &Reading,
        roomy: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let host = cx.entity();
        let count = |text: String| text.chars().filter(|c| !c.is_whitespace()).count();
        let label = match &reading.page {
            None => progress(reading.slow).to_owned(),
            Some(page) if page.lines.is_empty() => tr("没有找到文字", "No text found").to_owned(),
            Some(_) => {
                let count = count(reading.text(false));
                match reading.chosen {
                    Some(_) => tr(format!("已选{count}个字"), format!("{count} selected")),
                    None => tr(format!("共{count}个字"), format!("{count} characters")),
                }
            }
        };
        let empty = reading.is_empty();
        let blocks = reading.page.iter().flat_map(|page| &page.blocks);
        let has_breaks = blocks.into_iter().any(|block| block.len() > 1);
        let keeps_breaks = Snipeek::get(cx).settings.keep_breaks;
        div()
            .flex()
            .items_center()
            .gap(px(2.))
            .child(toolbar::grip(&host, cx))
            .child(
                div()
                    .pl(px(4.))
                    .pr(px(8.))
                    .text_color(Theme::get(cx).muted)
                    .child(label),
            )
            .child(divider(cx))
            .child(
                IconButton::new("translate", IconName::Languages, tr("翻译", "Translate"))
                    .chosen(reading.translates)
                    .disabled(empty)
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_translation(cx))),
            )
            .child(
                IconButton::new(
                    "breaks",
                    IconName::WrapText,
                    tr("保留换行", "Keep line breaks"),
                )
                .chosen(keeps_breaks && has_breaks)
                .disabled(!has_breaks)
                .on_click(cx.listener(|_, _, _, cx| {
                    Snipeek::update_settings(cx, |settings| {
                        settings.keep_breaks = !settings.keep_breaks;
                    });
                    cx.notify();
                })),
            )
            .child(
                IconButton::new(
                    "hide",
                    IconName::EyeOff,
                    tr("给隐私信息打码", "Hide private info"),
                )
                .disabled(empty)
                .on_click(cx.listener(|this, _, _, cx| this.hide_private_parts(cx))),
            )
            .child(
                IconButton::new("close", IconName::X, tr("关闭", "Close"))
                    .keys("Esc")
                    .on_click(cx.listener(|this, _, window, cx| this.back(window, cx))),
            )
            .child(self.copy_button(empty, roomy, cx))
    }

    /// The text as it will be copied, or its translation, to one side of the selection where there
    /// is room. The former only shows where it hides nothing of the selection.
    pub(super) fn text_panel(&self, roomy: bool, cx: &mut Context<Self>) -> Option<Div> {
        let reading = self.reading.as_ref().filter(|it| !it.is_empty())?;
        let theme = Theme::get(cx);
        let written = |text: String| {
            div()
                .id("read-text")
                .flex_initial()
                .min_h_0()
                .overflow_y_scroll()
                .text_size(px(13.))
                .line_height(px(20.))
                .child(text.replace('\t', "    "))
        };
        let content = match &reading.translation {
            _ if !reading.translates => div()
                .flex()
                .flex_col()
                .min_h_0()
                .child(written(self.read_text(cx)?)),
            None => div()
                .text_color(theme.muted)
                .child(tr("正在翻译", "Translating")),
            Some(Ok(text)) => {
                let copied = text.clone();
                let copy = ui::text_button(
                    "copy-translation",
                    tr("复制译文", "Copy translation"),
                    ui::Weight::Plain,
                    cx,
                );
                let copy = copy.on_click(move |_, _, cx| {
                    leave(cx);
                    copy_text(&copied, cx);
                });
                div()
                    .flex()
                    .flex_col()
                    .flex_initial()
                    .min_h_0()
                    .gap(px(8.))
                    .child(written(text.clone()))
                    .child(div().flex().flex_none().justify_end().child(copy))
            }
            Some(Err(trouble)) => trouble.show(cx),
        };
        let area = self.area();
        let place = self.bar_place(roomy);
        let bar = Rect::new(place.left, place.y, place.width, ui::bar_height(roomy));
        let frame = Rect::new(0., self.top, self.frame.width, self.frame.height - self.top);
        // Beside the selection both can be read together.
        let (x, width, room) = match layout::beside(&area, &bar, &frame) {
            Some(place) => place,
            None => {
                let bottom = frame.bottom() - layout::GAP;
                let bar = (bar.y, bar.height);
                let room = layout::room(&self.labelled_area(), bar, self.top, bottom);
                let covers = room.upwards && room.y > area.y;
                if covers && !reading.translates {
                    return None;
                }
                let width = area.width.clamp(280., 560.).min(frame.width - 16.);
                let x = area.x.min(frame.width - width - 8.).max(8.);
                (x, width, room)
            }
        };
        let panel = ui::panel(cx)
            .absolute()
            .left(px(x))
            .w(px(width))
            .max_h(px(room.height.min(520.)))
            .flex()
            .flex_col()
            .overflow_hidden()
            .p(px(12.))
            .child(content);
        Some(match room.upwards {
            true => panel.bottom(px(self.frame.height - room.y)),
            false => panel.top(px(room.y)),
        })
    }
}

/// What is going on while text is read.
pub(super) fn progress(is_slow: bool) -> &'static str {
    match is_slow {
        true => tr(
            "正在准备，首次识别约需15秒",
            "Getting ready, about 15 seconds the first time",
        ),
        false => tr("正在识别文字", "Reading text"),
    }
}
