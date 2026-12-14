//! Side navigation, tabs and the command bar. Each is one Tab stop; arrows move inside.

use super::{
    Badge, Handler, Menu, MenuItem, NativeTheme, controls::icon_in, controls::tip, dip, fill,
    gpui_rgb, handler, kept, menu::MenuClose, painted, sub_id,
};
use crate::{ButtonKind, Control, Icon, Interaction};
use gpui::{
    App, ClickEvent, ElementId, Entity, FocusHandle, IntoElement, KeyDownEvent, RenderOnce,
    ScrollHandle, SharedString, Window, div, prelude::*, px,
};

/// One Tab stop shared by a row of items, and which of them the arrows are on.
#[derive(Clone)]
pub(crate) struct Roving {
    pub focus: FocusHandle,
    pub cursor: usize,
}

/// The roving state of group `id`, its cursor clamped to `len`, and whether the keyboard
/// ring is shown.
pub(crate) fn roving(
    id: &ElementId,
    start: usize,
    len: usize,
    window: &mut Window,
    cx: &mut App,
) -> (Entity<Roving>, Roving, bool) {
    let state = window.use_keyed_state(sub_id(id, "roving"), cx, |_, cx| Roving {
        focus: cx.focus_handle().tab_stop(true),
        cursor: start,
    });
    let mut value = state.read(cx).clone();
    let focused = value.focus.is_focused(window);
    if !focused {
        // Out of focus the cursor waits on the current item.
        value.cursor = start;
    }
    value.cursor = value.cursor.min(len.saturating_sub(1));
    (state, value, focused && window.last_input_was_keyboard())
}

/// Where an arrow key takes the cursor. `None` when the key is not a move.
pub(crate) fn step(key: &str, cursor: usize, len: usize, vertical: bool) -> Option<usize> {
    if len == 0 {
        return None;
    }
    let (back, forth) = if vertical {
        ("up", "down")
    } else {
        ("left", "right")
    };
    Some(match key {
        k if k == back => cursor.saturating_sub(1),
        k if k == forth => (cursor + 1).min(len - 1),
        "home" => 0,
        "end" => len - 1,
        _ => return None,
    })
}

/// An entry of the side navigation.
#[derive(Clone)]
pub struct NavItem {
    icon: Icon,
    label: SharedString,
    badge: Option<SharedString>,
}

impl NavItem {
    pub fn new(icon: Icon, label: impl Into<SharedString>) -> Self {
        Self {
            icon,
            label: label.into(),
            badge: None,
        }
    }

    /// A count at the right of the entry.
    pub fn badge(mut self, text: impl Into<SharedString>) -> Self {
        self.badge = Some(text.into());
        self
    }
}

/// A group of navigation entries. The current one is marked by fill alone.
#[derive(IntoElement)]
pub struct Navigation {
    id: ElementId,
    title: Option<SharedString>,
    items: Vec<NavItem>,
    current: Option<usize>,
    rail: bool,
    on_select: Option<Handler<usize>>,
}

impl Navigation {
    pub fn new(id: impl Into<ElementId>, items: Vec<NavItem>) -> Self {
        Self {
            id: id.into(),
            title: None,
            items,
            current: None,
            rail: false,
            on_select: None,
        }
    }

    /// A small heading above the group.
    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn current(mut self, index: Option<usize>) -> Self {
        self.current = index;
        self
    }

    /// Icons only, with the labels as tooltips. [`Frame`](super::Frame) sets this in a
    /// narrow window.
    pub fn rail(mut self, rail: bool) -> Self {
        self.rail = rail;
        self
    }

