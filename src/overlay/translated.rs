//! The screen in another language: every text is written anew where it stands, as it looks there.

use std::sync::Arc;

use snipeek_core::blocks::{Page, is_language, tidy};
use snipeek_core::ocr::TextLine;
use snipeek_core::render::Sprite;
use snipeek_core::{cover, labels};

use super::reading::{Lines, progress};
use super::*;

/// What can be translated to, besides what fits the text.
const LANGUAGES: [&str; 11] = [
    "zh-Hans", "zh-Hant", "en", "ja", "ko", "fr", "de", "es", "pt", "it", "ru",
];
/// Where the languages are that can be downloaded.
const SYSTEM_SETTINGS: &str = "x-apple.systempreferences:com.apple.Localization-Settings.extension";
/// How wide the list of languages and the panel with a trouble are.
const LIST: f32 = 180.;
const TROUBLE: f32 = 300.;

pub(super) struct Translated {
    /// Tells the answers for this text from those for earlier ones.
    pub(super) round: u32,
    /// Whether it takes longer than reading alone does.
    pub(super) slow: bool,
    /// The area whose text is translated.
    area: Rect,
    /// Nothing while the text is still being read.
    page: Option<Arc<Page>>,
    patches: Vec<Patch>,
    /// The main language of the text, and the one it is translated to.
    languages: Option<(String, String)>,
    is_done: bool,
    trouble: Option<Trouble>,
    /// Whether the original shows instead, because of the button or while a key is held.
    is_hidden: bool,
    is_peeking: bool,
    /// The picture without the translation while that is drawn into the one that is edited.
    original: Option<Bitmap>,
}

/// A paragraph in the other language.
struct Patch {
    block: usize,
    text: String,
    sprite: Sprite,
    surface: Surface,
}

impl Translated {
    pub(super) fn is_busy(&self) -> bool {
        !self.is_done
    }
}

/// Why there is no translation.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Trouble {
    NoText,
    /// All of it is in the wanted language.
    NoNeed,
    /// The system has to download this language first.
    Missing(String),
    Unknown,
    Failed,
}

impl Trouble {
    pub(super) fn of(outcome: Outcome) -> Option<Self> {
        match outcome {
            Outcome::Translated(_) | Outcome::Same => None,
            Outcome::NotInstalled(language) => Some(Self::Missing(language)),
            Outcome::NotSupported(_) => Some(Self::Unknown),
            Outcome::Failed(reason) => {
                eprintln!("the translation failed: {reason}");
                Some(Self::Failed)
            }
        }
    }

    fn text(&self) -> String {
        match self {
            Self::NoText => tr("没有找到文字", "No text found").into(),
            Self::NoNeed => tr("没有需要翻译的文字", "Nothing to translate").into(),
            Self::Missing(language) => {
                let name = language_name(language);
                tr(
                    format!("需要先下载{name}，才能翻译。"),
                    format!("Download {name} first to translate this."),
                )
            }
            Self::Unknown => tr("暂不支持翻译该语言", "This language isn’t supported yet").into(),
            Self::Failed => tr("翻译失败，请稍后再试", "Couldn’t translate. Try again.").into(),
        }
    }

    /// What is wrong and, where that is known, a way to put it right.
    pub(super) fn show(&self, cx: &App) -> Div {
        let content = div()
            .flex()
            .items_center()
            .gap(px(12.))
            .child(div().flex_1().min_w_0().child(self.text()));
        if !matches!(self, Self::Missing(_)) {
            return content.text_color(Theme::get(cx).muted);
        }
        let open = ui::text_button("download", tr("去下载", "Download"), ui::Weight::Plain, cx);
        content.child(open.on_click(|_, _, cx| {
            leave(cx);
            cx.open_url(SYSTEM_SETTINGS);
        }))
    }
}

/// The language to translate to, if one is chosen, and the one the user reads.
pub(super) fn wanted(cx: &App) -> (Option<String>, &'static str) {
    let reads = if is_chinese() { "zh-Hans" } else { "en" };
    (Snipeek::get(cx).settings.translate_to.clone(), reads)
}

impl Overlay {
    /// Whether the translation is looked at, rather than edited like any other picture.
    pub(super) fn shows_translation(&self) -> bool {
        self.translated
            .as_ref()
            .is_some_and(|it| it.original.is_none())
    }

