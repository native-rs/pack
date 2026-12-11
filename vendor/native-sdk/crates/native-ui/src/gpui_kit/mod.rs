//! GPUI building blocks for native. components, styled only from design tokens.
//!
//! Enable `features = ["gpui"]` on `native-ui`. Every builder returns a plain `Div`, so the
//! caller adds ids, handlers and children the usual GPUI way.

mod chrome;
mod controls;
pub mod showcase;
mod surfaces;

use crate::{ColorScheme, Rgb, Theme};
use gpui::{Rgba, rgb, rgba};

/// Converts a `native-ui` `Rgb` token into an opaque GPUI `Rgba`.
#[inline]
pub fn gpui_rgb(color: Rgb) -> Rgba {
    rgb(color.hex())
}

/// Converts a `native-ui` `Rgb` token with an 8-bit alpha into a GPUI `Rgba`.
#[inline]
pub fn gpui_rgba(color: Rgb, alpha: u8) -> Rgba {
    rgba(color.rgba_u32(alpha))
}

/// Shared theme state registered via `cx.set_global(NativeTheme::new(...))`.
#[derive(Clone, Copy, Debug)]
pub struct NativeTheme {
    pub scheme: ColorScheme,
    pub tokens: Theme,
}

impl gpui::Global for NativeTheme {}

impl NativeTheme {
    pub const fn new(scheme: ColorScheme) -> Self {
        Self {
            scheme,
            tokens: Theme::for_scheme(scheme),
        }
    }

    pub const fn toggled(self) -> Self {
        match self.scheme {
            ColorScheme::Light => Self::new(ColorScheme::Dark),
            ColorScheme::Dark => Self::new(ColorScheme::Light),
        }
    }
}