    pub fn on_select(mut self, f: impl Fn(&usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(handler(f));
        self
    }
}

impl RenderOnce for Navigation {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = NativeTheme::get(cx).tokens;
        let (m, c) = (t.metrics, t.colors);
        let len = self.items.len();
        let (state, roving, visible) = roving(&self.id, self.current.unwrap_or(0), len, window, cx);
        let rail = self.rail;
        let select = self.on_select.clone();
        let cursor = roving.cursor;
        let rows: Vec<_> = self
            .items
            .into_iter()
            .enumerate()
            .map(|(index, item)| {
                let interaction = Interaction {
                    selected: self.current == Some(index),
                    keyboard_focus: visible && cursor == index,
                    ..Default::default()
                };
                let paint = t.paint(Control::NavItem, interaction);
                let hover = t.paint(
                    Control::NavItem,
                    Interaction {
                        hovered: true,
                        ..interaction
                    },
                );
                let select = select.clone();
                let state = state.clone();
                painted(div().id(("nav", index)), paint, &t)
                    .h(dip(m.nav_item_height))
                    .w_full()
                    .rounded(dip(m.control_radius))
                    .flex()
                    .items_center()
                    .gap(dip(m.gap_md))
                    .px(dip(m.gap_md) - dip(m.focus_width))
                    .when(rail, |s| s.justify_center().px_0())
                    .cursor_pointer()
                    .hover(move |s| s.bg(fill(hover.fill)))
                    .on_click(move |_: &ClickEvent, window, cx| {
                        state.update(cx, |s, _| s.cursor = index);
                        if let Some(select) = &select {
                            select(&index, window, cx);
                        }
                    })
                    .child(icon_in(
                        item.icon,
                        if interaction.selected { c.ink } else { c.muted },
                        cx,
                    ))
                    .when(rail, |s| s.tooltip(tip(item.label.clone())))
                    .when(!rail, |s| {
                        s.child(div().flex_1().min_w_0().truncate().child(item.label))
                            .children(item.badge.map(Badge::new))
                    })
            })
            .collect();
        div()
            .id(self.id)
            .track_focus(&roving.focus)
            .w_full()
            .flex()
            .flex_col()
            .gap(dip(m.nav_item_gap))
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                let key = event.keystroke.key.as_str();
                if let Some(next) = step(key, cursor, len, true) {
                    state.update(cx, |s, cx| {
                        s.cursor = next;
                        cx.notify();
                    });
                    cx.stop_propagation();
                } else if matches!(key, "enter" | "space") && len > 0 {
                    if let Some(select) = &self.on_select {
                        select(&cursor, window, cx);
                    }
                    cx.stop_propagation();
                }
            })
            .children(self.title.filter(|_| !rail).map(|title| {
                div()
                    .h(dip(m.compact_height))
                    .px(dip(m.gap_md))
                    .flex()
                    .items_center()
                    .text_size(dip(t.typography.secondary_size))
                    .text_color(gpui_rgb(c.muted))
                    .child(div().truncate().child(title))
            }))
            .children(rows)
    }
}

/// A tab of the title bar.
#[derive(Clone)]
pub struct Tab {
    label: SharedString,
    icon: Option<Icon>,
}

impl Tab {
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            icon: None,
        }
    }

    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }
}

/// The tab strip. Tabs shrink to `tab_min_width`, then the strip scrolls and keeps the
/// active tab in view.
#[derive(IntoElement)]
pub struct Tabs {
    id: ElementId,
    tabs: Vec<Tab>,
    active: usize,
    on_select: Option<Handler<usize>>,
    on_close: Option<Handler<usize>>,
    close_label: SharedString,
}

impl Tabs {
    pub fn new(id: impl Into<ElementId>, tabs: Vec<Tab>, active: usize) -> Self {
        Self {
            id: id.into(),
            tabs,
            active,
            on_select: None,
            on_close: None,
            close_label: "Закрыть вкладку".into(),
        }
    }

