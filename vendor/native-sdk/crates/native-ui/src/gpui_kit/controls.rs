//! Buttons, the switch, the slider, progress, and the small labels.

use super::{Handler, NativeTheme, dip, fill, focus_stop, gpui_rgb, handler, painted};
use crate::{ButtonKind, Control, ICON_FONT, Icon, Interaction, Rgb};
use gpui::{
    AnyView, App, ClickEvent, Context, Div, ElementId, FocusHandle, IntoElement, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, Render, RenderOnce, SharedString, Stateful,
    Window, canvas, div, prelude::*, px, svg,
};

/// Command icon in the text colour `ink`.
pub fn icon(icon: Icon, cx: &App) -> Div {
    icon_in(icon, NativeTheme::get(cx).tokens.colors.ink, cx)
}

/// Command icon painted in `color`. An SVG does not inherit the colour of the element around
/// it, so the colour is always given.
pub fn icon_in(icon: Icon, color: Rgb, cx: &App) -> Div {
    let size = dip(NativeTheme::get(cx).tokens.metrics.icon_size);
    match icon.svg() {
        Some(data) => div().flex_none().child(
            svg()
                .data(data)
                .size(size)
                .flex_none()
                .text_color(gpui_rgb(color)),
        ),
        None => div()
            .flex_none()
            .font_family(ICON_FONT)
            .text_size(px(10.0))
            .text_color(gpui_rgb(color))
            .children(
                icon.glyph()
                    .map(|glyph| SharedString::from(glyph.to_string())),
            ),
    }
}

struct Tip(SharedString);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = NativeTheme::get(cx).tokens;
        div()
            .px(dip(theme.metrics.gap_sm))
            .py(dip(theme.metrics.gap_xs))
            .rounded(dip(theme.metrics.control_radius))
            .bg(gpui_rgb(theme.colors.raised))
            .border_1()
            .border_color(gpui_rgb(theme.colors.rule))
            .text_color(gpui_rgb(theme.colors.ink))
            .text_size(dip(theme.typography.secondary_size))
            .font_family(theme.typography.family)
            .child(self.0.clone())
    }
}

/// Controls that belong together, such as the choices of a setting or the buttons of a row:
/// one line with the catalog's gap, wrapping when the place is narrow.
pub fn group<E: IntoElement>(controls: impl IntoIterator<Item = E>, cx: &App) -> Div {
    let m = NativeTheme::get(cx).tokens.metrics;
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(dip(m.gap_sm))
        .children(controls)
}

pub(crate) fn tip(text: SharedString) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    move |_, cx| cx.new(|_| Tip(text.clone())).into()
}

/// The shared body of every pressable control: paint for rest, hover, press and keyboard
/// focus, one Tab stop, Enter and Space press it.
pub(crate) fn pressable(
    id: ElementId,
    control: Control,
    mut state: Interaction,
    on_click: Option<Handler<ClickEvent>>,
    own_focus: Option<(FocusHandle, bool)>,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let theme = NativeTheme::get(cx).tokens;
    let (focus, visible) = own_focus.unwrap_or_else(|| focus_stop(id.clone(), window, cx));
    let off = state.disabled || state.busy;
    state.keyboard_focus = visible;
    let rest = theme.paint(control, state);
    let hover = theme.paint(
        control,
        Interaction {
            hovered: true,
            ..state
        },
    );
    let pressed = theme.paint(
        control,
        Interaction {
            pressed: true,
            ..state
        },
    );
    let mut element = painted(div().id(id), rest, &theme)
        .rounded(dip(theme.metrics.control_radius))
        .flex()
        .flex_none()
        .items_center()
        .justify_center();
    if off {
        return element;
    }
    element = element
        .track_focus(&focus)
        .cursor_pointer()
        .hover(move |s| s.bg(fill(hover.fill)))
        .active(move |s| s.bg(fill(pressed.fill)));
    if let Some(on_click) = on_click {
        let key_click = on_click.clone();
        element = element
            .on_click(move |event, window, cx| {
                cx.stop_propagation();
                on_click(event, window, cx)
            })
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space")
                    && !event.keystroke.modifiers.control
                    && !event.keystroke.modifiers.alt
                {
                    cx.stop_propagation();
                    key_click(&ClickEvent::default(), window, cx);
                }
            });
    }
    element
}

/// A button with a label. One per screen is [`Button::primary`].
#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    label: SharedString,
    kind: ButtonKind,
    icon: Option<Icon>,
    state: Interaction,
    focus: Option<(FocusHandle, bool)>,
    on_click: Option<Handler<ClickEvent>>,
}

