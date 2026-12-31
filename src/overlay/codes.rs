//! The QR codes in the selection: what they say, and what can be done with it.

use snipeek_platform::codes::{self, Code};

use super::*;

const WIDTH: f32 = 360.;
/// The least room that is left for the text beside the buttons.
const TEXT: f32 = 206.;
const LINE: f32 = 18.;
/// So many codes show at once. The others are scrolled to.
const SHOWN: usize = 4;

#[derive(Default)]
pub(super) struct Codes {
    /// The selection that was looked at last.
    area: Option<Rect>,
    round: u32,
    pub(super) found: Vec<Code>,
}

impl Codes {
    /// Starts over, as with another picture.
    pub(super) fn forget(&mut self) {
        self.area = None;
        self.round += 1;
        self.found.clear();
    }
}

impl Overlay {
    /// Looks for codes in the selection when that has changed.
    pub(super) fn look_for_codes(&mut self, cx: &mut Context<Self>) {
        let area = self.selection;
        if self.codes.area == Some(area) {
            return;
        }
        self.codes.area = Some(area);
        self.codes.round += 1;
        let round = self.codes.round;
        // Until it is done, the ones still inside are kept, so that the button does not blink.
        let is_inside = |code: &Code| code.rect.intersect(&area) == code.rect;
        self.codes.found.retain(is_inside);
        let image = self.editor.base.clone();
        cx.spawn(async move |this, cx| {
            let found = cx
                .background_spawn(async move { codes::find(&image.crop(area)?) })
                .await;
            let mut found = found.unwrap_or_else(|error| {
                eprintln!("no codes can be looked for: {error:#}");
                Vec::new()
            });
            for code in &mut found {
                code.rect = code.rect.translate(area.x, area.y);
            }
            let _ = this.update(cx, |this, cx| {
                if this.codes.round != round {
                    return;
                }
                if found.is_empty() && this.menu == Some(Menu::Codes) {
                    this.menu = None;
                }
                this.codes.found = found;
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) const CODES_WIDTH: f32 = WIDTH;

    pub(super) fn codes_height(&self, roomy: bool) -> f32 {
        let rows = self.codes.found.iter().take(SHOWN);
        let rows: f32 = rows.map(|code| row_height(&code.text, roomy)).sum();
        rows + 8. + 2.
    }

    /// What the codes say, each with what can be done with it.
    pub(super) fn codes_panel(&self, roomy: bool, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let row = |(index, code): (usize, &Code)| {
            let (copied, opened) = (code.text.clone(), code.text.clone());
            let button = |id: &'static str, label| {
                ui::text_button((id, index), label, ui::Weight::Plain, cx)
            };
            let open = is_link(&code.text).then(|| {
                button("open-code", tr("打开", "Open")).on_click(move |_, _, cx| {
                    leave(cx);
                    cx.open_url(opened.trim());
                })
            });
            let copy = button("copy-code", tr("复制", "Copy")).on_click(move |_, _, cx| {
                leave(cx);
                copy_text(&copied, cx);
            });
            div()
                .h(px(row_height(&code.text, roomy)))
                .flex_none()
                .pl(px(8.))
                .pr(px(4.))
                .flex()
                .items_center()
                .gap(px(6.))
                .when(index > 0, |row| row.border_t_1().border_color(theme.line))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .pr(px(6.))
                        .text_size(px(13.))
                        .line_height(px(LINE))
                        .line_clamp(lines(&code.text))
                        .child(SharedString::from(shown(&code.text))),
                )
                .children(open)
                .child(copy)
        };
        let rows: Vec<Div> = self.codes.found.iter().enumerate().map(row).collect();
        ui::panel(cx).w(px(WIDTH)).p(px(4.)).child(
            div()
                .id("codes")
                .max_h(px(self.codes_height(roomy) - 10.))
                .flex()
                .flex_col()
                .overflow_y_scroll()
                .children(rows),
        )
    }
}

/// As much of a text as could ever show, in one piece.
fn shown(text: &str) -> String {
    let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
    words.chars().take(240).collect()
}

/// About how many lines a text takes, of which no more than three show.
fn lines(text: &str) -> usize {
    let width = |letter: char| if letter.is_ascii() { 7.6 } else { 13.5 };
    let width: f32 = shown(text).chars().map(width).sum();
    ((width / TEXT).ceil() as usize).clamp(1, 3)
}

fn row_height(text: &str, roomy: bool) -> f32 {
    let button = if roomy { 38. } else { 28. };
    (lines(text) as f32 * LINE).max(button) + 12.
}

/// Whether a text is nothing but the address of a page. Other addresses may start something in an
/// app, so they are only copied.
fn is_link(text: &str) -> bool {
    let text = text.trim();
    let rest = ["https://", "http://"].into_iter().find_map(|start| {
        let head = text.get(..start.len())?;
        head.eq_ignore_ascii_case(start)
            .then(|| &text[start.len()..])
    });
    let is_plain = |rest: &str| !rest.contains(|c: char| c.is_whitespace() || c.is_control());
    rest.is_some_and(|rest| is_plain(rest) && rest.starts_with(char::is_alphanumeric))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_addresses_of_pages_can_be_opened() {
        for link in [
            "https://example.com",
            " HTTP://example.com/a?b=1#c\n",
            "https://例子.中国/路径",
        ] {
            assert!(is_link(link), "{link}");
        }
        for other in [
            "",
            "https://",
            "https:///etc",
            "file:///etc/hosts",
            "example.com",
            "javascript:alert(1)",
            "https://a.com and more",
            "WIFI:T:WPA;S:Office;P:test-1234;;",
            "二维码",
        ] {
            assert!(!is_link(other), "{other}");
        }
    }

    #[test]
    fn a_row_has_room_for_up_to_three_lines() {
        assert_eq!(lines("短"), 1);
        assert_eq!(lines("https://example.com/snipeek?from=code"), 2);
        assert_eq!(lines(&"很长".repeat(500)), 3);
        assert_eq!(shown("a\n b\t\tc "), "a b c");
        assert!(row_height("a", true) > row_height("a", false));
        assert!(row_height(&"很长".repeat(500), false) >= 3. * LINE);
    }
}
