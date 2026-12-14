//! The list: rows of uniform height, selection, the keyboard, a row's menu and actions.

use super::{
    Badge, Button, Empty, Handler, IconButton, Menu, MenuItem, NativeTheme, controls::icon_in, dip,
    fill, gpui_rgb, handler, menu::MenuClose, sub_id,
};
use crate::{Control, Icon, Interaction};
use gpui::{
    AnyElement, App, ClickEvent, ElementId, FocusHandle, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, Pixels, Point, RenderOnce, ScrollStrategy, SharedString,
    UniformListScrollHandle, Window, canvas, div, prelude::*, uniform_list,
};
use std::{collections::HashMap, rc::Rc};

type Leading = Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>;

#[derive(Clone)]
struct RowAction {
    icon: Option<Icon>,
    label: SharedString,
    primary: bool,
}

/// One row: what the program knows about an item, with no drawing.
#[derive(Clone)]
pub struct ListRow {
    title: SharedString,
    subtitle: Option<SharedString>,
    icon: Option<Icon>,
    leading: Option<Leading>,
    detail: Option<SharedString>,
    badge: Option<SharedString>,
    disabled: bool,
    actions: Vec<RowAction>,
}

impl ListRow {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            subtitle: None,
            icon: None,
            leading: None,
            detail: None,
            badge: None,
            disabled: false,
            actions: Vec::new(),
        }
    }

    /// A second line in the muted colour. Rows of the list become two lines tall.
    pub fn subtitle(mut self, text: impl Into<SharedString>) -> Self {
        self.subtitle = Some(text.into());
        self
    }

    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// The program's own picture at the left: a file's Windows icon, a logo, a preview.
    pub fn leading(mut self, f: impl Fn(&mut Window, &mut App) -> AnyElement + 'static) -> Self {
        self.leading = Some(Rc::new(f));
        self
    }

    /// A secondary column at the right (size, date, version). Hidden in a narrow window.
    pub fn detail(mut self, text: impl Into<SharedString>) -> Self {
        self.detail = Some(text.into());
        self
    }

    pub fn badge(mut self, text: impl Into<SharedString>) -> Self {
        self.badge = Some(text.into());
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// An icon button at the right of the row. Reported to [`List::on_action`] by its place
    /// among the row's actions.
    pub fn action(mut self, icon: Icon, label: impl Into<SharedString>) -> Self {
        self.actions.push(RowAction {
            icon: Some(icon),
            label: label.into(),
            primary: false,
        });
        self
    }

    /// A button with a label at the right of the row.
    pub fn button(mut self, label: impl Into<SharedString>, primary: bool) -> Self {
        self.actions.push(RowAction {
            icon: None,
            label: label.into(),
            primary,
        });
        self
    }
}

struct ListState {
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
    /// The buttons of the rows, by row and place: only those of the active row are Tab stops.
    stops: HashMap<usize, FocusHandle>,
    /// Whether the list had the focus when it was last drawn.
    focused: bool,
    cursor: usize,
    /// Items in one line: 1 for rows, the number of columns for tiles.
    columns: usize,
    /// Whether the list was last drawn as tiles.
    tiles: bool,
    /// The room the list got, known after the first paint.
    room: gpui::Size<Pixels>,
    /// Where a Shift selection started.
    anchor: usize,
    /// The open row menu: the row, and the pointer position unless opened by the keyboard.
    menu: Option<(usize, Option<Point<Pixels>>)>,
}