    /// Whether the tools are there, or what was read or translated is.
    pub(super) fn has_tools(&self) -> bool {
        self.reading.is_none() && !self.shows_translation()
    }

    pub(super) fn has_whole(&self) -> bool {
        self.selection == self.whole()
    }

    /// Translates the whole display when that is what the overlay is for, and else the selection.
    pub(super) fn start_translating(&mut self, cx: &mut Context<Self>) {
        self.rounds += 1;
        let area = match self.mode {
            Mode::Translate => self.whole(),
            _ => self.selection,
        };
        self.translated = Some(Translated {
            round: self.rounds,
            slow: false,
            area,
            page: None,
            patches: Vec::new(),
            languages: None,
            is_done: false,
            trouble: None,
            is_hidden: false,
            is_peeking: false,
            original: None,
        });
        if self.mode == Mode::Translate && self.phase != Phase::Selected {
            (self.selection, self.phase) = (area, Phase::Selected);
        }
        if self.mode == Mode::Translate && self.ahead.is_none() {
            self.read_ahead(cx);
        }
        self.say_if_slow(self.rounds, cx);
        self.go_on_translating(cx);
        cx.notify();
    }

    /// Goes on when the text was not read yet.
    pub(super) fn go_on_translating(&mut self, cx: &mut Context<Self>) {
        let waiting = self.translated.as_ref().filter(|it| it.page.is_none());
        let Some((round, area)) = waiting.map(|it| (it.round, it.area)) else {
            return;
        };
        match self.lines_in(area, cx) {
            Lines::Here(lines) => self.translate_lines(round, Task::ready(lines), cx),
            Lines::Coming(lines) => self.translate_lines(round, lines, cx),
            Lines::Later => {}
        }
    }

    fn translate_lines(&mut self, round: u32, lines: Task<Vec<TextLine>>, cx: &mut Context<Self>) {
        let image = self.editor.base.clone();
        // What is looked at most likely comes first.
        let front = self.window_under(self.mouse);
        let front = front.map(|window| self.in_picture(&window.frame));
        let (target, reads) = wanted(cx);
        cx.spawn(async move |this, cx| {
            let lines = lines.await;
            let base = image.clone();
            let studied = cx.background_spawn(async move {
                let page = Page::new(lines);
                let looks = cover::study(&base, &page);
                (Arc::new(page), Arc::new(looks))
            });
            let (page, looks) = studied.await;
            let texts = (0..page.blocks.len()).map(|block| (block, page.body(block)));
            let mut texts: Vec<(usize, String)> =
                texts.filter(|(_, text)| is_language(text)).collect();
            texts.sort_by_key(|(block, _)| {
                let area = page.block_area(*block);
                let is_front = front.is_some_and(|front| front.intersect(&area) == area);
                !is_front
            });
            let is_empty = texts.is_empty();
            let change = |cx: &mut gpui::AsyncApp, act: &mut dyn FnMut(&mut Translated)| {
                this.update(cx, |this, cx| {
                    let translated = this.translated.as_mut();
                    let translated = translated.filter(|it| it.round == round);
                    cx.notify();
                    translated.map(act).is_some()
                })
                .unwrap_or(false)
            };
            let is_wanted = change(cx, &mut |translated| {
                translated.page = Some(page.clone());
                translated.trouble = is_empty.then_some(Trouble::NoText);
                translated.is_done = is_empty;
            });
            if !is_wanted || is_empty {
                return;
            }
            let (blocks, texts): (Vec<usize>, Vec<String>) = texts.into_iter().unzip();
            let answers = translate_all(&texts, target.as_deref(), reads);
            let (mut trouble, mut names_labels) = (None, false);
            while let Ok(first) = answers.recv().await {
                let mut done = Vec::new();
                let mut next = Some(first);
                while let Some(answer) = next {
                    match answer {
                        Answer::Languages(from, to) => {
                            names_labels = has_labels(&from, &to);
                            change(cx, &mut |it| {
                                it.languages = Some((from.clone(), to.clone()));
                            });
                        }
                        Answer::Text(index, Outcome::Translated(text)) => {
                            let label = labels::in_chinese(&texts[index]);
                            let label = label.filter(|_| names_labels).map(str::to_owned);
                            done.push((blocks[index], label.unwrap_or_else(|| tidy(&text))));
                        }
                        Answer::Text(_, outcome) => trouble = trouble.or(Trouble::of(outcome)),
                    }
                    next = answers.try_recv().ok();
                }
                let (image, looks) = (image.clone(), looks.clone());
                let written = cx.background_spawn(async move {
                    let write = |(block, text): (usize, String)| {
                        let sprite = cover::cover(&image, &looks[block], &text)?;
                        let surface = Surface::new(&sprite.image);
                        Some(Patch {
                            block,
                            text,
                            sprite,
                            surface,
                        })
                    };
                    done.into_iter().filter_map(write).collect::<Vec<_>>()
                });
                let mut written = written.await;
                if !change(cx, &mut |it| it.patches.append(&mut written)) {
                    return;
                }
            }
            change(cx, &mut |it| {
                it.is_done = true;
                // One line in an odd language is no trouble as long as the rest is there.
                if it.patches.is_empty() {
                    it.trouble = Some(trouble.clone().unwrap_or(Trouble::NoNeed));
                }
            });
        })
        .detach();
    }

