//! The Design catalog as GPUI components.
//!
//! Enable `features = ["gpui"]`. A program calls [`init`] once, opens its window with
//! [`open_window`] and builds the screen from the components of this module, passing data,
//! labels and handlers. The components bring the look, the states, keyboard focus and the
//! keys of `tokens/CONTROLS.md`.
//!
//! A part the catalog does not have (a table, a chart, a canvas) is drawn by the program
//! itself with [`custom`], from the same [`NativeTheme`] and [`Icon`](crate::Icon)s.

mod controls;
mod dialog;
mod frame;
mod input;
mod list;
mod menu;
mod navigation;
mod settings;
mod states;
mod window;

pub use controls::{
    Badge, Button, IconButton, Keys, Progress, Slider, Switch, group, icon, icon_in,
};
pub use dialog::Dialog;
pub use frame::{Frame, Scroll, mark};
pub use input::{InputEvent, InputState, TextField};
pub use list::{List, ListRow};
pub use menu::{Menu, MenuItem};
pub use navigation::{Command, CommandBar, NavItem, Navigation, Tab, Tabs};
pub use settings::{SettingsGroup, SettingsPage, SettingsRow};
pub use states::{Banner, Empty, Loading, ProgressRow, custom};
pub use window::{WindowSpec, open_window};

use crate::{ColorScheme, Fill, Material, Paint, Profile, Rgb, Theme};
use gpui::{
    App, ElementId, FocusHandle, Hsla, Pixels, Rgba, SharedString, Styled, Window,
    WindowAppearance, WindowBackgroundAppearance, px, rgb, rgba,
};
use std::rc::Rc;

/// A handler the program gives to a component. `cx.listener(..)` fits as it is.
pub type Handler<T> = Rc<dyn Fn(&T, &mut Window, &mut App)>;

pub(crate) fn handler<T>(f: impl Fn(&T, &mut Window, &mut App) + 'static) -> Handler<T> {
    Rc::new(f)
}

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

/// A token distance in device-independent pixels.
#[inline]
pub fn dip(value: u16) -> Pixels {
    px(f32::from(value))
}

/// The profile in use and the tokens it resolves to. One per program, held as a GPUI global.
#[derive(Clone, Copy, Debug)]
pub struct NativeTheme {
    pub profile: Profile,
    pub scheme: ColorScheme,
    pub tokens: Theme,
    /// False where Windows has no Mica or its transparency effects are off: the frame is then
    /// opaque whatever the profile says.
    pub translucent: bool,
}

impl gpui::Global for NativeTheme {}

impl NativeTheme {
    /// The theme of `profile` when Windows is in the dark theme or not.
    pub fn resolve(profile: Profile, system_dark: bool) -> Self {
        let translucent = window::system_has_mica();
        let mut effective = profile;
        if !translucent {
            effective.material = Material::Solid;
        }
        let tokens = effective.theme(system_dark);
        Self {
            profile,
            scheme: tokens.scheme,
            tokens,
            translucent: translucent && profile.material != Material::Solid,
        }
    }

    /// The theme in use. Call [`init`] before the first window.
    pub fn get(cx: &App) -> Self {
        *cx.global::<Self>()
    }

    /// Changes the profile of the running program: every window is redrawn and takes the new
    /// material at once.
    pub fn set_profile(profile: Profile, cx: &mut App) {
        let dark = system_dark(cx.window_appearance());
        Self::apply(Self::resolve(profile, dark), cx);
    }

    /// Follows Windows when it switches between light and dark. [`open_window`] wires this.
    pub fn system_changed(appearance: WindowAppearance, cx: &mut App) {
        let profile = Self::get(cx).profile;
        Self::apply(Self::resolve(profile, system_dark(appearance)), cx);
    }

