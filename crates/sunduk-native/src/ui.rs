//! The look of the program: light, square and dense, like the classic archivers for Windows.

use gpui_kit::assets::{IconName, icon_assets};
use gpui_kit::base::input::{Input, InputState};
use gpui_kit::base::{
    Scrollbar, ScrollbarHandle, ScrollbarMode, ScrollbarStyles, ScrollbarTheme, TestSupportExt,
    Theme, ThemeAppearance,
};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, AnyView, App, BoxShadow, ClickEvent, Div, ElementId, Entity, FontWeight, Hsla,
    Pixels, RenderOnce, Role, SharedString, Stateful, Window, WindowControlArea, div, hsla, point,
    px, relative, svg,
};

/// Dialogs, menus and bars.
pub const FACE: Hsla = grey(0.945);
/// Lists and text fields.
pub const PAPER: Hsla = grey(1.0);
pub const INK: Hsla = grey(0.1);
pub const SOFT: Hsla = grey(0.36);
pub const FAINT: Hsla = grey(0.5);
pub const LINE: Hsla = grey(0.86);
pub const EDGE: Hsla = grey(0.68);
pub const ACCENT: Hsla = blue(0.38);
/// Under the pointer.
pub const HOVER: Hsla = blue(0.95);
/// Marked rows and open menus.
pub const MARK: Hsla = blue(0.895);
pub const MARK_EDGE: Hsla = blue(0.76);
pub const DANGER: Hsla = Hsla { h: 0.01, s: 0.7, l: 0.42, a: 1.0 };

const fn grey(lightness: f32) -> Hsla {
    Hsla { h: 0.0, s: 0.0, l: lightness, a: 1.0 }
}

const fn blue(lightness: f32) -> Hsla {
    Hsla { h: 0.569, s: 1.0, l: lightness, a: 1.0 }
}

pub fn shadow() -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: hsla(0.0, 0.0, 0.0, 0.22),
        offset: point(px(0.0), px(3.0)),
        blur_radius: px(12.0),
        spread_radius: px(0.0),
        inset: false,
    }]
}

icon_assets!(pub Symbols, [
    Check, ChevronDown, ChevronRight, ChevronUp, CircleAlert, CircleCheck, Eye, EyeOff, Lock,
    Minus, Pause, Search, Square, X,
]);

pub fn setup(cx: &mut App) {
    let theme = Theme::global_mut(cx);
    theme.appearance = ThemeAppearance::Light;
    let colors = &mut theme.tokens.colors;
    colors.background = PAPER;
    colors.surface = PAPER;
    colors.foreground = INK;
    colors.surface_foreground = INK;
    colors.muted_foreground = FAINT;
    colors.border = LINE;
    colors.selection = blue(0.8);
    theme.scrollbar = ScrollbarTheme::new().with_mode(ScrollbarMode::Always).with_styles(
        ScrollbarStyles::default()
            .thumb(|thumb| thumb.bg(grey(0.76)).width(px(8.0)).radius(px(4.0)))
            .thumb_hover(|thumb| thumb.bg(grey(0.6)))
            .thumb_active(|thumb| thumb.bg(grey(0.5))),
    );
}

pub fn icon(name: IconName) -> gpui_kit::Svg {
    svg().path(name.path()).flex_none().size(px(14.0)).text_color(SOFT)
}

type OnClick = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// A push button. The main one of a dialog has a blue frame.
#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    label: SharedString,
    primary: bool,
    disabled: bool,
    in_tab_order: bool,
    on_click: Option<OnClick>,
}

impl Button {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            primary: false,
            disabled: false,
            in_tab_order: true,
            on_click: None,
        }
    }

    pub fn primary(mut self) -> Self {
        self.primary = true;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// For buttons that must not take the keyboard away from the file list.
    pub fn no_focus(mut self) -> Self {
        self.in_tab_order = false;
        self
    }

    pub fn on_click(
        mut self,
        listener: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(listener));
        self
    }
}

