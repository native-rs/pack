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
use native_pack::{
    Entry, Format, Progress as PackProgress, create, extract_beside, list_with_cancel,
};
use native_ui::{
    Profile, ThemeMode,
    gpui_kit::{
        Button, Empty, Frame, NativeTheme, Progress, WindowSpec, dip, gpui_rgb, init, open_window,
    },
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
    gpui_platform::application().run(move |cx: &mut App| {
        let mode = match native_contracts::core::preferences("native.pack").theme {
            native_contracts::core::Theme::Light => ThemeMode::Light,
            native_contracts::core::Theme::Dark => ThemeMode::Dark,
            native_contracts::core::Theme::System => ThemeMode::System,
        };
        init(
            Profile {
                mode,
                ..Profile::DEFAULT
            },
            cx,
        );
        open_window(
            WindowSpec::new("native. / Pack", 720., 510.).min_size(560., 370.),
            cx,
            move |window, cx| PackWindow::new(initial, window, cx),
        );
    });
}

struct PackWindow {
    archive: Option<PathBuf>,
    entries: Vec<Entry>,
    status: String,
    total_bytes: u64,
    fraction: Option<f32>,
    busy: bool,
    cancel: Option<Arc<AtomicBool>>,
    format: Format,
    focus: FocusHandle,
    open_focus: FocusHandle,
}

