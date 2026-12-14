//! A queue of running work with progress, a confirmation and an error, built from the same
//! `native_ui::gpui_kit` API as the `browse` example.
//!
//!   cargo run -p native-ui --features gpui --example queue
//!
//! F2 switches system / light / dark. `NATIVE_PROFILE` works as in `browse`.

#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(target_os = "windows")]
mod app {
    use gpui::{App, Context, IntoElement, Render, SharedString, Window, prelude::*};
    use native_ui::gpui_kit::{
        Banner, Command, CommandBar, Dialog, Empty, Frame, NativeTheme, ProgressRow, Scroll,
        WindowSpec, init, open_window,
    };
    use native_ui::{Icon, Profile, ThemeMode};
    use std::time::Duration;

    #[derive(Clone, Copy, PartialEq)]
    enum State {
        Waiting,
        Running,
        Paused,
        Failed,
        Done,
    }

    struct Job {
        name: SharedString,
        megabytes: f32,
        done: f32,
        state: State,
        /// Fails once at this share, as a lost connection would.
        fails_at: Option<f32>,
    }

    fn jobs() -> Vec<Job> {
        let job = |name: &'static str, megabytes, fails_at| Job {
            name: name.into(),
            megabytes,
            done: 0.0,
            state: State::Waiting,
            fails_at,
        };
        vec![
            job("Отчёт за четвёртый квартал.pdf", 18.0, None),
            job(
                "Резервная копия проекта и исходных материалов от 14 декабря.zip",
                96.0,
                Some(0.4),
            ),
            job("Видео с презентации.mp4", 240.0, None),
            job("Фотографии.zip", 64.0, None),
        ]
    }

    struct Queue {
        jobs: Vec<Job>,
        /// The "Clear the queue?" dialog is open.
        confirm_clear: bool,
        notice: Option<SharedString>,
    }

    impl Queue {
        fn new(cx: &mut Context<Self>) -> Self {
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(120))
                        .await;
                    if this.update(cx, |this, cx| this.tick(cx)).is_err() {
                        break;
                    }
                }
            })
            .detach();
            Self {
                jobs: jobs(),
                confirm_clear: false,
                notice: None,
            }
        }

        /// One job runs at a time; the next waiting one starts when it ends.
        fn tick(&mut self, cx: &mut Context<Self>) {
            if !self.jobs.iter().any(|job| job.state == State::Running) {
                match self.jobs.iter_mut().find(|job| job.state == State::Waiting) {
                    Some(next) => next.state = State::Running,
                    None => return,
                }
            }
            for job in self
                .jobs
                .iter_mut()
                .filter(|job| job.state == State::Running)
            {
                job.done = (job.done + 1.5 / job.megabytes).min(1.0);
                if job.fails_at.is_some_and(|at| job.done >= at) {
                    job.fails_at = None;
                    job.state = State::Failed;
                } else if job.done >= 1.0 {
                    job.state = State::Done;
                }
            }
            cx.notify();
        }

        fn row(&self, index: usize, cx: &mut Context<Self>) -> ProgressRow {
            let job = &self.jobs[index];
            let set = |state: State| {
                cx.listener(move |this: &mut Self, _: &gpui::ClickEvent, _, cx| {
                    this.jobs[index].state = state;
                    cx.notify();
                })
            };
            let row = ProgressRow::new(
                ("job", index),
                job.name.clone(),
                (job.state != State::Waiting).then_some(job.done),
            );
            let row = match job.state {
                State::Waiting => row.value("В очереди"),
                State::Running => row
                    .value(format!(
                        "{:.0} из {:.0} МБ",
                        job.done * job.megabytes,
                        job.megabytes
                    ))
                    .action(Icon::Pause, "Приостановить", set(State::Paused)),
                State::Paused => row.value("Приостановлено").action(
                    Icon::Play,
                    "Продолжить",
                    set(State::Waiting),
                ),
                State::Failed => row.error(Some("Соединение прервано".into())).action(
                    Icon::ArrowClockwise,
                    "Повторить",
                    set(State::Waiting),
                ),
                State::Done => row.value("Готово"),
            };
            row.action(
                Icon::Dismiss,
                "Убрать из очереди",
                cx.listener(move |this, _, _, cx| {
                    this.jobs.remove(index);
                    cx.notify();
                }),
            )
        }
    }

    impl Render for Queue {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let failed = self
                .jobs
                .iter()
                .filter(|job| job.state == State::Failed)
                .count();
            let left = self
                .jobs
                .iter()
                .filter(|job| job.state != State::Done)
                .count();
            let dialog = self.confirm_clear.then(|| {
                Dialog::new("clear", "Очистить очередь?", "Очистить")
                    .text(format!(
                        "Незавершённых загрузок: {left}. Они будут остановлены, а уже скачанные части удалены. Готовые файлы останутся в папке «Загрузки»."
                    ))
                    .destructive()
                    .on_confirm(cx.listener(|this, _, _, cx| {
                        this.jobs.clear();
                        this.confirm_clear = false;
                        this.notice = Some("Очередь очищена".into());
                        cx.notify();
                    }))
                    .on_cancel(cx.listener(|this, _, _, cx| {
                        this.confirm_clear = false;
                        cx.notify();
                    }))
            });
            let content = if self.jobs.is_empty() {
                Empty::new("Очередь пуста")
                    .action(
                        "Добавить примеры",
                        cx.listener(|this, _, _, cx| {
                            this.jobs = jobs();
                            this.notice = None;
                            cx.notify();
                        }),
                    )
                    .into_any_element()
            } else {
                Scroll::new("queue")
                    .children((0..self.jobs.len()).map(|index| self.row(index, cx)))
                    .into_any_element()
            };
            let banner = if failed > 0 {
                Some(
                    Banner::new(
                        "failed",
                        format!("Не удалось скачать: {failed}. Проверьте подключение к сети."),
                    )
                    .error()
                    .action(
                        "Повторить все",
                        cx.listener(|this, _, _, cx| {
                            for job in this
                                .jobs
                                .iter_mut()
                                .filter(|job| job.state == State::Failed)
                            {
                                job.state = State::Waiting;
                            }
                            cx.notify();
                        }),
                    ),
                )
            } else {
                self.notice.clone().map(|notice| {
                    Banner::new("notice", notice).dismiss(
                        "Закрыть",
                        cx.listener(|this, _, _, cx| {
                            this.notice = None;
                            cx.notify();
                        }),
                    )
                })
            };
            Frame::new("Загрузки")
                .commands(CommandBar::new(
                    "commands",
                    vec![
                        Command::new(Icon::Pause, "Приостановить все").on_click(cx.listener(
                            |this, _, _, cx| {
                                for job in &mut this.jobs {
                                    if matches!(job.state, State::Running | State::Waiting) {
                                        job.state = State::Paused;
                                    }
                                }
                                cx.notify();
                            },
                        )),
                        Command::new(Icon::Delete, "Очистить очередь")
                            .separated()
                            .disabled(self.jobs.is_empty())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.confirm_clear = true;
                                cx.notify();
                            })),
                    ],
                ))
                .content(
                    gpui::div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .children(banner)
                        .child(content),
                )
                .status(format!("В очереди: {left}"), "")
                .dialog(dialog)
                .on_key(|event, _, cx| {
                    if event.keystroke.key == "f2" {
                        let mut profile = NativeTheme::get(cx).profile;
                        profile.mode = match profile.mode {
                            ThemeMode::System => ThemeMode::Light,
                            ThemeMode::Light => ThemeMode::Dark,
                            ThemeMode::Dark => ThemeMode::System,
                        };
                        NativeTheme::set_profile(profile, cx);
                    }
                })
        }
    }

    pub fn run() {
        gpui_platform::application().run(|cx: &mut App| {
            let stored = std::env::var("NATIVE_PROFILE")
                .unwrap_or_default()
                .replace(';', "\n");
            init(Profile::parse(&stored).unwrap_or_default(), cx);
            open_window(
                WindowSpec::new("Загрузки", 720.0, 520.0),
                cx,
                |_, cx| Queue::new(cx),
            );
        });
    }
}

#[cfg(target_os = "windows")]
fn main() {
    app::run();
}

#[cfg(not(target_os = "windows"))]
fn main() {
    eprintln!("The native-ui examples run on Windows.");
}
