//! The smallest native. component: one window with a search field, a list and a command.
//! Copy this file as `src/main.rs` of a new program and replace the data.
//!
//!   cargo run -p native-ui --features gpui --example template

#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(target_os = "windows")]
mod app {
    use gpui::{App, Context, Entity, IntoElement, Render, Window, prelude::*};
    use native_ui::gpui_kit::{
        Command, CommandBar, Frame, InputEvent, InputState, List, ListRow, TextField, WindowSpec,
        init, open_window,
    };
    use native_ui::{Icon, Profile};

    struct Component {
        search: Entity<InputState>,
        items: Vec<&'static str>,
        selected: Vec<usize>,
    }

    impl Component {
        fn new(cx: &mut Context<Self>) -> Self {
            let search = cx.new(|cx| InputState::new("Поиск", cx));
            // The field tells the view when its text changes.
            cx.subscribe(&search, |this: &mut Self, _, event: &InputEvent, cx| {
                if !matches!(event, InputEvent::Change) {
                    return;
                }
                // Rows are numbered within the filtered list, so a new filter drops the choice.
                this.selected.clear();
                cx.notify();
            })
            .detach();
            Self {
                search,
                items: vec!["Первая запись", "Вторая запись", "Третья запись"],
                selected: Vec::new(),
            }
        }
    }

    impl Render for Component {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let query = self.search.read(cx).value().to_lowercase();
            let rows = self
                .items
                .iter()
                .filter(|item| item.to_lowercase().contains(&query))
                .map(|item| ListRow::new(*item).icon(Icon::Document))
                .collect();
            Frame::new("Компонент")
                .address(TextField::new(&self.search).icon(Icon::Search))
                .commands(CommandBar::new(
                    "commands",
                    vec![Command::new(Icon::Add, "Добавить").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.items.push("Новая запись");
                            cx.notify();
                        },
                    ))],
                ))
                .content(
                    List::new("items", rows)
                        .selected(self.selected.clone())
                        .empty("Ничего не найдено")
                        .on_select(cx.listener(|this, rows: &Vec<usize>, _, cx| {
                            this.selected = rows.clone();
                            cx.notify();
                        })),
                )
                .status(format!("Записей: {}", self.items.len()), "")
        }
    }

    pub fn run() {
        gpui_platform::application().run(|cx: &mut App| {
            // The profile every native. program shares; a program reads the stored one here.
            init(Profile::DEFAULT, cx);
            open_window(
                WindowSpec::new("Компонент", 640.0, 480.0),
                cx,
                |_, cx| Component::new(cx),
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