impl PackWindow {
    fn new(initial: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let open_focus = cx.focus_handle().tab_stop(true);
        let mut view = Self {
            archive: None,
            entries: Vec::new(),
            status: "Готово".into(),
            total_bytes: 0,
            fraction: None,
            busy: false,
            cancel: None,
            format: Format::Zip,
            focus: cx.focus_handle(),
            open_focus: open_focus.clone(),
        };
        if let Some(path) = initial {
            view.load(path, window, cx);
        } else {
            window.focus(&open_focus, cx);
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
        let (token, _) = self.start_job("Читаю содержимое…", window, cx);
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
                this.finish_job(window, cx);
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
        let (token, progress) = self.start_job("Создаю архив…", window, cx);
        let output = path.clone();
        let task = cx.background_spawn(async move {
            let cancelled = || token.load(Ordering::Relaxed);
            create(&sources, &output, cancelled, progress)
        });
        cx.spawn_in(window, async move |entity, cx| {
            let result = task.await;
            let _ = entity.update_in(cx, |this, window, cx| {
                this.finish_job(window, cx);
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
        let (token, progress) = self.start_job("Извлекаю файлы…", window, cx);
        self.fraction = (self.total_bytes > 0).then_some(0.0);
        let task = cx.background_spawn(async move {
            let cancelled = || token.load(Ordering::Relaxed);
            extract_beside(&path, cancelled, progress)
        });
        cx.spawn_in(window, async move |entity, cx| {
            let result = task.await;
            let _ = entity.update_in(cx, |this, window, cx| {
                this.finish_job(window, cx);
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
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Arc<AtomicBool>, impl FnMut(PackProgress) + use<>) {
        self.busy = true;
        window.focus(&self.focus, cx);
        self.status = status.into();
        let token = Arc::new(AtomicBool::new(false));
        self.cancel = Some(token.clone());
        let (send, receive) = async_channel::bounded::<PackProgress>(1);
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

    fn finish_job(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.busy = false;
        self.cancel = None;
        self.fraction = None;
        window.focus(&self.open_focus, cx);
    }

    fn cancel_job(&mut self, cx: &mut Context<Self>) {
        if let Some(token) = &self.cancel {
            token.store(true, Ordering::Relaxed);
            self.status = "Останавливаю операцию…".into();
            cx.notify();
        }
    }

    fn rows(&self, range: std::ops::Range<usize>, cx: &App) -> Vec<Div> {
        let t = NativeTheme::get(cx).tokens;
        let c = t.colors;
        let m = t.metrics;
        let ty = t.typography;
        range
            .map(|index| {
                let row = &self.entries[index];
                div()
                    .w_full()
                    .h(dip(m.row_height))
                    .flex()
                    .items_center()
                    .gap(dip(m.gap_sm))
                    .px(dip(m.gap_md))
                    .border_b_1()
                    .border_color(gpui_rgb(c.rule))
                    .text_size(dip(ty.body_size))
                    .text_color(gpui_rgb(c.ink))
                    .child(entry_name(row))
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_right()
                            .text_size(dip(ty.secondary_size))
                            .text_color(gpui_rgb(c.muted))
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
        let t = NativeTheme::get(cx).tokens;
        let c = t.colors;
        let m = t.metrics;
        let ty = t.typography;

        let can_extract = self.archive.is_some() && !self.busy;
        let archive_name = self
            .archive
            .as_ref()
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned());

        let mut open = Button::new("open", "Открыть")
            .focus(self.open_focus.clone(), self.open_focus.is_focused(window))
            .disabled(self.busy)
            .on_click(cx.listener(|this, _, window, cx| this.choose_archive(window, cx)));
        if !can_extract {
            open = open.primary();
        }
        let mut commands = div()
            .flex()
            .items_center()
            .gap(dip(m.gap_sm))
            .px(dip(m.gap_lg))
            .py(dip(m.gap_sm))
            .border_b_1()
            .border_color(gpui_rgb(c.rule))
            .flex_shrink_0()
            .child(open)
            .child(
                Button::new("create", "Из файлов")
                    .disabled(self.busy)
                    .on_click(
                        cx.listener(|this, _, window, cx| this.choose_sources(false, window, cx)),
                    ),
            )
            .child(
                Button::new("folders", "Из папок")
                    .disabled(self.busy)
                    .on_click(
                        cx.listener(|this, _, window, cx| this.choose_sources(true, window, cx)),
                    ),
            )
            .child(div().flex_1());

        if self.cancel.is_some() {
            commands = commands.child(
                Button::new("cancel", "Отменить")
                    .destructive()
                    .on_click(cx.listener(|this, _, _, cx| this.cancel_job(cx))),
            );
        }
        if can_extract {
            commands = commands.child(
                Button::new("extract", "Извлечь рядом")
                    .primary()
                    .on_click(cx.listener(|this, _, window, cx| this.extract_archive(window, cx))),
            );
        }

        let mut formats = div()
            .flex()
            .items_center()
            .gap(dip(m.gap_xs))
            .px(dip(m.gap_lg))
            .py(dip(m.gap_xs))
            .border_b_1()
            .border_color(gpui_rgb(c.rule))
            .flex_shrink_0()
            .child(
                div()
                    .text_size(dip(ty.secondary_size))
                    .text_color(gpui_rgb(c.muted))
                    .mr(dip(m.gap_xs))
                    .child("Новый архив"),
            );
        for (fmt, id) in [
            (Format::Zip, "zip"),
            (Format::Seven, "seven"),
            (Format::Tar, "tar"),
            (Format::TarGz, "gzip"),
        ] {
            let mut btn = Button::new(id, fmt.label())
                .disabled(self.busy)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.busy {
                        this.format = fmt;
                        cx.notify();
                    }
                }));
            if self.format == fmt {
                btn = btn.primary();
            }
            formats = formats.child(btn);
        }

        let mut body = div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .child(commands)
            .child(formats);

        if let Some(name) = archive_name {
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .w_full()
                    .flex_shrink_0()
                    .h(dip(m.compact_height))
                    .px(dip(m.gap_md))
                    .gap(dip(m.gap_sm))
                    .border_b_1()
                    .border_color(gpui_rgb(c.rule))
                    .text_size(dip(ty.secondary_size))
                    .text_color(gpui_rgb(c.muted))
                    .child(div().min_w_0().flex_1().truncate().child(name))
                    .child(div().flex_shrink_0().child("Размер")),
            );
        }

        if self.entries.is_empty() {
            let message = if self.busy {
                "Подготовка…"
            } else if self.archive.is_some() {
                "В архиве нет файлов"
            } else {
                "Открой ZIP, 7z, RAR, TAR или TAR.GZ либо выбери файлы для нового архива"
            };
            body = body.child(Empty::new(message));
        } else {
            body = body.child(
                uniform_list(
                    "entries",
                    self.entries.len(),
                    cx.processor(|this, range, _, cx| this.rows(range, cx)),
                )
                .w_full()
                .flex_1(),
            );
        }

        if self.busy {
            body = body.child(
                div()
                    .px(dip(m.gap_lg))
                    .py(dip(m.gap_xs))
                    .border_t_1()
                    .border_color(gpui_rgb(c.rule))
                    .child(Progress::new(self.fraction)),
            );
        }

        let format_label = self
            .archive
            .as_deref()
            .and_then(Format::from_path)
            .map_or("Pack", Format::label);

        Frame::new("Pack")
            .content(body)
            .status(self.status.clone(), format_label)
            .on_key(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "o" if event.keystroke.modifiers.control => this.choose_archive(window, cx),
                    "n" if event.keystroke.modifiers.control => {
                        this.choose_sources(event.keystroke.modifiers.shift, window, cx)
                    }
                    "escape" => this.cancel_job(cx),
                    _ => {}
                }
            }))
    }
}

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