impl Button {
    /// A quiet (secondary) button.
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            kind: ButtonKind::Quiet,
            icon: None,
            state: Interaction::default(),
            focus: None,
            on_click: None,
        }
    }

    /// Uses a focus handle the caller owns instead of the button's own, and says whether the
    /// keyboard ring shows. For a container that manages focus itself, as a dialog does.
    pub fn focus(mut self, handle: FocusHandle, ring: bool) -> Self {
        self.focus = Some((handle, ring));
        self
    }

    /// The main step of the screen or dialog, filled with the accent.
    pub fn primary(mut self) -> Self {
        self.kind = ButtonKind::Primary;
        self
    }

    /// An action that removes or cannot be undone.
    pub fn destructive(mut self) -> Self {
        self.kind = ButtonKind::Destructive;
        self
    }

    pub fn kind(mut self, kind: ButtonKind) -> Self {
        self.kind = kind;
        self
    }

    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.state.disabled = disabled;
        self
    }

    /// The action is running: the button cannot be pressed again until it ends.
    pub fn busy(mut self, busy: bool) -> Self {
        self.state.busy = busy;
        self
    }

    /// Shown as pressed in: a toolbar button whose mode is on.
    pub fn selected(mut self, selected: bool) -> Self {
        self.state.selected = selected;
        self
    }

    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(handler(f));
        self
    }
}

impl RenderOnce for Button {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = NativeTheme::get(cx).tokens;
        let control = Control::Button(self.kind);
        let paint = theme.paint(control, self.state);
        let padding = if self.kind == ButtonKind::Toolbar {
            theme.metrics.gap_sm
        } else {
            theme.metrics.gap_lg
        };
        pressable(
            self.id,
            control,
            self.state,
            self.on_click,
            self.focus,
            window,
            cx,
        )
        .h(dip(theme.metrics.button_height))
        .max_w_full()
        .px(dip(padding))
        .gap(dip(theme.metrics.gap_sm))
        .children(self.icon.map(|icon| icon_in(icon, paint.text, cx)))
        .child(div().min_w_0().truncate().child(self.label))
    }
}

/// A square button that shows only an icon. The label is its tooltip and its name for
/// assistive tools, so it is required.
#[derive(IntoElement)]
pub struct IconButton {
    id: ElementId,
    icon: Icon,
    label: SharedString,
    state: Interaction,
    focus: Option<(FocusHandle, bool)>,
    on_click: Option<Handler<ClickEvent>>,
}

impl IconButton {
    /// Uses a focus handle the caller owns, as [`Button::focus`] does.
    pub fn focus(mut self, handle: FocusHandle, ring: bool) -> Self {
        self.focus = Some((handle, ring));
        self
    }

    pub fn new(id: impl Into<ElementId>, icon: Icon, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            icon,
            label: label.into(),
            state: Interaction::default(),
            focus: None,
            on_click: None,
        }
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.state.disabled = disabled;
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.state.selected = selected;
        self
    }

    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(handler(f));
        self
    }
}

impl RenderOnce for IconButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = NativeTheme::get(cx).tokens;
        let control = Control::Button(ButtonKind::Toolbar);
        let paint = theme.paint(control, self.state);
        pressable(
            self.id,
            control,
            self.state,
            self.on_click,
            self.focus,
            window,
            cx,
        )
        .size(dip(theme.metrics.compact_height))
        .tooltip(tip(self.label))
        .child(icon_in(self.icon, paint.text, cx))
    }
}

/// A switch. The word beside it names the state, so the state does not rest on colour.
#[derive(IntoElement)]
pub struct Switch {
    id: ElementId,
    on: bool,
    labels: Option<(SharedString, SharedString)>,
    disabled: bool,
    on_toggle: Option<Handler<bool>>,
}

impl Switch {
    pub fn new(id: impl Into<ElementId>, on: bool) -> Self {
        Self {
            id: id.into(),
            on,
            labels: None,
            disabled: false,
            on_toggle: None,
        }
    }