impl RenderOnce for Button {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let edge = if self.primary && !self.disabled { ACCENT } else { EDGE };
        div()
            .id(self.id)
            .role(Role::Button)
            .aria_label(self.label.clone())
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .h(px(25.0))
            .min_w(px(82.0))
            .px(px(12.0))
            .rounded(px(3.0))
            .border_1()
            .border_color(if self.disabled { LINE } else { edge })
            .bg(if self.disabled { FACE } else { grey(0.99) })
            .text_color(if self.disabled { grey(0.62) } else { INK })
            .whitespace_nowrap()
            .when(!self.disabled, |this| {
                this.hover(|style| style.bg(HOVER).border_color(ACCENT))
                    .active(|style| style.bg(MARK).border_color(ACCENT))
                    .when_some(self.on_click, |this, listener| {
                        this.on_click(move |event, window, cx| {
                            cx.stop_propagation();
                            listener(event, window, cx)
                        })
                    })
            })
            .when(self.in_tab_order && !self.disabled, |this| {
                this.focusable()
                    .tab_index(0)
                    .focus_visible(|style| style.bg(HOVER).border_color(ACCENT))
            })
            .child(self.label)
            .test_support()
    }
}

/// A bare symbol, for the places inside and next to other controls.
pub fn icon_button(
    id: impl Into<ElementId>,
    name: IconName,
    hint: impl Into<SharedString>,
    enabled: bool,
    listener: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let hint = hint.into();
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(hint.clone())
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(20.0))
        .rounded(px(3.0))
        .child(icon(name).text_color(if enabled { SOFT } else { grey(0.75) }))
        .when(enabled, |this| {
            this.hover(|style| style.bg(MARK)).on_click(move |event, window, cx| {
                cx.stop_propagation();
                listener(event, window, cx)
            })
        })
        .tooltip(tip(hint))
        .test_support()
        .into_any_element()
}

/// A round (one of several) or a square (on or off) mark with words next to it.
fn mark_button(
    id: ElementId,
    label: SharedString,
    enabled: bool,
    mark: Div,
    listener: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    div()
        .id(id)
        .aria_label(label.clone())
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.0))
        .h(px(20.0))
        .px(px(2.0))
        .rounded(px(3.0))
        .border_1()
        .border_color(hsla(0.0, 0.0, 0.0, 0.0))
        .child(mark)
        .child(label)
        .when(!enabled, |this| this.text_color(grey(0.62)))
        .when(enabled, |this| {
            this.focusable()
                .tab_index(0)
                .focus_visible(|style| style.border_color(EDGE))
                .on_click(move |event, window, cx| {
                    cx.stop_propagation();
                    listener(event, window, cx)
                })
        })
        .test_support()
        .into_any_element()
}

fn mark_frame(on: bool, enabled: bool) -> Div {
    let ink = match (enabled, on) {
        (false, _) => grey(0.75),
        (true, true) => ACCENT,
        (true, false) => grey(0.45),
    };
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(14.0))
        .border_1()
        .border_color(ink)
        .bg(PAPER)
}

pub fn radio(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    on: bool,
    listener: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let mark = mark_frame(on, true)
        .rounded_full()
        .when(on, |this| this.child(div().size(px(7.0)).rounded_full().bg(ACCENT)));
    mark_button(id.into(), label.into(), true, mark, listener)
}

pub fn check(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    on: bool,
    enabled: bool,
    listener: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let ink = if enabled { ACCENT } else { grey(0.75) };
    let mark = mark_frame(on, enabled).rounded(px(2.0)).when(on, |this| {
        this.child(icon(IconName::Check).size(px(11.0)).text_color(ink))
    });
    mark_button(id.into(), label.into(), enabled, mark, listener)
}

struct Tip(SharedString);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().pl(px(6.0)).pt(px(8.0)).child(
            div()
                .px(px(7.0))
                .py(px(3.0))
                .rounded(px(3.0))
                .bg(PAPER)
                .border_1()
                .border_color(EDGE)
                .shadow(shadow())
                .font_family("Segoe UI")
                .text_size(px(12.0))
                .text_color(INK)
                .child(self.0.clone()),
        )
    }
}

pub fn tip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView {
    let text = text.into();
    move |_, cx| cx.new(|_| Tip(text.clone())).into()
}

/// The frame of text fields and drop-down lists.
pub fn field_frame(focused: bool, enabled: bool) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(4.0))
        .h(px(24.0))
        .px(px(6.0))
        .rounded(px(2.0))
        .bg(if enabled { PAPER } else { FACE })
        .border_1()
        .border_color(if focused { ACCENT } else { EDGE })
        .when(!enabled, |this| this.text_color(grey(0.62)))
}

pub fn text_field(state: &Entity<InputState>, focused: bool, enabled: bool) -> Div {
    field_frame(focused, enabled).child(div().flex_1().min_w_0().child(Input::new(state)))
}

pub fn progress_bar(percent: Option<f32>) -> Div {
    let part = percent.unwrap_or(0.0).clamp(0.0, 100.0) / 100.0;
    div()
        .w_full()
        .h(px(16.0))
        .p(px(1.0))
        .bg(PAPER)
        .border_1()
        .border_color(EDGE)
        .child(div().h_full().w(relative(part)).bg(hsla(0.36, 0.72, 0.42, 1.0)))
}