    pub fn on_select(mut self, f: impl Fn(&usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(handler(f));
        self
    }

    /// Gives every tab a close button; Ctrl+W closes the active tab.
    pub fn on_close(mut self, f: impl Fn(&usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(handler(f));
        self
    }

    /// The tooltip of the close button, for a program that is not in Russian.
    pub fn close_label(mut self, label: impl Into<SharedString>) -> Self {
        self.close_label = label.into();
        self
    }
}

impl RenderOnce for Tabs {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = NativeTheme::get(cx).tokens;
        let (m, c) = (t.metrics, t.colors);
        let len = self.tabs.len();
        let active = self.active.min(len.saturating_sub(1));
        let (state, roving, visible) = roving(&self.id, active, len, window, cx);
        let (_, scroll) = kept(sub_id(&self.id, "scroll"), window, cx, ScrollHandle::new);
        // Bring the active tab into view when it changes.
        let (shown, last) = kept(sub_id(&self.id, "shown"), window, cx, || usize::MAX);
        if last != active {
            scroll.scroll_to_item(active);
            shown.update(cx, |s, _| *s = active);
        }
        let cursor = roving.cursor;
        let select = self.on_select.clone();
        let close = self.on_close.clone();
        let close_label = self.close_label.clone();
        let tabs: Vec<_> = self
            .tabs
            .into_iter()
            .enumerate()
            .map(|(index, tab)| {
                let interaction = Interaction {
                    selected: index == active,
                    keyboard_focus: visible && cursor == index,
                    ..Default::default()
                };
                let paint = t.paint(Control::Tab, interaction);
                let hover = t.paint(
                    Control::Tab,
                    Interaction {
                        hovered: true,
                        ..interaction
                    },
                );
                let select = select.clone();
                let state = state.clone();
                let close_button = close.clone().map(|close| {
                    let wash = t.wash();
                    div()
                        .id(("tab-close", index))
                        .size(dip(m.icon_size) + dip(m.gap_xs))
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .rounded(dip(m.menu_item_radius))
                        .hover(move |s| s.bg(fill(wash)))
                        .tooltip(tip(close_label.clone()))
                        .on_click(move |_: &ClickEvent, window, cx| {
                            cx.stop_propagation();
                            close(&index, window, cx);
                        })
                        .child(icon_in(Icon::Cancel, c.muted, cx))
                });
                painted(div().id(("tab", index)), paint, &t)
                    .h(dip(m.tab_height))
                    .min_w(dip(m.tab_min_width))
                    .max_w(dip(m.tab_max_width))
                    .flex_1()
                    .rounded(dip(m.control_radius))
                    .flex()
                    .items_center()
                    .gap(dip(m.gap_sm))
                    .pl(dip(m.gap_md))
                    .pr(dip(m.gap_sm))
                    .cursor_pointer()
                    .hover(move |s| s.bg(fill(hover.fill)))
                    .on_click(move |_: &ClickEvent, window, cx| {
                        state.update(cx, |s, _| s.cursor = index);
                        if let Some(select) = &select {
                            select(&index, window, cx);
                        }
                    })
                    .children(tab.icon.map(|icon| icon_in(icon, c.muted, cx)))
                    .child(div().flex_1().min_w_0().truncate().child(tab.label))
                    .children(close_button)
            })
            .collect();
        let (on_select, on_close) = (self.on_select, self.on_close);
        div()
            .id(self.id)
            .track_focus(&roving.focus)
            .track_scroll(&scroll)
            .overflow_x_scroll()
            .h_full()
            .flex()
            .items_center()
            .gap(dip(m.nav_item_gap))
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                let key = event.keystroke.key.as_str();
                if event.keystroke.modifiers.control && key == "w" {
                    if let Some(close) = &on_close {
                        close(&active, window, cx);
                        cx.stop_propagation();
                    }
                } else if let Some(next) = step(key, cursor, len, false) {
                    state.update(cx, |s, cx| {
                        s.cursor = next;
                        cx.notify();
                    });
                    scroll.scroll_to_item(next);
                    cx.stop_propagation();
                } else if matches!(key, "enter" | "space") && len > 0 {
                    if let Some(select) = &on_select {
                        select(&cursor, window, cx);
                    }
                    cx.stop_propagation();
                }
            })
            .children(tabs)
    }
}

/// A command of the command bar.
pub struct Command {
    icon: Icon,
    label: SharedString,
    selected: bool,
    disabled: bool,
    separated: bool,
    on_click: Option<Handler<ClickEvent>>,
    menu: Option<Vec<MenuItem>>,
}

impl Command {
    /// The label is shown beside the icon in a wide window and as a tooltip in a narrow one.
    pub fn new(icon: Icon, label: impl Into<SharedString>) -> Self {
        Self {
            icon,
            label: label.into(),
            selected: false,
            disabled: false,
            separated: false,
            on_click: None,
            menu: None,
        }
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Starts a new group: a vertical line is drawn before this command.
    pub fn separated(mut self) -> Self {
        self.separated = true;
        self
    }

    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(handler(f));
        self
    }

    /// The command opens this menu under itself instead of acting.
    pub fn menu(mut self, items: Vec<MenuItem>) -> Self {
        self.menu = Some(items);
        self
    }
}

/// The command bar above the content. Below `command_labels_below` the labels hide.
#[derive(IntoElement)]
pub struct CommandBar {
    id: ElementId,
    commands: Vec<Command>,
    trailing: Vec<Command>,
}

impl CommandBar {
    pub fn new(id: impl Into<ElementId>, commands: Vec<Command>) -> Self {
        Self {
            id: id.into(),
            commands,
            trailing: Vec::new(),
        }
    }

    /// Commands at the right edge: view, sorting, "more".
    pub fn trailing(mut self, commands: Vec<Command>) -> Self {
        self.trailing = commands;
        self
    }
}

