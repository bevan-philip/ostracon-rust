//! Everything drawn above the list: the task overview, dialogs, settings and the toast.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::button::{Button, ButtonCustomVariant, ButtonGroup, ButtonVariants as _};
use gpui_kit::component::input::{Input, Textarea, TextareaState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::text::TextView;
use gpui_kit::component::{Disableable as _, Icon, Selectable as _, Sizable as _, Size};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use jiff::ZonedDateTime;
use ostracon_core::backup::Backup;
use ostracon_core::settings::{Appearance, Scheme};
use ostracon_core::{ProjectColor, TaskId};

use super::actions::{Confirm, Escape, NewSubtask};
use super::quick_add::QuickAddInput;
use super::theme::{self, Palette, TASK_TEXT};
use super::workspace::{OverviewPicker, Panel, Workspace};
use crate::format;
use crate::state::{AppState, Composer, Dialog, Undo};

/// The backdrop's padding above a modal card.
const MODAL_TOP: f32 = 72.;
/// Between the overview's checkbox and its name.
const OVERVIEW_CHECK_GAP: f32 = 6.;
/// The overview's name input's own left padding, so its text lines up with what's below.
const OVERVIEW_INPUT_PAD: f32 = 8.;
/// The overview's description's line height and its padding above and below, outside the editor as inside, so
/// it doesn't shift when editing starts.
pub const DESCRIPTION_LINE: f32 = 20.;
pub const DESCRIPTION_PAD_Y: f32 = 2.;
/// The most rows the overview editor's description grows to before it scrolls.
pub const DESCRIPTION_MAX_ROWS: usize = 12;
/// Above and below the name and description inside the overview's editor.
const OVERVIEW_EDITOR_PAD_Y: f32 = 6.;

impl Workspace {
    /// The modal layer, if anything is open, topmost first.
    pub fn render_modal(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let palette = theme::palette(cx);
        let (content, context) = match (&self.panel, &self.state.dialog) {
            (Panel::ConfirmRestore(path), _) => (
                self.render_confirm_restore(path.clone(), &palette, cx),
                "Dialog",
            ),
            (Panel::Settings, _) => (self.render_settings(&palette, cx), "Settings"),
            (_, Dialog::ConfirmDeleteTasks(ids)) => (
                self.render_confirm_delete_tasks(ids.clone(), &palette, cx),
                "Dialog",
            ),
            (_, Dialog::ConfirmDeleteProject(id)) => {
                let name = self
                    .state
                    .project_by_id(*id)
                    .map(|p| p.name.clone())
                    .unwrap_or_default();
                let count = self
                    .state
                    .tasks()
                    .iter()
                    .filter(|t| t.project_id == *id)
                    .count();
                (
                    self.render_confirm_delete_project(name, count, &palette, cx),
                    "Dialog",
                )
            }
            (_, Dialog::ConfirmDiscard(_)) => (
                self.confirm_card(
                    "Discard unsaved changes?".into(),
                    "Your unsaved changes will be discarded.".into(),
                    "Discard",
                    &palette,
                    cx,
                ),
                "Dialog",
            ),
            (_, Dialog::ProjectEditor(_)) => (self.render_project_editor(&palette, cx), "Dialog"),
            (_, Dialog::None) if self.overview.is_some() => {
                (self.render_overview(&palette, window, cx)?, "Overview")
            }
            _ => return None,
        };
        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .justify_center()
                .items_start()
                .pt(px(MODAL_TOP))
                .bg(palette.backdrop)
                .key_context(format!("Modal {context}").as_str())
                .track_focus(&self.modal_focus)
                .occlude()
                // A click on the backdrop closes the top layer, as Esc does, except that it closes the overview
                // even while it is being edited, asking first about unsaved changes. It calls the handlers rather
                // than dispatching the action, which would need focus to be inside the modal.
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        let overview_on_top = this.panel == Panel::None
                            && this.state.dialog == Dialog::None
                            && this
                                .overview
                                .as_ref()
                                .is_some_and(|o| matches!(o.picker, OverviewPicker::Closed));
                        if overview_on_top {
                            this.leave_overview(None, window, cx);
                        } else {
                            this.escape(&Escape, window, cx);
                        }
                    }),
                )
                .child(content)
                .into_any_element(),
        )
    }

    fn card(palette: &Palette, width: f32) -> Div {
        div()
            .flex()
            .flex_col()
            .w(px(width))
            .max_h(relative(0.85))
            .rounded_xl()
            .border_1()
            .border_color(palette.card_border)
            .bg(palette.card)
            .shadow_2xl()
            .text_color(palette.text)
            // Clicks inside the card don't reach the backdrop.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
    }

    fn render_overview(
        &mut self,
        palette: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let overview = self.overview.as_ref()?;
        let task = self.state.task(overview.task)?.clone();
        let now = ZonedDateTime::now();
        let project = self.state.project_by_id(task.project_id).cloned();
        // A sub-task names its parent above its own name, as Todoist does, and opens it on a click.
        let parent = task.parent_id.and_then(|pid| {
            let parent = self.state.task(pid)?;
            let open = self
                .state
                .subtasks(pid)
                .iter()
                .filter(|t| !t.is_completed())
                .count();
            Some((pid, parent.name.clone(), parent.is_completed(), open))
        });
        let subtasks: Vec<_> = self.state.subtasks(task.id).into_iter().cloned().collect();
        self.subtask_descriptions.get_mut().start_frame();
        let editor = overview
            .editor
            .as_ref()
            .map(|e| (e.name.clone(), e.description.clone()));
        let suggestions = editor
            .as_ref()
            .and_then(|(name, _)| name.update(cx, |name, cx| name.render_suggestions(palette, cx)));
        let (date_picker, reminder_editor) = match &overview.picker {
            OverviewPicker::Closed => (None, None),
            OverviewPicker::Date(p) => (Some(p.clone().into_any_element()), None),
            OverviewPicker::Reminders(e) => (None, Some(e.clone().into_any_element())),
        };
        let id = task.id;
        let completed = task.is_completed();
        let subtask_composer = self
            .composer
            .clone()
            .filter(|_| self.state.composer == Composer::AddingInOverview { parent: id });

        let entity = cx.entity();
        let projects = self.state.projects().to_vec();
        let due_label = task.due.map(|d| {
            (
                format::due_label(d, &now),
                palette.urgency(format::urgency(d, &now)),
            )
        });
        let reminders: Vec<String> = task
            .reminders
            .iter()
            .map(|r| format::reminder_label(*r, &now))
            .collect();

        // Todoist's measurements: the name's text, the description icon, the sub-tasks and the divider all
        // start at the same inset.
        let text_inset = px(theme::CHECKBOX + OVERVIEW_CHECK_GAP + OVERVIEW_INPUT_PAD);
        let open_subtasks = subtasks.iter().filter(|t| !t.is_completed()).count();
        let add_subtask = match subtask_composer {
            // The full composer, as for adding a task in the list.
            Some(composer) => div()
                .ml(text_inset - px(4.))
                .py_2()
                .child(composer)
                .into_any_element(),
            None => div()
                .id("overview-add-subtask")
                .flex()
                .items_center()
                .gap_2p5()
                .ml(text_inset)
                .py_2()
                .cursor_pointer()
                .text_size(px(14.))
                .text_color(palette.muted)
                .hover(|d| d.text_color(palette.accent))
                .child(Icon::new(Lucide::Plus).small().text_color(palette.accent))
                .child("Add sub-task")
                .on_click(
                    cx.listener(|this, _, window, cx| this.new_subtask(&NewSubtask, window, cx)),
                )
                .test_support()
                .into_any_element(),
        };
        let main = div()
            .id("overview-main")
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .overflow_y_scroll()
            .gap_1()
            .pl(px(18.))
            .pr_4()
            .pt_4()
            .pb_4()
            .when_some(parent, |d, (pid, name, done, open)| {
                d.child(
                    div().flex().pb_2().child(
                        div()
                            .id("overview-parent")
                            .flex()
                            .items_center()
                            .gap_2()
                            .min_w_0()
                            .px_2p5()
                            .py_1()
                            .rounded_md()
                            .border_1()
                            .border_color(palette.card_border)
                            .cursor_pointer()
                            .hover(|d| d.bg(palette.row_hover))
                            .text_size(px(13.))
                            .text_color(palette.muted)
                            .child(
                                div()
                                    .size(px(12.))
                                    .flex_none()
                                    .rounded_full()
                                    .border(px(1.5))
                                    .border_color(palette.muted)
                                    .when(done, |d| d.bg(palette.faint)),
                            )
                            .child(div().min_w_0().truncate().child(name))
                            .child(div().w_px().h(px(14.)).bg(palette.hairline))
                            .child(Icon::new(Lucide::GitBranch).xsmall())
                            .child(open.to_string())
                            .child(Icon::new(Lucide::ChevronRight).xsmall())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.leave_overview(Some(pid), window, cx)
                            }))
                            .test_support(),
                    ),
                )
            })
            .child(
                div()
                    .flex()
                    .gap(px(OVERVIEW_CHECK_GAP))
                    .items_start()
                    .child(
                        div()
                            .id("overview-check")
                            // Level with the name's first line, which the editor's frame moves down.
                            .mt(px(if editor.is_some() {
                                5. + OVERVIEW_EDITOR_PAD_Y + 1.
                            } else {
                                5.
                            }))
                            .size(px(theme::CHECKBOX))
                            .flex_none()
                            .rounded_full()
                            .border(px(1.5))
                            .border_color(palette.muted)
                            .when(completed, |d| d.bg(palette.faint))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.act(window, cx, |s| s.toggle_completed_of(&[id]))
                            })),
                    )
                    .child(match editor {
                        Some((name, description)) => self.render_overview_editor(
                            name,
                            description,
                            suggestions,
                            palette,
                            window,
                            cx,
                        ),
                        None => div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .id("overview-name")
                                    .debug_selector(|| "overview-name".into())
                                    .px(px(OVERVIEW_INPUT_PAD))
                                    .cursor_text()
                                    .text_size(px(20.))
                                    .line_height(px(28.))
                                    .font_weight(FontWeight::BOLD)
                                    .child(task.name.clone())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.edit_overview(false, window, cx)
                                    }))
                                    .test_support(),
                            )
                            .child(
                                div()
                                    .id("overview-description")
                                    .relative()
                                    .debug_selector(|| "overview-description".into())
                                    .flex()
                                    .items_start()
                                    .gap_2()
                                    .px(px(OVERVIEW_INPUT_PAD))
                                    .py(px(DESCRIPTION_PAD_Y))
                                    .cursor_text()
                                    .text_size(px(14.))
                                    .line_height(px(DESCRIPTION_LINE))
                                    // As in Todoist, the icon marks only the empty placeholder; a
                                    // description starts where the name does.
                                    .when(task.description.is_empty(), |d| {
                                        d.child(
                                            Icon::new(Lucide::TextAlignStart)
                                                .small()
                                                .mt(px(3.))
                                                .text_color(palette.faint),
                                        )
                                        .child(div().text_color(palette.faint).child("Description"))
                                    })
                                    .when(!task.description.is_empty(), |d| {
                                        d.child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_color(palette.muted)
                                                .debug_selector(|| {
                                                    "overview-description-text".into()
                                                })
                                                // Not selectable, so a click opens the editor, as in
                                                // Todoist; a link still opens.
                                                .child(
                                                    TextView::markdown(
                                                        "overview-description-markdown",
                                                        task.description.clone(),
                                                    )
                                                    .selectable(false),
                                                ),
                                        )
                                    })
                                    .child({
                                        let height = overview.description_height.clone();
                                        canvas(
                                            move |bounds, _, _| height.set(bounds.size.height),
                                            |_, _, _, _| {},
                                        )
                                        .absolute()
                                        .size_full()
                                    })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.edit_overview(true, window, cx)
                                    }))
                                    .test_support(),
                            )
                            .into_any_element(),
                    }),
            )
            .child(div().h(px(20.)))
            .when(!subtasks.is_empty(), |d| {
                d.child(
                    div()
                        .ml(text_inset)
                        .pb_1()
                        .border_b_1()
                        .border_color(palette.hairline)
                        .text_size(px(14.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(format!(
                            "Sub-tasks {}/{}",
                            subtasks.len() - open_subtasks,
                            subtasks.len()
                        )),
                )
            })
            .children(subtasks.into_iter().map(|sub| {
                let sid = sub.id;
                let done = sub.is_completed();
                let description = self.subtask_descriptions.borrow_mut().preview(
                    sid,
                    &sub.description,
                    "subtask-description-ellipsis",
                    palette,
                    cx,
                );
                div()
                    .id(("subtask", sid.0 as usize))
                    .flex()
                    .items_start()
                    .gap_2p5()
                    .ml(text_inset)
                    .py_2()
                    .border_b_1()
                    .border_color(palette.hairline)
                    .cursor_pointer()
                    .hover(|d| d.bg(palette.row_hover))
                    .child(
                        div()
                            .id(("subtask-check", sid.0 as usize))
                            // Level with the name's line.
                            .mt(px(2.))
                            .size(px(16.))
                            .flex_none()
                            .rounded_full()
                            .border(px(1.5))
                            .border_color(palette.muted)
                            .when(done, |d| d.bg(palette.faint))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.act(window, cx, |s| s.toggle_completed_of(&[sid]));
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_size(px(TASK_TEXT - 1.))
                                    .line_height(px(20.))
                                    .text_color(if done { palette.faint } else { palette.text })
                                    .when(done, |d| d.line_through())
                                    .child(sub.name.clone()),
                            )
                            .children(description),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.leave_overview(Some(sid), window, cx)
                    }))
            }))
            .child(add_subtask);

        let side_label = |label: &'static str| {
            div()
                .text_size(px(13.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(palette.muted)
                .debug_selector(move || format!("overview-label-{label}"))
                .child(label)
        };
        // A section of the side panel: its label with an optional button on the right, then its values, divided
        // from the next. Values keep to the left: stretched across the panel, a button centres its content, and
        // wrappers such as a dropdown menu's would stretch even when the button itself doesn't.
        let section = |label: &'static str, add: Option<Button>| {
            div()
                .flex()
                .flex_col()
                .items_start()
                .gap_1()
                .py(px(10.))
                .border_b_1()
                .border_color(palette.hairline)
                .child(
                    div()
                        .flex()
                        .self_stretch()
                        .items_center()
                        .justify_between()
                        .h(px(24.))
                        .child(side_label(label))
                        .children(add),
                )
        };
        let add_button = |id: &'static str, tooltip: &'static str| {
            Button::new(id)
                .ghost()
                .small()
                .icon(Icon::new(Lucide::Plus))
                .tooltip(tooltip)
        };

        let project_icon = || match &project {
            Some(p) if !p.is_inbox => {
                Icon::new(Lucide::Hash).text_color(theme::project_color(p.color))
            }
            _ => Icon::new(Lucide::Inbox),
        };
        let header_icon = project_icon();
        let project_value = side_value(
            Button::new("overview-project"),
            project_icon(),
            project
                .as_ref()
                .map_or("Inbox".to_owned(), |p| p.name.clone()),
        )
        .dropdown_menu(move |mut menu, _, _| {
            for p in &projects {
                let (pid, entity) = (p.id, entity.clone());
                menu = menu.item(PopupMenuItem::new(p.name.clone()).on_click(
                    move |_, window, cx| {
                        entity.update(cx, |this, cx| {
                            this.act(window, cx, |s| {
                                s.move_task_to(id, pid);
                            })
                        });
                    },
                ));
            }
            menu
        });

        let open_date =
            cx.listener(|this, _, window, cx| this.open_overview_picker(true, window, cx));
        let open_reminders = || {
            cx.listener(|this, _: &ClickEvent, window, cx| {
                this.open_overview_picker(false, window, cx)
            })
        };
        let date_section = match due_label {
            None => section(
                "Date",
                Some(add_button("overview-date", "Add date").on_click(open_date)),
            ),
            Some((label, color)) => section("Date", None).child(
                div()
                    .flex()
                    .self_stretch()
                    .items_center()
                    .justify_between()
                    .child(
                        side_value(
                            Button::new("overview-date"),
                            Icon::new(Lucide::Calendar).text_color(color),
                            label,
                        )
                        .text_color(color)
                        .on_click(open_date),
                    )
                    .child(
                        Button::new("overview-date-clear")
                            .custom(
                                ButtonCustomVariant::new(cx)
                                    .color(transparent_black())
                                    .foreground(palette.muted)
                                    .hover(palette.overdue.opacity(0.15))
                                    .active(palette.overdue.opacity(0.25)),
                            )
                            .small()
                            .icon(Icon::new(Lucide::X))
                            .tooltip("Remove date")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.close_overview_picker(window, cx);
                                this.act(window, cx, |s| s.set_due_of_only(id, None));
                            })),
                    ),
            ),
        };
        let reminders_section = section(
            "Reminders",
            Some(add_button("overview-reminders", "Edit reminders").on_click(open_reminders())),
        )
        .children(reminders.into_iter().enumerate().map(|(i, r)| {
            side_value(
                Button::new(("overview-reminder", i)),
                Icon::new(Lucide::Bell),
                r,
            )
            .on_click(open_reminders())
        }));

        let side = div()
            .flex()
            .flex_col()
            .w(px(260.))
            .flex_none()
            .px_6()
            .pt_2()
            .bg(palette.sidebar)
            .child(section("Project", None).child(project_value))
            .child(with_picker(date_section, date_picker, palette))
            .child(with_picker(reminders_section, reminder_editor, palette));

        let can_step_back = self.state.overview_neighbour(-1).is_some();
        let can_step_on = self.state.overview_neighbour(1).is_some();
        Some(
            Self::card(palette, 864.)
                // Todoist's overview fills the window's height, less the backdrop's top padding and a margin.
                .h(window.viewport_size().height - px(MODAL_TOP + 40.))
                .max_h_full()
                .overflow_hidden()
                .bg(palette.page)
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_between()
                        .h(px(48.))
                        .pl(px(18.))
                        .pr_3()
                        .border_b_1()
                        .border_color(palette.hairline)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .text_size(px(14.))
                                .font_weight(FontWeight::MEDIUM)
                                .child(header_icon.small())
                                .child(project.as_ref().map_or(String::new(), |p| p.name.clone())),
                        )
                        .child(
                            div()
                                .flex()
                                .gap_1()
                                .child(
                                    Button::new("overview-prev")
                                        .ghost()
                                        .small()
                                        .icon(Icon::new(Lucide::ChevronUp))
                                        .disabled(!can_step_back)
                                        .tooltip("Previous task (↑)")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.step(-1, window, cx)
                                        })),
                                )
                                .child(
                                    Button::new("overview-next")
                                        .ghost()
                                        .small()
                                        .icon(Icon::new(Lucide::ChevronDown))
                                        .disabled(!can_step_on)
                                        .tooltip("Next task (↓)")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.step(1, window, cx)
                                        })),
                                )
                                .child(
                                    Button::new("overview-more")
                                        .ghost()
                                        .small()
                                        .icon(Icon::new(Lucide::Ellipsis))
                                        .tooltip("More actions")
                                        .dropdown_menu({
                                            let entity = cx.entity();
                                            move |menu, _, _| {
                                                let entity = entity.clone();
                                                menu.item(
                                                    PopupMenuItem::new("Delete task…")
                                                        .icon(Icon::new(Lucide::Trash))
                                                        .on_click(move |_, window, cx| {
                                                            entity.update(cx, |this, cx| {
                                                                this.act(window, cx, |s| {
                                                                    s.request_delete(Some(id))
                                                                })
                                                            });
                                                        }),
                                                )
                                            }
                                        }),
                                )
                                .child(
                                    Button::new("overview-close")
                                        .ghost()
                                        .small()
                                        .icon(Icon::new(Lucide::X))
                                        .tooltip("Close (Esc)")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.leave_overview(None, window, cx)
                                        })),
                                ),
                        ),
                )
                .child(div().flex().flex_1().min_h_0().child(main).child(side))
                .into_any_element(),
        )
    }

    /// The overview's name and description open for editing, framed as in Todoist, with Cancel and Save below.
    fn render_overview_editor(
        &self,
        name: Entity<QuickAddInput>,
        description: Entity<TextareaState>,
        suggestions: Option<AnyElement>,
        palette: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let can_save = self.can_save_overview(cx);
        let empty = description.read(cx).value().is_empty();
        // The description opened as many rows tall as it was outside the editor. Once it has been laid out it
        // knows its own height, so it can shrink to fit again.
        let opening = self
            .overview
            .as_ref()
            .and_then(|o| o.editor.as_ref())
            .is_some_and(|e| !e.description_sized);
        if opening {
            cx.on_next_frame(window, |this, _, cx| {
                if let Some(editor) = this.overview.as_mut().and_then(|o| o.editor.as_mut()) {
                    editor.description_sized = true;
                    editor
                        .description
                        .update(cx, |d, cx| d.set_auto_grow(1, DESCRIPTION_MAX_ROWS, cx));
                }
            });
        }
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .flex_col()
                    // With the border, the name's text stays where it was before editing.
                    .px(px(OVERVIEW_INPUT_PAD - 1.))
                    .py(px(OVERVIEW_EDITOR_PAD_Y))
                    .rounded_lg()
                    .border_1()
                    .border_color(palette.card_border)
                    .child(
                        div()
                            .font_weight(FontWeight::BOLD)
                            .debug_selector(|| "overview-editor-name".into())
                            .child(name),
                    )
                    .when_some(suggestions, |d, s| {
                        d.child(
                            div()
                                .h_0()
                                .child(deferred(anchored().child(s)).with_priority(2)),
                        )
                    })
                    // As outside the editor, the icon marks only an empty description, and a description
                    // starts where the name does.
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .gap_2()
                            .when(empty, |d| {
                                d.child(
                                    div()
                                        .flex_none()
                                        .mt(px(5.))
                                        .debug_selector(|| "overview-editor-icon".into())
                                        .child(
                                            Icon::new(Lucide::TextAlignStart)
                                                .small()
                                                .text_color(palette.faint),
                                        ),
                                )
                            })
                            .child(
                                // A multi-line input pads its text inside, whatever its own padding says.
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    // Wrapping at the same width as outside the editor, too.
                                    .mx(-Size::Small.input_px())
                                    .debug_selector(|| "overview-editor-description".into())
                                    .child(
                                        Textarea::new(&description)
                                            .appearance(false)
                                            .small()
                                            .text_size(px(14.))
                                            .text_color(palette.muted),
                                    ),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("overview-cancel")
                            .small()
                            .label("Cancel")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.act(window, cx, AppState::cancel_editing_overview)
                            })),
                    )
                    .child(
                        Button::new("overview-save")
                            .small()
                            .primary()
                            .label("Save")
                            .disabled(!can_save)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.save_overview(window, cx)),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn render_confirm_delete_tasks(
        &self,
        ids: Vec<TaskId>,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let title = match ids.as_slice() {
            [one] => format!(
                "Delete \"{}\"?",
                self.state
                    .task(*one)
                    .map(|t| t.name.clone())
                    .unwrap_or_default()
            ),
            many => format!("Delete {} tasks?", many.len()),
        };
        let subtasks = self
            .state
            .tasks()
            .iter()
            .filter(|t| self.state.ancestors(t.id).iter().any(|a| ids.contains(a)))
            .count();
        let detail = match subtasks {
            0 => "This can't be undone.".to_owned(),
            1 => "Its sub-task will be deleted too. This can't be undone.".to_owned(),
            n => format!("Their {n} sub-tasks will be deleted too. This can't be undone."),
        };
        self.confirm_card(title, detail, "Delete", palette, cx)
    }

    fn render_confirm_delete_project(
        &self,
        name: String,
        count: usize,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let detail = match count {
            0 => "This can't be undone.".to_owned(),
            1 => "Its task will be deleted too. This can't be undone.".to_owned(),
            n => format!("Its {n} tasks will be deleted too. This can't be undone."),
        };
        self.confirm_card(
            format!("Delete \"{name}\"?"),
            detail,
            "Delete project",
            palette,
            cx,
        )
    }

    fn render_confirm_restore(
        &self,
        path: std::path::PathBuf,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let name = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.confirm_card(
            format!("Restore \"{name}\"?"),
            "Your current projects and tasks are replaced with the backup's. They are saved first, as \"Ostracon before restore …\", so you can go back.".into(),
            "Restore",
            palette,
            cx,
        )
    }

    fn confirm_card(
        &self,
        title: String,
        detail: String,
        action: &'static str,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        Self::card(palette, 420.)
            .p_5()
            .gap_2()
            .child(
                div()
                    .text_size(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
            .child(
                div()
                    .text_size(px(13.5))
                    .text_color(palette.muted)
                    .child(detail),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .mt_3()
                    .child(
                        Button::new("dialog-cancel")
                            .small()
                            .label("Cancel")
                            .on_click(
                                cx.listener(|this, _, window, cx| this.escape(&Escape, window, cx)),
                            ),
                    )
                    .child(
                        Button::new("dialog-confirm")
                            .small()
                            .danger()
                            .label(action)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.confirm(&Confirm, window, cx)
                            })),
                    ),
            )
            .into_any_element()
    }

    fn render_project_editor(&mut self, palette: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let editing = matches!(&self.state.dialog, Dialog::ProjectEditor(d) if d.project.is_some());
        let swatches = ProjectColor::ALL.into_iter().map(|color| {
            let chosen = color == self.project_color;
            div()
                .id(color.key())
                .size(px(26.))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(theme::project_color(color))
                .cursor_pointer()
                .when(chosen, |d| d.border_2().border_color(palette.text))
                .tooltip(move |window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(color.display_name())
                        .build(window, cx)
                })
                .when(chosen, |d| {
                    d.child(
                        Icon::new(Lucide::Check)
                            .xsmall()
                            .text_color(gpui_kit::white()),
                    )
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.project_color = color;
                    cx.notify();
                }))
        });
        Self::card(palette, 440.)
            .p_5()
            .gap_3()
            .child(
                div()
                    .text_size(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(if editing {
                        "Edit project"
                    } else {
                        "Add project"
                    }),
            )
            .when_some(self.project_name.clone(), |d, input| {
                d.child(Input::new(&input))
            })
            .child(
                div()
                    .text_size(px(12.5))
                    .text_color(palette.muted)
                    .child(format!("Colour: {}", self.project_color.display_name())),
            )
            .child(div().flex().flex_wrap().gap_2().children(swatches))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .mt_2()
                    .child(
                        Button::new("project-cancel")
                            .small()
                            .label("Cancel")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.act(window, cx, |s| s.cancel_dialog())
                            })),
                    )
                    .child(
                        Button::new("project-save")
                            .small()
                            .primary()
                            .label(if editing { "Save" } else { "Add" })
                            .on_click(
                                cx.listener(|this, _, window, cx| this.save_project(window, cx)),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn render_settings(&self, palette: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let backup = &self.state.backup;
        let now = ZonedDateTime::now();
        let mut body = div().flex().flex_col().gap_2();
        if !backup.available() {
            body = body.child(div().text_size(px(13.5)).text_color(palette.muted).child(
                "Backups are off because OSTRACON_DATABASE points at another database, so a test database never overwrites your real backups.",
            ));
        } else {
            let folder = backup.folder.as_ref().map(|f| f.path.display().to_string());
            let last = backup
                .policy
                .last_backup
                .map(|at| format::moment_label(at, &now));
            body = body
                .child(div().text_size(px(13.5)).text_color(palette.muted).child(
                    "Choose a folder, such as one in OneDrive, and Ostracon copies your tasks there when they change (at most once a minute) and when it quits. It keeps one file a day for the last two days. Each copy is written elsewhere first and moved in, so the sync service never sees a half-written file.",
                ))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .mt_1()
                        .child(Icon::new(Lucide::FolderOpen).small())
                        .child(div().flex_1().text_size(px(13.5)).overflow_hidden().text_ellipsis().child(folder.clone().unwrap_or_else(|| "Backups are off".into())))
                        .child(Button::new("choose-folder").small().label(if folder.is_some() { "Change…" } else { "Choose Folder…" }).on_click(cx.listener(|this, _, window, cx| this.choose_backup_folder(window, cx))))
                        .when(folder.is_some(), |d| d.child(Button::new("backups-off").small().ghost().label("Turn Off").on_click(cx.listener(|this, _, window, cx| this.act(window, cx, |s| s.set_backup_folder(None)))))),
                )
                .when(folder.is_some(), |d| {
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_size(px(13.))
                            .text_color(palette.muted)
                            .child(last.map_or("No backup yet".to_owned(), |l| format!("Last backup: {l}")))
                            .child(Button::new("back-up-now").small().ghost().label("Back Up Now").on_click(cx.listener(|this, _, window, cx| this.act(window, cx, |s| s.back_up_now())))),
                    )
                })
                .when_some(backup.error.clone(), |d, e| d.child(div().text_size(px(13.)).text_color(palette.overdue).child(format!("The last backup failed: {e}"))));
            let restorable: Vec<Backup> = backup
                .folder
                .as_ref()
                .map(|f| f.restorable())
                .unwrap_or_default();
            if !restorable.is_empty() {
                body = body
                    .child(div().h(px(1.)).bg(palette.hairline).my_2())
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Restore from backup"),
                    )
                    .children(restorable.into_iter().enumerate().map(|(i, b)| {
                        let path = b.path.clone();
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_size(px(13.5))
                            .child(b.title())
                            .child(
                                Button::new(("restore", i))
                                    .small()
                                    .ghost()
                                    .label("Restore…")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.panel = Panel::ConfirmRestore(path.clone());
                                        cx.notify();
                                    })),
                            )
                    }));
            }
        }
        let database = self
            .state
            .database_path()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "In memory".into());
        Self::card(palette, 560.)
            .p_5()
            .gap_3()
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_size(px(18.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Settings"),
                    )
                    .child(
                        Button::new("settings-close")
                            .ghost()
                            .xsmall()
                            .icon(Icon::new(Lucide::X))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.panel = Panel::None;
                                this.sync(window, cx);
                            })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Appearance"),
                    )
                    .child(
                        ButtonGroup::new("appearance").small().outline().children(
                            [
                                (Appearance::System, "System"),
                                (Appearance::Light, "Light"),
                                (Appearance::Dark, "Dark"),
                            ]
                            .into_iter()
                            .map(|(appearance, label)| {
                                Button::new(label)
                                    .label(label)
                                    .selected(self.state.appearance == appearance)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.set_appearance(appearance, window, cx)
                                    }))
                            }),
                        ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Colours"),
                    )
                    .child(
                        ButtonGroup::new("scheme").small().outline().children(
                            [
                                (Scheme::Classic, "Classic", None),
                                (Scheme::Flexoki, "Flexoki", None),
                                (Scheme::Merino, "Merino", None),
                                (Scheme::MadoromiHaru, "Haru", Some("Madoromi, spring")),
                                (Scheme::MadoromiNatsu, "Natsu", Some("Madoromi, summer")),
                                (Scheme::MadoromiAki, "Aki", Some("Madoromi, autumn")),
                                (Scheme::MadoromiFuyu, "Fuyu", Some("Madoromi, winter")),
                            ]
                            .into_iter()
                            .map(|(scheme, label, tooltip)| {
                                Button::new(label)
                                    .label(label)
                                    .when_some(tooltip, |b, tooltip| b.tooltip(tooltip))
                                    .selected(self.state.scheme == scheme)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.set_scheme(scheme, window, cx)
                                    }))
                            }),
                        ),
                    ),
            )
            .child(div().h(px(1.)).bg(palette.hairline).my_1())
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Backups"),
            )
            .child(body)
            .child(div().h(px(1.)).bg(palette.hairline).my_1())
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(palette.faint)
                    .child(format!("Database: {database}")),
            )
            .into_any_element()
    }

    pub fn render_toast(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let palette = theme::palette(cx);
        let toast = self.state.toast.clone()?;
        let id = toast.id;
        Some(
            div()
                .absolute()
                .bottom(px(24.))
                .left(px(theme::SIDEBAR_WIDTH + 24.))
                .flex()
                .items_center()
                .gap_3()
                .pl_4()
                .pr_2()
                .py_2()
                .rounded_lg()
                .bg(palette.toast)
                .text_color(palette.toast_text)
                .text_size(px(13.5))
                .shadow_lg()
                .child(toast.message.clone())
                .when(matches!(toast.undo, Some(Undo::Reopen(_))), |d| {
                    d.child(
                        div()
                            .id("toast-undo")
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .cursor_pointer()
                            .text_color(palette.toast_action)
                            .font_weight(FontWeight::SEMIBOLD)
                            .hover(|d| d.bg(rgba(0xffffff1a)))
                            .child("Undo")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.act(window, cx, |s| s.undo_toast())
                            })),
                    )
                })
                .child(
                    div()
                        .id("toast-close")
                        .p_1()
                        .rounded_md()
                        .cursor_pointer()
                        .hover(|d| d.bg(rgba(0xffffff1a)))
                        .child(Icon::new(Lucide::X).xsmall())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.act(window, cx, |s| s.dismiss_toast(id))
                        })),
                )
                .into_any_element(),
        )
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = theme::palette(cx);
        let root = div()
            .key_context("Workspace")
            .relative()
            .flex()
            .size_full()
            .bg(palette.page)
            .text_color(palette.text)
            .font_family(theme::FONT_FAMILY);
        let root = self.with_actions(root, cx);
        let sidebar = self.render_sidebar(cx);
        let list = div()
            .key_context("TaskList")
            .track_focus(&self.list_focus)
            .flex()
            .flex_1()
            .h_full()
            .child(self.render_list(cx));
        let modal = self.render_modal(window, cx);
        let toast = self.render_toast(cx);
        root.child(sidebar)
            .child(list)
            .children(modal)
            .children(toast)
    }
}

