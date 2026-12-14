//! The part of native-ui that needs no GPUI: profile, paint and icons. Path and Srez draw
//! with their own code from exactly these values.

use native_ui::{
    ACCENT_CONTRAST, Accent, ButtonKind, ColorScheme, Control, DESIGN_RELEASE, Density, Fill, Icon,
    Interaction, Material, Profile, Rgb, Theme, ThemeMode,
};

const SCHEMES: [ColorScheme; 2] = [ColorScheme::Light, ColorScheme::Dark];

#[test]
fn sdk_is_built_from_design_v1() {
    assert_eq!(DESIGN_RELEASE, "1.0.0");
}

/// `tokens/SOURCE` names the Design commit the tokens were copied from.
#[test]
fn source_names_the_revision_of_the_tokens() {
    let source = include_str!("../tokens/SOURCE");
    let field = |name: &str| {
        source
            .lines()
            .find_map(|line| line.strip_prefix(name)?.strip_prefix(": "))
            .unwrap_or_else(|| panic!("no {name} in tokens/SOURCE"))
    };
    assert_eq!(field("revision"), native_ui::DESIGN_REVISION);
    assert_eq!(field("release"), DESIGN_RELEASE);
    assert_eq!(field("commit").len(), 40);
}

#[test]
fn default_profile_is_the_plain_theme() {
    for dark in [false, true] {
        let theme = Profile::DEFAULT.theme(dark);
        let scheme = if dark {
            ColorScheme::Dark
        } else {
            ColorScheme::Light
        };
        assert_eq!(theme, Theme::for_scheme(scheme));
    }
}

#[test]
fn mode_follows_windows_only_when_asked() {
    let profile = |mode| Profile {
        mode,
        ..Profile::DEFAULT
    };
    assert_eq!(
        profile(ThemeMode::System).theme(true).scheme,
        ColorScheme::Dark
    );
    assert_eq!(
        profile(ThemeMode::System).theme(false).scheme,
        ColorScheme::Light
    );
    assert_eq!(
        profile(ThemeMode::Light).theme(true).scheme,
        ColorScheme::Light
    );
    assert_eq!(
        profile(ThemeMode::Dark).theme(false).scheme,
        ColorScheme::Dark
    );
}

#[test]
fn every_accent_reads_in_both_themes() {
    let custom = [
        0xff0000, 0xffff00, 0x00ff00, 0x0000ff, 0xffffff, 0x000000, 0x808080, 0xe91e63,
    ]
    .map(|hex| Accent::Custom(Rgb::from_hex(hex)));
    for accent in Accent::ALL.iter().copied().chain(custom) {
        for scheme in SCHEMES {
            let colors = accent.colors(scheme);
            let base = Theme::for_scheme(scheme).colors;
            for (what, a, b) in [
                ("text on the accent", colors.action_text, colors.action),
                ("text on hover", colors.action_text, colors.action_hover),
                ("text on press", colors.action_text, colors.action_pressed),
                ("accent on paper", colors.action, base.paper),
                ("accent on canvas", colors.action, base.canvas),
            ] {
                assert!(
                    a.contrast(b) >= ACCENT_CONTRAST,
                    "{accent:?} in {scheme:?}: {what} is {:.2}",
                    a.contrast(b)
                );
            }
        }
    }
}

#[test]
fn compact_density_shrinks_rows_and_keeps_type() {
    let roomy = Profile::DEFAULT.theme(false);
    let compact = Profile {
        density: Density::Compact,
        ..Profile::DEFAULT
    }
    .theme(false);
    assert!(compact.metrics.row_height < roomy.metrics.row_height);
    assert!(compact.metrics.menu_row_height < roomy.metrics.menu_row_height);
    assert!(compact.metrics.command_bar_height < roomy.metrics.command_bar_height);
    assert_eq!(compact.typography, roomy.typography);
    assert_eq!(compact.metrics.icon_size, roomy.metrics.icon_size);
    assert_eq!(compact.colors, roomy.colors);
}

#[test]
fn solid_material_makes_the_frame_opaque() {
    for dark in [false, true] {
        let on = |material| {
            Profile {
                material,
                ..Profile::DEFAULT
            }
            .theme(dark)
        };
        let (tint, opacity) = on(Material::Solid).frame();
        assert_eq!((tint, opacity), (on(Material::Solid).colors.canvas, 1.0));
        for material in [Material::Mica, Material::MicaAlt] {
            assert!(on(material).frame().1 < 1.0);
        }
    }
}

#[test]
fn stored_profile_round_trips_and_tolerates_old_files() {
    for mode in ThemeMode::ALL.iter().copied() {
        for accent in Accent::ALL
            .iter()
            .copied()
            .chain([Accent::Custom(Rgb::from_hex(0x3a7d44))])
        {
            for density in Density::ALL.iter().copied() {
                for material in Material::ALL.iter().copied() {
                    let profile = Profile {
                        mode,
                        accent,
                        density,
                        material,
                    };
                    assert_eq!(Profile::parse(&profile.stored()), Ok(profile));
                }
            }
        }
    }
    // A file from before accents existed, with a key from a later release.
    let old = Profile::parse("theme=dark\nfuture=1\n").unwrap();
    assert_eq!(
        old,
        Profile {
            mode: ThemeMode::Dark,
            ..Profile::DEFAULT
        }
    );
    assert!(Profile::parse("accent=blue").is_err());
    assert!(Profile::parse("material=acrylic").is_err());
}

#[test]
fn paint_states_are_distinct_and_selection_is_fill_only() {
    for scheme in SCHEMES {
        let theme = Theme::for_scheme(scheme);
        let state = |f: fn(&mut Interaction)| {
            let mut state = Interaction::default();
            f(&mut state);
            state
        };
        for control in [Control::Row, Control::NavItem, Control::MenuItem] {
            let rest = theme.paint(control, Interaction::default());
            let hover = theme.paint(control, state(|s| s.hovered = true));
            let selected = theme.paint(control, state(|s| s.selected = true));
            assert_eq!(rest.fill, Fill::Clear);
            assert!(matches!(hover.fill, Fill::Wash { .. }));
            assert_eq!(selected.fill, Fill::Solid(theme.colors.selected));
            // Selection is the fill alone: no border and no marker colour.
            assert_eq!(selected.border, None);
            assert_eq!(selected.text, theme.colors.ink);
            assert_ne!(hover.fill, selected.fill);
        }
        let focus = theme.paint(Control::Row, state(|s| s.keyboard_focus = true));
        assert_eq!(focus.focus, Some(theme.colors.focus));
        let off = theme.paint(
            Control::Button(ButtonKind::Primary),
            state(|s| {
                s.disabled = true;
                s.hovered = true;
                s.keyboard_focus = true;
            }),
        );
        assert_eq!(off.fill, Fill::Solid(theme.colors.action));
        assert_eq!(off.focus, None);
        assert!(off.opacity < 1.0);
    }
}

#[test]
fn icons_are_the_design_set() {
    assert_eq!(Icon::ALL.len(), 221 + 4);
    assert_eq!(Icon::Back, Icon::ArrowLeft);
    assert_eq!(Icon::Settings.name(), "settings");
    for icon in [
        Icon::Warning,
        Icon::Info,
        Icon::Search,
        Icon::Dismiss,
        Icon::Checkmark,
    ] {
        assert!(icon.svg().is_some());
    }
}
