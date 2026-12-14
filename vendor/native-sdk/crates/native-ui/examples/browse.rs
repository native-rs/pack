//! A window with search, a list, menus and settings, built only from `native_ui::gpui_kit`.
//!
//!   cargo run -p native-ui --features gpui --example browse
//!
//! F2 switches system / light / dark, F3 shows the notes as tiles. `NATIVE_PROFILE="theme=dark;accent=green;density=compact"`
//! starts with another profile.

#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(target_os = "windows")]
mod app {
    use gpui::{App, Context, Entity, IntoElement, Render, SharedString, Window, prelude::*};
    use native_ui::gpui_kit::{
        Button, Command, CommandBar, Frame, InputEvent, InputState, List, ListRow, MenuItem,
        NativeTheme, NavItem, Navigation, SettingsGroup, SettingsPage, SettingsRow, Slider, Switch,
        TextField, WindowSpec, group, init, open_window,
    };
    use native_ui::{Accent, Density, Icon, Material, Profile, ThemeMode};

    struct Note {
        title: &'static str,
        place: &'static str,
        changed: &'static str,
    }

    const NOTES: &[Note] = &[
        Note {
            title: "Список покупок на выходные",
            place: "Личное",
            changed: "сегодня",
        },
        Note {
            title: "Протокол встречи по выпуску обновления для бухгалтерии и склада",
            place: "Работа",
            changed: "вчера",
        },
        Note {
            title: "Идеи для подарков",
            place: "Личное",
            changed: "12 дек",
        },
        Note {
            title: "Черновик письма подрядчику",
            place: "Работа",
            changed: "10 дек",
        },
        Note {
            title: "Рецепт медовика",
            place: "Личное",
            changed: "2 дек",
        },
        Note {
            title: "Заметки с конференции",
            place: "Работа",
            changed: "28 ноя",
        },
        Note {
            title: "Планы на отпуск",
            place: "Личное",
            changed: "15 ноя",
        },
        Note {
            title: "Список литературы",
            place: "Учёба",
            changed: "3 ноя",
        },
        Note {
            title: "Показания счётчиков",
            place: "Личное",
            changed: "28 окт",
        },
    ];

    #[derive(Clone, Copy, PartialEq)]
    enum Screen {
        Notes,
        Settings,
    }

    struct Browse {
        search: Entity<InputState>,
        screen: Screen,
        selected: Vec<usize>,
        tiles: bool,
        newest_first: bool,
        section: usize,
        autosave: bool,
        text_scale: f32,
        said: SharedString,
    }

    impl Browse {
        fn new(cx: &mut Context<Self>) -> Self {
            let search = cx.new(|cx| InputState::new("Поиск по заметкам", cx));
            cx.subscribe(&search, |this: &mut Self, _, event: &InputEvent, cx| {
                if !matches!(event, InputEvent::Change) {
                    return;
                }
                this.selected.clear();
                cx.notify();
            })
            .detach();
            Self {
                search,
                screen: Screen::Notes,
                selected: Vec::new(),
                tiles: false,
                newest_first: true,
                section: 0,
                autosave: true,
                text_scale: 0.5,
                said: "Готово".into(),
            }
        }

        /// The notes that match the search, in the chosen order.
        fn shown(&self, cx: &App) -> Vec<&'static Note> {
            let query = self.search.read(cx).value().to_lowercase();
            let mut notes: Vec<_> = NOTES
                .iter()
                .filter(|note| note.title.to_lowercase().contains(&query))
                .collect();
            if !self.newest_first {
                notes.reverse();
            }
            notes
        }

        fn say(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
            self.said = text.into();
            cx.notify();
        }

        fn set_profile(change: impl FnOnce(&mut Profile), cx: &mut App) {
            let mut profile = NativeTheme::get(cx).profile;
            change(&mut profile);
            NativeTheme::set_profile(profile, cx);
        }