    /// Takes the translation away.
    pub(super) fn end_translation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(translated) = self.translated.take() else {
            return;
        };
        for patch in &translated.patches {
            patch.surface.release(window, cx);
        }
        if let Some(original) = translated.original {
            self.put_base(original, window, cx);
        }
        self.menu = None;
        cx.notify();
    }

    fn put_base(&mut self, base: Bitmap, window: &mut Window, cx: &mut Context<Self>) {
        self.surface.release(window, cx);
        self.surface = Surface::new(&base);
        self.editor.base = base;
    }

    pub(super) fn translate_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.end_translation(window, cx);
        self.start_translating(cx);
    }

    /// Translates the rest when the selection has grown beyond what was read.
    pub(super) fn keep_translated(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let area = self.translated.as_ref().map(|it| it.area);
        let selection = self.selection;
        if self.shows_translation()
            && area.is_some_and(|area| area.intersect(&selection) != selection)
        {
            self.translate_again(window, cx);
        }
    }

    /// Goes from the tools to the translation, which may be there already.
    pub(super) fn open_translation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editor.finish_typing(window, cx);
        self.editor.set_tool(None, window, cx);
        self.menu = None;
        let original = self.translated.as_mut().and_then(|it| it.original.take());
        match original {
            Some(original) => {
                self.put_base(original, window, cx);
                self.keep_translated(window, cx);
                cx.notify();
            }
            None => self.start_translating(cx),
        }
    }

    /// Goes on to the tools, with the translation in the picture.
    fn edit_translation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let composed = self.with_translation();
        let Some(translated) = &mut self.translated else {
            return;
        };
        translated.original = Some(self.editor.base.clone());
        if let Some(composed) = composed {
            self.put_base(composed, window, cx);
        }
        (self.mode, self.menu) = (Mode::Capture, None);
        cx.notify();
    }

    /// The picture with the translation in it, if that shows.
    pub(super) fn with_translation(&self) -> Option<Bitmap> {
        let translated = self.translated.as_ref()?;
        let shows = translated.original.is_none()
            && !translated.is_hidden
            && !translated.patches.is_empty();
        shows.then(|| {
            let sprites = translated.patches.iter().map(|patch| &patch.sprite);
            cover::lay(&self.editor.base, sprites)
        })
    }

    /// Whether what will be copied is not what was on the screen.
    pub(super) fn is_translated(&self) -> bool {
        self.translated
            .as_ref()
            .is_some_and(|it| !it.patches.is_empty() && !it.is_hidden)
    }

    /// What to draw over the picture.
    pub(super) fn written_over(&self) -> Vec<((f32, f32), Surface)> {
        let translated = self
            .translated
            .as_ref()
            .filter(|it| it.original.is_none() && !it.is_hidden && !it.is_peeking);
        let patches = translated.iter().flat_map(|it| &it.patches);
        patches
            .map(|patch| {
                let at = (patch.sprite.x as f32, patch.sprite.y as f32);
                (at, patch.surface.clone())
            })
            .collect()
    }

    /// Shows the original while a key is held.
    pub(super) fn peek(&mut self, is_held: bool, cx: &mut Context<Self>) {
        if let Some(translated) = &mut self.translated
            && translated.is_peeking != is_held
        {
            translated.is_peeking = is_held;
            cx.notify();
        }
    }

    /// Copies the text in the selection in the other language.
    pub(super) fn copy_translation(&mut self, cx: &mut Context<Self>) {
        let Some(translated) = &self.translated else {
            return;
        };
        let Some(page) = &translated.page else { return };
        let is_inside = |block: &usize| {
            let area = page.block_area(*block);
            let middle = At::new(area.x + area.width / 2., area.y + area.height / 2.);
            self.selection.contains(middle)
        };
        let text = |block: usize| {
            let patch = translated.patches.iter().find(|patch| patch.block == block);
            patch.map_or_else(|| page.block_text(block), |patch| patch.text.clone())
        };
        let blocks = (0..page.blocks.len()).filter(is_inside);
        let text = blocks.map(text).collect::<Vec<_>>().join("\n");
        if !text.is_empty() {
            leave(cx);
            copy_text(&text, cx);
        }
    }

    const fn languages_width() -> f32 {
        168.
    }

    pub(super) fn translated_width(roomy: bool) -> f32 {
        let buttons = ui::bar_width(6, 2, roomy) + ui::side(roomy);
        buttons + Self::languages_width() + copy_width(roomy) + 4.
    }

    /// What is translated to what, and what can be done with it.
    pub(super) fn translated_bar(
        &self,
        translated: &Translated,
        roomy: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = Theme::get(cx);
        let host = cx.entity();
        let label = match (&translated.trouble, &translated.languages) {
            (Some(Trouble::NoText | Trouble::NoNeed), _) => translated
                .trouble
                .as_ref()
                .map(Trouble::text)
                .unwrap_or_default(),
            (Some(_), _) => tr("未能翻译", "Not translated").into(),
            _ if translated.page.is_none() => progress(translated.slow).into(),
            (None, Some((from, to))) if translated.is_done => {
                format!("{} → {}", language_name(from), language_name(to))
            }
            _ => tr("正在翻译", "Translating").into(),
        };
        let is_open = self.menu == Some(Menu::Languages);
        let languages = div()
            .id("languages")
            .h(px(ui::side(roomy)))
            .min_w(px(Self::languages_width()))
            .px(px(8.))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(6.))
            .rounded(px(RADIUS))
            .when(is_open, |button| button.bg(theme.track))
            .when(!is_open, |button| {
                button.hover(|style| style.bg(theme.hover))
            })
            .child(label)
            .child(ui::icon(IconName::ChevronDown, 12.).text_color(theme.muted))
            .tooltip(|_, cx| {
                let hint = tr("选择翻译成的语言", "Translate to");
                ui::hint_view(hint.into(), "".into(), cx)
            })
            .on_click(cx.listener(|this, _, _, cx| {
                let is_open = this.menu == Some(Menu::Languages);
                this.menu = (!is_open).then_some(Menu::Languages);
                cx.notify();
            }));
        let nothing = translated.patches.is_empty();
        let button = |id, icon, hint: &'static str, keys: &'static str| {
            IconButton::new(id, icon, hint).keys(keys)
        };
        div()
            .flex()
            .items_center()
            .gap(px(2.))
            .child(toolbar::grip(&host, cx))
            .child(languages)
            .child(divider(cx))
            .child(
                button(
                    "original",
                    IconName::Eye,
                    tr("显示原文", "Show original"),
                    tr("按住空格", "Hold Space"),
                )
                .chosen(translated.is_hidden)
                .disabled(nothing)
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(translated) = &mut this.translated {
                        translated.is_hidden = !translated.is_hidden;
                    }
                    cx.notify();
                })),
            )
            .child(
                button(
                    "copy-text",
                    IconName::ClipboardType,
                    tr("复制译文", "Copy translation"),
                    "⇧⌘C",
                )
                .disabled(nothing)
                .on_click(cx.listener(|this, _, _, cx| this.copy_translation(cx))),
            )
            .child(
                button("edit", IconName::PenLine, tr("标注", "Mark up"), "")
                    .on_click(cx.listener(|this, _, window, cx| this.edit_translation(window, cx))),
            )
            .child(divider(cx))
            .child(
                button("close", IconName::X, tr("关闭", "Close"), "Esc").on_click(cx.listener(
                    |this, _, window, cx| match this.mode {
                        Mode::Translate => leave(cx),
                        _ => this.end_translation(window, cx),
                    },
                )),
            )
            .child(
                button("pin", IconName::Pin, tr("贴图", "Pin"), "⌘P")
                    .on_click(cx.listener(|this, _, window, cx| this.pin(window, cx))),
            )
            .child(
                button("save", IconName::Download, tr("保存", "Save"), "⌘S")
                    .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
            )
            .child(self.copy_button(false, roomy, cx))
    }

    /// The panel that belongs to the bar: the languages, or what went wrong.
    pub(super) fn translated_panel(
        &self,
        translated: &Translated,
        stand: &mut Stand,
        roomy: bool,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let row = if roomy { 38. } else { 28. };
        let has_list = self.menu == Some(Menu::Languages);
        let trouble = translated.trouble.as_ref();
        let trouble = trouble.filter(|it| !matches!(it, Trouble::NoText | Trouble::NoNeed));
        let (width, height) = match (has_list, trouble) {
            (true, _) => (LIST, row * (LANGUAGES.len() + 1) as f32 + 10.),
            (false, Some(_)) => (TROUBLE, 54.),
            (false, None) => return None,
        };
        let free = (self.top, self.frame.height);
        stand.panel_above = is_panel_above(stand.top, height, free, stand.second_above, roomy);
        let place = stand.panel(stand.left + 24. + width / 2., width, false, roomy);
        if let (false, Some(trouble)) = (has_list, trouble) {
            let panel = ui::panel(cx).p(px(12.)).child(trouble.show(cx));
            return Some(place.child(panel));
        }
        let chosen = Snipeek::get(cx).settings.translate_to.clone();
        let theme = Theme::get(cx);
        let choices = std::iter::once(None).chain(LANGUAGES.map(Some));
        let rows = choices.enumerate().map(|(index, choice)| {
            let is_chosen = chosen.as_deref() == choice;
            div()
                .id(("language", index))
                .h(px(row))
                .px(px(8.))
                .flex()
                .items_center()
                .justify_between()
                .rounded(px(RADIUS - 1.))
                .text_size(px(13.))
                .hover(|style| style.bg(theme.hover))
                .active(|style| style.bg(theme.line))
                .child(choice.map_or(tr("自动", "Automatic").into(), language_name))
                .when(is_chosen, |row| row.child(ui::icon(IconName::Check, 14.)))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.menu = None;
                    cx.notify();
                    if is_chosen {
                        return;
                    }
                    Snipeek::update_settings(cx, |settings| {
                        settings.translate_to = choice.map(str::to_owned);
                    });
                    this.translate_again(window, cx);
                }))
        });
        let list = ui::panel(cx).w(px(LIST)).p(px(4.)).children(rows);
        Some(place.child(list))
    }
}

