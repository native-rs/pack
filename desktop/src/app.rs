use std::{
    io,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use gpui::{prelude::*, *};
use native_contracts::{Action, read_frame};
use native_pack::{Entry, Format, Progress, create, extract_beside, list_with_cancel};
use native_ui::{
    Button, ColorScheme, Interaction,
    gpui_kit::{NativeTheme, gpui_rgb},
};

pub fn run() {
    let initial = match std::env::args_os().nth(1) {
        Some(arg) if arg == "--native-register" => {
            std::process::exit(i32::from(
                native_contracts::runtime::register_self("native.pack").is_err(),
            ));
        }
        Some(arg) if arg == "--native-request" => {
            let request = read_frame(&mut io::stdin().lock()).unwrap_or_else(|err| {
                eprintln!("Pack: {err}");
                std::process::exit(20);
            });
            if !matches!(request.action, Action::OpenArchive { .. }) {
                std::process::exit(21);
            }
            if native_contracts::runtime::acknowledge(&request, io::stdout().lock()).is_err() {
                std::process::exit(22);
            }
            let Action::OpenArchive { archive } = request.action else {
                std::process::exit(2);
            };
            Some(PathBuf::from(archive))
        }
        path => path.map(PathBuf::from),
    };
    gpui_platform::application().run(move |cx| {
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(720.), px(510.)),
                cx,
            ))),
            window_min_size: Some(size(px(560.), px(370.))),
            titlebar: Some(TitlebarOptions {
                title: Some("Pack".into()),
                ..Default::default()
            }),
            window_background: WindowBackgroundAppearance::Opaque,
            ..Default::default()
        };
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let opened = cx.open_window(options, move |window, cx| {
            cx.new(|cx| PackWindow::new(initial, window, cx))
        });
        cx.spawn(async move |cx| match opened.await {
            Ok(handle) => cx.update(|app| {
                let _ = handle.update(app, |_, window, _| window.activate_window());
            }),
            Err(error) => {
                eprintln!("Не удалось открыть Pack: {error:#}");
                cx.update(|app| app.quit());
            }
        })
        .detach();
    });
}

struct PackWindow {
    core_theme: native_contracts::core::Theme,
    archive: Option<PathBuf>,
    entries: Vec<Entry>,
    status: String,
    total_bytes: u64,
    fraction: Option<f32>,
    busy: bool,
    cancel: Option<Arc<AtomicBool>>,
    focus: FocusHandle,
    open_focus: FocusHandle,
    create_focus: FocusHandle,
    folder_focus: FocusHandle,
    formats: [FocusHandle; 4],
    format: Format,
    extract_focus: FocusHandle,
    cancel_focus: FocusHandle,
}

impl PackWindow {
    fn new(initial: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut view = Self {
            core_theme: native_contracts::core::preferences("native.pack").theme,
            archive: None,
            entries: Vec::new(),
            status: "Готово".into(),
            total_bytes: 0,
            fraction: None,
            busy: false,
            cancel: None,
            focus: cx.focus_handle(),
            open_focus: cx.focus_handle().tab_stop(true),
            create_focus: cx.focus_handle().tab_stop(true),
            folder_focus: cx.focus_handle().tab_stop(true),
            formats: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            format: Format::Zip,
            extract_focus: cx.focus_handle().tab_stop(true),
            cancel_focus: cx.focus_handle().tab_stop(true),
        };
        window.focus(&view.open_focus, cx);
        if let Some(path) = initial {
            view.load(path, window, cx);
        }
        view
    }