    /// The words for "on" and "off" shown to the left of the track.
    pub fn labels(mut self, on: impl Into<SharedString>, off: impl Into<SharedString>) -> Self {
        self.labels = Some((on.into(), off.into()));
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Called with the new state.
    pub fn on_toggle(mut self, f: impl Fn(&bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(handler(f));
        self
    }
}

impl RenderOnce for Switch {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = NativeTheme::get(cx).tokens;
        let m = theme.metrics;
        let state = Interaction {
            selected: self.on,
            disabled: self.disabled,
            ..Default::default()
        };
        let on = self.on;
        let toggle = self.on_toggle.clone();
        let click = toggle.clone().map(|toggle| {
            handler(move |_: &ClickEvent, w: &mut Window, cx: &mut App| toggle(&!on, w, cx))
        });
        let mut track = pressable(
            self.id.clone(),
            Control::Switch,
            state,
            click,
            None,
            window,
            cx,
        )
        .w(dip(m.switch_width))
        .h(dip(m.switch_height))
        .rounded(dip(m.switch_height / 2))
        .when(on, |s| s.justify_end())
        .when(!on, |s| s.justify_start())
        .px(dip(m.switch_inset) - dip(m.hairline_width))
        .child(
            div()
                .size(dip(m.switch_thumb))
                .rounded(dip(m.switch_thumb / 2))
                .bg(gpui_rgb(if on {
                    theme.colors.ink
                } else {
                    theme.colors.muted
                })),
        );
        if let (Some(toggle), false) = (toggle, self.disabled) {
            track = track.on_key_down(move |event: &KeyDownEvent, window, cx| {
                let wanted = match event.keystroke.key.as_str() {
                    "left" => false,
                    "right" => true,
                    _ => return,
                };
                cx.stop_propagation();
                if wanted != on {
                    toggle(&wanted, window, cx);
                }
            });
        }
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(dip(m.gap_sm))
            .children(self.labels.map(|(yes, no)| {
                div()
                    .text_size(dip(theme.typography.secondary_size))
                    .text_color(gpui_rgb(theme.colors.muted))
                    .child(if on { yes } else { no })
            }))
            .child(track)
    }
}

/// A slider over `0.0..=1.0`. `step` is one press of an arrow key.
#[derive(IntoElement)]
pub struct Slider {
    id: ElementId,
    value: f32,
    step: f32,
    disabled: bool,
    on_change: Option<Handler<f32>>,
}

impl Slider {
    pub fn new(id: impl Into<ElementId>, value: f32) -> Self {
        Self {
            id: id.into(),
            value: value.clamp(0.0, 1.0),
            step: 0.05,
            disabled: false,
            on_change: None,
        }
    }

    pub fn step(mut self, step: f32) -> Self {
        self.step = step;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Called with the new value while the thumb moves.
    pub fn on_change(mut self, f: impl Fn(&f32, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(handler(f));
        self
    }
}

impl RenderOnce for Slider {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = NativeTheme::get(cx).tokens;
        let m = theme.metrics;
        let (focus, visible) = focus_stop(self.id.clone(), window, cx);
        // The track's place on screen, known after the first paint.
        let bounds = window.use_keyed_state(super::sub_id(&self.id, "bounds"), cx, |_, _| {
            gpui::Bounds::<gpui::Pixels>::default()
        });
        let (dragging, _) = super::kept(super::sub_id(&self.id, "drag"), window, cx, || false);
        let value = self.value;
        let thumb = f32::from(m.slider_thumb);
        // The track gives way in a narrow place, so the thumb travels over the width it got.
        let travel_in = move |area: gpui::Bounds<gpui::Pixels>| {
            let width = f32::from(area.size.width);
            (if width > 0.0 {
                width
            } else {
                f32::from(m.slider_width)
            } - thumb)
                .max(1.0)
        };
        let mut root = div()
            .id(self.id)
            .relative()
            .flex_shrink_1()
            .min_w_0()
            .max_w_full()
            .w(dip(m.slider_width))
            .h(dip(m.slider_height))
            .rounded(dip(m.control_radius))
            .flex()
            .items_center()
            .when(self.disabled, |s| s.opacity(theme.wash.disabled_opacity))
            .child({
                let bounds = bounds.clone();
                let (drag, change) = (dragging.clone(), self.on_change.clone());
                canvas(
                    move |area, _, cx| bounds.update(cx, |b, _| *b = area),
                    move |area, _, window, _| {
                        // A drag follows the pointer anywhere in the window until release.
                        let Some(change) = change else { return };
                        let moved = drag.clone();
                        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                            if phase == gpui::DispatchPhase::Bubble && *moved.read(cx) {
                                let left = f32::from(area.origin.x) + thumb / 2.0;
                                let value = (f32::from(event.position.x) - left) / travel_in(area);
                                change(&value.clamp(0.0, 1.0), window, cx);
                            }
                        });
                        window.on_mouse_event(move |_: &gpui::MouseUpEvent, _, _, cx| {
                            if *drag.read(cx) {
                                drag.update(cx, |d, _| *d = false);
                            }
                        });
                    },
                )
                .absolute()
                .size_full()
            })
            .child(
                div()
                    .w_full()
                    .h(dip(m.slider_track))
                    .rounded(dip(m.slider_track / 2))
                    .relative()
                    .bg(gpui_rgb(theme.colors.pressed))
                    // The filled part and the thumb are placed as shares of the width the
                    // slider got in this frame, so they never lag behind a resize.
                    .child(
                        div()
                            .h_full()
                            .w(px(thumb / 2.0))
                            .rounded_l(dip(m.slider_track / 2))
                            .bg(gpui_rgb(theme.colors.action)),
                    )
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left(px(thumb / 2.0))
                            .right(px(thumb / 2.0))
                            .child(
                                div()
                                    .h_full()
                                    .w(gpui::relative(value))
                                    .bg(gpui_rgb(theme.colors.action)),
                            ),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right(px(thumb))
                    .h(dip(m.slider_thumb))
                    .child(
                        div()
                            .absolute()
                            .left(gpui::relative(value))
                            .size(dip(m.slider_thumb))
                            .rounded(dip(m.slider_thumb / 2))
                            .bg(gpui_rgb(theme.colors.paper))
                            .border(dip(if visible {
                                m.focus_width
                            } else {
                                m.hairline_width
                            }))
                            .border_color(gpui_rgb(if visible {
                                theme.colors.focus
                            } else {
                                theme.colors.edge
                            })),
                    ),
            );
        let (Some(change), false) = (self.on_change, self.disabled) else {
            return root;
        };
        let step = self.step;
        let at = {
            let bounds = bounds.clone();
            move |x: gpui::Pixels, cx: &App| {
                let area = *bounds.read(cx);
                let left = f32::from(area.origin.x) + thumb / 2.0;
                ((f32::from(x) - left) / travel_in(area)).clamp(0.0, 1.0)
            }
        };
        root = root
            .track_focus(&focus)
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, {
                let (change, at) = (change.clone(), at.clone());
                move |event: &MouseDownEvent, window, cx| {
                    dragging.update(cx, |d, _| *d = true);
                    change(&at(event.position.x, cx), window, cx)
                }
            })
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                let next = match event.keystroke.key.as_str() {
                    "left" | "down" => value - step,
                    "right" | "up" => value + step,
                    "home" => 0.0,
                    "end" => 1.0,
                    _ => return,
                };
                cx.stop_propagation();
                change(&next.clamp(0.0, 1.0), window, cx);
            });
        root
    }
}

