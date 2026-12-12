//! Controls: buttons, icons, inputs, toggles, badges, shortcut chips, progress.

use super::{NativeTheme, gpui_rgb};
use crate::{Button, ICON_FONT, Icon, Interaction};
use gpui::{Div, SharedString, div, prelude::*, px};

impl NativeTheme {
    /// Button styled from tokens, including the keyboard focus ring.
    pub fn button(&self, role: Button, state: Interaction, label: impl Into<SharedString>) -> Div {
        let style = self.tokens.button(role, state);
        let mut el = div()
            .h(px(f32::from(self.tokens.metrics.button_height)))
            .px(px(f32::from(self.tokens.metrics.gap_md)))
            .rounded(px(f32::from(self.tokens.metrics.control_radius)))
            .bg(gpui_rgb(style.fill))
            .text_color(gpui_rgb(style.text))
            .flex()
            .items_center()
            .justify_center()
            .child(label.into());
        if let Some(focus) = style.focus {
            el = el.border_2().border_color(gpui_rgb(focus));
        } else if let Some(border) = style.border {
            el = el.border_1().border_color(gpui_rgb(border));
        }
        el
    }

    /// Single-colour command glyph from the Windows icon font; inherits the text colour.
    pub fn icon(&self, icon: Icon) -> Div {
        div()
            .font_family(ICON_FONT)
            .text_size(px(f32::from(self.tokens.metrics.icon_size)))
            .child(SharedString::from(icon.code_point().to_string()))
    }

    /// Borderless square command-bar button. Give it an id and a tooltip at the call site.
    pub fn icon_button(&self, state: Interaction, icon: Icon) -> Div {
        let style = self.tokens.button(Button::Toolbar, state);
        let size = f32::from(self.tokens.metrics.compact_height);
        let mut el = div()
            .w(px(size))
            .h(px(size))
            .rounded(px(f32::from(self.tokens.metrics.control_radius)))
            .bg(gpui_rgb(style.fill))
            .text_color(gpui_rgb(style.text))
            .flex()
            .items_center()
            .justify_center()
            .child(self.icon(icon));
        if let Some(focus) = style.focus {
            el = el.border_2().border_color(gpui_rgb(focus));
        }
        el
    }

    /// Text field container for search, the address bar and the `Run` prompt.
    pub fn text_input(
        &self,
        state: Interaction,
        value: impl Into<SharedString>,
        is_placeholder: bool,
    ) -> Div {
        let style = self.tokens.input(state);
        let text_color = if is_placeholder && !state.disabled && !state.busy {
            self.tokens.colors.muted
        } else {
            style.text
        };
        let mut el = div()
            .h(px(f32::from(self.tokens.metrics.button_height)))
            .px(px(f32::from(self.tokens.metrics.gap_sm)))
            .rounded(px(f32::from(self.tokens.metrics.control_radius)))
            .bg(gpui_rgb(style.fill))
            .text_color(gpui_rgb(text_color))
            .flex()
            .items_center()
            .child(value.into());
        if let Some(focus) = style.focus {
            el = el.border_2().border_color(gpui_rgb(focus));
        } else if let Some(border) = style.border {
            el = el.border_1().border_color(gpui_rgb(border));
        }
        el
    }

    /// Toggle switch.
    pub fn toggle_switch(&self, checked: bool, state: Interaction) -> Div {
        let role = if checked {
            Button::Primary
        } else {
            Button::Quiet
        };
        let style = self.tokens.button(role, state);
        let thumb_bg = if checked || state.disabled || state.busy {
            style.text
        } else {
            self.tokens.colors.muted
        };
        let mut track = div()
            .w(px(36.0))
            .h(px(20.0))
            .p(px(if style.focus.is_some() { 1.0 } else { 2.0 }))
            .rounded(px(10.0))
            .bg(gpui_rgb(style.fill))
            .flex()
            .items_center();
        if checked {
            track = track.justify_end();
        } else {
            track = track.justify_start();
        }
        if let Some(focus) = style.focus {
            track = track.border_2().border_color(gpui_rgb(focus));
        } else if !checked {
            track = track
                .border_1()
                .border_color(gpui_rgb(self.tokens.colors.edge));
        }
        track.child(
            div()
                .w(px(14.0))
                .h(px(14.0))
                .rounded(px(7.0))
                .bg(gpui_rgb(thumb_bg)),
        )
    }

    /// Flat neutral count or status label.
    pub fn badge(&self, text: impl Into<SharedString>) -> Div {
        div()
            .px(px(6.0))
            .py(px(1.0))
            .rounded(px(4.0))
            .bg(gpui_rgb(self.tokens.colors.hover))
            .text_size(px(f32::from(self.tokens.typography.caption_size)))
            .text_color(gpui_rgb(self.tokens.colors.muted))
            .child(text.into())
    }

    /// Determinate progress bar; `fraction` is clamped to `0.0..=1.0`.
    pub fn progress(&self, fraction: f32) -> Div {
        let height = f32::from(self.tokens.metrics.progress_height);
        div()
            .w_full()
            .h(px(height))
            .rounded(px(height / 2.0))
            .bg(gpui_rgb(self.tokens.colors.rule))
            .child(
                div()
                    .h_full()
                    .w(gpui::relative(fraction.clamp(0.0, 1.0)))
                    .rounded(px(height / 2.0))
                    .bg(gpui_rgb(self.tokens.colors.action)),
            )
    }

    /// Keyboard shortcut keycap chip (e.g. `Win+V`, `Ctrl+K`).
    pub fn kbd_chip(&self, keys: impl Into<SharedString>) -> Div {
        div()
            .px(px(6.0))
            .py(px(2.0))
            .rounded(px(4.0))
            .bg(gpui_rgb(self.tokens.colors.canvas))
            .border_1()
            .border_color(gpui_rgb(self.tokens.colors.edge))
            .text_size(px(f32::from(self.tokens.typography.caption_size)))
            .text_color(gpui_rgb(self.tokens.colors.muted))
            .child(keys.into())
    }

    /// Muted section heading for sidebars and settings groups.
    pub fn section_header(&self, title: impl Into<SharedString>) -> Div {
        div()
            .px(px(f32::from(self.tokens.metrics.gap_sm)))
            .py(px(f32::from(self.tokens.metrics.gap_xs)))
            .text_size(px(f32::from(self.tokens.typography.caption_size)))
            .text_color(gpui_rgb(self.tokens.colors.muted))
            .child(title.into())
    }

    /// 1px hairline horizontal divider.
    pub fn divider(&self) -> Div {
        div()
            .w_full()
            .h(px(f32::from(self.tokens.metrics.hairline_width)))
            .bg(gpui_rgb(self.tokens.colors.rule))
    }
}
