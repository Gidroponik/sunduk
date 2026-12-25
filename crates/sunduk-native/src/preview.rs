//! A look inside a file without unpacking the archive.

use crate::app::{Place, Sunduk};
use crate::dialogs::PasswordFor;
use crate::job::{describe, password_problem};
use crate::ui::{Button, EDGE, FAINT, INK, LINE, PAPER, fact, icon, icon_button, scrollbar};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Div, Image, ImageFormat, ListHorizontalSizingBehavior, ObjectFit, SharedString,
    StyledImage, Task, UniformListScrollHandle, div, img, px, uniform_list,
};
use sunduk_core::{PreviewContent, SundukError, preview_entry};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

/// Files that are only passed on the way with the arrow keys are not read.
const SETTLE: Duration = Duration::from_millis(90);
/// Longer lines are cut: laying out a minified file of one line would stop the window.
const MAX_LINE: usize = 600;

#[derive(Default)]
enum Content {
    #[default]
    Nothing,
    Loading,
    Text { lines: Arc<Vec<SharedString>>, note: Option<&'static str> },
    Picture(Arc<Image>),
    Unknown,
    Failed(SundukError),
}

#[derive(Default)]
pub struct Preview {
    content: Content,
    scroll: UniformListScrollHandle,
    _load: Option<Task<()>>,
}

impl Preview {
    pub fn load(
        &mut self,
        archive: &Path,
        entry: String,
        password: Option<String>,
        cx: &mut Context<Sunduk>,
    ) {
        self.content = Content::Loading;
        let archive = archive.to_path_buf();
        self._load = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SETTLE).await;
            let read = cx.background_spawn(async move {
                match preview_entry(&archive, &entry, password.as_deref()) {
                    Ok(content) => prepare(content),
                    Err(error) => Content::Failed(error),
                }
            });
            let content = read.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(preview) = &mut this.preview {
                    preview.content = content;
                    cx.notify();
                }
            });
        }));
    }

    /// Gives back the memory of a decoded picture.
    pub fn release(self, cx: &mut Context<Sunduk>) {
        if let Content::Picture(picture) = self.content {
            picture.remove_asset(cx);
        }
    }
}

fn prepare(content: PreviewContent) -> Content {
    match content {
        PreviewContent::Text { text, truncated, .. } => Content::Text {
            lines: Arc::new(lines(&text)),
            note: truncated.then_some("Only the beginning is shown"),
        },
        PreviewContent::Image { mime, data, .. } => match picture_format(&mime) {
            Some(format) => Content::Picture(Arc::new(Image::from_bytes(format, data))),
            None => Content::Unknown,
        },
        PreviewContent::Binary { hex_head, .. } => Content::Text {
            lines: Arc::new(narrow_hex(&hex_head)),
            note: Some("No preview for this type of file"),
        },
    }
}

fn lines(text: &str) -> Vec<SharedString> {
    text.lines()
        .map(|line| match line.char_indices().nth(MAX_LINE) {
            Some((end, _)) => format!("{}…", &line[..end]).replace('\t', "    ").into(),
            None => line.replace('\t', "    ").into(),
        })
        .collect()
}

/// Splits the lines of the engine, `offset  16 bytes  |text|`, in two to fit the side panel.
fn narrow_hex(dump: &str) -> Vec<SharedString> {
    let mut rows = Vec::new();
    for (row, line) in dump.lines().enumerate() {
        let bytes: Vec<&str> = line.get(10..57).unwrap_or_default().split_whitespace().collect();
        let text = line.get(60..line.len().saturating_sub(1)).unwrap_or_default();
        for (half, part) in bytes.chunks(8).enumerate() {
            let start = half * 8;
            let text = text.get(start..start + part.len()).unwrap_or_default();
            let offset = row * 16 + start;
            rows.push(format!("{offset:04X}  {:<23}  {text}", part.join(" ")).into());
        }
    }
    rows
}

fn picture_format(mime: &str) -> Option<ImageFormat> {
    Some(match mime {
        "image/png" => ImageFormat::Png,
        "image/jpeg" => ImageFormat::Jpeg,
        "image/gif" => ImageFormat::Gif,
        "image/webp" => ImageFormat::Webp,
        "image/bmp" => ImageFormat::Bmp,
        "image/x-icon" => ImageFormat::Ico,
        "image/svg+xml" => ImageFormat::Svg,
        _ => return None,
    })
}

