use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::{card, muted, page_header};
use crate::model::{Todo, Timestamp, to_local};
use crate::store::{Store, end_of_today, start_of_today, store};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Filter {
    Today,
    All,
    Done,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Due {
    None,
    Today,
    Tomorrow,
    NextWeek,
}

impl Due {
    fn next(self) -> Self {
        match self {
            Due::None => Due::Today,
            Due::Today => Due::Tomorrow,
            Due::Tomorrow => Due::NextWeek,
            Due::NextWeek => Due::None,
        }
    }
    fn label(self) -> &'static str {
        match self {
            Due::None => "No due date",
            Due::Today => "Due today",
            Due::Tomorrow => "Due tomorrow",
            Due::NextWeek => "Due in a week",
        }
    }
    /// End of the chosen day.
    fn timestamp(self) -> Option<Timestamp> {
        let days = match self {
            Due::None => return None,
            Due::Today => 0,
            Due::Tomorrow => 1,
            Due::NextWeek => 7,
        };
        Some(end_of_today() + days * 86_400)
    }
}

fn priority_label(p: i64) -> &'static str {
    match p {
        3 => "High",
        2 => "Medium",
        1 => "Low",
        _ => "No priority",
    }
}

pub struct TodosView {
    store: Entity<Store>,
    input: Entity<InputState>,
    priority: i64,
    due: Due,
    filter: Filter,
    editing: Option<(String, Entity<InputState>)>,
    go_pomodoro: Box<dyn Fn(&mut Window, &mut App)>,
    _subs: Vec<Subscription>,
}

