//! Menus: a command's dropdown, a row's context menu, submenus.

use super::{Handler, Keys, NativeTheme, controls::icon_in, dip, fill, gpui_rgb, handler, sub_id};
use crate::{Control, Icon, Interaction};
use gpui::{
    App, ClickEvent, ElementId, FocusHandle, IntoElement, KeyDownEvent, Pixels, Point, RenderOnce,
    SharedString, Window, anchored, deferred, div, prelude::*,
};
use std::time::Duration;

/// How a menu was closed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MenuClose {
    /// Esc or ←: one level. The menu that opened it stays.
    Level,
    /// An item was chosen or the pointer was pressed elsewhere: the whole menu.
    All,
}

/// An item of a menu.
#[derive(Clone)]
pub struct MenuItem {
    label: SharedString,
    icon: Option<Icon>,
    keys: Option<SharedString>,
    disabled: bool,
    checked: bool,
    separator: bool,
    on_click: Option<Handler<ClickEvent>>,
    submenu: Vec<MenuItem>,
}

impl MenuItem {
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            icon: None,
            keys: None,
            disabled: false,
            checked: false,
            separator: false,
            on_click: None,
            submenu: Vec::new(),
        }
    }

    /// A line between groups of items.
    pub fn separator() -> Self {
        Self {
            separator: true,
            ..Self::new("")
        }
    }

    /// An item that opens `items` beside itself.
    pub fn submenu(label: impl Into<SharedString>, items: Vec<MenuItem>) -> Self {
        Self {
            submenu: items,
            ..Self::new(label)
        }
    }

    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// The shortcut shown at the right, for example `Ctrl+C`. The menu does not bind it.
    pub fn keys(mut self, keys: impl Into<SharedString>) -> Self {
        self.keys = Some(keys.into());
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// A tick at the left: the option is on.
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(handler(f));
        self
    }

    fn usable(&self) -> bool {
        !self.separator && !self.disabled
    }
}

struct MenuState {
    focus: FocusHandle,
    /// What had the focus before the menu took it.
    restore: Option<FocusHandle>,
    taken: bool,
    active: Option<usize>,
    submenu: Option<usize>,
}

/// An open menu. Render it while it is open, as a child of the element it belongs to (it
/// appears at that element's place) or with [`Menu::at`]; remove it in `on_close`.
///
/// It takes the keyboard while open: ↑ ↓ Home End move, Enter and Space choose, → opens a
/// submenu, ← and Esc close a level, a letter jumps to the item that starts with it.
#[derive(IntoElement)]
pub struct Menu {
    id: ElementId,
    items: Vec<MenuItem>,
    position: Option<Point<Pixels>>,
    on_close: Option<Handler<MenuClose>>,
}

impl Menu {
    pub fn new(id: impl Into<ElementId>, items: Vec<MenuItem>) -> Self {
        Self {
            id: id.into(),
            items,
            position: None,
            on_close: None,
        }
    }

    /// Opens at a point of the window, such as where the pointer was pressed.
    pub fn at(mut self, position: Point<Pixels>) -> Self {
        self.position = Some(position);
        self
    }