/// A progress bar. `None` is an unknown duration: a segment runs along the track.
#[derive(IntoElement)]
pub struct Progress {
    fraction: Option<f32>,
    danger: bool,
}

impl Progress {
    pub fn new(fraction: Option<f32>) -> Self {
        Self {
            fraction: fraction.map(|f| f.clamp(0.0, 1.0)),
            danger: false,
        }
    }

    /// The bar of something that failed or is nearly full.
    pub fn danger(mut self, danger: bool) -> Self {
        self.danger = danger;
        self
    }
}

impl RenderOnce for Progress {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = NativeTheme::get(cx).tokens;
        let height = dip(theme.metrics.progress_height);
        let color = gpui_rgb(if self.danger {
            theme.colors.danger
        } else {
            theme.colors.action
        });
        let bar = div().h_full().rounded(height / 2.0).bg(color);
        let track = div()
            .relative()
            .w_full()
            .h(height)
            .rounded(height / 2.0)
            .bg(gpui_rgb(theme.colors.rule))
            .overflow_hidden();
        match self.fraction {
            Some(fraction) => track
                .child(bar.w(gpui::relative(fraction)))
                .into_any_element(),
            // With reduced motion the segment stands still in the middle.
            None if cx.reduce_motion() => track
                .child(
                    bar.absolute()
                        .left(gpui::relative(0.35))
                        .w(gpui::relative(0.3)),
                )
                .into_any_element(),
            None => track
                .child(gpui::AnimationExt::with_animation(
                    bar.absolute().w(gpui::relative(0.3)),
                    "run",
                    gpui::Animation::new(std::time::Duration::from_millis(1400)).repeat(),
                    |bar, t| bar.left(gpui::relative(-0.3 + 1.3 * t)),
                ))
                .into_any_element(),
        }
    }
}

/// A flat neutral count or status word.
#[derive(IntoElement)]
pub struct Badge(SharedString);

impl Badge {
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self(text.into())
    }
}

impl RenderOnce for Badge {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = NativeTheme::get(cx);
        let t = theme.tokens;
        div()
            .flex_none()
            .px(dip(t.metrics.gap_sm) - px(2.0))
            .rounded(dip(t.metrics.menu_item_radius))
            .bg(theme.hover_wash())
            .text_size(dip(t.typography.caption_size))
            .text_color(gpui_rgb(t.colors.muted))
            .child(self.0)
    }
}

/// A keyboard shortcut, as shown in menus and hints.
#[derive(IntoElement)]
pub struct Keys(SharedString);

impl Keys {
    pub fn new(keys: impl Into<SharedString>) -> Self {
        Self(keys.into())
    }
}

impl RenderOnce for Keys {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = NativeTheme::get(cx).tokens;
        div()
            .flex_none()
            .text_size(dip(t.typography.secondary_size))
            .text_color(gpui_rgb(t.colors.muted))
            .child(self.0)
    }
}
