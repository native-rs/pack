//! native. design tokens (light and dark), control states, icon glyphs and the GPUI kit.

#[cfg(feature = "gpui")]
pub mod gpui_kit;
mod icon;

pub use icon::{ICON_FONT, ICON_FONT_FALLBACK, Icon};

/// Inter static faces with Latin and Cyrillic. See the bundled SIL Open Font License.
#[cfg(feature = "inter")]
pub const INTER_REGULAR: &[u8] = include_bytes!("../assets/fonts/Inter-400Regular.ttf");
#[cfg(feature = "inter")]
pub const INTER_BOLD: &[u8] = include_bytes!("../assets/fonts/Inter-700Bold.ttf");

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ColorScheme {
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    pub const fn from_hex(hex: u32) -> Self {
        Self((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
    }

    pub const fn components(self) -> (u8, u8, u8) {
        (self.0, self.1, self.2)
    }

    pub const fn hex(self) -> u32 {
        ((self.0 as u32) << 16) | ((self.1 as u32) << 8) | self.2 as u32
    }

    /// Packed 0xRRGGBBAA representation for GPUI `rgba(...)`.
    pub const fn rgba_u32(self, alpha: u8) -> u32 {
        (self.hex() << 8) | alpha as u32
    }

    pub fn contrast(self, other: Self) -> f64 {
        let a = self.luminance();
        let b = other.luminance();
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    fn luminance(self) -> f64 {
        let channel = |value: u8| {
            let value = f64::from(value) / 255.0;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(self.0) + 0.7152 * channel(self.1) + 0.0722 * channel(self.2)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub canvas: Rgb,
    pub paper: Rgb,
    pub panel: Rgb,
    pub raised: Rgb,
    pub ink: Rgb,
    pub muted: Rgb,
    pub disabled_text: Rgb,
    pub rule: Rgb,
    pub edge: Rgb,
    pub hover: Rgb,
    pub pressed: Rgb,
    pub selected: Rgb,
    pub focus: Rgb,
    pub disabled: Rgb,
    pub action: Rgb,
    pub action_hover: Rgb,
    pub action_pressed: Rgb,
    pub action_text: Rgb,
    pub danger: Rgb,
    pub danger_fill: Rgb,
    pub danger_hover: Rgb,
    pub danger_pressed: Rgb,
    pub warning: Rgb,
    pub warning_fill: Rgb,
    pub success: Rgb,
    pub success_fill: Rgb,
}

#[derive(Clone, Copy, Debug)]
pub struct BackdropSpec {
    pub default: &'static str,
    pub light_tint: Rgb,
    pub light_opacity: f32,
    pub dark_tint: Rgb,
    pub dark_opacity: f32,
    pub popup_light_opacity: f32,
    pub popup_dark_opacity: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Metrics {
    pub gap_xs: u16,
    pub gap_sm: u16,
    pub gap_md: u16,
    pub gap_lg: u16,
    pub gap_xl: u16,
    pub button_height: u16,
    pub compact_height: u16,
    pub row_height: u16,
    pub roomy_row_height: u16,
    pub toolbar_height: u16,
    pub sidebar_width: u16,
    pub icon_size: u16,
    pub control_radius: u16,
    pub popup_radius: u16,
    pub window_radius: u16,
    pub hairline_width: u16,
    pub focus_width: u16,
    pub indicator_width: u16,
    pub indicator_height: u16,
    pub progress_height: u16,
}

#[derive(Clone, Copy, Debug)]
pub struct Typography {
    pub family: &'static str,
    pub fallback: &'static str,
    pub caption_size: u16,
    pub secondary_size: u16,
    pub body_size: u16,
    pub lead_size: u16,
    pub section_size: u16,
    pub heading_size: u16,
    pub weight_regular: u16,
    pub weight_medium: u16,
    pub weight_semibold: u16,
    pub weight_bold: u16,
}

#[derive(Clone, Copy, Debug)]
pub struct Motion {
    pub control_ms: u16,
    pub popup_ms: u16,
    pub panel_ms: u16,
}

#[derive(Clone, Copy, Debug)]
pub struct Theme {
    pub colors: Palette,
    pub metrics: Metrics,
    pub typography: Typography,
    pub motion: Motion,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Button {
    /// Filled `action` button: the one main step of a dialog or page.
    Primary,
    /// Bordered secondary button.
    Quiet,
    /// Borderless command-bar button that blends into `paper` until hovered.
    Toolbar,
    Destructive,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Interaction {
    pub hovered: bool,
    pub pressed: bool,
    pub selected: bool,
    pub keyboard_focus: bool,
    pub disabled: bool,
    pub busy: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ControlStyle {
    pub fill: Rgb,
    pub text: Rgb,
    pub border: Option<Rgb>,
    pub focus: Option<Rgb>,
}

impl Theme {
    pub const LIGHT: Self = LIGHT;
    pub const DARK: Self = DARK;
    pub const BACKDROP: BackdropSpec = BACKDROP;

    pub const fn for_scheme(scheme: ColorScheme) -> Self {
        match scheme {
            ColorScheme::Light => Self::LIGHT,
            ColorScheme::Dark => Self::DARK,
        }
    }

    pub fn button(self, role: Button, state: Interaction) -> ControlStyle {
        let palette = self.colors;
        if state.disabled || state.busy {
            return ControlStyle {
                fill: if role == Button::Toolbar {
                    palette.paper
                } else {
                    palette.disabled
                },
                text: palette.disabled_text,
                border: None,
                focus: None,
            };
        }
        let (normal, hover, pressed, selected, text, border) = match role {
            Button::Primary => (
                palette.action,
                palette.action_hover,
                palette.action_pressed,
                palette.action_pressed,
                palette.action_text,
                None,
            ),
            Button::Quiet => (
                palette.paper,
                palette.hover,
                palette.pressed,
                palette.selected,
                palette.ink,
                Some(palette.edge),
            ),
            Button::Toolbar => (
                palette.paper,
                palette.hover,
                palette.pressed,
                palette.selected,
                palette.ink,
                None,
            ),
            Button::Destructive => (
                palette.danger_fill,
                palette.danger_hover,
                palette.danger_pressed,
                palette.danger_pressed,
                palette.danger,
                None,
            ),
        };
        let fill = if state.pressed {
            pressed
        } else if state.selected {
            selected
        } else if state.hovered {
            hover
        } else {
            normal
        };
        ControlStyle {
            fill,
            text,
            border,
            // The ring is painted inside the control. Primary fills invert the surface.
            focus: state.keyboard_focus.then_some(if role == Button::Primary {
                palette.action_text
            } else {
                palette.focus
            }),
        }
    }

    pub fn row(self, state: Interaction) -> ControlStyle {
        let palette = self.colors;
        let disabled = state.disabled || state.busy;
        let fill = if disabled {
            palette.disabled
        } else if state.pressed {
            palette.pressed
        } else if state.selected {
            palette.selected
        } else if state.hovered {
            palette.hover
        } else {
            palette.paper
        };
        ControlStyle {
            fill,
            text: if disabled {
                palette.disabled_text
            } else {
                palette.ink
            },
            border: None,
            focus: (state.keyboard_focus && !disabled).then_some(palette.focus),
        }
    }

    pub fn input(self, state: Interaction) -> ControlStyle {
        let palette = self.colors;
        let disabled = state.disabled || state.busy;
        ControlStyle {
            fill: if disabled {
                palette.disabled
            } else {
                palette.raised
            },
            text: if disabled {
                palette.disabled_text
            } else {
                palette.ink
            },
            border: Some(if state.keyboard_focus && !disabled {
                palette.focus
            } else {
                palette.edge
            }),
            focus: (state.keyboard_focus && !disabled).then_some(palette.focus),
        }
    }

    pub const fn uses_motion(self, reduced_motion: bool) -> u16 {
        if reduced_motion {
            0
        } else {
            self.motion.control_ms
        }
    }

    pub const fn uses_popup_motion(self, reduced_motion: bool) -> u16 {
        if reduced_motion {
            0
        } else {
            self.motion.popup_ms
        }
    }
}

include!(concat!(env!("OUT_DIR"), "/design.rs"));