impl Sunduk {
    pub fn render_preview(&self, preview: &Preview, cx: &mut Context<Self>) -> Div {
        let lang = self.lang;
        let id = self.single();
        let title = match id {
            Some(id) => self.tree.node(id).name.clone(),
            None => lang.tr("Preview").into(),
        };
        let message = |text: SharedString| {
            div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(14.0))
                .p(px(20.0))
                .text_center()
                .text_color(FAINT)
                .child(text)
        };
        let body: AnyElement = match &preview.content {
            Content::Nothing => message(lang.tr("Select a file to look inside").into()).into_any_element(),
            Content::Loading => message(lang.tr("Loading...").into()).into_any_element(),
            Content::Unknown => {
                message(lang.tr("No preview for this type of file").into()).into_any_element()
            }
            Content::Failed(error) if password_problem(error).is_some() => {
                let wrong = password_problem(error) == Some(true);
                message(describe(error, lang).into())
                    .child(
                        Button::new("preview-password", lang.tr("Enter password"))
                            .no_focus()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.ask_password(PasswordFor::Keep, wrong, window, cx);
                            })),
                    )
                    .into_any_element()
            }
            Content::Failed(error) => message(describe(error, lang).into()).into_any_element(),
            Content::Picture(picture) => div()
                .flex_1()
                .min_h_0()
                .p(px(12.0))
                .child(
                    img(picture.clone())
                        .size_full()
                        .object_fit(ObjectFit::ScaleDown)
                        .with_fallback(move || {
                            div()
                                .text_color(FAINT)
                                .child(lang.tr("No preview for this type of file"))
                                .into_any_element()
                        }),
                )
                .into_any_element(),
            Content::Text { lines, .. } => {
                let lines = lines.clone();
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        uniform_list("preview-lines", lines.len(), move |range, _, _| {
                            range
                                .map(|line| {
                                    div()
                                        .h(px(18.0))
                                        .px(px(10.0))
                                        .whitespace_nowrap()
                                        .child(lines[line].clone())
                                })
                                .collect()
                        })
                        .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
                        .track_scroll(&preview.scroll)
                        .size_full()
                        .py(px(10.0))
                        .font_family("Consolas")
                        .text_color(INK),
                    )
                    .child(scrollbar("preview-scrollbar", &preview.scroll))
                    .into_any_element()
            }
        };
        let note = match &preview.content {
            Content::Text { note: Some(note), .. } => Some(lang.tr(note)),
            _ => None,
        };

        div()
            .flex()
            .flex_col()
            .w(px(360.0))
            .flex_none()
            .h_full()
            .border_1()
            .border_color(EDGE)
            .bg(PAPER)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.0))
                    .h(px(23.0))
                    .px(px(6.0))
                    .border_b_1()
                    .border_color(LINE)
                    .child(icon(IconName::Eye))
                    .child(div().flex_1().min_w_0().truncate().child(title))
                    .child(icon_button(
                        "close-preview",
                        IconName::X,
                        lang.tr("Close preview"),
                        true,
                        cx.listener(|this, _, _, cx| this.toggle_preview(cx)),
                    )),
            )
            .child(body)
            .children(note.map(|note| div().flex_none().px(px(12.0)).py(px(5.0)).text_color(FAINT).child(note)))
            .children(id.map(|id| self.render_facts(id)))
    }

    /// Size, date and the rest about one item.
    fn render_facts(&self, id: u32) -> Div {
        let lang = self.lang;
        let node = self.tree.node(id);
        let mut facts = div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(4.0))
            .px(px(12.0))
            .py(px(8.0))
            .border_t_1()
            .border_color(LINE);
        let path = match &self.place {
            Place::Archive { .. } => self.tree.path(id),
            Place::Disk(dir) => dir.join(self.tree.path(id)).to_string_lossy().into_owned(),
        };
        facts = facts.child(fact(lang.tr("Path"), path));
        if let Some(size) = node.size {
            facts = facts.child(fact(lang.tr("Size"), lang.bytes(size)));
        }
        if let Some(packed) = node.packed {
            facts = facts.child(fact(lang.tr("Packed"), lang.bytes(packed)));
        }
        if let Some(modified) = &node.modified {
            facts = facts.child(fact(lang.tr("Modified"), lang.date(modified)));
        }
        if let Some(method) = &node.method {
            facts = facts.child(fact(lang.tr("Method"), method.clone()));
        }
        facts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hex_dump_fits_the_panel() {
        let bytes: Vec<u8> = (0..27).chain(*b"|Az").collect();
        let content = sunduk_core::preview::build_preview("data.bin", &bytes, 30);
        let PreviewContent::Binary { hex_head, .. } = content else { panic!("not binary") };
        let rows = narrow_hex(&hex_head);
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[1], "0008  08 09 0A 0B 0C 0D 0E 0F  ........");
        assert_eq!(rows[3], "0018  18 19 1A 7C 41 7A        ...|Az");
    }

    #[test]
    fn long_lines_are_cut_on_a_letter() {
        let text = format!("a\tb\r\n{}", "я".repeat(MAX_LINE + 5));
        let lines = lines(&text);
        assert_eq!(lines[0], "a    b");
        assert_eq!(lines[1].chars().count(), MAX_LINE + 1);
    }
}
