//! Waiting, nothing to show, failure, running work, and the place for a program's own
//! drawing.

use super::{
    Button, Handler, IconButton, NativeTheme, Progress, controls::icon_in, dip, gpui_rgb, handler,
};
use crate::{Icon, Theme};
use gpui::{
    App, Bounds, Canvas, ClickEvent, ElementId, IntoElement, Pixels, RenderOnce, SharedString,
    Window, canvas, div, prelude::*,
};

/// A line in place of content that is being read: "Чтение папки…". Show it only when the
/// answer takes longer than 300 ms; nothing is dimmed and no skeletons are drawn.
#[derive(IntoElement)]
pub struct Loading(SharedString);

impl Loading {
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self(text.into())
    }
}

impl RenderOnce for Loading {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = NativeTheme::get(cx).tokens;
        div()
            .flex_1()
            .min_h_0()
            .p(dip(t.metrics.gap_xl))
            .text_color(gpui_rgb(t.colors.muted))
            .child(self.0)
    }
}

/// One muted line in the middle of an area with nothing in it, and at most one button.
#[derive(IntoElement)]
pub struct Empty {
    text: SharedString,
    action: Option<(SharedString, Handler<ClickEvent>)>,
}

impl Empty {
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self {
            text: text.into(),
            action: None,
        }
    }

    /// The one thing that can be done about it.
    pub fn action(
        mut self,
        label: impl Into<SharedString>,
        f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.action = Some((label.into(), handler(f)));
        self
    }
}

impl RenderOnce for Empty {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = NativeTheme::get(cx).tokens;
        div()
            .flex_1()
            .min_h_0()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(dip(t.metrics.gap_md))
            .p(dip(t.metrics.gap_xl))
            .text_color(gpui_rgb(t.colors.muted))
            .child(div().max_w_full().child(self.text))
            .children(self.action.map(|(label, action)| {
                Button::new("empty-action", label)
                    .on_click(move |event, window, cx| action(event, window, cx))
            }))
    }
}

/// A notice above the content: what failed and why, with the way out at the right.
/// Without [`Banner::error`] it is a neutral notice.
#[derive(IntoElement)]
pub struct Banner {
    id: ElementId,
    text: SharedString,
    error: bool,
    action: Option<(SharedString, Handler<ClickEvent>)>,
    dismiss: Option<(SharedString, Handler<ClickEvent>)>,
}

impl Banner {
    pub fn new(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            text: text.into(),
            error: false,
            action: None,
            dismiss: None,
        }
    }

    pub fn error(mut self) -> Self {
        self.error = true;
        self
    }

    /// "Повторить", "Открыть параметры".
    pub fn action(
        mut self,
        label: impl Into<SharedString>,
        f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.action = Some((label.into(), handler(f)));
        self
    }

    /// A close button; `label` is its tooltip.
    pub fn dismiss(
        mut self,
        label: impl Into<SharedString>,
        f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.dismiss = Some((label.into(), handler(f)));
        self
    }
}

impl RenderOnce for Banner {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = NativeTheme::get(cx).tokens;
        let (m, c) = (t.metrics, t.colors);
        let (icon, color, surface) = if self.error {
            (Icon::Warning, c.danger, c.danger_fill)
        } else {
            (Icon::Info, c.muted, c.panel)
        };
        div()
            .id(self.id)
            .w_full()
            .flex()
            .flex_none()
            .items_center()
            .gap(dip(m.gap_md))
            .px(dip(m.gap_md))
            .py(dip(m.gap_sm))
            .bg(gpui_rgb(surface))
            .border_b_1()
            .border_color(gpui_rgb(c.rule))
            .child(icon_in(icon, color, cx))
            .child(div().flex_1().min_w_0().child(self.text))
            .children(self.action.map(|(label, action)| {
                Button::new("banner-action", label)
                    .on_click(move |event, window, cx| action(event, window, cx))
            }))
            .children(self.dismiss.map(|(label, action)| {
                IconButton::new("banner-dismiss", Icon::Dismiss, label)
                    .on_click(move |event, window, cx| action(event, window, cx))
            }))
    }
}

/// One piece of running work: what is happening and to what at the left, a number at the
/// right, the bar under them, and quiet actions (pause, cancel, retry) beside it.
#[derive(IntoElement)]
pub struct ProgressRow {
    id: ElementId,
    label: SharedString,
    value: SharedString,
    fraction: Option<f32>,
    error: Option<SharedString>,
    actions: Vec<(Icon, SharedString, Handler<ClickEvent>)>,
}

impl ProgressRow {
    /// `fraction` is `None` while the duration is unknown.
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        fraction: Option<f32>,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            value: SharedString::default(),
            fraction,
            error: None,
            actions: Vec::new(),
        }
    }

    /// The number at the right: a share, a speed, the time left.
    pub fn value(mut self, value: impl Into<SharedString>) -> Self {
        self.value = value.into();
        self
    }

    /// The work failed: the reason replaces the number and the bar turns to `danger`.
    pub fn error(mut self, error: Option<SharedString>) -> Self {
        self.error = error;
        self
    }

    pub fn action(
        mut self,
        icon: Icon,
        label: impl Into<SharedString>,
        f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.actions.push((icon, label.into(), handler(f)));
        self
    }
}

impl RenderOnce for ProgressRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = NativeTheme::get(cx).tokens;
        let (m, c) = (t.metrics, t.colors);
        let failed = self.error.is_some();
        let fraction = if failed {
            Some(self.fraction.unwrap_or(1.0))
        } else {
            self.fraction
        };
        let actions = self
            .actions
            .into_iter()
            .enumerate()
            .map(|(at, (icon, label, action))| {
                IconButton::new(("progress-action", at), icon, label)
                    .on_click(move |event, window, cx| action(event, window, cx))
            });
        div()
            .id(self.id)
            .w_full()
            .min_h(dip(m.settings_row_min_height))
            .flex()
            .flex_none()
            .items_center()
            .gap(dip(m.gap_md))
            .py(dip(m.gap_sm))
            .border_b_1()
            .border_color(gpui_rgb(c.rule))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(dip(m.gap_sm))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(dip(m.gap_md))
                            .children(failed.then(|| icon_in(Icon::Warning, c.danger, cx)))
                            .child(div().flex_1().min_w_0().truncate().child(self.label))
                            .child(
                                div()
                                    .flex_shrink_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(dip(t.typography.secondary_size))
                                    .text_color(gpui_rgb(c.muted))
                                    .child(self.error.unwrap_or(self.value)),
                            ),
                    )
                    .child(Progress::new(fraction).danger(failed)),
            )
            .children(actions)
    }
}

/// The place for a part the catalog does not have: a table, a chart, a canvas.
///
/// `paint` gets the area in window coordinates and the [`Theme`] in use, and draws with
/// GPUI's paint calls (`window.paint_quad`, `paint_path`, `paint_svg`, text shaping). Take
/// every colour and size from the theme, and icons from [`Icon::svg`](crate::Icon::svg):
/// the part then follows the profile like the rest of the window. Size the returned element
/// like any other (`.h(..)`, `.flex_1()`), and wrap it in a `div().id(..)` with handlers
/// for pointer and keys.
pub fn custom(
    paint: impl FnOnce(Bounds<Pixels>, Theme, &mut Window, &mut App) + 'static,
) -> Canvas<()> {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, cx| {
            let theme = NativeTheme::get(cx).tokens;
            paint(bounds, theme, window, cx)
        },
    )
}
