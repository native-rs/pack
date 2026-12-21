use std::{
    io,
    path::{Path, PathBuf},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use gpui::{prelude::*, *};
use native_contracts::{Action, read_frame};
use native_pack::{ExtractStage, Format, Progress, create, extract_beside_observed, inspect};
use native_ui::{
    Accent, ButtonKind as Button, ColorScheme, Control, Interaction, Material, Profile, Rgb,
    ThemeMode,
    gpui_kit::{
        AccentPicker, InputEvent, InputState, NativeTheme, Progress as DesignProgress, dip,
        gpui_rgb, gpui_rgba, init, painted,
    },
};

#[path = "open_menu.rs"]
mod open_menu;
#[path = "registration.rs"]
mod registration;

#[path = "archive_view.rs"]
mod archive_view;

use archive_view::{ArchiveView, Id, ROOT, Sort};

macro_rules! glyph {
    ($name:literal) => {
        include_bytes!(concat!("../assets/", $name, ".svg")).as_slice()
    };
}

const FORMATS: [(&str, &str, Format, &str); 5] = [
    (
        "ZIP",
        ".zip",
        Format::Zip,
        "Открывается штатными средствами Windows.",
    ),
    ("7z", ".7z", Format::Seven, "Сжатие LZMA2."),
    ("TAR", ".tar", Format::Tar, "Архив без сжатия."),
    ("TAR.GZ", ".tar.gz", Format::TarGz, "TAR с GZIP-сжатием."),
    ("TGZ", ".tgz", Format::TarGz, "Короткое расширение TAR.GZ."),
];

pub fn run() {
    let initial = match std::env::args_os().nth(1) {
        Some(arg) if arg == "--native-register" => {
            std::process::exit(i32::from(
                native_contracts::runtime::register_self("native.pack").is_err(),
            ));
        }
        Some(arg) if arg == "--windows-open-menu-on" || arg == "--windows-open-menu-off" => {
            std::process::exit(i32::from(
                open_menu::set_enabled(arg == "--windows-open-menu-on").is_err(),
            ));
        }
        Some(arg) if arg == "--native-unregister" => {
            std::process::exit(i32::from(
                open_menu::set_enabled(false)
                    .and_then(|()| registration::unregister_self())
                    .is_err(),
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
        // SDK owns the profile, painter and text input; Pack keeps its archive layout.
        init(
            design_profile(
                native_contracts::core::preferences("native.pack").theme,
                &native_ui::look(),
            ),
            cx,
        );
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(720.), px(430.)),
                cx,
            ))),
            window_min_size: Some(size(px(560.), px(355.))),
            titlebar: Some(TitlebarOptions {
                title: Some("Pack".into()),
                appears_transparent: true,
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
            let view = cx.new(|cx| PackWindow::new(initial, window, cx));
            let weak = view.downgrade();
            window.on_window_should_close(cx, move |window, cx| {
                weak.update(cx, |this, cx| {
                    if this.job.is_none() {
                        return true;
                    }
                    if !this.close_after_cancel {
                        this.modal = Some(Modal::ConfirmClose);
                        this.menu = None;
                        this.dismiss_focus.focus(window, cx);
                        cx.notify();
                    }
                    false
                })
                .unwrap_or(true)
            });
            view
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum JobKind {
    Open,
    Create,
    Extract,
}
struct Job {
    kind: JobKind,
    token: Arc<AtomicBool>,
    progress: Progress,
    total: Option<u64>,
    destination: Option<PathBuf>,
}
enum Update {
    Stage(ExtractStage),
    Progress(Progress),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Menu {
    New,
    More,
    Format,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Modal {
    Create,
    Formats,
    Accent,
    ConfirmClose,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tone {
    Normal,
    Success,
    Caution,
    Error,
}
struct Notice {
    tone: Tone,
    title: &'static str,
    detail: String,
    path: Option<PathBuf>,
}

struct Draft {
    sources: Vec<PathBuf>,
    folders: bool,
    format: usize,
}
struct Document {
    path: PathBuf,
    archive: ArchiveView,
    encrypted_zip: bool,
}

#[derive(Clone, Copy)]
enum Cmd {
    Open,
    New,
    More,
    Sources(bool),
    Save,
    Extract,
    Cancel,
    ResultFolder,
    CloseArchive,
    ShowFormats,
    ShowAccent,
    ArchiveMenu,
    Dismiss,
    ConfirmClose,
    FormatMenu,
    Format(usize),
    Back,
    Up,
    Folder(Id),
    Sort(Sort),
    CopyPath,
}

struct PackWindow {
    core_theme: native_contracts::core::Theme,
    /// The look shared by all applications; Pack's accent is in it.
    look: String,
    accent_failed: bool,
    document: Option<Document>,
    folder: Id,
    back: Vec<Id>,
    visible: Vec<Id>,
    selected: Option<usize>,
    sort: Sort,
    desc: bool,
    rows_scroll: UniformListScrollHandle,
    query: Entity<InputState>,
    query_text: String,
    name: Entity<InputState>,
    _subscription: Subscription,
    _name_subscription: Subscription,
    job: Option<Job>,
    notice: Option<Notice>,
    open_menu_enabled: Option<bool>,
    draft: Option<Draft>,
    picking: bool,
    close_after_cancel: bool,
    menu: Option<Menu>,
    menu_selection: Option<usize>,
    modal: Option<Modal>,
    window_focus: FocusHandle,
    list_focus: FocusHandle,
    new_focus: FocusHandle,
    open_focus: FocusHandle,
    extract_focus: FocusHandle,
    more_focus: FocusHandle,
    cancel_focus: FocusHandle,
    modal_focus: FocusHandle,
    format_focus: FocusHandle,
    dismiss_focus: FocusHandle,
    accent_focus: FocusHandle,
}

impl PackWindow {
    fn new(initial: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query = cx.new(|cx| InputState::new("Найти в архиве", cx));
        let name = cx.new(|cx| InputState::new("Имя архива", cx));
        let subscription = cx.subscribe(&query, |this: &mut Self, q, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.query_text = q.read(cx).value().to_string();
                this.rebuild();
                cx.notify();
            }
        });
        let name_subscription = cx.subscribe_in(
            &name,
            window,
            |this: &mut Self, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::Submit)
                    && this.modal == Some(Modal::Create)
                    && this.menu.is_none()
                {
                    this.choose_destination(window, cx);
                }
            },
        );
        let mut this = Self {
            core_theme: native_contracts::core::preferences("native.pack").theme,
            look: native_ui::look(),
            accent_failed: false,
            document: None,
            folder: ROOT,
            back: Vec::new(),
            visible: Vec::new(),
            selected: None,
            sort: Sort::Name,
            desc: false,
            rows_scroll: UniformListScrollHandle::new(),
            query,
            query_text: String::new(),
            name,
            _subscription: subscription,
            _name_subscription: name_subscription,
            job: None,
            notice: None,
            open_menu_enabled: None,
            draft: None,
            picking: false,
            close_after_cancel: false,
            menu: None,
            menu_selection: None,
            modal: None,
            window_focus: cx.focus_handle(),
            list_focus: cx.focus_handle().tab_stop(true),
            new_focus: cx.focus_handle().tab_stop(true),
            open_focus: cx.focus_handle().tab_stop(true),
            extract_focus: cx.focus_handle().tab_stop(true),
            more_focus: cx.focus_handle().tab_stop(true),
            cancel_focus: cx.focus_handle().tab_stop(true),
            modal_focus: cx.focus_handle().tab_stop(true),
            format_focus: cx.focus_handle().tab_stop(true),
            dismiss_focus: cx.focus_handle().tab_stop(true),
            accent_focus: cx.focus_handle(),
        };
        let theme = this.theme(window, cx);
        cx.set_global(theme);
        this.open_focus.focus(window, cx);
        if let Some(path) = initial {
            this.load(path, false, window, cx);
        }
        this
    }

    fn busy(&self) -> bool {
        self.job.is_some() || self.picking
    }
    fn rebuild(&mut self) {
        self.visible = self
            .document
            .as_ref()
            .map(|d| {
                d.archive
                    .items(self.folder, &self.query_text, self.sort, self.desc)
            })
            .unwrap_or_default();
        self.selected = None;
        self.rows_scroll = UniformListScrollHandle::new();
    }
    fn clear_query(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.query_text.clear();
        self.query.update(cx, |q, cx| q.set_value("", window, cx));
    }
    fn navigate(&mut self, id: Id, record: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = &self.document else { return };
        if !d.archive.node(id).is_some_and(|node| node.is_dir) || id == self.folder {
            return;
        }
        if record {
            self.back.push(self.folder);
        }
        self.folder = id;
        self.clear_query(w, cx);
        self.rebuild();
        self.list_focus.focus(w, cx);
    }
    fn message(&mut self, tone: Tone, title: &'static str, detail: String, path: Option<PathBuf>) {
        self.notice = Some(Notice {
            tone,
            title,
            detail,
            path,
        });
    }

    fn choose_archive(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        self.picking = true;
        let dialog = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Открыть архив".into()),
        });
        cx.spawn_in(window, async move |entity, cx| {
            let result = dialog.await;
            let _ = entity.update_in(cx, |this, window, cx| {
                this.picking = false;
                match result {
                    Ok(Ok(Some(paths))) => {
                        if let Some(path) = paths.into_iter().next() {
                            this.load(path, false, window, cx);
                        }
                    }
                    Ok(Ok(None)) => this.open_focus.focus(window, cx),
                    _ => this.message(
                        Tone::Error,
                        "Не удалось открыть диалог",
                        "Повторите выбор файла.".into(),
                        None,
                    ),
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn choose_sources(&mut self, folders: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        self.picking = true;
        let picker = cx.prompt_for_paths(PathPromptOptions {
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
            let result = picker.await;
            let _ = entity.update_in(cx, |this, w, cx| {
                this.picking = false;
                match result {
                    Ok(Ok(Some(paths))) if !paths.is_empty() => {
                        this.draft = Some(Draft {
                            sources: paths,
                            folders,
                            format: 0,
                        });
                        this.modal = Some(Modal::Create);
                        this.name.update(cx, |input, cx| {
                            input.set_value("Архив", w, cx);
                            input.select_all(w, cx);
                            input.focus(w, cx);
                        });
                    }
                    Ok(Ok(_)) => this.new_focus.focus(w, cx),
                    _ => this.message(
                        Tone::Error,
                        "Не удалось открыть диалог",
                        "Повторите выбор файлов или папок.".into(),
                        None,
                    ),
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn choose_destination(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        let Some(draft) = &self.draft else {
            return;
        };
        let name = self.name.read(cx).value().trim().to_owned();
        if name.is_empty() || name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|']) {
            self.message(
                Tone::Error,
                "Введите имя архива",
                "Имя не должно содержать путь или недопустимые символы.".into(),
                None,
            );
            cx.notify();
            return;
        }
        let (_, suffix, fmt, _) = FORMATS[draft.format];
        let suggested = if name.to_ascii_lowercase().ends_with(suffix) {
            name
        } else {
            format!("{name}{suffix}")
        };
        let start = draft
            .sources
            .first()
            .and_then(|p| p.parent())
            .unwrap_or_else(|| Path::new("."));
        self.picking = true;
        let dlg = cx.prompt_for_new_path(start, Some(&suggested));
        cx.spawn_in(w, async move |entity, cx| {
            let result = dlg.await;
            let _ = entity.update_in(cx, |this, w, cx| {
                this.picking = false;
                match result {
                    Ok(Ok(Some(path))) => match output_path(path, fmt, suffix) {
                        Ok(path) => {
                            if let Some(Draft { sources, .. }) = this.draft.take() {
                                this.modal = None;
                                this.create_archive(sources, path, w, cx);
                            }
                        }
                        Err(error) => this.message(
                            Tone::Error,
                            "Формат не совпадает с именем",
                            error.to_string(),
                            None,
                        ),
                    },
                    Ok(Ok(None)) => this.name.update(cx, |input, cx| input.focus(w, cx)),
                    _ => this.message(
                        Tone::Error,
                        "Не удалось открыть диалог",
                        "Повторите выбор папки сохранения.".into(),
                        None,
                    ),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn load(&mut self, path: PathBuf, created: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        let token = self.begin(JobKind::Open, w, cx);
        let input = path.clone();
        let task = cx.background_spawn(async move {
            let listing = inspect(&input, || token.load(Ordering::Relaxed))?;
            Ok::<_, io::Error>((ArchiveView::new(listing.entries), listing.encrypted_zip))
        });
        cx.spawn_in(w, async move |entity, cx| {
            let result = task.await;
            let _ = entity.update_in(cx, |this, w, cx| {
                this.job = None;
                if this.finish_if_closing(w) {
                    return;
                }
                match result {
                    Ok((archive, encrypted_zip)) => {
                        this.document = Some(Document {
                            path: path.clone(),
                            archive,
                            encrypted_zip,
                        });
                        this.folder = ROOT;
                        this.back.clear();
                        this.clear_query(w, cx);
                        this.rebuild();
                        if encrypted_zip {
                            this.message(
                                Tone::Caution,
                                "ZIP защищён паролем",
                                "Имена доступны, но Pack пока не распаковывает архивы с паролем."
                                    .into(),
                                None,
                            );
                        } else if created {
                            this.message(
                                Tone::Success,
                                "Архив создан",
                                path.display().to_string(),
                                None,
                            );
                        }
                    }
                    Err(error) if created => {
                        this.message(
                            Tone::Caution,
                            "Архив сохранён, но список не открыт",
                            describe(error),
                            None,
                        );
                    }
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => {
                        this.message(Tone::Normal, "Открытие отменено", "".into(), None);
                    }
                    Err(error) => this.message(
                        Tone::Error,
                        "Не удалось открыть архив",
                        describe(error),
                        None,
                    ),
                }
                this.open_focus.focus(w, cx);
                cx.notify();
            });
        })
        .detach();
    }
    fn create_archive(
        &mut self,
        sources: Vec<PathBuf>,
        path: PathBuf,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let token = self.begin(JobKind::Create, w, cx);
        let send = self.updates(&token, w, cx);
        let output = path.clone();
        let task = cx.background_spawn(async move {
            let mut last = Instant::now();
            create(
                &sources,
                &output,
                || token.load(Ordering::Relaxed),
                |value| {
                    if last.elapsed() >= Duration::from_millis(100) {
                        let _ = send.try_send(Update::Progress(value));
                        last = Instant::now();
                    }
                },
            )
        });
        cx.spawn_in(w, async move |entity, cx| {
            let result = task.await;
            let _ = entity.update_in(cx, |this, w, cx| {
                this.job = None;
                if this.finish_if_closing(w) {
                    return;
                }
                match result {
                    Ok(_) => this.load(path, true, w, cx),
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => {
                        this.message(
                            Tone::Caution,
                            "Создание отменено",
                            "Новый архив не записан.".into(),
                            None,
                        );
                    }
                    Err(error) => this.message(
                        Tone::Error,
                        "Не удалось создать архив",
                        describe(error),
                        None,
                    ),
                }
                if this.job.is_none() {
                    this.new_focus.focus(w, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn extract_archive(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        let Some(path) = self
            .document
            .as_ref()
            .filter(|d| !d.encrypted_zip)
            .map(|d| d.path.clone())
        else {
            return;
        };
        let token = self.begin(JobKind::Extract, w, cx);
        let send = self.updates(&token, w, cx);
        let task = cx.background_spawn(async move {
            use std::cell::Cell;
            let progress = Cell::new(Progress::default());
            let mut reserved = None;
            let mut last = Instant::now();
            let result = extract_beside_observed(
                &path,
                || token.load(Ordering::Relaxed),
                |value| {
                    progress.set(value);
                    if last.elapsed() >= Duration::from_millis(100) {
                        let _ = send.try_send(Update::Progress(value));
                        last = Instant::now();
                    }
                },
                |stage| {
                    if let ExtractStage::Destination(ref path) = stage {
                        reserved = Some(path.clone());
                    }
                    let _ = send.try_send(Update::Stage(stage));
                },
            );
            (result, progress.into_inner(), reserved)
        });
        cx.spawn_in(w, async move |entity, cx| {
            let (result, progress, reserved) = task.await;
            let _ = entity.update_in(cx, |this, w, cx| {
                this.job = None;
                if this.finish_if_closing(w) {
                    return;
                }
                if let Ok((stats, destination)) = result {
                    this.message(
                        Tone::Success,
                        "Архив распакован",
                        format!("Файлов: {} · {}", stats.files, destination.display()),
                        Some(destination),
                    );
                } else if let Err(error) = result {
                    let canceled = error.kind() == io::ErrorKind::Interrupted;
                    let written = (progress.files != 0).then_some(reserved).flatten();
                    let mut detail = if canceled {
                        String::new()
                    } else {
                        describe(error)
                    };
                    if let Some(path) = &written {
                        if !detail.is_empty() {
                            detail.push_str(" · ");
                        }
                        detail.push_str(&format!(
                            "Файлов сохранено: {} · {}",
                            progress.files,
                            path.display()
                        ));
                    } else if canceled {
                        detail.push_str("Завершённых файлов нет.");
                    }
                    this.message(
                        if canceled { Tone::Caution } else { Tone::Error },
                        if canceled {
                            "Распаковка отменена"
                        } else {
                            "Не удалось распаковать архив"
                        },
                        detail,
                        written,
                    );
                }
                this.extract_focus.focus(w, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn begin(&mut self, kind: JobKind, w: &mut Window, cx: &mut Context<Self>) -> Arc<AtomicBool> {
        self.notice = None;
        let token = Arc::new(AtomicBool::new(false));
        self.job = Some(Job {
            kind,
            token: token.clone(),
            progress: Progress::default(),
            total: None,
            destination: None,
        });
        self.cancel_focus.focus(w, cx);
        cx.notify();
        token
    }
    fn updates(
        &self,
        token: &Arc<AtomicBool>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> async_channel::Sender<Update> {
        let (send, recv) = async_channel::unbounded();
        let token = token.clone();
        cx.spawn_in(w, async move |entity, cx| {
            while let Ok(event) = recv.recv().await {
                if entity
                    .update_in(cx, |this, _, cx| {
                        let Some(job) = &mut this.job else { return };
                        if !Arc::ptr_eq(&job.token, &token) || token.load(Ordering::Relaxed) {
                            return;
                        }
                        match event {
                            Update::Stage(ExtractStage::Prepared { bytes, .. }) => {
                                job.total = Some(bytes)
                            }
                            Update::Stage(ExtractStage::Destination(path)) => {
                                job.destination = Some(path)
                            }
                            Update::Progress(value) => job.progress = value,
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        send
    }
    fn finish_if_closing(&self, w: &mut Window) -> bool {
        if self.close_after_cancel {
            w.remove_window();
            true
        } else {
            false
        }
    }
    fn cancel(&mut self) {
        if let Some(job) = &self.job {
            job.token.store(true, Ordering::Relaxed);
        }
    }

    fn act(&mut self, action: Cmd, w: &mut Window, cx: &mut Context<Self>) {
        let menu = self.menu.take();
        self.menu_selection = None;
        match action {
            Cmd::Open => self.choose_archive(w, cx),
            Cmd::New if !self.busy() => self.menu = (menu != Some(Menu::New)).then_some(Menu::New),
            Cmd::More => {
                self.menu = (menu != Some(Menu::More)).then_some(Menu::More);
                if self.menu.is_some() {
                    self.open_menu_enabled = open_menu::enabled().ok();
                }
            }
            Cmd::Sources(folders) => self.choose_sources(folders, w, cx),
            Cmd::Save => self.choose_destination(w, cx),
            Cmd::Extract => self.extract_archive(w, cx),
            Cmd::Cancel => self.cancel(),
            Cmd::ResultFolder => {
                if let Some(path) = self.notice.as_ref().and_then(|n| n.path.as_ref())
                    && let Err(error) = std::process::Command::new("explorer.exe").arg(path).spawn()
                    && let Some(n) = self.notice.as_mut()
                {
                    n.detail = describe(error);
                }
            }
            Cmd::CloseArchive if !self.busy() => {
                self.document = None;
                self.notice = None;
                self.folder = ROOT;
                self.back.clear();
                self.clear_query(w, cx);
                self.rebuild();
                self.open_focus.focus(w, cx);
            }
            Cmd::ShowFormats => {
                self.modal = Some(Modal::Formats);
                self.dismiss_focus.focus(w, cx);
            }
            Cmd::ShowAccent => {
                // Hub may have changed it since Pack started.
                self.look = native_ui::look();
                self.accent_failed = false;
                self.modal = Some(Modal::Accent);
                self.dismiss_focus.focus(w, cx);
            }
            Cmd::ArchiveMenu if self.job.is_none() => {
                if let Some(previous) = self.open_menu_enabled {
                    match open_menu::set_enabled(!previous) {
                        Ok(()) if previous => self.message(Tone::Success, "Пункт отключён", "Обычное открытие архивов не изменилось.".into(), None),
                        Ok(()) => self.message(Tone::Success, "Пункт добавлен", "В Проводнике: ПКМ по архиву → «Показать дополнительные параметры» → «Открыть в Pack».".into(), None),
                        Err(err) => self.message(Tone::Error, "Не удалось изменить меню", err.to_string(), None),
                    }
                    self.open_menu_enabled = open_menu::enabled().ok();
                }
            }
            Cmd::Dismiss => {
                self.modal = None;
                self.draft = None;
                self.open_focus.focus(w, cx);
            }
            Cmd::ConfirmClose => {
                self.modal = None;
                self.close_after_cancel = true;
                self.cancel();
            }
            Cmd::FormatMenu => self.menu = (menu != Some(Menu::Format)).then_some(Menu::Format),
            Cmd::Format(idx) => {
                if let Some(draft) = &mut self.draft {
                    draft.format = idx;
                }
            }
            Cmd::Back => {
                if let Some(id) = self.back.pop() {
                    self.navigate(id, false, w, cx);
                }
            }
            Cmd::Up => {
                if let Some(node) = self
                    .document
                    .as_ref()
                    .and_then(|d| d.archive.node(self.folder))
                {
                    self.navigate(node.parent, true, w, cx);
                }
            }
            Cmd::Folder(id) => self.navigate(id, true, w, cx),
            Cmd::Sort(sort) => {
                self.desc = self.sort == sort && !self.desc;
                self.sort = sort;
                self.rebuild();
            }
            Cmd::CopyPath => {
                if let Some(document) = &self.document {
                    let path = document.path.display().to_string();
                    cx.write_to_clipboard(ClipboardItem::new_string(path.clone()));
                    self.message(Tone::Normal, "Путь скопирован", path, None);
                }
            }
            _ => {}
        }
        cx.notify();
    }
    fn keys(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let k = e.keystroke.key.as_str();
        let mods = e.keystroke.modifiers;
        if k == "escape" {
            if self.menu.take().is_some() {
                self.menu_selection = None;
                cx.notify();
                return;
            }
            if self.modal.is_some() && !self.picking {
                self.act(Cmd::Dismiss, w, cx);
                return;
            }
            if self.query.focus_handle(cx).is_focused(w) && !self.query_text.is_empty() {
                self.clear_query(w, cx);
                self.rebuild();
                cx.notify();
                return;
            }
            if self.job.is_some() && self.modal.is_none() {
                self.cancel();
                cx.notify();
                return;
            }
        }
        if let Some(menu) = self.menu {
            let count = match menu {
                Menu::New => 2,
                Menu::More => 5,
                Menu::Format => FORMATS.len(),
            };
            if matches!(k, "down" | "up") {
                self.menu_selection = Some(match self.menu_selection {
                    Some(i) if k == "down" => (i + 1) % count,
                    Some(i) => (i + count - 1) % count,
                    None if k == "up" => count - 1,
                    None => 0,
                });
                cx.stop_propagation();
                cx.notify();
                return;
            }
            if k == "enter"
                && let Some(i) = self.menu_selection
            {
                let cmd = match menu {
                    Menu::New => Cmd::Sources(i == 1),
                    Menu::More => [
                        Cmd::CopyPath,
                        Cmd::CloseArchive,
                        Cmd::ShowFormats,
                        Cmd::ShowAccent,
                        Cmd::ArchiveMenu,
                    ][i],
                    Menu::Format => Cmd::Format(i),
                };
                if menu != Menu::More
                    || i == 2
                    || i == 3
                    || (i == 4 && self.open_menu_enabled.is_some() && self.job.is_none())
                    || (i < 2 && self.document.is_some() && self.job.is_none())
                {
                    self.act(cmd, w, cx);
                }
                cx.stop_propagation();
                return;
            }
            if k == "tab" {
                self.menu = None;
                self.menu_selection = None;
                cx.notify();
            }
        }
        if k == "tab" {
            if self.modal == Some(Modal::Accent) {
                // The wheel and its reset button keep their own stops; walk to the next
                // one inside the dialog instead of the window behind it.
                for _ in 0..32 {
                    if mods.shift {
                        w.focus_prev(cx)
                    } else {
                        w.focus_next(cx)
                    }
                    if self.dismiss_focus.is_focused(w) || self.accent_focus.contains_focused(w, cx)
                    {
                        break;
                    }
                }
            } else if let Some(modal) = self.modal {
                let handles = match modal {
                    Modal::Create => vec![
                        self.name.focus_handle(cx),
                        self.format_focus.clone(),
                        self.dismiss_focus.clone(),
                        self.modal_focus.clone(),
                    ],
                    Modal::Formats | Modal::Accent => vec![self.dismiss_focus.clone()],
                    Modal::ConfirmClose => {
                        vec![self.dismiss_focus.clone(), self.modal_focus.clone()]
                    }
                };
                let idx = handles.iter().position(|f| f.is_focused(w)).unwrap_or(0);
                let next = if mods.shift {
                    (idx + handles.len() - 1) % handles.len()
                } else {
                    (idx + 1) % handles.len()
                };
                handles[next].focus(w, cx);
            } else if mods.shift {
                w.focus_prev(cx)
            } else {
                w.focus_next(cx)
            }
            cx.stop_propagation();
            return;
        }
        if self.modal.is_some() {
            return;
        }
        if mods.control {
            match k {
                "o" => self.act(Cmd::Open, w, cx),
                "n" => self.act(Cmd::Sources(mods.shift), w, cx),
                "e" => self.act(Cmd::Extract, w, cx),
                "f" if self.document.is_some() => self.query.update(cx, |input, cx| {
                    input.focus(w, cx);
                    input.select_all(w, cx);
                }),
                _ => {}
            }
            return;
        }
        if mods.alt && k == "up" {
            self.act(Cmd::Up, w, cx);
            return;
        }
        if self.list_focus.is_focused(w) && !self.visible.is_empty() {
            match k {
                "backspace" => self.act(Cmd::Up, w, cx),
                "enter" => {
                    if let Some(id) = self.selected.and_then(|i| self.visible.get(i)).copied() {
                        self.activate_row(id, w, cx);
                    }
                }
                "up" | "down" | "home" | "end" => {
                    let last = self.visible.len() - 1;
                    let next = match k {
                        "home" => 0,
                        "end" => last,
                        "up" => self.selected.map_or(0, |i| i.saturating_sub(1)),
                        _ => self.selected.map_or(0, |i| (i + 1).min(last)),
                    };
                    self.selected = Some(next);
                    self.rows_scroll
                        .scroll_to_item(next, ScrollStrategy::Nearest);
                    cx.notify();
                }
                _ => {}
            }
        }
    }
    fn activate_row(&mut self, id: Id, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(node) = self.document.as_ref().and_then(|d| d.archive.node(id)) {
            if node.is_dir {
                self.navigate(id, true, w, cx);
            } else if self.job.is_none() {
                self.message(
                    Tone::Normal,
                    "Файл находится в архиве",
                    "Сначала распакуйте архив, чтобы открыть файл.".into(),
                    None,
                );
            }
        }
        cx.notify();
    }
}

impl Drop for PackWindow {
    fn drop(&mut self) {
        self.cancel();
    }
}

fn output_path(mut path: PathBuf, format: Format, suffix: &str) -> io::Result<PathBuf> {
    if let Some(found) = Format::from_path(&path) {
        if found == format {
            return Ok(path);
        }
    } else if path.extension().is_none() {
        path.as_mut_os_string().push(suffix);
        return Ok(path);
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidInput,
        format!("Укажите расширение {suffix} или поменяйте формат."),
    ))
}

fn describe(error: io::Error) -> String {
    match error.kind() {
        io::ErrorKind::StorageFull => "Недостаточно места на диске.".into(),
        io::ErrorKind::PermissionDenied => "Нет доступа. Проверьте права на файл и папку.".into(),
        io::ErrorKind::AlreadyExists => {
            "Файл с таким именем уже есть. Существующий файл не изменён.".into()
        }
        io::ErrorKind::NotFound => "Файл или папка больше недоступны.".into(),
        _ if error.to_string() == "Invalid checksum" => {
            "Контрольная сумма не совпала. Возможно, архив повреждён.".into()
        }
        _ => error.to_string(),
    }
}

fn format_size(bytes: u64) -> String {
    let mut value = bytes as f64;
    let mut unit = "Б";
    for next in ["КиБ", "МиБ", "ГиБ", "ТиБ", "ПиБ"] {
        if value < 1024.0 {
            break;
        }
        value /= 1024.0;
        unit = next;
    }
    if unit == "Б" {
        format!("{bytes} {unit}")
    } else {
        format!("{value:.1} {unit}").replace('.', ",")
    }
}
fn file_type(node: &archive_view::Node) -> String {
    if node.is_dir {
        return "Папка".into();
    }
    match node.extension().to_ascii_lowercase().as_str() {
        "pdf" => "Документ PDF".into(),
        "xls" | "xlsx" => "Таблица Excel".into(),
        "doc" | "docx" => "Документ Word".into(),
        "txt" => "Текстовый файл".into(),
        "" => "Файл".into(),
        e => format!("Файл {}", e.to_ascii_uppercase()),
    }
}
fn icon(asset: &'static [u8], color: Rgb, n: f32) -> Svg {
    svg()
        .data(asset)
        .size(px(n))
        .flex_shrink_0()
        .text_color(gpui_rgb(color))
}
fn file_symbol(node: &archive_view::Node) -> Img {
    static FOLDER: OnceLock<Arc<Image>> = OnceLock::new();
    static PDF: OnceLock<Arc<Image>> = OnceLock::new();
    static SHEET: OnceLock<Arc<Image>> = OnceLock::new();
    static WORD: OnceLock<Arc<Image>> = OnceLock::new();
    static TEXT: OnceLock<Arc<Image>> = OnceLock::new();
    let (cache, data) = if node.is_dir {
        (&FOLDER, glyph!("file-folder"))
    } else {
        match node.extension() {
            "pdf" => (&PDF, glyph!("file-pdf")),
            "xls" | "xlsx" => (&SHEET, glyph!("file-sheet")),
            "doc" | "docx" => (&WORD, glyph!("file-word")),
            _ => (&TEXT, glyph!("file-text")),
        }
    };
    img(cache
        .get_or_init(|| Arc::new(Image::from_bytes(ImageFormat::Svg, data.to_vec())))
        .clone())
    .size(px(16.))
    .flex_shrink_0()
}
fn row() -> Div {
    div().flex().min_w_0().items_center()
}
fn stack() -> Div {
    div().flex().min_w_0().flex_col()
}

fn design_profile(theme: native_contracts::core::Theme, look: &str) -> Profile {
    let mode = match theme {
        native_contracts::core::Theme::System => ThemeMode::System,
        native_contracts::core::Theme::Light => ThemeMode::Light,
        native_contracts::core::Theme::Dark => ThemeMode::Dark,
    };
    Profile {
        mode,
        material: Material::Solid,
        ..Profile::from_stored_for(look, "pack")
    }
}

impl PackWindow {
    /// `None` returns Pack to its own colour.
    fn set_accent(&mut self, accent: Option<Accent>) {
        let saved =
            native_ui::edit_look(|look| Profile::with_app_accent(look, "pack", accent)).is_ok();
        self.accent_failed = !saved;
        if saved {
            self.look = native_ui::look();
        }
    }
    fn theme(&self, window: &Window, cx: &App) -> NativeTheme {
        let profile = design_profile(self.core_theme, &self.look);
        let system_dark = matches!(
            window.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        );
        let current = NativeTheme::get(cx);
        if current.profile == profile && current.scheme == profile.mode.scheme(system_dark) {
            current
        } else {
            NativeTheme::resolve(profile, system_dark)
        }
    }
    #[allow(clippy::too_many_arguments)]
    fn button(
        &self,
        id: impl Into<ElementId>,
        title: impl Into<SharedString>,
        glyph: Option<&'static [u8]>,
        kind: Button,
        disabled: bool,
        focus: Option<&FocusHandle>,
        action: Cmd,
        theme: NativeTheme,
        w: &Window,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let tokens = theme.tokens;
        let c = tokens.colors;
        let control = Control::Button(kind);
        let state = Interaction {
            disabled,
            keyboard_focus: !disabled
                && w.last_input_was_keyboard()
                && focus.is_some_and(|f| f.is_focused(w)),
            ..Default::default()
        };
        let data = tokens.paint(control, state);
        let hover = tokens.paint(
            control,
            Interaction {
                hovered: true,
                ..state
            },
        );
        let active = tokens.paint(
            control,
            Interaction {
                pressed: true,
                ..state
            },
        );
        let label = title.into();
        let mut button = painted(
            row()
                .id(id)
                .h(dip(tokens.metrics.button_height))
                .flex_shrink_0()
                .gap(dip(tokens.metrics.gap_sm))
                .px(dip(tokens.metrics.gap_md))
                .rounded(dip(tokens.metrics.control_radius)),
            data,
            &tokens,
        );
        if let Some(asset) = glyph {
            button = button.child(icon(asset, data.text, 16.));
        }
        if !label.is_empty() {
            button = button.child(label);
        }
        if !disabled {
            if let Some(focus) = focus {
                button = button.track_focus(focus);
            }
            button = button
                .cursor_pointer()
                .hover(move |e| e.bg(gpui_rgb(hover.fill.over(c.paper))))
                .active(move |e| e.bg(gpui_rgb(active.fill.over(c.paper))))
                .on_click(cx.listener(move |this, _, w, cx| {
                    this.act(action, w, cx);
                    cx.stop_propagation();
                }));
        }
        button
    }
    fn chrome(&self, t: NativeTheme, w: &Window) -> Div {
        let c = t.tokens.colors;
        let mut bar = row()
            .h(px(36.))
            .flex_shrink_0()
            .bg(gpui_rgb(c.canvas))
            .child(
                row()
                    .h_full()
                    .flex_1()
                    .pl(px(12.))
                    .gap(px(8.))
                    .window_control_area(WindowControlArea::Drag)
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(icon(glyph!("archive"), c.ink, 16.))
                    .child("Pack"),
            );
        for (id, area, asset) in [
            ("min", WindowControlArea::Min, glyph!("subtract")),
            (
                "max",
                WindowControlArea::Max,
                if w.is_maximized() {
                    glyph!("arrow_minimize")
                } else {
                    glyph!("square")
                },
            ),
            ("close", WindowControlArea::Close, glyph!("dismiss")),
        ] {
            bar = bar.child(
                row()
                    .id(id)
                    .w(px(44.))
                    .h_full()
                    .justify_center()
                    .window_control_area(area)
                    .hover(move |el| {
                        el.bg(gpui_rgb(if id == "close" {
                            c.danger_fill
                        } else {
                            c.selected
                        }))
                    })
                    .child(icon(asset, c.ink, 12.)),
            );
        }
        bar
    }
    fn address(&self, t: NativeTheme, w: &Window, cx: &Context<Self>) -> Div {
        let c = t.tokens.colors;
        let mut address = row()
            .h(px(31.))
            .flex_1()
            .px(px(8.))
            .gap(px(5.))
            .rounded(px(6.))
            .border_1()
            .border_color(gpui_rgb(c.edge))
            .bg(gpui_rgb(c.paper))
            .overflow_hidden();
        if let Some(d) = &self.document {
            let name = d
                .path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            address = address
                .child(icon(glyph!("folder_zip"), c.muted, 16.))
                .child(
                    self.crumb_button("root-folder", name, ROOT, t, cx)
                        .font_weight(FontWeight::SEMIBOLD),
                );
            let ids = d.archive.crumbs(self.folder);
            for &id in ids
                .iter()
                .rev()
                .take(2)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
            {
                if let Some(node) = d.archive.node(id) {
                    address = address
                        .child(icon(glyph!("chevron_right"), c.muted, 12.))
                        .child(self.crumb_button(("folder", id), node.name.clone(), id, t, cx));
                }
            }
        } else {
            address = address.child(icon(glyph!("archive"), c.muted, 16.)).child(
                div()
                    .truncate()
                    .text_color(gpui_rgb(c.muted))
                    .child("Нет открытого архива"),
            );
        }
        let search = row()
            .w(px(188.))
            .flex_shrink_0()
            .h(px(31.))
            .pl(px(8.))
            .rounded(px(6.))
            .border_1()
            .border_color(gpui_rgb(if self.query.focus_handle(cx).is_focused(w) {
                c.focus
            } else {
                c.edge
            }))
            .bg(gpui_rgb(c.paper))
            .child(icon(glyph!("search"), c.muted, 16.))
            .when(self.document.is_some(), |d| d.child(self.query.clone()))
            .when(self.document.is_none(), |d| {
                d.child(
                    div()
                        .pl(px(7.))
                        .text_size(px(12.))
                        .text_color(gpui_rgb(c.disabled_text))
                        .child("Найти в архиве"),
                )
            });
        let nav_button = |id, glyph, disabled, action| {
            self.button(
                id,
                "",
                Some(glyph),
                Button::Toolbar,
                disabled,
                None,
                action,
                t,
                w,
                cx,
            )
            .w(px(28.))
            .h(px(28.))
            .px(px(0.))
            .justify_center()
            .bg(gpui_rgb(c.canvas))
        };
        row()
            .h(px(39.))
            .flex_shrink_0()
            .px(px(11.))
            .pb(px(6.))
            .gap(px(6.))
            .bg(gpui_rgb(c.canvas))
            .child(nav_button(
                "back",
                glyph!("arrow_left"),
                self.back.is_empty(),
                Cmd::Back,
            ))
            .child(nav_button(
                "up",
                glyph!("arrow_up"),
                self.folder == ROOT,
                Cmd::Up,
            ))
            .child(address)
            .child(search)
    }
    fn crumb_button(
        &self,
        id: impl Into<ElementId>,
        text: String,
        target: Id,
        t: NativeTheme,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let c = t.tokens.colors;
        row()
            .id(id)
            .h(px(25.))
            .px(px(4.))
            .rounded(px(4.))
            .max_w(px(210.))
            .cursor_pointer()
            .hover(move |d| d.bg(gpui_rgb(c.hover)))
            .child(div().truncate().child(text))
            .on_click(cx.listener(move |this, _, w, cx| this.act(Cmd::Folder(target), w, cx)))
    }
    fn toolbar(&self, t: NativeTheme, w: &Window, cx: &Context<Self>) -> Div {
        let c = t.tokens.colors;
        row()
            .h(px(42.))
            .flex_shrink_0()
            .gap(px(4.))
            .px(px(10.))
            .border_t_1()
            .border_b_1()
            .border_color(gpui_rgb(c.rule))
            .bg(gpui_rgb(c.paper))
            .child(
                self.button(
                    "new",
                    "Новый архив",
                    Some(glyph!("add")),
                    Button::Toolbar,
                    self.busy(),
                    Some(&self.new_focus),
                    Cmd::New,
                    t,
                    w,
                    cx,
                )
                .child(icon(glyph!("chevron_down"), c.muted, 12.)),
            )
            .child(self.button(
                "open",
                "Открыть",
                Some(glyph!("folder_open")),
                Button::Toolbar,
                self.busy(),
                Some(&self.open_focus),
                Cmd::Open,
                t,
                w,
                cx,
            ))
            .child(div().w(px(1.)).h(px(20.)).bg(gpui_rgb(c.rule)).mx(px(3.)))
            .child(div().flex_1())
            .child(self.button(
                "extract",
                "Распаковать рядом",
                Some(glyph!("folder_open_down")),
                Button::Primary,
                self.busy() || self.document.as_ref().is_none_or(|d| d.encrypted_zip),
                Some(&self.extract_focus),
                Cmd::Extract,
                t,
                w,
                cx,
            ))
            .child(self.button(
                "more",
                "",
                Some(glyph!("more_horizontal")),
                Button::Toolbar,
                false,
                Some(&self.more_focus),
                Cmd::More,
                t,
                w,
                cx,
            ))
    }
    fn cols(&self, t: NativeTheme, cx: &Context<Self>) -> Div {
        let c = t.tokens.colors;
        let head = |sort, label, id| {
            row()
                .id(id)
                .gap(px(5.))
                .h_full()
                .px(px(6.))
                .cursor_pointer()
                .hover(move |h| h.bg(gpui_rgb(c.hover)))
                .text_color(gpui_rgb(c.muted))
                .child(label)
                .when(self.sort == sort, |d| {
                    d.child(icon(
                        if self.desc {
                            glyph!("chevron_down")
                        } else {
                            glyph!("chevron_up")
                        },
                        c.muted,
                        11.,
                    ))
                })
                .on_click(cx.listener(move |this, _, w, cx| this.act(Cmd::Sort(sort), w, cx)))
        };
        row()
            .h(px(30.))
            .mx(px(12.))
            .flex_shrink_0()
            .border_b_1()
            .border_color(gpui_rgb(c.rule))
            .text_size(px(12.))
            .child(head(Sort::Name, "Имя", "sort-name").flex_1())
            .child(head(Sort::Type, "Тип", "sort-type").w(px(137.)))
            .child(
                head(Sort::Size, "Размер", "sort-size")
                    .w(px(88.))
                    .justify_end()
                    .pr(px(10.)),
            )
    }
    fn rows(
        &self,
        range: std::ops::Range<usize>,
        t: NativeTheme,
        cx: &Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let c = t.tokens.colors;
        let Some(d) = &self.document else {
            return Vec::new();
        };
        range
            .filter_map(|index| {
                let id = *self.visible.get(index)?;
                let n = d.archive.node(id)?;
                let selected = self.selected == Some(index);
                let sub = (!self.query_text.is_empty() && n.parent != self.folder)
                    .then(|| d.archive.relative_path(n.parent, self.folder))
                    .flatten();
                let suffix_parts = (!n.is_dir)
                    .then(|| n.name.rsplit_once('.'))
                    .flatten()
                    .filter(|(stem, ext)| {
                        !stem.is_empty() && !ext.is_empty() && ext.chars().count() <= 12
                    });
                let (name, suffix) = suffix_parts.map_or((n.name.as_str(), None), |(stem, ext)| {
                    (stem, Some(format!(".{ext}")))
                });
                let rest = t.tokens.paint(
                    Control::Row,
                    Interaction {
                        selected,
                        ..Default::default()
                    },
                );
                let hover = t.tokens.paint(
                    Control::Row,
                    Interaction {
                        hovered: true,
                        ..Default::default()
                    },
                );
                Some(
                    painted(
                        row()
                            .id(("file", id))
                            .h(dip(t.tokens.metrics.row_height))
                            .w_full()
                            .rounded(dip(t.tokens.metrics.control_radius)),
                        rest,
                        &t.tokens,
                    )
                    .when(!selected, |d| {
                        d.hover(move |d| d.bg(gpui_rgb(hover.fill.over(c.paper))))
                    })
                    .child(
                        row()
                            .flex_1()
                            .gap(px(8.))
                            .px(px(6.))
                            .child(file_symbol(n))
                            .child(
                                row()
                                    .min_w_0()
                                    .child(div().min_w_0().truncate().child(name.to_owned()))
                                    .when_some(suffix, |d, s| {
                                        d.child(div().flex_shrink_0().child(s))
                                    }),
                            )
                            .when_some(sub, |d, s| {
                                d.child(
                                    div()
                                        .truncate()
                                        .text_size(px(12.))
                                        .text_color(gpui_rgb(c.muted))
                                        .child(format!("· {s}")),
                                )
                            }),
                    )
                    .child(
                        div()
                            .w(px(137.))
                            .flex_shrink_0()
                            .pl(px(6.))
                            .truncate()
                            .text_color(gpui_rgb(c.muted))
                            .child(file_type(n)),
                    )
                    .child(
                        div()
                            .w(px(88.))
                            .flex_shrink_0()
                            .pr(px(10.))
                            .text_right()
                            .text_color(gpui_rgb(c.muted))
                            .child(if n.is_dir {
                                "—".into()
                            } else {
                                format_size(n.size)
                            }),
                    )
                    .on_click(cx.listener(
                        move |this, event: &ClickEvent, w, cx| {
                            this.selected = Some(index);
                            this.list_focus.focus(w, cx);
                            if event.click_count() > 1 {
                                this.activate_row(id, w, cx);
                            } else {
                                cx.notify();
                            }
                        },
                    )),
                )
            })
            .collect()
    }
    fn main_area(&self, t: NativeTheme, w: &Window, cx: &Context<Self>) -> Div {
        let c = t.tokens.colors;
        let content = stack().flex_1().min_h_0().bg(gpui_rgb(c.paper));
        if self.document.is_none() {
            return content
                .items_center()
                .justify_center()
                .gap(px(8.))
                .child(icon(glyph!("archive"), c.muted, 33.))
                .child(
                    div()
                        .text_size(px(17.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Откройте архив"),
                )
                .child(
                    div()
                        .text_color(gpui_rgb(c.muted))
                        .child("Посмотрите, что внутри, или создайте новый архив."),
                )
                .child(
                    row()
                        .gap(px(8.))
                        .mt(px(6.))
                        .child(self.button(
                            "empty-open",
                            "Открыть архив…",
                            Some(glyph!("folder_open")),
                            Button::Primary,
                            self.busy(),
                            None,
                            Cmd::Open,
                            t,
                            w,
                            cx,
                        ))
                        .child(self.button(
                            "empty-new",
                            "Создать архив",
                            Some(glyph!("add")),
                            Button::Quiet,
                            self.busy(),
                            None,
                            Cmd::New,
                            t,
                            w,
                            cx,
                        )),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(gpui_rgb(c.muted))
                        .child("ZIP, 7z, RAR, TAR, TAR.GZ"),
                );
        }
        content.child(self.cols(t, cx)).child(
            stack()
                .mx(px(12.))
                .pt(px(3.))
                .flex_1()
                .min_h_0()
                .track_focus(&self.list_focus)
                .when(self.visible.is_empty(), |d| {
                    d.items_center()
                        .justify_center()
                        .text_color(gpui_rgb(c.muted))
                        .child(if self.query_text.is_empty() {
                            "В этой папке нет файлов"
                        } else {
                            "Ничего не найдено"
                        })
                })
                .when(!self.visible.is_empty(), |d| {
                    d.child(
                        uniform_list(
                            "archive-entries",
                            self.visible.len(),
                            cx.processor(move |this, range, _, cx| this.rows(range, t, cx)),
                        )
                        .w_full()
                        .flex_1()
                        .track_scroll(&self.rows_scroll),
                    )
                }),
        )
    }
    fn status(&self, t: NativeTheme) -> Div {
        let c = t.tokens.colors;
        let mut bar = row()
            .h(px(29.))
            .flex_shrink_0()
            .gap(px(10.))
            .px(px(12.))
            .border_t_1()
            .border_color(gpui_rgb(c.rule))
            .bg(gpui_rgb(c.canvas))
            .text_color(gpui_rgb(c.muted))
            .text_size(px(12.));
        if let Some(d) = &self.document {
            let n = self.visible.len();
            let label = match (n % 10, n % 100) {
                (_, 11..=14) => "объектов",
                (1, _) => "объект",
                (2..=4, _) => "объекта",
                _ => "объектов",
            };
            bar = bar
                .child(format!("{n} {label}"))
                .child(div().w(px(1.)).h(px(12.)).bg(gpui_rgb(c.edge)))
                .child(Format::from_path(&d.path).map_or("ZIP", Format::label))
                .child(div().flex_1())
                .child(format!(
                    "После распаковки: {}",
                    format_size(d.archive.total_bytes())
                ));
        } else {
            bar = bar.child("Готово");
        }
        bar
    }
    fn job_bar(&self, t: NativeTheme, w: &Window, cx: &Context<Self>) -> Option<Div> {
        let c = t.tokens.colors;
        let frame = stack()
            .flex_shrink_0()
            .border_t_1()
            .border_color(gpui_rgb(c.rule))
            .bg(gpui_rgb(c.paper))
            .px(px(12.))
            .py(px(8.))
            .gap(px(6.));
        if let Some(job) = &self.job {
            let cancelling = job.token.load(Ordering::Relaxed);
            let finishing = job
                .total
                .is_some_and(|n| job.destination.is_some() && (n == 0 || job.progress.bytes >= n));
            let title = if cancelling {
                "Останавливаем…"
            } else if finishing {
                "Завершение"
            } else {
                match job.kind {
                    JobKind::Open => "Открываем архив…",
                    JobKind::Create => "Создаём архив…",
                    JobKind::Extract if job.destination.is_none() => "Проверяем архив…",
                    JobKind::Extract => "Распаковка",
                }
            };
            let ratio = job
                .total
                .filter(|&n| n > 0 && !cancelling && !finishing && job.destination.is_some())
                .map(|n| (job.progress.bytes as f64 / n as f64).clamp(0., 0.99) as f32);
            let where_to = job.destination.as_ref().map(|d| d.display().to_string());
            let detail = match (where_to, job.progress.files, job.progress.bytes) {
                (Some(path), files, bytes) if files > 0 || bytes > 0 => {
                    format!("Файлов: {files} · {} · {path}", format_size(bytes))
                }
                (Some(path), _, _) => path,
                (None, files, bytes) if files > 0 || bytes > 0 => {
                    format!("Файлов: {files} · {}", format_size(bytes))
                }
                _ if job.kind == JobKind::Extract => "В новую папку рядом с архивом".into(),
                _ => String::new(),
            };
            return Some(
                frame
                    .child(
                        row()
                            .gap(px(10.))
                            .child(
                                stack()
                                    .flex_1()
                                    .gap(px(2.))
                                    .child(
                                        row()
                                            .gap(px(7.))
                                            .child(icon(glyph!("folder_open_down"), c.ink, 16.))
                                            .child(
                                                div()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child(title),
                                            )
                                            .when_some(ratio, |d, p| {
                                                d.child(div().text_color(gpui_rgb(c.muted)).child(
                                                    format!("{}%", (p * 100.).floor() as u32),
                                                ))
                                            }),
                                    )
                                    .when(!detail.is_empty(), |d| {
                                        d.child(
                                            div()
                                                .truncate()
                                                .text_size(px(12.))
                                                .text_color(gpui_rgb(c.muted))
                                                .child(detail),
                                        )
                                    }),
                            )
                            .child(self.button(
                                "cancel",
                                "Отмена",
                                None,
                                Button::Quiet,
                                cancelling,
                                Some(&self.cancel_focus),
                                Cmd::Cancel,
                                t,
                                w,
                                cx,
                            )),
                    )
                    .when_some(ratio, |d, p| d.child(DesignProgress::new(Some(p)))),
            );
        }
        self.notice.as_ref().map(|notice| {
            let (glyph, tint) = match notice.tone {
                Tone::Success => (glyph!("checkmark_circle"), c.success),
                Tone::Caution => (glyph!("error_circle"), c.warning),
                Tone::Error => (glyph!("error_circle"), c.danger),
                Tone::Normal => (glyph!("info"), c.muted),
            };
            frame.child(
                row()
                    .gap(px(10.))
                    .child(
                        stack()
                            .flex_1()
                            .gap(px(2.))
                            .child(
                                row().gap(px(7.)).child(icon(glyph, tint, 16.)).child(
                                    div().font_weight(FontWeight::SEMIBOLD).child(notice.title),
                                ),
                            )
                            .when(!notice.detail.is_empty(), |d| {
                                d.child(
                                    div()
                                        .truncate()
                                        .text_size(px(12.))
                                        .text_color(gpui_rgb(c.muted))
                                        .child(notice.detail.clone()),
                                )
                            }),
                    )
                    .when(notice.path.is_some(), |d| {
                        d.child(self.button(
                            "open-result",
                            "Открыть папку",
                            Some(glyph!("folder_open")),
                            Button::Quiet,
                            false,
                            None,
                            Cmd::ResultFolder,
                            t,
                            w,
                            cx,
                        ))
                    }),
            )
        })
    }
    fn menu_panel(&self, kind: Menu, t: NativeTheme, w: &Window, cx: &Context<Self>) -> Div {
        let c = t.tokens.colors;
        let mut menu = stack()
            .absolute()
            .top(px(113.))
            .w(px(222.))
            .p(px(4.))
            .bg(gpui_rgb(c.raised))
            .border_1()
            .border_color(gpui_rgb(c.edge))
            .rounded(px(8.))
            .shadow_md();
        let item = |id, title, glyph, action, disabled, index| {
            self.button(
                id,
                title,
                glyph,
                Button::Toolbar,
                disabled,
                None,
                action,
                t,
                w,
                cx,
            )
            .when(self.menu_selection == Some(index), |item| {
                item.bg(gpui_rgb(c.selected))
            })
        };
        match kind {
            Menu::New => {
                menu = menu
                    .left(px(10.))
                    .child(item(
                        "from-files",
                        "Из файлов…",
                        Some(glyph!("document_multiple")),
                        Cmd::Sources(false),
                        false,
                        0,
                    ))
                    .child(item(
                        "from-folders",
                        "Из папок…",
                        Some(glyph!("folder")),
                        Cmd::Sources(true),
                        false,
                        1,
                    ));
            }
            Menu::More => {
                menu = menu
                    .right(px(10.))
                    .child(item(
                        "copy-path",
                        "Скопировать путь",
                        Some(glyph!("copy")),
                        Cmd::CopyPath,
                        self.document.is_none() || self.job.is_some(),
                        0,
                    ))
                    .child(item(
                        "close-archive",
                        "Закрыть архив",
                        Some(glyph!("dismiss")),
                        Cmd::CloseArchive,
                        self.document.is_none() || self.busy(),
                        1,
                    ))
                    .child(item(
                        "formats",
                        "Поддержка форматов",
                        Some(glyph!("info")),
                        Cmd::ShowFormats,
                        false,
                        2,
                    ))
                    .child(item(
                        "accent",
                        "Цвет Pack…",
                        Some(glyph!("color")),
                        Cmd::ShowAccent,
                        false,
                        3,
                    ))
                    .child(item(
                        "archive-menu",
                        if self.open_menu_enabled == Some(true) {
                            "Убрать «Открыть в Pack»"
                        } else {
                            "Добавить «Открыть в Pack»"
                        },
                        None,
                        Cmd::ArchiveMenu,
                        self.open_menu_enabled.is_none() || self.job.is_some(),
                        4,
                    ));
            }
            Menu::Format => {}
        }
        menu
    }
    fn dialog(&self, kind: Modal, t: NativeTheme, w: &Window, cx: &Context<Self>) -> Div {
        let c = t.tokens.colors;
        let title = match kind {
            Modal::Create => "Новый архив",
            Modal::Formats => "Поддержка форматов",
            Modal::Accent => "Цвет Pack",
            Modal::ConfirmClose => "Закрыть Pack?",
        };
        let mut body = stack().p(px(17.)).gap(px(8.)).child(
            div()
                .text_size(px(15.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
        );
        match kind {
            Modal::Create => {
                if let Some(draft) = &self.draft {
                    let (label, _, _, helper) = FORMATS[draft.format];
                    body = body
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(gpui_rgb(c.muted))
                                .child(format!(
                                    "{}: {}",
                                    if draft.folders {
                                        "Папки"
                                    } else {
                                        "Файлы"
                                    },
                                    draft.sources.len()
                                )),
                        )
                        .child(
                            row()
                                .gap(px(8.))
                                .mt(px(4.))
                                .child(div().w(px(55.)).child("Имя"))
                                .child(
                                    row()
                                        .flex_1()
                                        .h(px(31.))
                                        .rounded(px(6.))
                                        .border_1()
                                        .border_color(gpui_rgb(c.edge))
                                        .bg(gpui_rgb(c.paper))
                                        .child(self.name.clone()),
                                ),
                        )
                        .child(
                            row()
                                .gap(px(8.))
                                .child(div().w(px(55.)).child("Формат"))
                                .child(
                                    self.button(
                                        "choose-format",
                                        label,
                                        None,
                                        Button::Quiet,
                                        self.picking,
                                        Some(&self.format_focus),
                                        Cmd::FormatMenu,
                                        t,
                                        w,
                                        cx,
                                    )
                                    .flex_1()
                                    .justify_between()
                                    .child(icon(
                                        glyph!("chevron_down"),
                                        c.muted,
                                        12.,
                                    )),
                                ),
                        )
                        .when(self.menu == Some(Menu::Format), |b| {
                            let mut choices = stack().ml(px(63.)).gap(px(2.));
                            for (i, (f, _, _, _)) in FORMATS.iter().enumerate() {
                                choices = choices.child(self.button(
                                    ("archive-format", i),
                                    *f,
                                    None,
                                    Button::Toolbar,
                                    false,
                                    None,
                                    Cmd::Format(i),
                                    t,
                                    w,
                                    cx,
                                ));
                            }
                            b.child(choices)
                        })
                        .child(
                            div()
                                .ml(px(63.))
                                .text_size(px(11.))
                                .text_color(gpui_rgb(c.muted))
                                .child(helper),
                        )
                        .when_some(
                            self.notice.as_ref().filter(|n| n.tone == Tone::Error),
                            |d, n| {
                                d.child(
                                    div()
                                        .text_color(gpui_rgb(c.danger))
                                        .text_size(px(12.))
                                        .child(n.detail.clone()),
                                )
                            },
                        );
                }
            }
            Modal::Formats => {
                body=body.child(div().text_color(gpui_rgb(c.muted)).child("Открытие и распаковка: ZIP, 7z, RAR, TAR, TAR.GZ, TGZ. Создание: ZIP, 7z, TAR, TAR.GZ, TGZ."))
                    .child(div().text_color(gpui_rgb(c.muted)).child("Pack не создаёт RAR и не распаковывает архивы с паролем."));
            }
            Modal::Accent => {
                let own = Accent::of_app("pack");
                body = body
                    .child(
                        div().track_focus(&self.accent_focus).child(
                            AccentPicker::new(
                                "accent",
                                Profile::app_accent(&self.look, "pack").unwrap_or(own),
                                own,
                                "Кнопка",
                                "Выбранная строка",
                                "Цвет приложения",
                            )
                            .on_change(cx.listener(
                                move |this, accent: &Accent, w, cx| {
                                    this.set_accent((*accent != own).then_some(*accent));
                                    if *accent == own {
                                        // The reset button is now disabled and cannot keep focus.
                                        this.dismiss_focus.focus(w, cx);
                                    }
                                    cx.notify();
                                },
                            )),
                        ),
                    )
                    .when(self.accent_failed, |body| {
                        body.child(
                            div()
                                .text_color(gpui_rgb(c.danger))
                                .child("Не удалось сохранить цвет."),
                        )
                    });
            }
            Modal::ConfirmClose => {
                body = body.child(
                    div()
                        .text_color(gpui_rgb(c.muted))
                        .child("Операция остановится. Уже извлечённые файлы останутся на диске."),
                );
            }
        }
        let mut foot = row()
            .justify_end()
            .gap(px(8.))
            .px(px(16.))
            .py(px(11.))
            .border_t_1()
            .border_color(gpui_rgb(c.rule))
            .bg(gpui_rgb(c.canvas))
            .child(self.button(
                "dialog-dismiss",
                if matches!(kind, Modal::Formats | Modal::Accent) {
                    "Закрыть"
                } else {
                    "Отмена"
                },
                None,
                Button::Quiet,
                self.picking,
                Some(&self.dismiss_focus),
                Cmd::Dismiss,
                t,
                w,
                cx,
            ));
        if !matches!(kind, Modal::Formats | Modal::Accent) {
            foot = foot.child(self.button(
                "dialog-action",
                if kind == Modal::Create {
                    "Сохранить…"
                } else {
                    "Отменить операцию и закрыть"
                },
                None,
                Button::Primary,
                self.picking,
                Some(&self.modal_focus),
                if kind == Modal::Create {
                    Cmd::Save
                } else {
                    Cmd::ConfirmClose
                },
                t,
                w,
                cx,
            ));
        }
        row()
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .size_full()
            .occlude()
            .justify_center()
            .bg(gpui_rgba(
                Rgb::from_hex(0),
                if t.scheme == ColorScheme::Dark {
                    105
                } else {
                    58
                },
            ))
            .child(
                stack()
                    // The wheel and its samples stay side by side.
                    .w(px(if kind == Modal::Accent { 480. } else { 420. }))
                    .max_w(relative(0.94))
                    .overflow_hidden()
                    .bg(gpui_rgb(c.raised))
                    .border_1()
                    .border_color(gpui_rgb(c.edge))
                    .rounded(px(8.))
                    .shadow_lg()
                    .child(body)
                    .child(foot),
            )
    }
}

impl Render for PackWindow {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme(w, cx);
        if cx
            .try_global::<NativeTheme>()
            .is_none_or(|current| current.scheme != t.scheme || current.profile != t.profile)
        {
            cx.set_global(t);
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .text_color(gpui_rgb(t.tokens.colors.ink))
            .font_family(t.tokens.typography.family)
            .text_size(dip(t.tokens.typography.body_size))
            .relative()
            .track_focus(&self.window_focus)
            .bg(gpui_rgb(t.tokens.colors.canvas))
            .on_key_down(cx.listener(|this, event, w, cx| this.keys(event, w, cx)))
            .child(self.chrome(t, w))
            .child(self.address(t, w, cx))
            .child(self.toolbar(t, w, cx))
            .child(self.main_area(t, w, cx))
            .when_some(self.job_bar(t, w, cx), |d, job| d.child(job))
            .child(self.status(t))
            .when_some(self.menu.filter(|&m| m != Menu::Format), |d, m| {
                d.child(self.menu_panel(m, t, w, cx))
            })
            .when_some(self.modal, |d, m| d.child(self.dialog(m, t, w, cx)))
    }
}