    fn apply(theme: Self, cx: &mut App) {
        cx.set_global(theme);
        cx.refresh_windows();
        let background = theme.window_background();
        // Deferred: the window whose event led here cannot be updated until it returns.
        cx.defer(move |cx| {
            for handle in cx.windows() {
                let _ = handle.update(cx, |_, window, _| {
                    window.set_background_appearance(background);
                    window.refresh();
                });
            }
        });
    }

    /// What GPUI is asked to put behind the window.
    pub fn window_background(&self) -> WindowBackgroundAppearance {
        match self.tokens.material {
            Material::MicaAlt => WindowBackgroundAppearance::MicaAltBackdrop,
            Material::Mica => WindowBackgroundAppearance::MicaBackdrop,
            Material::Solid => WindowBackgroundAppearance::Opaque,
        }
    }

    /// The fill of the window's frame: translucent over Mica, opaque otherwise.
    pub fn frame_fill(&self) -> Rgba {
        let (tint, opacity) = self.tokens.frame();
        gpui_rgba(tint, (opacity.clamp(0.0, 1.0) * 255.0).round() as u8)
    }

    /// The hover fill for an element with no fill of its own, on any surface and over Mica.
    pub fn hover_wash(&self) -> Rgba {
        fill(self.tokens.wash())
    }
}

fn system_dark(appearance: WindowAppearance) -> bool {
    matches!(
        appearance,
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    )
}

/// Call once, before the first window: registers the theme and the keys of text fields.
pub fn init(profile: Profile, cx: &mut App) {
    let dark = system_dark(cx.window_appearance());
    cx.set_global(NativeTheme::resolve(profile, dark));
    input::bind_keys(cx);
}

pub(crate) fn fill(fill: Fill) -> Rgba {
    match fill {
        Fill::Clear => rgba(0),
        Fill::Solid(color) => gpui_rgb(color),
        Fill::Wash { tint, opacity } => gpui_rgba(tint, (opacity * 255.0).round() as u8),
    }
}

/// Puts a [`Paint`] on an element: fill, text colour, border or keyboard ring, opacity.
/// The ring replaces the border and sits inside the element, so nothing moves when it shows.
pub fn painted<E: Styled>(element: E, paint: Paint, theme: &Theme) -> E {
    let mut element = element
        .bg(fill(paint.fill))
        .text_color(gpui_rgb(paint.text));
    if paint.opacity < 1.0 {
        element = element.opacity(paint.opacity);
    }
    if let Some(focus) = paint.focus {
        element
            .border(dip(theme.metrics.focus_width))
            .border_color(gpui_rgb(focus))
    } else if let Some(border) = paint.border {
        element
            .border(dip(theme.metrics.hairline_width))
            .border_color(gpui_rgb(border))
    } else {
        element
            .border(dip(theme.metrics.focus_width))
            .border_color(Hsla::transparent_black())
    }
}

/// A focus handle that lives as long as the element `id` is on screen, and whether it holds
/// the keyboard focus right now (focus set by a click does not count).
pub(crate) fn focus_stop(
    id: impl Into<ElementId>,
    window: &mut Window,
    cx: &mut App,
) -> (FocusHandle, bool) {
    let handle = window
        .use_keyed_state(id, cx, |_, cx| cx.focus_handle().tab_stop(true))
        .read(cx)
        .clone();
    let visible = handle.is_focused(window) && window.last_input_was_keyboard();
    (handle, visible)
}

/// A piece of state that lives as long as the element `id` is on screen.
pub(crate) fn kept<S: Clone + 'static>(
    id: impl Into<ElementId>,
    window: &mut Window,
    cx: &mut App,
    init: impl FnOnce() -> S,
) -> (gpui::Entity<S>, S) {
    let state = window.use_keyed_state(id, cx, |_, _| init());
    let value = state.read(cx).clone();
    (state, value)
}

pub(crate) fn sub_id(id: &ElementId, part: &'static str) -> ElementId {
    ElementId::Name(SharedString::from(format!("{id}:{part}")))
}
