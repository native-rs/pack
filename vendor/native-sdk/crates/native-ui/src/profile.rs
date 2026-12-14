//! The appearance profile: what a person may choose about the look, and nothing else.
//!
//! A profile is four values: theme, accent, density and window material. [`Profile::theme`]
//! turns it into the [`Theme`] every component draws from, so two programs that hold the
//! same profile and the same Design release look the same, whatever draws them.

use crate::{AccentColors, ColorScheme, Rgb, Theme};

/// Which palette is in use.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum ThemeMode {
    /// Follows Windows and changes with it while the program runs.
    #[default]
    System,
    Light,
    Dark,
}

/// The colour of the main button, the switch that is on and the progress bar.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum Accent {
    #[default]
    Graphite,
    Green,
    Orange,
    Rose,
    /// Any colour. It is made lighter or darker until it reads on the surface of the theme
    /// in use, so one choice works in both themes.
    Custom(Rgb),
}

/// How tall rows and bars are.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum Density {
    #[default]
    Comfortable,
    Compact,
}

/// What the window's frame is made of. The work area is opaque with every material.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum Material {
    #[default]
    MicaAlt,
    Mica,
    /// Opaque `canvas`. Also what a window gets where Windows has no Mica.
    Solid,
}

/// A profile value that is not one of the names this Design release defines.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UnknownValue {
    pub key: &'static str,
    pub value: String,
}

impl std::fmt::Display for UnknownValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "unknown {} {:?}", self.key, self.value)
    }
}

impl std::error::Error for UnknownValue {}

macro_rules! names {
    ($type:ident, $key:literal, $($variant:ident => $name:literal),+) => {
        impl $type {
            pub const ALL: &[Self] = &[$(Self::$variant),+];

            /// The name used in Design tokens and in the stored profile.
            pub const fn name(self) -> &'static str {
                match self {
                    $(Self::$variant => $name,)+
                    #[allow(unreachable_patterns)]
                    _ => "custom",
                }
            }
        }

        impl std::str::FromStr for $type {
            type Err = UnknownValue;

            fn from_str(text: &str) -> Result<Self, UnknownValue> {
                match text {
                    $($name => Ok(Self::$variant),)+
                    _ => Self::other(text).ok_or_else(|| UnknownValue {
                        key: $key,
                        value: text.to_owned(),
                    }),
                }
            }
        }
    };
}

names!(ThemeMode, "theme", System => "system", Light => "light", Dark => "dark");
names!(Accent, "accent", Graphite => "graphite", Green => "green", Orange => "orange", Rose => "rose");
names!(Density, "density", Comfortable => "comfortable", Compact => "compact");
names!(Material, "material", MicaAlt => "mica_alt", Mica => "mica", Solid => "solid");

impl ThemeMode {
    fn other(_: &str) -> Option<Self> {
        None
    }

    pub const fn scheme(self, system_dark: bool) -> ColorScheme {
        match self {
            Self::Light => ColorScheme::Light,
            Self::Dark => ColorScheme::Dark,
            Self::System if system_dark => ColorScheme::Dark,
            Self::System => ColorScheme::Light,
        }
    }
}

impl Density {
    fn other(_: &str) -> Option<Self> {
        None
    }
}

impl Material {
    fn other(_: &str) -> Option<Self> {
        None
    }
}

impl Accent {
    /// `#RRGGBB` is a custom accent.
    fn other(text: &str) -> Option<Self> {
        let hex = text.strip_prefix('#').filter(|hex| hex.len() == 6)?;
        u32::from_str_radix(hex, 16)
            .ok()
            .map(|hex| Self::Custom(Rgb::from_hex(hex)))
    }

    /// The stored form: a Design name, or `#RRGGBB` for a custom colour.
    pub fn stored(self) -> String {
        match self {
            Self::Custom(color) => format!("#{:06X}", color.hex()),
            named => named.name().to_owned(),
        }
    }

    /// The four action colours of this accent on the surfaces of `scheme`.
    pub fn colors(self, scheme: ColorScheme) -> AccentColors {
        let table = match scheme {
            ColorScheme::Light => &crate::ACCENTS_LIGHT,
            ColorScheme::Dark => &crate::ACCENTS_DARK,
        };
        match self {
            Self::Graphite => table[0],
            Self::Green => table[1],
            Self::Orange => table[2],
            Self::Rose => table[3],
            Self::Custom(color) => custom(color, scheme),
        }
    }
}

/// Text on an accent and an accent on a surface both keep this contrast (WCAG AA for text).
pub const ACCENT_CONTRAST: f64 = 4.5;

fn custom(color: Rgb, scheme: ColorScheme) -> AccentColors {
    let base = Theme::for_scheme(scheme).colors;
    // Towards the ink of the theme: darker in the light theme, lighter in the dark one.
    let (toward, text) = (base.ink, base.paper);
    let mut action = color;
    for step in 1..=20 {
        let reads = [base.paper, base.canvas, base.selected, text]
            .iter()
            .all(|other| action.contrast(*other) >= ACCENT_CONTRAST);
        if reads {
            break;
        }
        action = color.mix(toward, step as f32 / 20.0);
    }
    AccentColors {
        action,
        action_hover: action.mix(text, 0.14),
        action_pressed: action.mix(toward, 0.14),
        action_text: text,
    }
}

/// Everything a person may choose about the look of native. programs.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub struct Profile {
    pub mode: ThemeMode,
    pub accent: Accent,
    pub density: Density,
    pub material: Material,
}

impl Profile {
    /// The profile of a fresh installation: Windows' theme, graphite, comfortable, Mica Alt.
    pub const DEFAULT: Self = Self {
        mode: ThemeMode::System,
        accent: Accent::Graphite,
        density: Density::Comfortable,
        material: Material::MicaAlt,
    };

    /// The tokens to draw with. `system_dark` is what Windows reports now; it matters only
    /// when the profile follows the system.
    pub fn theme(self, system_dark: bool) -> Theme {
        let scheme = self.mode.scheme(system_dark);
        let mut theme = Theme::for_scheme(scheme);
        let accent = self.accent.colors(scheme);
        theme.colors.action = accent.action;
        theme.colors.action_hover = accent.action_hover;
        theme.colors.action_pressed = accent.action_pressed;
        theme.colors.action_text = accent.action_text;
        if self.density == Density::Compact {
            theme.metrics = crate::compact(theme.metrics);
        }
        theme.density = self.density;
        theme.material = self.material;
        theme
    }

    /// Reads the four `key=value` lines written by [`Profile::stored`]. A missing key keeps
    /// its default, so a profile written by an older release still loads; a value this
    /// release does not know is an error, so a newer profile is never silently changed.
    pub fn parse(text: &str) -> Result<Self, UnknownValue> {
        let mut profile = Self::DEFAULT;
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim();
            match key.trim() {
                "theme" => profile.mode = value.parse()?,
                "accent" => profile.accent = value.parse()?,
                "density" => profile.density = value.parse()?,
                "material" => profile.material = value.parse()?,
                _ => {}
            }
        }
        Ok(profile)
    }

    /// The stored form, one `key=value` per line. Stable across SDK releases.
    pub fn stored(self) -> String {
        format!(
            "theme={}\naccent={}\ndensity={}\nmaterial={}\n",
            self.mode.name(),
            self.accent.stored(),
            self.density.name(),
            self.material.name()
        )
    }
}