/// Whether labels have a name of their own between two languages.
pub(super) fn has_labels(from: &str, to: &str) -> bool {
    from.starts_with("en") && matches!(to, "zh" | "zh-Hans" | "zh-CN")
}

/// What a language is called, or its tag for one that is rarely met.
fn language_name(tag: &str) -> String {
    let main = tag.split('-').next().unwrap_or_default();
    let is_traditional = ["Hant", "TW", "HK", "MO"]
        .iter()
        .any(|part| tag.contains(part));
    let name = match main {
        "zh" if is_traditional => tr("繁体中文", "Traditional Chinese"),
        "zh" => tr("简体中文", "Simplified Chinese"),
        "en" => tr("英语", "English"),
        "ja" => tr("日语", "Japanese"),
        "ko" => tr("韩语", "Korean"),
        "fr" => tr("法语", "French"),
        "de" => tr("德语", "German"),
        "es" => tr("西班牙语", "Spanish"),
        "pt" => tr("葡萄牙语", "Portuguese"),
        "it" => tr("意大利语", "Italian"),
        "ru" => tr("俄语", "Russian"),
        "ar" => tr("阿拉伯语", "Arabic"),
        "nl" => tr("荷兰语", "Dutch"),
        "pl" => tr("波兰语", "Polish"),
        "tr" => tr("土耳其语", "Turkish"),
        "uk" => tr("乌克兰语", "Ukrainian"),
        "vi" => tr("越南语", "Vietnamese"),
        "th" => tr("泰语", "Thai"),
        "id" => tr("印尼语", "Indonesian"),
        "hi" => tr("印地语", "Hindi"),
        _ => tag,
    };
    name.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_language_on_the_list_has_a_name() {
        for tag in LANGUAGES {
            assert_ne!(language_name(tag), tag);
        }
        assert_ne!(language_name("zh-TW"), language_name("zh"));
        assert_eq!(language_name("en-GB"), language_name("en"));
        assert_eq!(language_name("xx"), "xx");
    }
}