    fn choose_archive(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let dialog = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Открыть ZIP, 7z, RAR, TAR или TAR.GZ".into()),
        });
        cx.spawn_in(window, async move |entity, cx| match dialog.await {
            Ok(Ok(Some(paths))) => {
                if let Some(path) = paths.into_iter().next() {
                    let _ = entity.update_in(cx, |this, window, cx| this.load(path, window, cx));
                }
            }
            Ok(Ok(None)) => {}
            _ => {
                let _ = entity.update_in(cx, |this, _, cx| {
                    this.status = "Не удалось открыть диалог выбора файла".into();
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn choose_sources(&mut self, folders: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let dialog = cx.prompt_for_paths(PathPromptOptions {
            files: !folders,
            directories: folders,
            multiple: true,
            prompt: Some(
                if folders {
                    "Выбрать папки"
                } else {
                    "Выбрать файлы"
                }
                .into(),
            ),
        });
        cx.spawn_in(window, async move |entity, cx| {
            if let Ok(Ok(Some(paths))) = dialog.await
                && !paths.is_empty()
            {
                let _ = entity.update_in(cx, |this, window, cx| {
                    this.choose_destination(paths, window, cx);
                });
            }
        })
        .detach();
    }

    fn choose_destination(
        &mut self,
        sources: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let start = sources
            .first()
            .and_then(|path| path.parent())
            .unwrap_or(Path::new("."));
        let format = self.format;
        let suggested = format!("Архив{}", format.suffix());
        let dialog = cx.prompt_for_new_path(start, Some(&suggested));
        cx.spawn_in(window, async move |entity, cx| {
            if let Ok(Ok(Some(mut path))) = dialog.await {
                if Format::from_path(&path).is_none() {
                    path.as_mut_os_string().push(format.suffix());
                }
                let _ = entity.update_in(cx, |this, window, cx| {
                    this.create_archive(sources, path, window, cx);
                });
            }
        })
        .detach();
    }

    fn load(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.archive = None;
        self.entries.clear();
        self.total_bytes = 0;
        window.focus(&self.cancel_focus, cx);
        let (token, _) = self.start_job("Читаю содержимое…", cx);
        let input = path.clone();
        let task = cx.background_spawn(async move {
            let entries = list_with_cancel(&input, || token.load(Ordering::Relaxed))?;
            let total = entries
                .iter()
                .filter(|entry| !entry.is_dir)
                .fold(0u64, |sum, entry| sum.saturating_add(entry.size));
            Ok::<_, io::Error>((entries, total))
        });
        cx.spawn_in(window, async move |entity, cx| {
            let result = task.await;
            let _ = entity.update_in(cx, |this, window, cx| {
                this.finish_job();
                window.focus(&this.open_focus, cx);
                match result {
                    Ok((entries, total)) => {
                        this.total_bytes = total;
                        this.status = format!(
                            "Записей в архиве: {} · После распаковки {}",
                            entries.len(),
                            format_size(total)
                        );
                        this.entries = entries;
                        this.archive = Some(path);
                    }
                    Err(error) => this.status = operation_error("Не удалось открыть архив", error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn create_archive(
        &mut self,
        sources: Vec<PathBuf>,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        window.focus(&self.cancel_focus, cx);
        let (token, progress) = self.start_job("Создаю архив…", cx);
        let output = path.clone();
        let task = cx.background_spawn(async move {
            let cancelled = || token.load(Ordering::Relaxed);
            create(&sources, &output, cancelled, progress)
        });
        cx.spawn_in(window, async move |entity, cx| {
            let result = task.await;
            let _ = entity.update_in(cx, |this, window, cx| {
                window.focus(&this.create_focus, cx);
                this.finish_job();
                match result {
                    Ok(_) => this.load(path, window, cx),
                    Err(error) => {
                        this.status = operation_error("Не удалось создать архив", error);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn extract_archive(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(path) = self.archive.clone() else {
            return;
        };
        window.focus(&self.cancel_focus, cx);
        let (token, progress) = self.start_job("Извлекаю файлы…", cx);
        self.fraction = (self.total_bytes > 0).then_some(0.0);
        let task = cx.background_spawn(async move {
            let cancelled = || token.load(Ordering::Relaxed);
            extract_beside(&path, cancelled, progress)
        });
        cx.spawn_in(window, async move |entity, cx| {
            let result = task.await;
            let _ = entity.update_in(cx, |this, window, cx| {
                window.focus(&this.extract_focus, cx);
                this.finish_job();
                this.status = match result {
                    Ok((progress, destination)) => format!(
                        "Извлечено файлов: {} · Папка «{}»",
                        progress.files,
                        destination
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                    ),
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => {
                        "Извлечение отменено. Готовые файлы сохранены".into()
                    }
                    Err(error) => operation_error("Не удалось извлечь файлы", error),
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn start_job(
        &mut self,
        status: &'static str,
        cx: &mut Context<Self>,
    ) -> (Arc<AtomicBool>, impl FnMut(Progress) + use<>) {
        self.busy = true;
        self.status = status.into();
        let token = Arc::new(AtomicBool::new(false));
        self.cancel = Some(token.clone());
        let (send, receive) = async_channel::bounded::<Progress>(1);
        let job = token.clone();
        cx.spawn(async move |entity, cx| {
            while let Ok(event) = receive.recv().await {
                let _ = entity.update(cx, |this, cx| {
                    let Some(current) = &this.cancel else { return };
                    if Arc::ptr_eq(current, &job) && !job.load(Ordering::Relaxed) {
                        if this.fraction.is_some() {
                            this.fraction = Some(event.bytes as f32 / this.total_bytes as f32);
                        }
                        this.status = format!(
                            "{status} Файлов: {} · {}",
                            event.files,
                            format_size(event.bytes)
                        );
                        cx.notify();
                    }
                });
            }
        })
        .detach();
        cx.notify();
        let mut last = std::time::Instant::now();
        let report = move |event| {
            if last.elapsed().as_millis() >= 100 {
                let _ = send.try_send(event);
                last = std::time::Instant::now();
            }
        };
        (token, report)
    }

    fn finish_job(&mut self) {
        self.busy = false;
        self.cancel = None;
        self.fraction = None;
    }

    fn cancel_job(&mut self, cx: &mut Context<Self>) {
        if let Some(token) = &self.cancel {
            token.store(true, Ordering::Relaxed);
            self.status = "Останавливаю операцию…".into();
            cx.notify();
        }
    }

    fn rows(&self, range: std::ops::Range<usize>, theme: NativeTheme) -> Vec<Div> {
        range
            .map(|index| {
                let row = &self.entries[index];
                theme
                    .list_row(Interaction::default())
                    .w_full()
                    .gap(px(f32::from(theme.tokens.metrics.gap_sm)))
                    .px(px(f32::from(theme.tokens.metrics.gap_md)))
                    .child(entry_name(row))
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_right()
                            .text_color(gpui_rgb(theme.tokens.colors.muted))
                            .child(if row.is_dir {
                                "Папка".into()
                            } else {
                                format_size(row.size)
                            }),
                    )
            })
            .collect()
    }
}

impl Drop for PackWindow {
    fn drop(&mut self) {
        if let Some(token) = &self.cancel {
            token.store(true, Ordering::Relaxed);
        }
    }
}

impl Render for PackWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let scheme = match self.core_theme {
            native_contracts::core::Theme::Light => ColorScheme::Light,
            native_contracts::core::Theme::Dark => ColorScheme::Dark,
            native_contracts::core::Theme::System => match window.appearance() {
                WindowAppearance::Dark | WindowAppearance::VibrantDark => ColorScheme::Dark,
                WindowAppearance::Light | WindowAppearance::VibrantLight => ColorScheme::Light,
            },
        };
        let theme = NativeTheme::new(scheme);
        let can_extract = self.archive.is_some() && !self.busy;
        let archive_name = self
            .archive
            .as_ref()
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned());

        let mut formats = theme.toolbar().flex_shrink_0().child(
            div()
                .text_size(px(13.))
                .text_color(gpui_rgb(theme.tokens.colors.muted))
                .child("Новый архив")
                .mr(px(8.)),
        );
        for (i, (fmt, id)) in [
            (Format::Zip, "zip"),
            (Format::Seven, "seven"),
            (Format::Tar, "tar"),
            (Format::TarGz, "gzip"),
        ]
        .into_iter()
        .enumerate()
        {
            formats = formats.child(
                command_button(
                    theme,
                    if self.format == fmt {
                        Button::Primary
                    } else {
                        Button::Quiet
                    },
                    button_state(&self.formats[i], window, self.busy),
                    fmt.label(),
                    id,
                )
                .track_focus(&self.formats[i])
                .on_click(cx.listener(move |this, _, window, cx| {
                    if !this.busy {
                        this.format = fmt;
                        window.focus(&this.formats[i], cx);
                        cx.notify();
                    }
                })),
            );
        }
        let commands = theme
            .toolbar()
            .flex_shrink_0()
            .child(
                command_button(
                    theme,
                    Button::Primary,
                    button_state(&self.open_focus, window, self.busy),
                    "Открыть",
                    "open",
                )
                .track_focus(&self.open_focus)
                .on_click(cx.listener(|this, _, window, cx| this.choose_archive(window, cx))),
            )
            .child(
                command_button(
                    theme,
                    Button::Quiet,
                    button_state(&self.create_focus, window, self.busy),
                    "Из файлов",
                    "create",
                )
                .track_focus(&self.create_focus)
                .on_click(
                    cx.listener(|this, _, window, cx| this.choose_sources(false, window, cx)),
                ),
            )
            .child(
                command_button(
                    theme,
                    Button::Quiet,
                    button_state(&self.folder_focus, window, self.busy),
                    "Из папок",
                    "folders",
                )
                .track_focus(&self.folder_focus)
                .on_click(cx.listener(|this, _, window, cx| this.choose_sources(true, window, cx))),
            )
            .child(div().flex_1())
            .when(self.cancel.is_some(), |bar| {
                bar.child(
                    command_button(
                        theme,
                        Button::Quiet,
                        button_state(&self.cancel_focus, window, false),
                        "Отменить",
                        "cancel",
                    )
                    .track_focus(&self.cancel_focus)
                    .on_click(cx.listener(|this, _, _, cx| this.cancel_job(cx))),
                )
            })
            .when(can_extract, |bar| {
                bar.child(
                    command_button(
                        theme,
                        Button::Toolbar,
                        button_state(&self.extract_focus, window, !can_extract),
                        "Извлечь рядом",
                        "extract",
                    )
                    .track_focus(&self.extract_focus)
                    .on_click(cx.listener(|this, _, window, cx| this.extract_archive(window, cx))),
                )
            });
        let content = div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .bg(gpui_rgb(theme.tokens.colors.paper))
            .when_some(archive_name, |content, name| {
                let metrics = theme.tokens.metrics;
                content.child(
                    div()
                        .flex()
                        .items_center()
                        .w_full()
                        .flex_shrink_0()
                        .h(px(f32::from(metrics.compact_height)))
                        .px(px(f32::from(metrics.gap_md)))
                        .gap(px(f32::from(metrics.gap_sm)))
                        .border_b_1()
                        .border_color(gpui_rgb(theme.tokens.colors.rule))
                        .text_size(px(f32::from(theme.tokens.typography.secondary_size)))
                        .text_color(gpui_rgb(theme.tokens.colors.muted))
                        .child(div().min_w_0().flex_1().truncate().child(name))
                        .child(div().flex_shrink_0().child("Размер")),
                )
            })
            .when(self.entries.is_empty(), |content| {
                content.child(
                    div()
                        .flex_1()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(gpui_rgb(theme.tokens.colors.muted))
                        .child(if self.busy {
                            "Подготовка…"
                        } else if self.archive.is_some() {
                            "В архиве нет файлов"
                        } else {
                            "Открой ZIP, 7z, RAR, TAR или TAR.GZ либо выбери файлы для нового архива"
                        }),
                )
            })
            .when(!self.entries.is_empty(), |content| {
                content.child(
                    uniform_list(
                        "entries",
                        self.entries.len(),
                        cx.processor(move |this, range, _, _| this.rows(range, theme)),
                    )
                    .w_full()
                    .flex_1(),
                )
            });

        theme
            .window_surface()
            .bg(gpui_rgb(theme.tokens.colors.canvas))
            .track_focus(&self.focus)
            // GPUI activates focused buttons on Enter and Space release.
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "tab" if event.keystroke.modifiers.shift => window.focus_prev(cx),
                    "tab" => window.focus_next(cx),
                    "o" if event.keystroke.modifiers.control => this.choose_archive(window, cx),
                    "n" if event.keystroke.modifiers.control => {
                        this.choose_sources(event.keystroke.modifiers.shift, window, cx)
                    }
                    "escape" => this.cancel_job(cx),
                    _ => {}
                }
            }))
            .child(commands)
            .child(formats)
            .child(content)
            .when_some(self.fraction, |view, fraction| {
                view.child(theme.progress(fraction).flex_shrink_0())
            })
            .child(
                theme
                    .status_bar(
                        self.status.clone(),
                        self.archive
                            .as_deref()
                            .and_then(Format::from_path)
                            .map_or("Pack", Format::label),
                    )
                    .flex_shrink_0(),
            )
    }
}

// Keep short extensions visible when the file name is wider than its column.
fn entry_name(entry: &Entry) -> Div {
    let name = &entry.name;
    let suffix = Path::new(name)
        .extension()
        .and_then(|part| part.to_str())
        .filter(|part| !entry.is_dir && !part.is_empty() && part.chars().count() <= 12);
    let stem = suffix.map_or(name.as_str(), |part| &name[..name.len() - part.len() - 1]);
    div()
        .flex()
        .min_w_0()
        .flex_1()
        .child(div().min_w_0().truncate().child(stem.to_owned()))
        .when_some(suffix, |row, part| {
            row.child(div().flex_shrink_0().child(format!(".{part}")))
        })
}

fn button_state(focus: &FocusHandle, window: &Window, disabled: bool) -> Interaction {
    Interaction {
        disabled,
        keyboard_focus: !disabled && focus.is_focused(window) && window.last_input_was_keyboard(),
        ..Interaction::default()
    }
}

fn command_button(
    theme: NativeTheme,
    role: Button,
    state: Interaction,
    label: &'static str,
    id: &'static str,
) -> Stateful<Div> {
    let button = theme.button(role, state, label).id(id);
    if state.disabled {
        return button;
    }
    let hover = theme.tokens.button(
        role,
        Interaction {
            hovered: true,
            ..state
        },
    );
    let pressed = theme.tokens.button(
        role,
        Interaction {
            pressed: true,
            ..state
        },
    );
    button
        .cursor_pointer()
        .hover(move |style| style.bg(gpui_rgb(hover.fill)))
        .active(move |style| style.bg(gpui_rgb(pressed.fill)))
}

fn operation_error(label: &str, error: io::Error) -> String {
    match error.kind() {
        io::ErrorKind::Interrupted => "Операция отменена".into(),
        io::ErrorKind::StorageFull => {
            "Недостаточно места. Освободи место на диске и повтори".into()
        }
        io::ErrorKind::PermissionDenied => "Нет доступа. Проверь права на файл и папку".into(),
        _ => format!("{label}. {error}"),
    }
}

fn format_size(bytes: u64) -> String {
    let mut value = bytes as f64;
    let mut unit = "Б";
    for next in ["КиБ", "МиБ", "ГиБ", "ТиБ", "ПиБ", "ЭиБ"] {
        if value < 1024.0 {
            break;
        }
        value /= 1024.0;
        unit = next;
    }
    if unit == "Б" {
        format!("{bytes} Б")
    } else {
        format!("{value:.1} {unit}").replace('.', ",")
    }
}