impl TodosView {
    pub fn new(go_pomodoro: Box<dyn Fn(&mut Window, &mut App)>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let store = store(cx);
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("What needs to be done?  (Enter to add)"));
        let subs = vec![
            cx.observe(&store, |_, _, cx| cx.notify()),
            cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = ev {
                    this.add(window, cx);
                }
            }),
        ];
        Self {
            store,
            input,
            priority: 0,
            due: Due::None,
            filter: Filter::Today,
            editing: None,
            go_pomodoro,
            _subs: subs,
        }
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title = self.input.read(cx).value().to_string();
        if title.trim().is_empty() {
            return;
        }
        let (priority, due) = (self.priority, self.due.timestamp());
        self.store.update(cx, |s, cx| s.add_todo(&title, priority, due, cx));
        self.input.update(cx, |i, cx| i.set_value("", window, cx));
        self.priority = 0;
        self.due = Due::None;
        cx.notify();
    }

    fn start_edit(&mut self, todo: &Todo, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| InputState::new(window, cx).default_value(todo.title.clone()));
        let id = todo.id.clone();
        let sub = cx.subscribe_in(&input, window, move |this, input, ev: &InputEvent, _, cx| match ev {
            InputEvent::PressEnter { .. } | InputEvent::Blur => {
                let title = input.read(cx).value().trim().to_string();
                if !title.is_empty() {
                    this.store.update(cx, |s, cx| s.update_todo(&id, cx, |t| t.title = title));
                }
                this.editing = None;
                cx.notify();
            }
            _ => {}
        });
        self._subs.push(sub);
        input.update(cx, |i, cx| i.focus(window, cx));
        self.editing = Some((todo.id.clone(), input));
        cx.notify();
    }

    fn visible(&self, cx: &App) -> Vec<Todo> {
        let end = end_of_today();
        self.store
            .read(cx)
            .todos
            .iter()
            .filter(|t| match self.filter {
                Filter::Today => !t.is_done() && t.due_at.is_some_and(|d| d <= end),
                Filter::All => !t.is_done(),
                Filter::Done => t.is_done(),
            })
            .cloned()
            .collect()
    }

    fn render_add_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        card(cx)
            .child(Input::new(&self.input).id("new-todo"))
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("prio")
                            .small()
                            .outline()
                            .icon(IconName::Flag)
                            .label(priority_label(self.priority))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.priority = (this.priority + 1) % 4;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("due")
                            .small()
                            .outline()
                            .icon(IconName::Calendar)
                            .label(self.due.label())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.due = this.due.next();
                                cx.notify();
                            })),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("add")
                            .small()
                            .primary()
                            .icon(IconName::Plus)
                            .label("Add")
                            .on_click(cx.listener(|this, _, window, cx| this.add(window, cx))),
                    ),
            )
    }

    fn render_filters(&self, counts: [usize; 3], cx: &mut Context<Self>) -> impl IntoElement {
        let mut row = h_flex().gap_1().py_3();
        for (i, (f, name)) in [(Filter::Today, "Today"), (Filter::All, "All open"), (Filter::Done, "Completed")]
            .into_iter()
            .enumerate()
        {
            let label = format!("{name} ({})", counts[i]);
            let btn = Button::new(name).small().label(label).on_click(cx.listener(move |this, _, _, cx| {
                this.filter = f;
                cx.notify();
            }));
            row = row.child(if self.filter == f { btn.primary() } else { btn.ghost() });
        }
        row
    }

    fn render_row(&self, t: &Todo, is_active_focus: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let id = t.id.clone();
        let done = t.is_done();

        let title: AnyElement = match &self.editing {
            Some((eid, input)) if *eid == t.id => Input::new(input).small().into_any_element(),
            _ => {
                let todo = t.clone();
                div()
                    .id(SharedString::from(format!("title-{}", t.id)))
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .when(done, |d| d.line_through().text_color(theme.muted_foreground))
                    .child(t.title.clone())
                    .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                        if ev.click_count() >= 2 {
                            this.start_edit(&todo, window, cx);
                        }
                    }))
                    .into_any_element()
            }
        };

        let mut meta = h_flex().gap_2().flex_shrink_0();
        if t.priority > 0 {
            let tag = match t.priority {
                3 => Tag::danger(),
                2 => Tag::warning(),
                _ => Tag::secondary(),
            };
            meta = meta.child(tag.small().child(priority_label(t.priority)));
        }
        if let Some(due) = t.due_at {
            let overdue = !done && due < start_of_today();
            let text = if due <= end_of_today() && due >= start_of_today() {
                "Today".to_string()
            } else {
                to_local(due).format("%d %b").to_string()
            };
            meta = meta.child(
                div()
                    .text_xs()
                    .text_color(if overdue { theme.danger } else { theme.muted_foreground })
                    .child(if overdue { format!("Overdue · {text}") } else { text }),
            );
        }
        if t.pomodoros_done > 0 {
            meta = meta.child(div().text_xs().child(format!("🍅 {}", t.pomodoros_done)));
        }

        let (id_check, id_focus, id_del, id_edit) = (id.clone(), id.clone(), id.clone(), t.clone());
        h_flex()
            .id(SharedString::from(format!("row-{}", t.id)))
            .gap_3()
            .px_3()
            .py_2()
            .rounded_md()
            .when(is_active_focus, |d| d.bg(theme.accent))
            .hover(|d| d.bg(theme.muted))
            .child(
                Checkbox::new(SharedString::from(format!("chk-{}", t.id)))
                    .checked(done)
                    .on_click(cx.listener(move |this, _: &bool, _, cx| {
                        this.store.update(cx, |s, cx| s.toggle_todo(&id_check, cx));
                    })),
            )
            .child(title)
            .child(meta)
            .when(!done, |d| {
                d.child(
                    Button::new(SharedString::from(format!("focus-{}", t.id)))
                        .xsmall()
                        .ghost()
                        .icon(IconName::Play)
                        .tooltip("Start a Pomodoro on this task")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let id = id_focus.clone();
                            this.store.update(cx, |s, cx| s.focus_on(Some(id), cx));
                            (this.go_pomodoro)(window, cx);
                        })),
                )
            })
            .child(
                Button::new(SharedString::from(format!("edit-{}", t.id)))
                    .xsmall()
                    .ghost()
                    .icon(IconName::Pencil)
                    .tooltip("Rename (or double-click the title)")
                    .on_click(cx.listener(move |this, _, window, cx| this.start_edit(&id_edit, window, cx))),
            )
            .child(
                Button::new(SharedString::from(format!("del-{}", t.id)))
                    .xsmall()
                    .ghost()
                    .icon(IconName::Trash)
                    .tooltip("Delete")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.store.update(cx, |s, cx| s.delete_todo(&id_del, cx));
                    })),
            )
    }
}

impl Render for TodosView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let end = end_of_today();
        let (counts, active_focus) = {
            let s = self.store.read(cx);
            let today = s.todos.iter().filter(|t| !t.is_done() && t.due_at.is_some_and(|d| d <= end)).count();
            let open = s.todos.iter().filter(|t| !t.is_done()).count();
            ([today, open, s.todos.len() - open], s.pomodoro.todo_id.clone())
        };
        let items = self.visible(cx);
        let subtitle = Some(format!("{} open · {} due today or overdue", counts[1], counts[0]));

        let mut list = v_flex().gap_1();
        if items.is_empty() {
            list = list.child(
                div().py_8().flex().justify_center().child(muted(
                    match self.filter {
                        Filter::Today => "Nothing due today. Pick something from \"All open\" or add a task.",
                        Filter::All => "No open tasks. Enjoy the calm!",
                        Filter::Done => "No completed tasks yet.",
                    },
                    cx,
                )),
            );
        }
        for t in &items {
            let active = active_focus.as_deref() == Some(t.id.as_str());
            list = list.child(self.render_row(t, active, cx));
        }

        v_flex()
            .size_full()
            .p_6()
            .child(page_header("Todos", subtitle, cx))
            .child(self.render_add_bar(cx))
            .child(self.render_filters(counts, cx))
            .child(div().id("todo-list").flex_1().min_h_0().overflow_y_scroll().child(list))
    }
}