impl RenderOnce for CommandBar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = NativeTheme::get(cx).tokens;
        let (m, c) = (t.metrics, t.colors);
        let labels = f32::from(window.viewport_size().width) >= f32::from(m.command_labels_below);
        let split = self.commands.len();
        let len = split + self.trailing.len();
        let (state, roving, visible) = roving(&self.id, 0, len, window, cx);
        let (open, open_at) = kept(sub_id(&self.id, "menu"), window, cx, || None::<usize>);
        let (shut, _) = kept(sub_id(&self.id, "shut"), window, cx, || false);
        let cursor = roving.cursor;
        // Each command's handler and whether it opens a menu.
        let mut clicks: Vec<(Option<Handler<ClickEvent>>, bool)> = Vec::with_capacity(len);
        let mut left = Vec::new();
        let mut right = Vec::new();
        for (index, command) in self.commands.into_iter().chain(self.trailing).enumerate() {
            let interaction = Interaction {
                selected: command.selected || open_at == Some(index),
                disabled: command.disabled,
                keyboard_focus: visible && cursor == index,
                ..Default::default()
            };
            let control = Control::Button(ButtonKind::Toolbar);
            let paint = t.paint(control, interaction);
            let hover = t.paint(
                control,
                Interaction {
                    hovered: true,
                    ..interaction
                },
            );
            let pressed = t.paint(
                control,
                Interaction {
                    pressed: true,
                    ..interaction
                },
            );
            let click: Option<Handler<ClickEvent>> = if command.disabled {
                None
            } else if command.menu.is_some() {
                let (open, shut) = (open.clone(), shut.clone());
                Some(handler(
                    move |event: &ClickEvent, _: &mut Window, cx: &mut App| {
                        // The press that closed this command's menu does not open it again.
                        if shut.update(cx, |s, _| std::mem::take(s)) && !event.is_keyboard() {
                            return;
                        }
                        open.update(cx, |o, cx| {
                            *o = Some(index);
                            cx.notify();
                        })
                    },
                ))
            } else {
                command.on_click.clone()
            };
            clicks.push((click.clone(), command.menu.is_some()));
            let state = state.clone();
            let has_menu = command.menu.is_some();
            let mut button = painted(div().id(("command", index)), paint, &t)
                .h(dip(m.compact_height))
                .min_w(dip(m.compact_height))
                .rounded(dip(m.control_radius))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .gap(dip(m.gap_sm))
                .px(dip(m.gap_sm) - dip(m.focus_width))
                .child(icon_in(command.icon, paint.text, cx))
                .when(labels, |s| {
                    s.child(div().whitespace_nowrap().child(command.label.clone()))
                })
                .when(!labels, |s| s.tooltip(tip(command.label.clone())))
                .when(has_menu && labels, |s| {
                    s.child(icon_in(Icon::ChevronDown, c.muted, cx))
                });
            if let Some(click) = click {
                let shut = shut.clone();
                let was_open = open_at == Some(index);
                button = button
                    .on_mouse_down(gpui::MouseButton::Left, move |_, _, cx| {
                        shut.update(cx, |s, _| *s = was_open)
                    })
                    .cursor_pointer()
                    .hover(move |s| s.bg(fill(hover.fill)))
                    .active(move |s| s.bg(fill(pressed.fill)))
                    .on_click(move |event: &ClickEvent, window, cx| {
                        state.update(cx, |s, _| s.cursor = index);
                        click(event, window, cx);
                    });
            }
            let menu = command
                .menu
                .filter(|_| open_at == Some(index))
                .map(|items| {
                    let open = open.clone();
                    div()
                        .absolute()
                        .left_0()
                        .top(dip(m.compact_height) + dip(m.popup_gap))
                        .child(Menu::new(("command-menu", index), items).on_close(
                            move |_: &MenuClose, _, cx| {
                                open.update(cx, |o, cx| {
                                    *o = None;
                                    cx.notify();
                                })
                            },
                        ))
                });
            let cell = div()
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .gap(dip(m.gap_sm))
                .when(command.separated, |s| {
                    s.child(div().w(px(1.0)).h(dip(m.icon_size)).bg(gpui_rgb(c.rule)))
                })
                .child(button)
                .children(menu);
            if index < split {
                left.push(cell);
            } else {
                right.push(cell);
            }
        }
        div()
            .id(self.id)
            .track_focus(&roving.focus)
            .h(dip(m.command_bar_height))
            .w_full()
            .flex()
            .flex_none()
            .items_center()
            .gap(dip(m.gap_xs))
            .px(dip(m.gap_md))
            .border_b_1()
            .border_color(gpui_rgb(c.rule))
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                let key = event.keystroke.key.as_str();
                if let Some(next) = step(key, cursor, len, false) {
                    state.update(cx, |s, cx| {
                        s.cursor = next;
                        cx.notify();
                    });
                    cx.stop_propagation();
                } else if let Some((Some(click), menu)) = clicks.get(cursor)
                    // Down opens a menu; it never runs a plain command.
                    && (matches!(key, "enter" | "space") || (*menu && key == "down"))
                {
                    click(&ClickEvent::default(), window, cx);
                    cx.stop_propagation();
                }
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(dip(m.gap_xs))
                    .overflow_hidden()
                    .children(left),
            )
            .children(right)
    }
}
