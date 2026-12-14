//! The settings screen: sections at the left, rows with one control each at the right.

use super::{NativeTheme, NavItem, Navigation, Scroll, controls::icon_in, dip, gpui_rgb};
use crate::Icon;
use gpui::{
    AnyElement, App, ElementId, IntoElement, RenderOnce, SharedString, Window, div, prelude::*,
};

/// One setting: its name, an explanation, and one control at the right. A change applies at
/// once; there is no "Save".
#[derive(IntoElement)]
pub struct SettingsRow {
    icon: Option<Icon>,
    title: SharedString,
    description: Option<SharedString>,
    control: Option<AnyElement>,
}

impl SettingsRow {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            icon: None,
            title: title.into(),
            description: None,
            control: None,
        }
    }

    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn description(mut self, text: impl Into<SharedString>) -> Self {
        self.description = Some(text.into());
        self
    }

    /// A [`Switch`](super::Switch), [`Slider`](super::Slider), [`Button`](super::Button),
    /// [`TextField`](super::TextField) or the program's own element.
    pub fn control(mut self, control: impl IntoElement) -> Self {
        self.control = Some(control.into_any_element());
        self
    }
}

impl RenderOnce for SettingsRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = NativeTheme::get(cx).tokens;
        let (m, c) = (t.metrics, t.colors);
        // In a narrow window the control goes under the text, aligned with it.
        let stacked = f32::from(window.viewport_size().width) < f32::from(m.settings_stack_below);
        let text = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(dip(m.nav_item_gap))
            .child(div().child(self.title))
            .children(self.description.map(|text| {
                div()
                    .text_size(dip(t.typography.secondary_size))
                    .text_color(gpui_rgb(c.muted))
                    .child(text)
            }))
            .when(stacked, |s| {
                s.gap(dip(m.gap_sm))
                    .children(self.control.is_some().then(|| div().h(dip(m.gap_xs))))
            });
        let (inline, below) = if stacked {
            (None, self.control)
        } else {
            (self.control, None)
        };
        div()
            .w_full()
            .min_h(dip(m.settings_row_min_height))
            .flex()
            .flex_none()
            .items_center()
            .gap(dip(m.gap_md))
            .py(dip(m.settings_row_padding))
            .border_b_1()
            .border_color(gpui_rgb(c.rule))
            .children(self.icon.map(|icon| icon_in(icon, c.muted, cx)))
            .child(
                // A control too wide to sit beside the text goes under it, whatever panels
                // the program has put around the page.
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(dip(m.gap_md))
                    .child(
                        text.flex_basis(dip(m.settings_stack_below / 2))
                            .children(below.map(|control| div().flex().child(control))),
                    )
                    .children(inline.map(|control| div().flex_none().max_w_full().child(control))),
            )
    }
}

/// A titled group of rows.
#[derive(IntoElement)]
pub struct SettingsGroup {
    title: SharedString,
    rows: Vec<AnyElement>,
}

impl SettingsGroup {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            rows: Vec::new(),
        }
    }

    pub fn row(mut self, row: impl IntoElement) -> Self {
        self.rows.push(row.into_any_element());
        self
    }
}

impl RenderOnce for SettingsGroup {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = NativeTheme::get(cx).tokens;
        div()
            .w_full()
            .flex()
            .flex_col()
            .flex_none()
            .pt(dip(t.metrics.settings_section_gap))
            .child(
                div()
                    .pb(dip(t.metrics.gap_xs))
                    .font_weight(gpui::FontWeight(f32::from(t.typography.weight_semibold)))
                    .child(self.title),
            )
            .children(self.rows)
    }
}

/// The settings screen every program shares: the list of sections at the left (a strip of
/// icons below `settings_nav_strip_below`), the page of the current section at the right.
#[derive(IntoElement)]
pub struct SettingsPage {
    id: ElementId,
    heading: SharedString,
    sections: Vec<NavItem>,
    current: usize,
    title: SharedString,
    groups: Vec<AnyElement>,
    on_section: Option<super::Handler<usize>>,
}

impl SettingsPage {
    /// `title` is the name of the current section, shown above its groups.
    pub fn new(
        id: impl Into<ElementId>,
        sections: Vec<NavItem>,
        current: usize,
        title: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            heading: "Настройки".into(),
            sections,
            current,
            title: title.into(),
            groups: Vec::new(),
            on_section: None,
        }
    }

    /// The word above the list of sections, for a program that is not in Russian.
    pub fn heading(mut self, heading: impl Into<SharedString>) -> Self {
        self.heading = heading.into();
        self
    }

    /// A [`SettingsGroup`], or any element that belongs on the page.
    pub fn group(mut self, group: impl IntoElement) -> Self {
        self.groups.push(group.into_any_element());
        self
    }

    pub fn on_section(mut self, f: impl Fn(&usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_section = Some(super::handler(f));
        self
    }
}

impl RenderOnce for SettingsPage {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = NativeTheme::get(cx).tokens;
        let (m, c) = (t.metrics, t.colors);
        let strip = f32::from(window.viewport_size().width) < f32::from(m.settings_nav_strip_below);
        let heading_weight = gpui::FontWeight(f32::from(t.typography.weight_semibold));
        let mut navigation = Navigation::new("sections", self.sections)
            .current(Some(self.current))
            .rail(strip);
        if let Some(on_section) = self.on_section {
            navigation =
                navigation.on_select(move |index, window, cx| on_section(index, window, cx));
        }
        div()
            .id(self.id)
            .flex_1()
            .min_h_0()
            .min_w_0()
            .flex()
            .child(
                div()
                    .id("settings-sections")
                    .h_full()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .gap(dip(m.gap_md))
                    .w(dip(if strip {
                        m.settings_nav_strip_width
                    } else {
                        m.settings_nav_width
                    }))
                    .p(dip(m.gap_sm))
                    .border_r_1()
                    .border_color(gpui_rgb(c.rule))
                    .overflow_y_scroll()
                    .when(!strip, |s| {
                        s.child(
                            div()
                                .px(dip(m.gap_md))
                                .pt(dip(m.gap_sm))
                                .text_size(dip(t.typography.heading_size))
                                .font_weight(heading_weight)
                                .child(self.heading),
                        )
                    })
                    .child(navigation),
            )
            .child(
                Scroll::new("settings-page")
                    .child(
                        div()
                            .text_size(dip(t.typography.heading_size))
                            .font_weight(heading_weight)
                            .child(self.title),
                    )
                    .children(self.groups),
            )
    }
}