/// Controls that belong together, in a frame with a title.
pub fn group(title: impl Into<SharedString>, body: Div) -> Div {
    // The title comes last, because it lies over the line of the frame.
    div().relative().pt(px(8.0)).flex().flex_col().child(body).child(
        div()
            .absolute()
            .top(px(0.0))
            .left(px(8.0))
            .px(px(3.0))
            .bg(FACE)
            .text_color(SOFT)
            .line_height(px(16.0))
            .child(title.into()),
    )
}

/// The frame and the inside of a [`group`].
pub fn group_body() -> Div {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .gap(px(5.0))
        .p(px(10.0))
        .pt(px(13.0))
        .rounded(px(3.0))
        .border_1()
        .border_color(LINE)
}

/// A caption above a control.
pub fn labelled(text: impl Into<SharedString>, control: impl IntoElement) -> Div {
    div().flex().flex_col().gap(px(3.0)).child(div().child(text.into())).child(control)
}

pub fn row() -> Div {
    div().flex().items_center().gap(px(8.0))
}

/// The heads of the pages of a dialog.
pub fn tab(
    id: &'static str,
    label: &'static str,
    open: bool,
    listener: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    div()
        .id(id)
        .role(Role::Tab)
        .aria_label(label)
        .px(px(12.0))
        .h(px(25.0))
        .flex()
        .items_center()
        .border_1()
        .border_color(EDGE)
        .rounded_t(px(3.0))
        .map(|this| {
            // The open page and its head are one sheet.
            if open {
                this.bg(FACE).border_b_0().font_weight(FontWeight::MEDIUM)
            } else {
                this.bg(grey(0.9)).text_color(SOFT).hover(|style| style.bg(HOVER))
            }
        })
        .child(label)
        .on_click(move |event, window, cx| {
            cx.stop_propagation();
            listener(event, window, cx)
        })
        .test_support()
        .into_any_element()
}

/// The title of a dialog. The small windows are moved by it.
pub fn dialog_title(title: SharedString, close: AnyElement) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(px(31.0))
        .pr(px(6.0))
        .bg(PAPER)
        .border_b_1()
        .border_color(LINE)
        .child(
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .h_full()
                .items_center()
                .gap(px(7.0))
                .px(px(10.0))
                .window_control_area(WindowControlArea::Drag)
                .child(crate::art::art(crate::art::Art::SmallLogo, 16.0))
                .child(div().truncate().child(title)),
        )
        .child(close)
}

/// The dialog itself, without the window behind it.
pub fn dialog(title: impl Into<SharedString>, width: Pixels, close: AnyElement) -> Stateful<Div> {
    div()
        .id("dialog")
        .occlude()
        .flex()
        .flex_col()
        .w(width)
        .max_w(relative(0.98))
        .max_h(relative(0.98))
        .bg(FACE)
        .text_color(INK)
        .child(dialog_title(title.into(), close))
}

/// Everything between the title and the buttons.
pub fn dialog_body() -> Div {
    div().flex().flex_col().flex_1().min_h_0().gap(px(10.0)).p(px(12.0)).pb(px(6.0))
}

/// Covers the window behind a dialog and keeps clicks away from it.
pub fn backdrop(content: impl IntoElement) -> Div {
    div()
        .absolute()
        .inset_0()
        .occlude()
        .flex()
        .items_center()
        .justify_center()
        .bg(hsla(0.0, 0.0, 0.0, 0.16))
        .child(content)
}

/// The buttons at the bottom of a dialog.
pub fn footer() -> Div {
    div().flex().flex_none().justify_end().items_center().gap(px(8.0)).px(px(12.0)).py(px(10.0))
}

pub fn scrollbar<H: ScrollbarHandle + Clone>(id: &'static str, handle: &H) -> Div {
    div().absolute().inset_0().child(Scrollbar::vertical(handle).id(id))
}

/// A line with a caption on the left and a value on the right.
pub fn fact(name: impl Into<SharedString>, value: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .gap(px(10.0))
        .child(div().w(px(120.0)).flex_none().text_color(SOFT).child(name.into()))
        .child(div().flex_1().min_w_0().child(value.into()))
}

pub fn warning_line(text: SharedString) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .text_color(DANGER)
        .child(icon(IconName::CircleAlert).text_color(DANGER))
        .child(div().flex_1().min_w_0().child(text))
}
