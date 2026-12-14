//! Opening a window on the material of the profile.

use super::NativeTheme;
use gpui::{
    App, AppContext, Bounds, Render, SharedString, TitlebarOptions, Window, WindowBounds,
    WindowOptions, px, size,
};

/// What a program says about its window. Everything else comes from the theme.
#[derive(Clone, Debug)]
pub struct WindowSpec {
    /// The name in the taskbar and Alt+Tab.
    pub title: SharedString,
    /// Size at first start, in device-independent pixels.
    pub size: (f32, f32),
    /// Smallest size. `None` is the Design minimum (`window_min_width` × `window_min_height`).
    pub min_size: Option<(f32, f32)>,
}

impl WindowSpec {
    pub fn new(title: impl Into<SharedString>, width: f32, height: f32) -> Self {
        Self {
            title: title.into(),
            size: (width, height),
            min_size: None,
        }
    }

    pub fn min_size(mut self, width: f32, height: f32) -> Self {
        self.min_size = Some((width, height));
        self
    }
}

/// Opens a window whose root is the view built by `build`, usually one that renders a
/// [`Frame`](super::Frame). The window takes the material of the profile, follows Windows
/// between light and dark, and the program ends when its last window closes.
pub fn open_window<V: Render + 'static>(
    spec: WindowSpec,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut gpui::Context<V>) -> V + 'static,
) {
    let theme = NativeTheme::get(cx);
    let m = theme.tokens.metrics;
    let min = spec.min_size.unwrap_or((
        f32::from(m.window_min_width),
        f32::from(m.window_min_height),
    ));
    let options = WindowOptions {
        titlebar: Some(TitlebarOptions {
            title: Some(spec.title.clone()),
            appears_transparent: true,
            ..Default::default()
        }),
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(spec.size.0), px(spec.size.1)),
            cx,
        ))),
        window_min_size: Some(size(px(min.0), px(min.1))),
        window_background: theme.window_background(),
        ..Default::default()
    };
    cx.on_window_closed(|cx, _| {
        if cx.windows().is_empty() {
            cx.quit();
        }
    })
    .detach();
    let opened = cx.open_window(options, move |window, cx| {
        window
            .observe_window_appearance(|window, cx| {
                NativeTheme::system_changed(window.appearance(), cx);
            })
            .detach();
        cx.new(|cx| build(window, cx))
    });
    let title = spec.title;
    cx.spawn(async move |cx| match opened.await {
        Ok(handle) => cx.update(|app| {
            let _ = handle.update(app, |_, window, _| window.activate_window());
        }),
        Err(error) => {
            eprintln!("{title}: the window did not open: {error:#}");
            cx.update(|app| app.quit());
        }
    })
    .detach();
}

/// Whether a window can sit on Mica: Windows has the material (11 22H2 and later) and its
/// "Transparency effects" switch is on.
#[cfg(windows)]
pub(crate) fn system_has_mica() -> bool {
    type Hkey = isize;
    const HKEY_CURRENT_USER: Hkey = 0x8000_0001_u32 as i32 as isize;
    const HKEY_LOCAL_MACHINE: Hkey = 0x8000_0002_u32 as i32 as isize;
    const RRF_RT_REG_SZ: u32 = 0x2;
    const RRF_RT_REG_DWORD: u32 = 0x10;
    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegGetValueW(
            key: Hkey,
            subkey: *const u16,
            value: *const u16,
            flags: u32,
            kind: *mut u32,
            data: *mut core::ffi::c_void,
            len: *mut u32,
        ) -> i32;
    }
    fn read(root: Hkey, key: &str, name: &str, kind: u32, out: &mut [u16; 16]) -> bool {
        let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<_>>();
        let mut len = 32u32;
        unsafe {
            RegGetValueW(
                root,
                wide(key).as_ptr(),
                wide(name).as_ptr(),
                kind,
                std::ptr::null_mut(),
                out.as_mut_ptr().cast(),
                &mut len,
            ) == 0
        }
    }
    let mut build = [0u16; 16];
    let mut effects = [0u16; 16];
    let has_mica = read(
        HKEY_LOCAL_MACHINE,
        r"SOFTWARE\Microsoft\Windows NT\CurrentVersion",
        "CurrentBuildNumber",
        RRF_RT_REG_SZ,
        &mut build,
    ) && String::from_utf16_lossy(&build)
        .trim_end_matches('\0')
        .parse::<u32>()
        .is_ok_and(|n| n >= 22621);
    // Read on every theme change: the switch can be turned while the program runs.
    let effects_off = read(
        HKEY_CURRENT_USER,
        r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
        "EnableTransparency",
        RRF_RT_REG_DWORD,
        &mut effects,
    ) && effects[0] == 0
        && effects[1] == 0;
    has_mica && !effects_off
}

#[cfg(not(windows))]
pub(crate) fn system_has_mica() -> bool {
    false
}
