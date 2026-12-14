//! How each control of the Design catalog looks in each state, without any drawing code.
//!
//! [`Theme::paint`] is the single source: the GPUI components of this crate call it, and so
//! does a program that draws its own table, chart or canvas.

use crate::{ButtonKind, Interaction, Rgb, Theme};

/// A control of the Design catalog (`tokens/CONTROLS.md`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Control {
    Button(ButtonKind),
    /// A row of a list on `paper`.
    Row,
    /// An entry of the side navigation, on the window's frame.
    NavItem,
    /// A tab in the title bar. `selected` is the active tab.
    Tab,
    MenuItem,
    Field,
    /// The track of a switch. `selected` is "on".
    Switch,
}

/// What lies under a control's content.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fill {
    /// Nothing: the surface below shows through.
    Clear,
    Solid(Rgb),
    /// `tint` at `opacity` over whatever is below, so it shows on every surface and over Mica.
    Wash {
        tint: Rgb,
        opacity: f32,
    },
}

impl Fill {
    /// The fill as one opaque colour when it lies on `surface`.
    pub fn over(self, surface: Rgb) -> Rgb {
        match self {
            Self::Clear => surface,
            Self::Solid(color) => color,
            Self::Wash { tint, opacity } => surface.mix(tint, opacity),
        }
    }
}

/// The look of one control in one state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Paint {
    pub fill: Fill,
    pub text: Rgb,
    /// Colour of icons and secondary text inside the control.
    pub muted: Rgb,
    /// A `hairline_width` border.
    pub border: Option<Rgb>,
    /// The `focus_width` keyboard ring, inside the border.
    pub focus: Option<Rgb>,
    /// Opacity of the whole control: below 1 only when it cannot be used.
    pub opacity: f32,
}

impl Theme {
    /// The hover fill.
    pub const fn wash(self) -> Fill {
        Fill::Wash {
            tint: self.wash.tint,
            opacity: self.wash.hover_opacity,
        }
    }

    /// The look of `control` in `state`. A disabled or busy control ignores hover, press and
    /// focus.
    pub fn paint(self, control: Control, state: Interaction) -> Paint {
        let c = self.colors;
        let off = state.disabled || state.busy;
        let on_action = matches!(control, Control::Button(ButtonKind::Primary));
        let (rest, hover, pressed, selected) = match control {
            Control::Button(ButtonKind::Primary) => (
                Fill::Solid(c.action),
                Fill::Solid(c.action_hover),
                Fill::Solid(c.action_pressed),
                Fill::Solid(c.action_pressed),
            ),
            Control::Button(ButtonKind::Destructive) => (
                Fill::Solid(c.danger_fill),
                Fill::Solid(c.danger_hover),
                Fill::Solid(c.danger_pressed),
                Fill::Solid(c.danger_pressed),
            ),
            Control::Button(ButtonKind::Quiet) => (
                self.wash(),
                Fill::Solid(c.pressed),
                Fill::Solid(c.pressed),
                Fill::Solid(c.selected),
            ),
            Control::Field => (self.wash(), self.wash(), self.wash(), self.wash()),
            Control::Tab => (
                Fill::Clear,
                self.wash(),
                Fill::Solid(c.pressed),
                Fill::Solid(c.paper),
            ),
            Control::Switch => (
                Fill::Clear,
                self.wash(),
                Fill::Solid(c.pressed),
                Fill::Solid(c.selected),
            ),
            Control::Button(ButtonKind::Toolbar)
            | Control::Row
            | Control::NavItem
            | Control::MenuItem => (
                Fill::Clear,
                self.wash(),
                Fill::Solid(c.pressed),
                Fill::Solid(c.selected),
            ),
        };
        let fill = if off {
            if state.selected { selected } else { rest }
        } else if state.pressed {
            pressed
        } else if state.selected {
            selected
        } else if state.hovered {
            hover
        } else {
            rest
        };
        let text = match control {
            Control::Button(ButtonKind::Primary) => c.action_text,
            Control::Button(ButtonKind::Destructive) => c.danger,
            _ => c.ink,
        };
        let border = match control {
            Control::Button(ButtonKind::Quiet) | Control::Field => Some(c.edge),
            Control::Switch => Some(c.muted),
            _ => None,
        };
        Paint {
            fill,
            text,
            muted: if on_action { c.action_text } else { c.muted },
            border,
            focus: (state.keyboard_focus && !off).then_some(if on_action {
                c.action_text
            } else {
                c.focus
            }),
            opacity: if off { self.wash.disabled_opacity } else { 1.0 },
        }
    }

    /// The tint of the window's frame (title bar, sidebar, status bar) and how opaque it is
    /// over the material. With [`crate::Material::Solid`] the frame is opaque.
    pub fn frame(self) -> (Rgb, f32) {
        let spec = Self::BACKDROP;
        let (tint, opacity) = match self.scheme {
            crate::ColorScheme::Light => (spec.light_tint, spec.light_opacity),
            crate::ColorScheme::Dark => (spec.dark_tint, spec.dark_opacity),
        };
        match self.material {
            crate::Material::Solid => (self.colors.canvas, 1.0),
            _ => (tint, opacity),
        }
    }
}
