//! Surfaces and rows: popups, list rows, navigation items, tabs, settings rows.

use super::{NativeTheme, gpui_rgb};
use crate::{Icon, Interaction};
use gpui::{Div, SharedString, div, prelude::*, px};

impl NativeTheme {
    /// Raised container for menus, dialogs and popups (`Run`, `Clip`, `Ctrl`, the `Srez` toolbar).
    pub fn popup_surface(&self) -> Div {
        div()
            .p(px(f32::from(self.tokens.metrics.gap_sm)))
            .bg(gpui_rgb(self.tokens.colors.raised))
            .border_1()
            .border_color(gpui_rgb(self.tokens.colors.edge))
            .rounded(px(f32::from(self.tokens.metrics.popup_radius)))
    }

    /// List row for `Path`, `Clip`, `Run` and `Flow`.
    pub fn list_row(&self, state: Interaction) -> Div {
        self.list_row_with_height(state, self.tokens.metrics.row_height)
    }

    /// Compact list row (`compact_height` = 28 DIP) for dense sidebar/list views.
    pub fn list_row_compact(&self, state: Interaction) -> Div {
        self.list_row_with_height(state, self.tokens.metrics.compact_height)
    }

    fn list_row_with_height(&self, state: Interaction, height: u16) -> Div {
        let style = self.tokens.row(state);
        let mut el = div()
            .h(px(f32::from(height)))
            .px(px(f32::from(self.tokens.metrics.gap_sm)))
            .rounded(px(f32::from(self.tokens.metrics.control_radius)))
            .bg(gpui_rgb(style.fill))
            .text_color(gpui_rgb(style.text))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(f32::from(self.tokens.metrics.gap_sm)));
        if let Some(focus) = style.focus {
            el = el.border_2().border_color(gpui_rgb(focus));
        }
        el
    }

    /// Tab for multi-tab windows like `Path`; the active tab differs by surface only.
    pub fn tab_item(&self, label: impl Into<SharedString>, active: bool) -> Div {
        let (bg, text) = if active {
            (self.tokens.colors.paper, self.tokens.colors.ink)
        } else {
            (self.tokens.colors.canvas, self.tokens.colors.muted)
        };
        div()
            .h(px(f32::from(self.tokens.metrics.compact_height)))
            .px(px(f32::from(self.tokens.metrics.gap_md)))
            .rounded(px(f32::from(self.tokens.metrics.control_radius)))
            .bg(gpui_rgb(bg))
            .text_color(gpui_rgb(text))
            .text_size(px(f32::from(self.tokens.typography.secondary_size)))
            .flex()
            .items_center()
            .child(label.into())
    }

    /// Navigation item. The current item gets the `selected` fill and the `action` indicator.
    pub fn nav_item(&self, state: Interaction, label: impl Into<SharedString>) -> Div {
        let colors = self.tokens.colors;
        let metrics = self.tokens.metrics;
        let disabled = state.disabled || state.busy;
        let fill = if disabled {
            colors.disabled
        } else if state.selected {
            colors.selected
        } else if state.pressed {
            colors.pressed
        } else if state.hovered {
            colors.hover
        } else {
            colors.panel
        };
        let indicator = if state.selected && !disabled {
            colors.action
        } else {
            fill
        };
        let mut el = div()
            .h(px(f32::from(metrics.row_height)))
            .pr(px(f32::from(metrics.gap_sm)))
            .rounded(px(f32::from(metrics.control_radius)))
            .bg(gpui_rgb(fill))
            .text_color(gpui_rgb(self.tokens.row(state).text))
            .flex()
            .items_center()
            .gap(px(f32::from(metrics.gap_sm)))
            .child(
                div()
                    .w(px(f32::from(metrics.indicator_width)))
                    .h(px(f32::from(metrics.indicator_height)))
                    .rounded(px(f32::from(metrics.indicator_width) / 2.0))
                    .bg(gpui_rgb(indicator)),
            )
            .child(label.into());
        if state.keyboard_focus && !disabled {
            el = el.border_2().border_color(gpui_rgb(colors.focus));
        }
        el
    }

    /// Settings row: title, description and a chevron, separated from neighbours by surface only.
    pub fn settings_row(
        &self,
        title: impl Into<SharedString>,
        subtitle: impl Into<SharedString>,
    ) -> Div {
        div()
            .w_full()
            .px(px(f32::from(self.tokens.metrics.gap_lg)))
            .py(px(f32::from(self.tokens.metrics.gap_md)))
            .rounded(px(f32::from(self.tokens.metrics.control_radius)))
            .bg(gpui_rgb(self.tokens.colors.panel))
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(div().child(title.into()))
                    .child(
                        div()
                            .text_size(px(f32::from(self.tokens.typography.secondary_size)))
                            .text_color(gpui_rgb(self.tokens.colors.muted))
                            .child(subtitle.into()),
                    ),
            )
            .child(
                self.icon(Icon::ChevronRight)
                    .text_size(px(f32::from(self.tokens.typography.secondary_size)))
                    .text_color(gpui_rgb(self.tokens.colors.muted)),
            )
    }
}
