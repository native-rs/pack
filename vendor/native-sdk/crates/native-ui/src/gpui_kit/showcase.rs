//! Showcase view that puts every kit primitive on one screen.

use super::{NativeTheme, gpui_rgb};
use crate::{Button, ColorScheme, Icon, Interaction};
use gpui::{Context, Div, FocusHandle, KeyDownEvent, Window, div, prelude::*, px};

/// Showcase root view with light/dark switching and keyboard focus.
pub struct ShowcaseView {
    pub scheme: ColorScheme,
    pub compact_rows: bool,
    root_focus: FocusHandle,
    theme_focus: FocusHandle,
    compact_focus: FocusHandle,
}

impl ShowcaseView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let root_focus = cx.focus_handle();
        window.focus(&root_focus, cx);
        Self {
            scheme: ColorScheme::Dark,
            compact_rows: false,
            root_focus,
            theme_focus: cx.focus_handle().tab_stop(true),
            compact_focus: cx.focus_handle().tab_stop(true),
        }
    }

    fn toggle_scheme(&mut self, cx: &mut Context<Self>) {
        self.scheme = match self.scheme {
            ColorScheme::Light => ColorScheme::Dark,
            ColorScheme::Dark => ColorScheme::Light,
        };
        cx.notify();
    }

    fn toggle_compact(&mut self, cx: &mut Context<Self>) {
        self.compact_rows = !self.compact_rows;
        cx.notify();
    }

    fn row(&self, theme: &NativeTheme, state: Interaction) -> Div {
        if self.compact_rows {
            theme.list_row_compact(state)
        } else {
            theme.list_row(state)
        }
    }
}

impl Render for ShowcaseView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = NativeTheme::new(self.scheme);
        let toggle_label = match self.scheme {
            ColorScheme::Light => "Dark",
            ColorScheme::Dark => "Light",
        };
        let theme_focused = self.theme_focus.is_focused(window);
        let compact_focused = self.compact_focus.is_focused(window);

        theme
            .window_surface()
            .track_focus(&self.root_focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "tab" if event.keystroke.modifiers.shift => window.focus_prev(cx),
                    "tab" => window.focus_next(cx),
                    "enter" | "space" if this.theme_focus.is_focused(window) => {
                        this.toggle_scheme(cx)
                    }
                    "enter" | "space" if this.compact_focus.is_focused(window) => {
                        this.toggle_compact(cx)
                    }
                    _ => {}
                }
            }))
            .child(
                theme
                    .titlebar("native.", Some("Набор компонентов".into()))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(theme.kbd_chip("Ctrl+K"))
                            .child(
                                theme
                                    .button(
                                        Button::Quiet,
                                        Interaction {
                                            keyboard_focus: theme_focused,
                                            ..Default::default()
                                        },
                                        toggle_label,
                                    )
                                    .id("theme-toggle")
                                    .track_focus(&self.theme_focus)
                                    .on_click(cx.listener(|this, _, _, cx| this.toggle_scheme(cx))),
                            ),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .flex()
                    .child(
                        theme
                            .sidebar()
                            .child(theme.section_header("Компоненты"))
                            .child(theme.nav_item(
                                Interaction {
                                    selected: true,
                                    ..Default::default()
                                },
                                "Path",
                            ))
                            .child(theme.nav_item(Interaction::default(), "Clip"))
                            .child(theme.nav_item(Interaction::default(), "Run"))
                            .child(theme.nav_item(Interaction::default(), "Flow"))
                            .child(theme.nav_item(Interaction::default(), "Srez")),
                    )
                    .child(
                        div()
                            .flex_1()
                            .bg(gpui_rgb(theme.tokens.colors.paper))
                            .p(px(16.0))
                            .flex()
                            .flex_col()
                            .gap(px(12.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(theme.tab_item("Документы", true))
                                    .child(theme.tab_item("Проекты", false))
                                    .child(theme.tab_item("Загрузки", false)),
                            )
                            .child(theme.text_input(
                                Interaction {
                                    ..Default::default()
                                },
                                "Поиск",
                                true,
                            ))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.0))
                                    .child(theme.icon_button(Interaction::default(), Icon::Back))
                                    .child(theme.icon_button(
                                        Interaction {
                                            disabled: true,
                                            ..Default::default()
                                        },
                                        Icon::Forward,
                                    ))
                                    .child(theme.icon_button(Interaction::default(), Icon::Up))
                                    .child(theme.icon_button(Interaction::default(), Icon::Refresh))
                                    .child(
                                        theme.icon_button(Interaction::default(), Icon::NewFolder),
                                    )
                                    .child(theme.icon_button(Interaction::default(), Icon::More)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(theme.button(
                                        Button::Primary,
                                        Interaction::default(),
                                        "Открыть",
                                    ))
                                    .child(theme.button(
                                        Button::Quiet,
                                        Interaction::default(),
                                        "Свойства",
                                    ))
                                    .child(theme.button(
                                        Button::Destructive,
                                        Interaction::default(),
                                        "Удалить",
                                    )),
                            )
                            .child(theme.divider())
                            .child(
                                self.row(
                                    &theme,
                                    Interaction {
                                        selected: true,
                                        ..Default::default()
                                    },
                                )
                                .child("Отчёт.docx")
                                .child(theme.badge("2")),
                            )
                            .child(
                                self.row(&theme, Interaction::default())
                                    .child("Снимок экрана.png")
                                    .child(theme.kbd_chip("F2")),
                            )
                            .child(theme.progress(0.62))
                            .child(theme.settings_row(
                                "Внешний вид",
                                "Тема, плотность строк, подложка окна",
                            ))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child("Компактные строки списка")
                                    .child(
                                        theme
                                            .toggle_switch(
                                                self.compact_rows,
                                                Interaction {
                                                    keyboard_focus: compact_focused,
                                                    ..Default::default()
                                                },
                                            )
                                            .id("compact-toggle")
                                            .track_focus(&self.compact_focus)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.toggle_compact(cx);
                                            })),
                                    ),
                            ),
                    ),
            )
            .child(theme.status_bar("2 элемента", crate::DESIGN_REVISION))
    }
}