    pub fn on_close(mut self, f: impl Fn(&MenuClose, &mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(handler(f));
        self
    }
}

fn next_usable(items: &[MenuItem], from: Option<usize>, forward: bool) -> Option<usize> {
    let len = items.len();
    let start = match (from, forward) {
        (Some(index), true) => index + 1,
        (Some(index), false) => index + len - 1,
        (None, true) => 0,
        (None, false) => len.saturating_sub(1),
    };
    (0..len)
        .map(|offset| {
            if forward {
                (start + offset) % len
            } else {
                (start + len - offset) % len
            }
        })
        .find(|index| items[*index].usable())
}

impl RenderOnce for Menu {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = NativeTheme::get(cx);
        let t = theme.tokens;
        let (m, c) = (t.metrics, t.colors);
        let state = window.use_keyed_state(sub_id(&self.id, "menu"), cx, |window, cx| MenuState {
            focus: cx.focus_handle(),
            restore: window.focused(cx),
            taken: false,
            active: None,
            submenu: None,
        });
        let (focus, taken, active, submenu) = {
            let s = state.read(cx);
            (s.focus.clone(), s.taken, s.active, s.submenu)
        };
        if !taken {
            window.focus(&focus, cx);
            let first = next_usable(&self.items, None, true);
            // Opened from the keyboard, the first item is ready; with the pointer none is.
            let keyboard = window.last_input_was_keyboard();
            state.update(cx, |s, _| {
                s.taken = true;
                if keyboard {
                    s.active = first;
                }
            });
        }
        let close = {
            let (state, on_close) = (state.clone(), self.on_close.clone());
            handler(move |how: &MenuClose, window: &mut Window, cx: &mut App| {
                if let Some(restore) = state.read(cx).restore.clone() {
                    window.focus(&restore, cx);
                }
                if let Some(on_close) = &on_close {
                    on_close(how, window, cx);
                }
            })
        };
        let has_icons = self
            .items
            .iter()
            .any(|item| item.icon.is_some() || item.checked);
        let items = self.items.clone();
        let rows = self.items.iter().enumerate().map(|(index, item)| {
            if item.separator {
                return div()
                    .h(dip(m.gap_sm) + dip(m.hairline_width))
                    .flex()
                    .items_center()
                    .child(div().w_full().h(dip(m.hairline_width)).bg(gpui_rgb(c.rule)))
                    .into_any_element();
            }
            let interaction = Interaction {
                hovered: active == Some(index) || submenu == Some(index),
                disabled: item.disabled,
                ..Default::default()
            };
            let paint = t.paint(Control::MenuItem, interaction);
            let has_sub = !item.submenu.is_empty();
            let mut row = div()
                .id(("item", index))
                .relative()
                .h(dip(m.menu_row_height))
                .rounded(dip(m.menu_item_radius))
                .flex()
                .items_center()
                .gap(dip(m.gap_md))
                .px(dip(m.gap_md))
                .bg(fill(paint.fill))
                .text_color(gpui_rgb(paint.text))
                .when(paint.opacity < 1.0, |s| s.opacity(paint.opacity))
                .when(has_icons, |s| {
                    let shown = if item.checked {
                        Some(Icon::Accept)
                    } else {
                        item.icon
                    };
                    s.child(match shown {
                        Some(icon) => icon_in(icon, paint.text, cx),
                        None => div().flex_none().size(dip(m.icon_size)),
                    })
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(item.label.clone()),
                )
                .children(item.keys.clone().map(Keys::new))
                .when(has_sub, |s| {
                    s.child(icon_in(Icon::ChevronRight, c.muted, cx))
                });
            if item.usable() {
                let hover_state = state.clone();
                let hover_focus = focus.clone();
                let click_state = state.clone();
                let (click, close) = (item.on_click.clone(), close.clone());
                let delay = Duration::from_millis(u64::from(t.motion.submenu_delay_ms));
                row = row
                    .on_hover(move |hovered: &bool, window, cx| {
                        if !*hovered {
                            return;
                        }
                        let closed = hover_state.update(cx, |s, cx| {
                            s.active = Some(index);
                            cx.notify();
                            s.submenu.is_some_and(|open| open != index) && {
                                s.submenu = None;
                                true
                            }
                        });
                        if closed {
                            // The submenu had the keyboard; it comes back to this menu.
                            window.focus(&hover_focus, cx);
                        }
                        if has_sub {
                            // The submenu opens if the pointer is still here after the delay.
                            let state = hover_state.clone();
                            cx.spawn(async move |cx| {
                                cx.background_executor().timer(delay).await;
                                cx.update(|cx| {
                                    state.update(cx, |s, cx| {
                                        if s.active == Some(index) {
                                            s.submenu = Some(index);
                                            cx.notify();
                                        }
                                    })
                                });
                            })
                            .detach();
                        }
                    })
                    .on_click(move |event: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        if has_sub {
                            click_state.update(cx, |s, cx| {
                                s.submenu = Some(index);
                                cx.notify();
                            });
                        } else {
                            close(&MenuClose::All, window, cx);
                            if let Some(click) = &click {
                                click(event, window, cx);
                            }
                        }
                    });
            }
            if has_sub && submenu == Some(index) {
                let (state, close) = (state.clone(), close.clone());
                row = row.child(div().absolute().top_0().right_0().child(
                    Menu::new(("submenu", index), item.submenu.clone()).on_close(
                        move |how: &MenuClose, window, cx| {
                            state.update(cx, |s, cx| {
                                s.submenu = None;
                                cx.notify();
                            });
                            if *how == MenuClose::All {
                                close(how, window, cx);
                            }
                        },
                    ),
                ));
            }
            row.into_any_element()
        });
        let keys_state = state.clone();
        let keys_close = close.clone();
        let out_close = close.clone();
        let popup = div()
            .id(self.id)
            .track_focus(&focus)
            .occlude()
            .min_w(dip(m.sidebar_min_width))
            .max_w(dip(m.menu_max_width))
            .max_h(window.viewport_size().height - dip(m.menu_edge) * 2.0)
            .overflow_y_scroll()
            .p(dip(m.gap_xs))
            .flex()
            .flex_col()
            .rounded(dip(m.popup_radius))
            .bg(gpui_rgb(c.raised))
            .border_1()
            .border_color(gpui_rgb(c.rule))
            .text_color(gpui_rgb(c.ink))
            .text_size(dip(t.typography.body_size))
            .font_family(t.typography.family)
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                cx.stop_propagation();
                let key = event.keystroke.key.as_str();
                let set = |active: Option<usize>, cx: &mut App| {
                    keys_state.update(cx, |s, cx| {
                        s.active = active;
                        cx.notify();
                    })
                };
                match key {
                    "down" => set(next_usable(&items, active, true), cx),
                    "up" => set(next_usable(&items, active, false), cx),
                    "home" => set(next_usable(&items, None, true), cx),
                    "end" => set(next_usable(&items, None, false), cx),
                    "escape" | "left" => keys_close(&MenuClose::Level, window, cx),
                    "tab" => keys_close(&MenuClose::All, window, cx),
                    "enter" | "space" | "right" => {
                        let Some(item) = active.and_then(|index| items.get(index)) else {
                            return;
                        };
                        if !item.submenu.is_empty() {
                            keys_state.update(cx, |s, cx| {
                                s.submenu = active;
                                cx.notify();
                            });
                        } else if key != "right" {
                            keys_close(&MenuClose::All, window, cx);
                            if let Some(click) = &item.on_click {
                                click(&ClickEvent::default(), window, cx);
                            }
                        }
                    }
                    _ => {
                        // A letter jumps to the next item that starts with it.
                        let Some(typed) = event.keystroke.key_char.as_deref() else {
                            return;
                        };
                        let typed = typed.to_lowercase();
                        let len = items.len();
                        let from = active.map_or(0, |index| index + 1);
                        let found = (0..len).map(|offset| (from + offset) % len).find(|index| {
                            items[*index].usable()
                                && items[*index].label.to_lowercase().starts_with(&typed)
                        });
                        if found.is_some() {
                            set(found, cx);
                        }
                    }
                }
            })
            .when(submenu.is_none(), |s| {
                // Only the innermost menu watches for a press outside.
                s.on_mouse_down_out(move |_, window, cx| out_close(&MenuClose::All, window, cx))
            })
            .children(rows);
        let mut place = anchored().snap_to_window_with_margin(dip(m.menu_edge));
        if let Some(position) = self.position {
            place = place.position(position);
        }
        deferred(place.child(popup)).with_priority(1)
    }
}