        fn notes(&self, cx: &mut Context<Self>) -> impl IntoElement {
            let shown = self.shown(cx);
            let titles: Vec<&'static str> = shown.iter().map(|note| note.title).collect();
            let rows = shown
                .iter()
                .map(|note| {
                    ListRow::new(note.title)
                        .icon(Icon::DocumentText)
                        .subtitle(note.place)
                        .detail(note.changed)
                        .action(Icon::Pin, "Закрепить")
                })
                .collect();
            let view = cx.entity();
            List::new("notes", rows)
                .tiles(self.tiles)
                .multiple(true)
                .selected(self.selected.iter().copied())
                .empty("Ничего не найдено")
                .on_select(cx.listener(|this, rows: &Vec<usize>, _, cx| {
                    this.selected = rows.clone();
                    cx.notify();
                }))
                .on_open(cx.listener({
                    let titles = titles.clone();
                    move |this, row: &usize, _, cx| {
                        this.say(format!("Открыта: {}", titles[*row]), cx)
                    }
                }))
                .on_action(cx.listener({
                    let titles = titles.clone();
                    move |this, (row, _): &(usize, usize), _, cx| {
                        this.say(format!("Закреплена: {}", titles[*row]), cx)
                    }
                }))
                .menu(move |row| {
                    let title = titles[row];
                    let item = |label: &'static str, icon, keys: &'static str| {
                        let view = view.clone();
                        MenuItem::new(label)
                            .icon(icon)
                            .keys(keys)
                            .on_click(move |_, _, cx| {
                                view.update(cx, |this, cx| {
                                    this.say(format!("{label}: {title}"), cx)
                                })
                            })
                    };
                    vec![
                        item("Открыть", Icon::Open, "Enter"),
                        item("Переименовать", Icon::Rename, "F2"),
                        MenuItem::submenu(
                            "Переместить в",
                            vec![
                                item("Личное", Icon::Folder, ""),
                                item("Работа", Icon::Folder, ""),
                                item("Учёба", Icon::Folder, ""),
                            ],
                        )
                        .icon(Icon::FolderArrowRight),
                        MenuItem::separator(),
                        item("Удалить", Icon::Delete, "Del"),
                    ]
                })
        }

