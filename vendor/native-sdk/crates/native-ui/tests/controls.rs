use native_ui::{ButtonKind as Button, ColorScheme, Interaction, Theme};

#[test]
fn light_and_dark_actions_meet_wcag_aa_contrast() {
    let states = [
        Interaction::default(),
        Interaction {
            hovered: true,
            ..Default::default()
        },
        Interaction {
            pressed: true,
            ..Default::default()
        },
        Interaction {
            selected: true,
            ..Default::default()
        },
    ];
    for scheme in [ColorScheme::Light, ColorScheme::Dark] {
        let theme = Theme::for_scheme(scheme);
        for role in [
            Button::Primary,
            Button::Quiet,
            Button::Toolbar,
            Button::Destructive,
        ] {
            for state in states {
                let focused = Interaction {
                    keyboard_focus: true,
                    ..state
                };
                let style = theme.button(role, focused);
                assert!(style.focus.unwrap().contrast(style.fill) >= 3.0);
                assert!(
                    style.fill.contrast(style.text) >= 4.5,
                    "{scheme:?} {role:?} {state:?} contrast too low: {:.2}",
                    style.fill.contrast(style.text)
                );
            }
        }
        let regular = theme.button(Button::Primary, Interaction::default());
        let pressed = theme.button(
            Button::Primary,
            Interaction {
                pressed: true,
                ..Default::default()
            },
        );
        let disabled = theme.button(
            Button::Primary,
            Interaction {
                disabled: true,
                pressed: true,
                ..Default::default()
            },
        );
        assert_ne!(pressed.fill, regular.fill);
        assert_eq!(disabled.fill, theme.colors.disabled);
        assert!(theme.colors.paper.contrast(theme.colors.ink) >= 7.0);
    }
}

#[test]
fn focus_row_and_input_states_work_in_both_themes() {
    for scheme in [ColorScheme::Light, ColorScheme::Dark] {
        let theme = Theme::for_scheme(scheme);
        let selected = theme.button(
            Button::Quiet,
            Interaction {
                selected: true,
                ..Default::default()
            },
        );
        let focused = theme.button(
            Button::Quiet,
            Interaction {
                selected: true,
                keyboard_focus: true,
                ..Default::default()
            },
        );
        assert!(selected.focus.is_none());
        assert_eq!(selected.fill, focused.fill);
        assert!(focused.focus.unwrap().contrast(focused.fill) >= 3.0);

        let row = theme.row(Interaction {
            hovered: true,
            ..Default::default()
        });
        assert_eq!(row.fill, theme.colors.hover);
        // The wash gives the paper's hover colour, and a hover that shows on the canvas and the panel.
        let near = |a: native_ui::Rgb, b: native_ui::Rgb| {
            (0..3).all(|i| (a.hex() >> (i * 8) & 255).abs_diff(b.hex() >> (i * 8) & 255) <= 1)
        };
        assert!(near(
            theme.hover_over(theme.colors.paper),
            theme.colors.hover
        ));
        for surface in [theme.colors.canvas, theme.colors.panel] {
            let shown = theme.hover_over(surface);
            assert!((shown.hex() & 255).abs_diff(surface.hex() & 255) >= 8);
        }

        let input = theme.input(Interaction {
            keyboard_focus: true,
            ..Default::default()
        });
        assert_eq!(input.border, Some(theme.colors.focus));

        assert_eq!(theme.uses_motion(false), theme.motion.control_ms);
        assert_eq!(theme.uses_motion(true), 0);
        assert_eq!(theme.uses_popup_motion(true), 0);
    }

    assert_eq!(Theme::BACKDROP.default, "mica_alt");
}

#[test]
fn toolbar_buttons_are_flat_and_icons_are_unique_private_use_glyphs() {
    use native_ui::Icon;
    use std::collections::HashSet;

    for scheme in [ColorScheme::Light, ColorScheme::Dark] {
        let theme = Theme::for_scheme(scheme);
        let rest = theme.button(Button::Toolbar, Interaction::default());
        assert_eq!(rest.fill, theme.colors.paper);
        assert!(rest.border.is_none());
        let disabled = theme.button(
            Button::Toolbar,
            Interaction {
                disabled: true,
                ..Default::default()
            },
        );
        assert_eq!(disabled.fill, theme.colors.paper);
        assert!(theme.colors.selected.contrast(theme.colors.action) >= 3.0);
    }

    let names: HashSet<&str> = Icon::ALL.iter().map(|icon| icon.name()).collect();
    assert_eq!(names.len(), Icon::ALL.len());
    // Every command icon is an SVG from the Fluent set; only the window buttons are font glyphs.
    for icon in Icon::ALL {
        let window = matches!(
            icon,
            Icon::WindowMinimize | Icon::WindowMaximize | Icon::WindowRestore | Icon::WindowClose
        );
        match icon.svg() {
            Some(data) => {
                assert!(!window);
                let text = std::str::from_utf8(data).unwrap();
                assert!(
                    text.contains("viewBox=\"0 0 16 16\"")
                        || text.contains("viewBox=\"0 0 20 20\""),
                    "{icon:?}"
                );
                assert!(text.contains("currentColor"), "{icon:?}");
            }
            None => {
                assert!(window, "{icon:?}");
                assert!(icon.glyph().is_some());
            }
        }
    }
}

#[test]
fn unavailable_controls_ignore_keyboard_and_pointer_states() {
    for theme in [Theme::LIGHT, Theme::DARK] {
        for busy in [false, true] {
            let state = Interaction {
                busy,
                disabled: !busy,
                pressed: true,
                hovered: true,
                keyboard_focus: true,
                selected: true,
            };
            for style in [
                theme.input(state),
                theme.row(state),
                theme.button(Button::Primary, state),
            ] {
                assert_eq!(style.focus, None);
                assert_eq!(style.fill, theme.colors.disabled);
                assert_eq!(style.text, theme.colors.disabled_text);
            }
            assert_eq!(theme.input(state).border, Some(theme.colors.edge));
        }
    }
}

#[test]
fn selection_remains_distinct_from_hover() {
    for theme in [native_ui::Theme::LIGHT, native_ui::Theme::DARK] {
        assert!(theme.colors.selected.contrast(theme.colors.hover) >= 1.2);
        assert!(theme.colors.action.contrast(theme.colors.selected) >= 3.0);
    }
}