/// A list of rows. It is one Tab stop: ↑ ↓ Home End PageUp PageDown move, Shift extends,
/// Ctrl+A selects all, Enter opens, Space selects, the Menu key or Shift+F10 opens the row's
/// menu, Esc clears the selection, a letter jumps to the row that starts with it.
///
/// Rows selected in a run form one block. Only the rows on screen are built, so a long list
/// costs what its visible part costs.
///
/// [`tiles`](Self::tiles) shows the same items as a grid of tiles: the same selection, menu,
/// actions and keys, and ← → move inside a line of tiles.
#[derive(IntoElement)]
pub struct List {
    id: ElementId,
    rows: Vec<ListRow>,
    selected: Vec<usize>,
    multiple: bool,
    tiles: bool,
    empty: Option<SharedString>,
    on_select: Option<Handler<Vec<usize>>>,
    on_open: Option<Handler<usize>>,
    on_action: Option<Handler<(usize, usize)>>,
    menu: Option<Rc<dyn Fn(usize) -> Vec<MenuItem>>>,
}

impl List {
    pub fn new(id: impl Into<ElementId>, rows: Vec<ListRow>) -> Self {
        Self {
            id: id.into(),
            rows,
            selected: Vec::new(),
            multiple: false,
            tiles: false,
            empty: None,
            on_select: None,
            on_open: None,
            on_action: None,
            menu: None,
        }
    }

    /// The selected rows, as the program holds them.
    pub fn selected(mut self, rows: impl IntoIterator<Item = usize>) -> Self {
        self.selected = rows.into_iter().collect();
        self
    }

    /// Lets Shift, Ctrl and Ctrl+A select several rows.
    pub fn multiple(mut self, multiple: bool) -> Self {
        self.multiple = multiple;
        self
    }

    /// Shows the items as a grid of tiles instead of rows. A tile holds the icon, the title
    /// and subtitle, and under them the detail and the actions. The number of columns follows
    /// the width; a narrow window has one.
    pub fn tiles(mut self, tiles: bool) -> Self {
        self.tiles = tiles;
        self
    }

    /// The line shown when there are no rows.
    pub fn empty(mut self, text: impl Into<SharedString>) -> Self {
        self.empty = Some(text.into());
        self
    }

