//! Choosing the font of a text.

use gpui::{
    App, AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement,
    KeyDownEvent, ParentElement, Render, ScrollStrategy, SharedString, Styled, Subscription,
    UniformListScrollHandle, Window, div, prelude::*, px, uniform_list,
};
use snipeek_core::text::{self, Family, Font};

use crate::lang::{self, tr};
use crate::palette::Palette;
use crate::text_input::{TextEvent, TextInput};
use crate::theme::{RADIUS, Theme};
use crate::touch;
use crate::ui::{self, IconName, icon};

const PADDING: f32 = 6.;
const BETWEEN: f32 = 6.;
/// How many rows show at once.
const ROWS: usize = 9;
/// How many of the last fonts are kept.
pub const KEPT: usize = 5;
/// The Chinese fonts that are used most, which come before the others.
const COMMON: [&str; 6] = [
    "PingFang SC",
    "Songti SC",
    "Kaiti SC",
    "Heiti SC",
    "Yuanti SC",
    "Hiragino Sans GB",
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FontsEvent {
    /// The font, and whether it was meant, or is only passed on the way to another.
    Changed(Font, bool),
    Closed,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Row {
    Heading(&'static str),
    Font(Font),
}

pub struct Fonts {
    font: Font,
    kept: Vec<Font>,
    rows: Vec<Row>,
    search: Entity<TextInput>,
    scroll: UniformListScrollHandle,
    _typed: Subscription,
}

impl EventEmitter<FontsEvent> for Fonts {}

impl Focusable for Fonts {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.search.focus_handle(cx)
    }
}

impl Fonts {
    pub fn new(font: Font, kept: Vec<Font>, cx: &mut Context<Self>) -> Self {
        let search =
            cx.new(|cx| TextInput::new("", cx).placeholder(tr("搜索字体", "Search fonts")));
        let typed = cx.subscribe(&search, |this, search, event, cx| match event {
            TextEvent::Changed => {
                let wanted = search.read(cx).text().to_owned();
                this.rows = rows(text::families(), &this.kept, &wanted, lang::is_chinese());
                this.show_font(ScrollStrategy::Top);
                cx.notify();
            }
            TextEvent::Submitted => {
                // The first one that was found, unless one of them was come to with the keys.
                if this.place().is_none() {
                    this.font = beside(&this.rows, None, true).unwrap_or(this.font);
                }
                cx.emit(FontsEvent::Changed(this.font, true));
            }
            TextEvent::Cancelled => cx.emit(FontsEvent::Closed),
        });
        let this = Self {
            font,
            rows: rows(text::families(), &kept, "", lang::is_chinese()),
            kept,
            search,
            scroll: UniformListScrollHandle::new(),
            _typed: typed,
        };
        this.show_font(ScrollStrategy::Center);
        this
    }

    pub const fn width() -> f32 {
        Palette::width()
    }

    /// The height it takes with its padding.
    pub fn height(roomy: bool) -> f32 {
        let row = row_height(roomy);
        PADDING * 2. + 2. + row + BETWEEN + row * ROWS as f32
    }

    fn place(&self) -> Option<usize> {
        let chosen = Row::Font(self.font);
        self.rows.iter().position(|row| *row == chosen)
    }

    fn show_font(&self, strategy: ScrollStrategy) {
        self.scroll
            .scroll_to_item(self.place().unwrap_or(0), strategy);
    }

    fn key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        // While composing, every key belongs to the input method.
        if self.search.read(cx).marked().is_some() {
            return;
        }
        let down = match event.keystroke.key.as_str() {
            "up" => false,
            "down" => true,
            _ => return,
        };
        cx.stop_propagation();
        if let Some(font) = beside(&self.rows, self.place(), down) {
            self.font = font;
            self.show_font(ScrollStrategy::Nearest);
            cx.emit(FontsEvent::Changed(font, false));
            cx.notify();
        }
    }
}

fn row_height(roomy: bool) -> f32 {
    if roomy { 40. } else { 28. }
}

/// The font above or below a row, or the first one when none is chosen.
fn beside(rows: &[Row], from: Option<usize>, down: bool) -> Option<Font> {
    let font = |row: &Row| match row {
        Row::Font(font) => Some(*font),
        Row::Heading(_) => None,
    };
    match (from, down) {
        (None, _) => rows.iter().find_map(font),
        (Some(from), true) => rows[from + 1..].iter().find_map(font),
        (Some(from), false) => rows[..from].iter().rev().find_map(font),
    }
}

/// What a font is called in the language of the interface.
pub fn name_of(font: Font) -> SharedString {
    let Some(name) = font.name() else {
        return tr("默认字体", "Default").into();
    };
    let family = text::families().iter().find(|family| family.font == font);
    family.map_or(name.into(), |family| name_in(family, lang::is_chinese()))
}

fn name_in(family: &Family, chinese: bool) -> SharedString {
    match &family.chinese_name {
        Some(name) if chinese => name.clone().into(),
        _ => family.name.into(),
    }
}

/// The fonts that a search finds, or all of them, with those first that are more likely wanted.
fn rows(families: &[Family], kept: &[Font], wanted: &str, chinese: bool) -> Vec<Row> {
    let wanted = wanted.trim().to_lowercase();
    let is_wanted = |family: &&Family| {
        let other = family.chinese_name.as_deref().unwrap_or_default();
        family.name.to_lowercase().contains(&wanted) || other.to_lowercase().contains(&wanted)
    };
    let place = |family: &Family| {
        let common = COMMON.iter().position(|name| *name == family.name);
        let is_traditional = [" TC", " HK", " MO"]
            .iter()
            .any(|end| family.name.ends_with(end));
        (common.unwrap_or(COMMON.len()), is_traditional)
    };
    let (mut own, other): (Vec<&Family>, Vec<&Family>) = families
        .iter()
        .filter(is_wanted)
        .partition(|family| family.is_chinese);
    own.sort_by_key(|family| place(family));
    let own = (tr("中文字体", "Chinese fonts"), own);
    let other = (tr("其他字体", "Fonts"), other);
    // Those of the language of the interface come first.
    let groups = if chinese { [own, other] } else { [other, own] };
    let mut rows = Vec::new();
    if wanted.is_empty() {
        rows.push(Row::Font(Font::default()));
        let known = |font: &&Font| families.iter().any(|family| family.font == **font);
        let kept: Vec<Row> = kept
            .iter()
            .filter(known)
            .map(|font| Row::Font(*font))
            .collect();
        if !kept.is_empty() {
            rows.push(Row::Heading(tr("最近使用", "Recent")));
            rows.extend(kept);
        }
    }
    for (heading, families) in groups {
        if !families.is_empty() {
            rows.push(Row::Heading(heading));
            rows.extend(families.iter().map(|family| Row::Font(family.font)));
        }
    }
    rows
}

impl Render for Fonts {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::get(cx);
        let roomy = touch::now_roomy();
        let height = row_height(roomy);
        let search = div()
            .h(px(height))
            .px(px(8.))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .rounded(px(RADIUS))
            .bg(theme.track)
            .child(icon(IconName::Search, 13.).text_color(theme.muted))
            .child(self.search.clone());
        let nothing = self.rows.is_empty().then(|| {
            div()
                .h(px(height * 2.))
                .flex()
                .items_center()
                .justify_center()
                .text_color(theme.muted)
                .child(tr("没有找到字体", "No fonts found"))
        });
        // A font can be among the recent ones as well, but is marked once.
        let chosen = self.place();
        let show = cx.processor(
            move |this: &mut Self, range: std::ops::Range<usize>, _, cx| {
                let theme = Theme::get(cx);
                range
                    .map(|index| {
                        let row = div()
                            .id(index)
                            .w_full()
                            .h(px(height))
                            .px(px(8.))
                            .flex()
                            .items_center()
                            .gap(px(8.));
                        let font = match this.rows[index] {
                            Row::Heading(name) => {
                                return row
                                    .pt(px(6.))
                                    .text_size(px(11.))
                                    .text_color(theme.muted)
                                    .child(name);
                            }
                            Row::Font(font) => font,
                        };
                        let name = div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(14.))
                            .when_some(font.name(), |name, family| name.font_family(family))
                            .child(name_of(font));
                        let is_chosen = chosen == Some(index);
                        row.rounded(px(RADIUS))
                            .when(is_chosen, |row| row.bg(theme.track))
                            .hover(|style| style.bg(theme.hover))
                            .active(|style| style.bg(theme.line))
                            .child(name)
                            .when(is_chosen, |row| row.child(icon(IconName::Check, 14.)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.font = font;
                                cx.emit(FontsEvent::Changed(font, true));
                            }))
                    })
                    .collect::<Vec<_>>()
            },
        );
        let list = uniform_list("fonts", self.rows.len(), show)
            .track_scroll(&self.scroll)
            .w_full()
            .h(px(height * ROWS as f32));
        ui::panel(cx)
            .w(px(Self::width()))
            .h(px(Self::height(roomy)))
            .p(px(PADDING))
            .flex()
            .flex_col()
            .gap(px(BETWEEN))
            .capture_key_down(cx.listener(Self::key_down))
            .child(search)
            .children(nothing)
            .when(!self.rows.is_empty(), |panel| panel.child(list))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn family(name: &str, chinese_name: Option<&str>) -> Family {
        let font = Font::named(name);
        Family {
            font,
            name: font.name().unwrap(),
            chinese_name: chinese_name.map(Into::into),
            is_chinese: chinese_name.is_some(),
        }
    }

    fn names(rows: &[Row]) -> Vec<&'static str> {
        let name = |row: &Row| match row {
            Row::Heading(_) => "-",
            Row::Font(font) => font.name().unwrap_or("usual"),
        };
        rows.iter().map(name).collect()
    }

    #[test]
    fn likely_fonts_come_first_and_a_search_knows_both_names() {
        let families = [
            family("Baoli SC", Some("报隶-简")),
            family("Georgia", None),
            family("Kaiti SC", Some("楷体-简")),
            family("Kaiti TC", Some("楷体-繁")),
            family("Menlo", None),
            family("Weibei SC", Some("魏碑-简")),
        ];
        let kept = [Font::named("Menlo"), Font::named("Gone")];
        assert_eq!(
            names(&rows(&families, &kept, "", true)),
            [
                "usual",
                "-",
                "Menlo",
                "-",
                "Kaiti SC",
                "Baoli SC",
                "Weibei SC",
                "Kaiti TC",
                "-",
                "Georgia",
                "Menlo"
            ]
        );
        let first = names(&rows(&families, &[], "", false))[2];
        assert_eq!(first, "Georgia");
        let found = |wanted: &str| names(&rows(&families, &kept, wanted, true));
        assert_eq!(found("楷"), ["-", "Kaiti SC", "Kaiti TC"]);
        assert_eq!(found(" kaiti s"), ["-", "Kaiti SC"]);
        assert_eq!(found("GEO"), ["-", "Georgia"]);
        assert!(found("nothing").is_empty());
    }

    #[test]
    fn the_arrow_keys_pass_over_headings() {
        let (a, b) = (Font::named("A"), Font::named("B"));
        let rows = [Row::Font(a), Row::Heading("-"), Row::Font(b)];
        assert_eq!(beside(&rows, Some(0), true), Some(b));
        assert_eq!(beside(&rows, Some(2), false), Some(a));
        assert_eq!(beside(&rows, Some(2), true), None);
        assert_eq!(beside(&rows, Some(0), false), None);
        assert_eq!(beside(&rows[1..], None, true), Some(b));
    }
}