        fn settings(&self, cx: &mut Context<Self>) -> impl IntoElement {
            let profile = NativeTheme::get(cx).profile;
            let choice =
                |id: &'static str, label: &'static str, on: bool, change: fn(&mut Profile)| {
                    Button::new(id, label)
                        .selected(on)
                        .on_click(move |_, _, cx| Self::set_profile(change, cx))
                };
            let row = |buttons: Vec<Button>| group(buttons, cx);
            let page = SettingsPage::new(
                "settings",
                vec![
                    NavItem::new(Icon::PaintBrush, "Оформление"),
                    NavItem::new(Icon::Edit, "Редактор"),
                ],
                self.section,
                if self.section == 0 {
                    "Оформление"
                } else {
                    "Редактор"
                },
            )
            .on_section(cx.listener(|this, section: &usize, _, cx| {
                this.section = *section;
                cx.notify();
            }));
            if self.section == 0 {
                page.group(
                    SettingsGroup::new("Тема")
                        .row(
                            SettingsRow::new("Режим")
                                .description("«Как в Windows» следует за системной темой, пока программа работает")
                                .control(row(vec![
                                    choice("mode-system", "Как в Windows", profile.mode == ThemeMode::System, |p| p.mode = ThemeMode::System),
                                    choice("mode-light", "Светлая", profile.mode == ThemeMode::Light, |p| p.mode = ThemeMode::Light),
                                    choice("mode-dark", "Тёмная", profile.mode == ThemeMode::Dark, |p| p.mode = ThemeMode::Dark),
                                ])),
                        )
                        .row(SettingsRow::new("Акцент").control(row(vec![
                            choice("accent-graphite", "Графит", profile.accent == Accent::Graphite, |p| p.accent = Accent::Graphite),
                            choice("accent-green", "Зелёный", profile.accent == Accent::Green, |p| p.accent = Accent::Green),
                            choice("accent-orange", "Оранжевый", profile.accent == Accent::Orange, |p| p.accent = Accent::Orange),
                            choice("accent-rose", "Розовый", profile.accent == Accent::Rose, |p| p.accent = Accent::Rose),
                        ])))
                        .row(
                            SettingsRow::new("Материал окна")
                                .description("Mica доступна в Windows 11 22H2 и новее; иначе окно сплошное")
                                .control(row(vec![
                                    choice("material-mica-alt", "Mica Alt", profile.material == Material::MicaAlt, |p| p.material = Material::MicaAlt),
                                    choice("material-mica", "Mica", profile.material == Material::Mica, |p| p.material = Material::Mica),
                                    choice("material-solid", "Сплошной", profile.material == Material::Solid, |p| p.material = Material::Solid),
                                ])),
                        )
                        .row(
                            SettingsRow::new("Компактные строки")
                                .description("Больше строк на экране: меньше высота строк, меню и панели команд")
                                .control(
                                    Switch::new("compact", profile.density == Density::Compact)
                                        .labels("Вкл.", "Откл.")
                                        .on_toggle(|on, _, cx| {
                                            let density = if *on { Density::Compact } else { Density::Comfortable };
                                            Self::set_profile(|p| p.density = density, cx)
                                        }),
                                ),
                        ),
                )
            } else {
                page.group(
                    SettingsGroup::new("Сохранение и текст")
                        .row(
                            SettingsRow::new("Сохранять автоматически")
                                .icon(Icon::Save)
                                .description("Заметка записывается на диск через секунду после последнего изменения")
                                .control(
                                    Switch::new("autosave", self.autosave)
                                        .labels("Вкл.", "Откл.")
                                        .on_toggle(cx.listener(|this, on: &bool, _, cx| {
                                            this.autosave = *on;
                                            cx.notify();
                                        })),
                                ),
                        )
                        .row(
                            SettingsRow::new("Размер текста заметки")
                                .icon(Icon::TextFont)
                                .control(Slider::new("text-scale", self.text_scale).step(0.1).on_change(
                                    cx.listener(|this, value: &f32, _, cx| {
                                        this.text_scale = *value;
                                        cx.notify();
                                    }),
                                )),
                        ),
                )
            }
        }
    }

    impl Render for Browse {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let go = |screen: Screen| {
                cx.listener(move |this: &mut Self, _: &usize, _, cx| {
                    this.screen = screen;
                    cx.notify();
                })
            };
            let count = self.shown(cx).len();
            let frame = Frame::new("Заметки")
                .address(
                    TextField::new(&self.search)
                        .icon(Icon::Search)
                        .clearable("Очистить поиск"),
                )
                .sidebar(
                    Navigation::new(
                        "places",
                        vec![
                            NavItem::new(Icon::DocumentMultiple, "Все заметки")
                                .badge(NOTES.len().to_string()),
                        ],
                    )
                    .current((self.screen == Screen::Notes).then_some(0))
                    .on_select(go(Screen::Notes)),
                )
                .sidebar_footer(
                    Navigation::new("footer", vec![NavItem::new(Icon::Settings, "Настройки")])
                        .current((self.screen == Screen::Settings).then_some(0))
                        .on_select(go(Screen::Settings)),
                )
                .status(
                    self.said.clone(),
                    format!("Заметок: {count}, выбрано: {}", self.selected.len()),
                )
                .on_key({
                    let view = cx.entity();
                    move |event, _, cx| {
                        if event.keystroke.key == "f3" {
                            view.update(cx, |this, cx| {
                                this.tiles = !this.tiles;
                                cx.notify();
                            });
                        }
                        if event.keystroke.key == "f2" {
                            Self::set_profile(
                                |p| {
                                    p.mode = match p.mode {
                                        ThemeMode::System => ThemeMode::Light,
                                        ThemeMode::Light => ThemeMode::Dark,
                                        ThemeMode::Dark => ThemeMode::System,
                                    }
                                },
                                cx,
                            );
                        }
                    }
                });
            match self.screen {
                Screen::Settings => frame.content(self.settings(cx)),
                Screen::Notes => {
                    let order = |label: &'static str, newest: bool, on: bool| {
                        MenuItem::new(label).checked(on).on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.newest_first = newest;
                                this.selected.clear();
                                cx.notify();
                            },
                        ))
                    };
                    frame
                        .commands(
                            CommandBar::new(
                                "commands",
                                vec![
                                    Command::new(Icon::Add, "Создать").on_click(
                                        cx.listener(|this, _, _, cx| this.say("Новая заметка", cx)),
                                    ),
                                    Command::new(Icon::Delete, "Удалить")
                                        .separated()
                                        .disabled(self.selected.is_empty())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            let count = this.selected.len();
                                            this.selected.clear();
                                            this.say(format!("В корзину: {count}"), cx)
                                        })),
                                ],
                            )
                            .trailing(vec![
                                Command::new(Icon::Sort, "Сортировка").menu(vec![
                                    order("Сначала новые", true, self.newest_first),
                                    order("Сначала старые", false, !self.newest_first),
                                ]),
                            ]),
                        )
                        .content(self.notes(cx))
                }
            }
        }
    }

    pub fn run() {
        gpui_platform::application().run(|cx: &mut App| {
            let stored = std::env::var("NATIVE_PROFILE")
                .unwrap_or_default()
                .replace(';', "\n");
            init(Profile::parse(&stored).unwrap_or_default(), cx);
            open_window(
                WindowSpec::new("Заметки", 920.0, 620.0),
                cx,
                |_, cx| Browse::new(cx),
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