    /// Called with the new selection, in ascending order.
    pub fn on_select(mut self, f: impl Fn(&Vec<usize>, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(handler(f));
        self
    }

    /// Enter or a double click on a row.
    pub fn on_open(mut self, f: impl Fn(&usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_open = Some(handler(f));
        self
    }

    /// A row's action was pressed: `(row, action)`.
    pub fn on_action(
        mut self,
        f: impl Fn(&(usize, usize), &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_action = Some(handler(f));
        self
    }

    /// The menu of a row: right click, the Menu key or Shift+F10.
    pub fn menu(mut self, f: impl Fn(usize) -> Vec<MenuItem> + 'static) -> Self {
        self.menu = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for List {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = NativeTheme::get(cx).tokens;
        let m = t.metrics;
        let len = self.rows.len();
        if len == 0 {
            return div()
                .flex_1()
                .min_h_0()
                .flex()
                .children(self.empty.map(Empty::new))
                .into_any_element();
        }
        let state = window.use_keyed_state(sub_id(&self.id, "list"), cx, |_, cx| ListState {
            focus: cx.focus_handle().tab_stop(true),
            scroll: UniformListScrollHandle::new(),
            stops: HashMap::new(),
            focused: false,
            cursor: 0,
            columns: 1,
            tiles: false,
            room: gpui::Size::default(),
            anchor: 0,
            menu: None,
        });
        let (focus, scroll, mut cursor, open_menu, room) = {
            let s = state.read(cx);
            (
                s.focus.clone(),
                s.scroll.clone(),
                s.cursor.min(len - 1),
                s.menu,
                s.room,
            )
        };
        let tiles = self.tiles;
        let columns = if tiles {
            // Before the first paint the window's width stands in for the list's.
            let width = if room.width > Pixels::ZERO {
                f32::from(room.width)
            } else {
                f32::from(window.viewport_size().width) - f32::from(m.sidebar_width)
            } - f32::from(m.gap_xs) * 2.0;
            let (tile, gap) = (f32::from(m.tile_min_width), f32::from(m.gap_sm));
            (((width + gap) / (tile + gap)) as usize).max(1)
        } else {
            1
        };
        if !self.multiple && self.selected.len() == 1 {
            let ext = self.selected[0].min(len - 1);
            if ext != cursor {
                cursor = ext;
                state.update(cx, |s, _| s.cursor = ext);
                scroll.scroll_to_item(ext / columns, ScrollStrategy::Nearest);
            }
        }
        // A row whose button has the focus is the active row: the page keys start from it.
        let held = state
            .read(cx)
            .stops
            .iter()
            .find(|(_, stop)| stop.is_focused(window))
            .map(|(key, _)| key / 8)
            .filter(|row| *row < len);
        let cursor = held.unwrap_or(cursor);
        let relaid = {
            let s = state.read(cx);
            s.columns != columns || s.tiles != tiles
        };
        if relaid {
            // The line of the active item differs between the two layouts. A list that is
            // not in use keeps the place the pointer scrolled it to.
            let follow = focus.is_focused(window) || held.is_some();
            state.update(cx, |s, _| {
                s.columns = columns;
                s.tiles = tiles;
                if follow {
                    s.scroll
                        .scroll_to_item(cursor / columns, ScrollStrategy::Nearest);
                }
            });
        }
        let ring = focus.is_focused(window) && window.last_input_was_keyboard();
        let entered = focus.is_focused(window);
        state.update(cx, |s, _| {
            s.cursor = cursor;
            // Tab into the list shows the active row, so that the next Tab finds its buttons.
            if entered && !s.focused && ring {
                s.scroll
                    .scroll_to_item(cursor / columns, ScrollStrategy::Nearest);
            }
            s.focused = entered;
        });
        let narrow = f32::from(window.viewport_size().width) < f32::from(m.command_labels_below);
        let two_lines = self.rows.iter().any(|row| row.subtitle.is_some());
        let height = if tiles {
            m.tile_height
        } else if two_lines {
            m.two_line_row_height
        } else {
            m.row_height
        };
        // Before the first paint the frame, command bar and status are taken as four rows.
        let tall = if room.height > Pixels::ZERO {
            f32::from(room.height)
        } else {
            f32::from(window.viewport_size().height) - f32::from(m.row_height) * 4.0
        };
        let line = f32::from(height) + if tiles { f32::from(m.gap_sm) } else { 0.0 };
        let page = ((tall / line) as usize).max(1) * columns;
        // A focused button that scrolled out of sight is no longer drawn: the list takes the
        // focus back, or the keyboard would be left with nothing.
        // Not while the layout changes: the scroll position is of the old layout until the
        // list is laid out again.
        if let Some(row) = held.filter(|_| room.height > Pixels::ZERO && !relaid) {
            let top = -f32::from(scroll.0.borrow().base_handle.offset().y);
            let at = (row / columns) as f32 * line;
            // The measured room includes the list's own padding on both sides.
            let sight = tall - f32::from(m.gap_xs) * 2.0;
            if at + line <= top || at >= top + sight {
                window.focus(&focus, cx);
            }
        }
        let rows = Rc::new(self.rows);
        let selected = Rc::new(self.selected);
        let multiple = self.multiple;
        let menu_for = self.menu.clone();

        // Everything that changes the selection goes through here.
        let choose = {
            let (state, rows, selected, on_select) = (
                state.clone(),
                rows.clone(),
                selected.clone(),
                self.on_select.clone(),
            );
            Rc::new(
                move |row: usize, extend: bool, toggle: bool, window: &mut Window, cx: &mut App| {
                    let anchor = state.read(cx).anchor.min(rows.len() - 1);
                    let mut next: Vec<usize> = if extend && multiple {
                        (anchor.min(row)..=anchor.max(row)).collect()
                    } else if toggle && multiple {
                        let mut set = selected.as_ref().clone();
                        match set.iter().position(|index| *index == row) {
                            Some(at) => drop(set.remove(at)),
                            None => set.push(row),
                        }
                        set
                    } else {
                        vec![row]
                    };
                    next.retain(|index| !rows[*index].disabled);
                    next.sort_unstable();
                    state.update(cx, |s, cx| {
                        s.cursor = row;
                        if !extend {
                            s.anchor = row;
                        }
                        s.scroll
                            .scroll_to_item(row / s.columns.max(1), ScrollStrategy::Nearest);
                        cx.notify();
                    });
                    if let Some(on_select) = &on_select {
                        on_select(&next, window, cx);
                    }
                },
            )
        };

        let list = {
            let (state, rows, selected, choose) = (
                state.clone(),
                rows.clone(),
                selected.clone(),
                choose.clone(),
            );
            let (on_open, on_action, has_menu) = (
                self.on_open.clone(),
                self.on_action.clone(),
                menu_for.is_some(),
            );
            let focus = focus.clone();
            let item = move |index: usize, window: &mut Window, cx: &mut App| {
                let row = &rows[index];
                let is_selected = selected.contains(&index);
                let interaction = Interaction {
                    selected: is_selected,
                    disabled: row.disabled,
                    keyboard_focus: ring && cursor == index,
                    ..Default::default()
                };
                let paint = t.paint(Control::Row, interaction);
                let hover = t.paint(
                    Control::Row,
                    Interaction {
                        hovered: true,
                        ..interaction
                    },
                );
                // A run of selected rows is one block: only its outer corners are round.
                let joins_up =
                    !tiles && is_selected && index > 0 && selected.contains(&(index - 1));
                let joins_down = !tiles && is_selected && selected.contains(&(index + 1));
                let radius = dip(m.control_radius);
                let leading = match (&row.leading, row.icon) {
                    (Some(leading), _) => Some(leading(window, cx)),
                    (None, Some(icon)) => Some(icon_in(icon, paint.muted, cx).into_any_element()),
                    (None, None) => None,
                };
                let action_state = state.clone();
                let actions = row.actions.iter().enumerate().map(|(at, action)| {
                    let on_action = on_action.clone();
                    let click = move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                        if let Some(on_action) = &on_action {
                            on_action(&(index, at), window, cx);
                        }
                    };
                    let key = index * 8 + at;
                    let id = ElementId::NamedInteger("row-action".into(), key as u64);
                    // Tab goes from the list to the buttons of the active row and then on,
                    // not through the buttons of every row.
                    let stop = action_state
                        .update(cx, |s, cx| {
                            s.stops
                                .entry(key)
                                .or_insert_with(|| cx.focus_handle())
                                .clone()
                        })
                        .tab_stop(index == cursor);
                    let ring = stop.is_focused(window) && window.last_input_was_keyboard();
                    match action.icon {
                        Some(icon) => IconButton::new(id, icon, action.label.clone())
                            .disabled(row.disabled)
                            .focus(stop, ring)
                            .on_click(click)
                            .into_any_element(),
                        None => {
                            let button = Button::new(id, action.label.clone())
                                .disabled(row.disabled)
                                .focus(stop, ring)
                                .on_click(click);
                            if action.primary {
                                button.primary().into_any_element()
                            } else {
                                button.into_any_element()
                            }
                        }
                    }
                });
                let (choose_click, choose_menu) = (choose.clone(), choose.clone());
                let (on_open, focus, focus_menu) = (on_open.clone(), focus.clone(), focus.clone());
                let (state, was_selected) = (state.clone(), is_selected);
                let actions: Vec<AnyElement> = actions.collect();
                let words = div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(div().truncate().child(row.title.clone()))
                    .children(row.subtitle.clone().map(|subtitle| {
                        div()
                            .truncate()
                            .text_size(dip(t.typography.secondary_size))
                            .text_color(gpui_rgb(paint.muted))
                            .child(subtitle)
                    }));
                let detail = row.detail.clone().map(|detail| {
                    div()
                        .text_size(dip(t.typography.secondary_size))
                        .text_color(gpui_rgb(paint.muted))
                        .child(detail)
                });
                let element = div()
                    .id(("row", index))
                    .bg(fill(paint.fill))
                    .text_color(gpui_rgb(paint.text))
                    .when(paint.opacity < 1.0, |s| s.opacity(paint.opacity));
                let mut element = if tiles {
                    // A tile keeps a hairline so that it reads as one item at rest;
                    // the focus ring replaces it without moving what is inside.
                    let edge = if paint.focus.is_some() {
                        m.focus_width
                    } else {
                        m.hairline_width
                    };
                    element
                        .flex_1()
                        .min_w_0()
                        .h(dip(height))
                        .flex()
                        .flex_col()
                        .justify_between()
                        .p(dip(m.gap_md - edge))
                        .rounded(radius)
                        .border(dip(edge))
                        .border_color(gpui_rgb(paint.focus.unwrap_or(t.colors.rule)))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(dip(m.gap_md))
                                .children(leading)
                                .child(words)
                                .children(row.badge.clone().map(Badge::new)),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(dip(m.gap_sm))
                                .min_h(dip(m.button_height))
                                // Beside two buttons the detail takes a second line
                                // instead of losing its end.
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .line_height(dip(m.button_height / 2))
                                        .line_clamp(2)
                                        .text_ellipsis()
                                        .children(detail),
                                )
                                .child(
                                    div()
                                        .flex_none()
                                        .flex()
                                        .gap(dip(m.gap_xs))
                                        .children(actions),
                                ),
                        )
                } else {
                    element
                        .h(dip(height))
                        .w_full()
                        .flex()
                        .items_center()
                        .gap(dip(m.gap_md))
                        .px(dip(m.gap_md))
                        .when(!joins_up, |s| s.rounded_t(radius))
                        .when(!joins_down, |s| s.rounded_b(radius))
                        .border(dip(m.focus_width))
                        .border_color(match paint.focus {
                            Some(focus) => gpui_rgb(focus),
                            None => gpui::rgba(0),
                        })
                        .children(leading)
                        .child(words)
                        .children(row.badge.clone().map(Badge::new))
                        .children(detail.filter(|_| !narrow).map(|d| d.flex_none()))
                        .children(actions)
                };
                if !row.disabled {
                    element = element.hover(move |s| s.bg(fill(hover.fill))).on_click(
                        move |event: &ClickEvent, window, cx| {
                            window.focus(&focus, cx);
                            let keys = event.modifiers();
                            choose_click(index, keys.shift, keys.control, window, cx);
                            if event.click_count() == 2
                                && let Some(on_open) = &on_open
                            {
                                on_open(&index, window, cx);
                            }
                        },
                    );
                    if has_menu {
                        element = element.on_mouse_down(
                            MouseButton::Right,
                            move |event: &MouseDownEvent, window, cx| {
                                window.focus(&focus_menu, cx);
                                if !was_selected {
                                    choose_menu(index, false, false, window, cx);
                                }
                                state.update(cx, |s, cx| {
                                    s.cursor = index;
                                    s.menu = Some((index, Some(event.position)));
                                    cx.notify();
                                });
                            },
                        );
                    }
                }
                element
            };
            let lines = len.div_ceil(columns);
            uniform_list("rows", lines, move |range, window, cx| {
                range
                    .map(|line| {
                        if !tiles {
                            return item(line, window, cx).into_any_element();
                        }
                        // One line of tiles: equal shares of the width, the last line padded.
                        div()
                            .w_full()
                            .h(dip(height + m.gap_sm))
                            .pb(dip(m.gap_sm))
                            .flex()
                            .gap(dip(m.gap_sm))
                            .children((0..columns).map(|column| {
                                let index = line * columns + column;
                                if index < len {
                                    item(index, window, cx).into_any_element()
                                } else {
                                    // Padded like a tile, so that it takes the same share.
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .px(dip(m.gap_md))
                                        .into_any_element()
                                }
                            }))
                            .into_any_element()
                    })
                    .collect::<Vec<_>>()
            })
            .track_scroll(&scroll)
            .size_full()
        };

        let menu = open_menu.zip(menu_for).map(|((row, position), items)| {
            let state = state.clone();
            let menu = Menu::new("row-menu", items(row)).on_close(move |_: &MenuClose, _, cx| {
                state.update(cx, |s, cx| {
                    s.menu = None;
                    cx.notify();
                })
            });
            match position {
                Some(position) => menu.at(position).into_any_element(),
                // From the keyboard the menu opens at the list's top left, inside the row area.
                None => div()
                    .absolute()
                    .left(dip(m.gap_xl))
                    .top(dip(m.gap_xl))
                    .child(menu)
                    .into_any_element(),
            }
        });

        let (on_open, on_select, has_menu) = (self.on_open, self.on_select, self.menu.is_some());
        let key_focus = focus.clone();
        let measured = state.clone();
        div()
            .id(self.id)
            .track_focus(&focus)
            .relative()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .p(dip(m.gap_xs))
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                let key = event.keystroke.key.as_str();
                // Keys pressed on a row's own button belong to that button, except the two
                // that turn the page: they go back to the list.
                if !key_focus.is_focused(window) {
                    if !matches!(key, "pageup" | "pagedown") {
                        return;
                    }
                    window.focus(&key_focus, cx);
                }
                let mods = event.keystroke.modifiers;
                let target = match key {
                    "up" if cursor >= columns => Some(cursor - columns),
                    "down" if cursor + columns < len => Some(cursor + columns),
                    "up" | "down" => Some(cursor),
                    "left" if tiles && cursor % columns > 0 => Some(cursor - 1),
                    "right" if tiles && cursor % columns + 1 < columns => {
                        Some((cursor + 1).min(len - 1))
                    }
                    "left" | "right" if tiles => Some(cursor),
                    "home" => Some(0),
                    "end" => Some(len - 1),
                    "pageup" => Some(cursor.saturating_sub(page)),
                    "pagedown" => Some((cursor + page).min(len - 1)),
                    _ => None,
                };
                if let Some(target) = target {
                    choose(target, mods.shift, false, window, cx);
                } else if key == "enter" {
                    if let Some(on_open) = &on_open {
                        on_open(&cursor, window, cx);
                    }
                } else if key == "space" {
                    choose(cursor, false, mods.control, window, cx);
                } else if key == "a" && mods.control && multiple {
                    if let Some(on_select) = &on_select {
                        let all = (0..len).filter(|index| !rows[*index].disabled).collect();
                        on_select(&all, window, cx);
                    }
                } else if key == "escape" && !selected.is_empty() {
                    if let Some(on_select) = &on_select {
                        on_select(&Vec::new(), window, cx);
                    }
                } else if has_menu && (key == "menu" || (key == "f10" && mods.shift)) {
                    state.update(cx, |s, cx| {
                        s.menu = Some((cursor, None));
                        cx.notify();
                    });
                } else if let Some(typed) = event
                    .keystroke
                    .key_char
                    .as_deref()
                    .filter(|_| !mods.control && !mods.alt)
                {
                    let typed = typed.to_lowercase();
                    let found = (1..=len)
                        .map(|offset| (cursor + offset) % len)
                        .find(|index| {
                            !rows[*index].disabled
                                && rows[*index].title.to_lowercase().starts_with(&typed)
                        });
                    match found {
                        Some(found) => choose(found, false, false, window, cx),
                        None => return,
                    }
                } else {
                    return;
                }
                cx.stop_propagation();
            })
            .child(
                // The width decides how many tiles fit in a line.
                canvas(
                    {
                        let state = measured;
                        move |area, window, cx| {
                            if state.read(cx).room != area.size {
                                let state = state.clone();
                                window.defer(cx, move |_, cx| {
                                    state.update(cx, |s, cx| {
                                        s.room = area.size;
                                        cx.notify();
                                    })
                                });
                            }
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(list)
            .children(menu)
            .into_any_element()
    }
}