/// A value in a section of the overview's side panel: icon and text, flush with the label above. The button's
/// own padding hangs out to the left so its hover background doesn't push the text in. `section` keeps it only as
/// wide as its content.
fn side_value(mut button: Button, icon: Icon, label: impl Into<SharedString>) -> Button {
    let id = button.interactivity().element_id.clone();
    button.ghost().small().ml(px(-8.)).h(px(28.)).child(
        div()
            .flex()
            .items_center()
            .gap_2p5()
            .text_size(px(14.))
            .when_some(id, |d, id| d.debug_selector(|| id.to_string()))
            .child(icon.small())
            .child(label.into()),
    )
}

/// `section` with the picker, if open, hanging just below it.
fn with_picker(section: Div, picker: Option<AnyElement>, palette: &Palette) -> Div {
    section.when_some(picker, |d, picker| {
        // A zero-height box in the flow marks the spot under the section for the popover to anchor to.
        d.child(
            div().h_0().child(
                deferred(
                    anchored().snap_to_window_with_margin(px(8.)).child(
                        div()
                            .occlude()
                            .mt_1()
                            .p_2()
                            .rounded_lg()
                            .border_1()
                            .border_color(palette.card_border)
                            .bg(palette.card)
                            .shadow_lg()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(picker),
                    ),
                )
                .with_priority(3),
            ),
        )
    })
}
