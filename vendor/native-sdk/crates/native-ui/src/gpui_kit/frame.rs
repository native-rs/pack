//! The window: title bar with the window's buttons, optional bars, sidebar, work area and
//! status bar, and the layer for a dialog.

use super::{CommandBar, Dialog, NativeTheme, Navigation, Tabs, controls::icon_in, dip, gpui_rgb};
use crate::Icon;
use gpui::{
    AnyElement, App, Div, ElementId, IntoElement, KeyDownEvent, RenderOnce, ScrollHandle,
    SharedString, Window, WindowControlArea, div, prelude::*, px,
};

/// The native. mark: two equal bars with an offset and a dot, on a 24 × 24 grid.
pub fn mark(size: f32, cx: &App) -> Div {
    let unit = size / 24.0;
    let ink = gpui_rgb(NativeTheme::get(cx).tokens.colors.ink);
    let bar = |x: f32, y: f32| {
        div()
            .absolute()
            .left(px(x * unit))
            .top(px(y * unit))
            .w(px(13.0 * unit))
            .h(px(5.6 * unit))
            .rounded(px(2.8 * unit))
            .bg(ink)
    };
    div()
        .relative()
        .flex_shrink_0()
        .size(px(size))
        .child(bar(3.0, 5.2))
        .child(bar(8.0, 13.2))
        .child(
            div()
                .absolute()
                .left(px(2.2 * unit))
                .top(px(13.8 * unit))
                .size(px(4.4 * unit))
                .rounded(px(2.2 * unit))
                .bg(ink),
        )
}

/// The root of a window. Give it the parts the program has; the rest is left out.
///
/// The frame (title bar, address strip, sidebar, status bar) lies on the window's material;
/// the work area is opaque `paper`. Tab and Shift+Tab move between controls; below
/// `sidebar_rail_below` the sidebar becomes a strip of icons.
#[derive(IntoElement)]
pub struct Frame {
    name: SharedString,
    tabs: Option<Tabs>,
    address: Option<AnyElement>,
    sidebar: Option<Navigation>,
    sidebar_footer: Option<Navigation>,
    commands: Option<CommandBar>,
    content: Option<AnyElement>,
    status: Option<(SharedString, SharedString)>,
    dialog: Option<Dialog>,
    on_key: Option<super::Handler<KeyDownEvent>>,
}

impl Frame {
    /// `name` is the short name of the program shown at the left of the title bar.
    pub fn new(name: impl Into<SharedString>) -> Self {
        Self {
            name: name.into(),
            tabs: None,
            address: None,
            sidebar: None,
            sidebar_footer: None,
            commands: None,
            content: None,
            status: None,
            dialog: None,
            on_key: None,
        }
    }

    /// Tabs stand in the title bar.
    pub fn tabs(mut self, tabs: Tabs) -> Self {
        self.tabs = Some(tabs);
        self
    }

    /// The strip under the title bar: usually a search or address field, with buttons.
    pub fn address(mut self, address: impl IntoElement) -> Self {
        self.address = Some(address.into_any_element());
        self
    }

    pub fn sidebar(mut self, navigation: Navigation) -> Self {
        self.sidebar = Some(navigation);
        self
    }

    /// Entries pinned to the bottom of the sidebar, such as "Settings".
    pub fn sidebar_footer(mut self, navigation: Navigation) -> Self {
        self.sidebar_footer = Some(navigation);
        self
    }

    /// The command bar stands in the work area, above the content.
    pub fn commands(mut self, commands: CommandBar) -> Self {
        self.commands = Some(commands);
        self
    }

    /// The work area. It fills the rest of the window.
    pub fn content(mut self, content: impl IntoElement) -> Self {
        self.content = Some(content.into_any_element());
        self
    }

    pub fn status(mut self, left: impl Into<SharedString>, right: impl Into<SharedString>) -> Self {
        self.status = Some((left.into(), right.into()));
        self
    }

    /// The one dialog that is open, if any. The window under it takes no input.
    pub fn dialog(mut self, dialog: Option<Dialog>) -> Self {
        self.dialog = dialog;
        self
    }

    /// Keys no control took: the program's own shortcuts.
    pub fn on_key(mut self, f: impl Fn(&KeyDownEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_key = Some(super::handler(f));
        self
    }
}

fn caption_button(
    id: &'static str,
    icon: Icon,
    area: WindowControlArea,
    cx: &App,
) -> impl IntoElement {
    let theme = NativeTheme::get(cx);
    let c = theme.tokens.colors;
    let close = matches!(area, WindowControlArea::Close);
    let (hover, pressed) = if close {
        (gpui_rgb(c.danger), gpui_rgb(c.danger_pressed))
    } else {
        (theme.hover_wash(), gpui_rgb(c.pressed))
    };
    div()
        .id(id)
        .w(px(46.0))
        .h_full()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .occlude()
        .window_control_area(area)
        .hover(move |s| s.bg(hover))
        .active(move |s| s.bg(pressed))
        .child(icon_in(icon, c.ink, cx))
}

impl RenderOnce for Frame {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = NativeTheme::get(cx);
        let t = theme.tokens;
        let (m, c) = (t.metrics, t.colors);
        let width = f32::from(window.viewport_size().width);
        let rail = width < f32::from(m.sidebar_rail_below);
        let modal = self.dialog.is_some();
        let frame_fill = theme.frame_fill();

