//! Runnable showcase of the native. GPUI kit:
//!   cargo run -p native-ui --features gpui --example showcase

#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(target_os = "windows")]
fn main() {
    use gpui::{prelude::*, *};
    use native_ui::gpui_kit::showcase::ShowcaseView;

    gpui_platform::application().run(|cx: &mut App| {
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(880.), px(660.)),
                cx,
            ))),
            window_min_size: Some(size(px(720.), px(610.))),
            titlebar: Some(TitlebarOptions {
                title: Some("native. — Компоненты".into()),
                ..Default::default()
            }),
            window_background: WindowBackgroundAppearance::MicaAltBackdrop,
            ..Default::default()
        };
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let opened = cx.open_window(options, |window, cx| {
            cx.new(|cx| ShowcaseView::new(window, cx))
        });
        cx.spawn(async move |cx| match opened.await {
            Ok(handle) => cx.update(|app| {
                let _ = handle.update(app, |_, window, _| {
                    window.activate_window();
                    window.refresh();
                });
            }),
            Err(error) => {
                eprintln!("Не удалось открыть окно компонентов: {error:#}");
                cx.update(|app| app.quit());
            }
        })
        .detach();
    });
}

#[cfg(not(target_os = "windows"))]
fn main() {
    eprintln!("The native-ui showcase runs on Windows 11 only.");
}