        let size_icon = if window.is_maximized() {
            Icon::WindowRestore
        } else {
            Icon::WindowMaximize
        };
        let title = div()
            .h(dip(m.toolbar_height))
            .w_full()
            .flex()
            .flex_none()
            .items_center()
            .child(
                div()
                    .id("native-title")
                    .h_full()
                    .flex()
                    .flex_none()
                    .items_center()
                    .pl(dip(m.gap_lg))
                    .pr(dip(m.gap_md))
                    .window_control_area(WindowControlArea::Drag)
                    .font_weight(gpui::FontWeight(f32::from(t.typography.weight_semibold)))
                    .child(self.name),
            )
            .children(
                self.tabs
                    .map(|tabs| div().min_w_0().flex_shrink_1().child(tabs)),
            )
            .child(
                div()
                    .id("native-title-drag")
                    .flex_1()
                    .min_w(dip(m.gap_xl))
                    .h_full()
                    .window_control_area(WindowControlArea::Drag),
            )
            .child(caption_button(
                "native-min",
                Icon::WindowMinimize,
                WindowControlArea::Min,
                cx,
            ))
            .child(caption_button(
                "native-max",
                size_icon,
                WindowControlArea::Max,
                cx,
            ))
            .child(caption_button(
                "native-close",
                Icon::WindowClose,
                WindowControlArea::Close,
                cx,
            ));

        let address = self.address.map(|address| {
            div()
                .h(dip(m.address_height))
                .w_full()
                .flex()
                .flex_none()
                .items_center()
                .gap(dip(m.gap_sm))
                .px(dip(m.gap_md))
                .child(address)
        });

        let sidebar = (self.sidebar.is_some() || self.sidebar_footer.is_some()).then(|| {
            div()
                .h_full()
                .flex()
                .flex_col()
                .flex_none()
                .w(dip(if rail { m.rail_width } else { m.sidebar_width }))
                .p(dip(m.gap_sm))
                .child(
                    div()
                        .id("native-sidebar-scroll")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .children(self.sidebar.map(|nav| nav.rail(rail))),
                )
                .children(self.sidebar_footer.map(|nav| nav.rail(rail)))
        });

        let has_sidebar = sidebar.is_some();
        let work = div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .bg(gpui_rgb(c.paper))
            .border_t_1()
            .border_color(gpui_rgb(c.rule))
            .when(has_sidebar, |s| {
                s.border_l_1().rounded_tl(dip(m.window_radius))
            })
            .overflow_hidden()
            .children(self.commands)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .children(self.content),
            );

        let status = self.status.map(|(left, right)| {
            div()
                .h(dip(m.compact_height))
                .w_full()
                .flex()
                .flex_none()
                .items_center()
                .justify_between()
                .gap(dip(m.gap_sm))
                .px(dip(m.gap_md))
                .border_t_1()
                .border_color(gpui_rgb(c.rule))
                .text_size(dip(t.typography.caption_size))
                .text_color(gpui_rgb(c.muted))
                .child(div().min_w_0().flex_1().truncate().child(left))
                .child(div().flex_none().child(right))
        });

        let on_key = self.on_key;
        // With nothing in focus GPUI sends keys to the root view, above this listener, so
        // the frame holds the focus itself until a control takes it.
        let root = window
            .use_keyed_state("native-frame-focus", cx, |_, cx| cx.focus_handle())
            .read(cx)
            .clone();
        if window.focused(cx).is_none() {
            window.focus(&root, cx);
        }
        div()
            .id("native-frame")
            .track_focus(&root)
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(frame_fill)
            .text_color(gpui_rgb(c.ink))
            .font_family(t.typography.family)
            .text_size(dip(t.typography.body_size))
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                let key = &event.keystroke;
                if key.key == "tab" && !key.modifiers.control && !key.modifiers.alt {
                    // A dialog keeps Tab to itself.
                    if !modal {
                        if key.modifiers.shift {
                            window.focus_prev(cx);
                        } else {
                            window.focus_next(cx);
                        }
                    }
                    cx.stop_propagation();
                } else if let Some(on_key) = &on_key {
                    on_key(event, window, cx);
                }
            })
            .child(title)
            .children(address)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .children(sidebar)
                    .child(work),
            )
            .children(status)
            .children(self.dialog)
    }
}

/// A scrolling column for content that is not a [`List`](super::List): a settings page, a
/// queue, a form.
#[derive(IntoElement)]
pub struct Scroll {
    id: ElementId,
    handle: Option<ScrollHandle>,
    children: Vec<AnyElement>,
    padded: bool,
}

impl Scroll {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            handle: None,
            children: Vec::new(),
            padded: true,
        }
    }

    /// Keeps the scroll position in a handle the program owns, to scroll from code.
    pub fn track(mut self, handle: &ScrollHandle) -> Self {
        self.handle = Some(handle.clone());
        self
    }

    /// No padding: the content reaches the edges, as a list does.
    pub fn flush(mut self) -> Self {
        self.padded = false;
        self
    }
}

impl ParentElement for Scroll {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for Scroll {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let m = NativeTheme::get(cx).tokens.metrics;
        let mut column = div()
            .id(self.id)
            .flex_1()
            .min_h_0()
            .min_w_0()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .when(self.padded, |s| s.px(dip(m.gap_xl)).py(dip(m.gap_lg)))
            .children(self.children);
        if let Some(handle) = &self.handle {
            column = column.track_scroll(handle);
        }
        column
    }
}
