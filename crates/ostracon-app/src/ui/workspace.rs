//! The window's root view. It owns the [`AppState`] and turns its state types into views: after every change
//! [`Workspace::sync`] creates or drops the composer, overview and dialog inputs so they match the state.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use ostracon_core::quickadd::Draft;
use ostracon_core::settings::{Appearance, Scheme};
use ostracon_core::tree::TaskRow;
use ostracon_core::{Project, ProjectColor, TaskId};

use super::actions::*;
use super::composer::{ComposerEvent, ComposerSeed, ComposerView};
use super::list::DescriptionViews;
use super::motion::Motion;
use super::overlays::{DESCRIPTION_LINE, DESCRIPTION_MAX_ROWS, DESCRIPTION_PAD_Y};
use super::pickers::{DatePicker, PickerEvent, ReminderEditor};
use super::quick_add::{QuickAddEvent, QuickAddInput};
use crate::platform::{NotificationResponse, Notifier, Permission};
use crate::state::{AppState, Composer, Dialog, View};

/// Tasks being dragged within the list or onto a project in the sidebar.
#[derive(Clone)]
pub struct DraggedTasks {
    pub ids: Vec<TaskId>,
    /// The task's name, or how many there are.
    pub label: SharedString,
    /// The task's row, when it is one, for its details; and in Today its project, as the row shows it.
    pub row: Option<TaskRow>,
    pub project: Option<Project>,
    pub show_completed: bool,
    /// The row it was picked up from: how big it was, and how far in its checkbox sat.
    pub size: Option<Size<Pixels>>,
    pub inset: Pixels,
}

/// How far the dragged card reaches left of its checkbox.
const CARD_PADDING: f32 = 12.;

impl Render for DraggedTasks {
    /// A card over the row it was picked up from, as in Todoist: its checkbox, name and details where they
    /// were, so it lifts out of the list and follows the pointer.
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use super::theme::{CHECKBOX, TASK_TEXT};
        let palette = super::theme::palette(cx);
        let meta = self.row.as_ref().map_or_else(Vec::new, |row| {
            let now = jiff::ZonedDateTime::now();
            super::list::row_meta(
                row,
                self.project.as_ref(),
                self.show_completed,
                &now,
                &palette,
            )
        });
        let card = div()
            .flex()
            .gap(px(10.))
            .px(px(CARD_PADDING))
            .py(px(9.))
            .rounded_md()
            .bg(palette.card)
            .border_1()
            .border_color(palette.card_border)
            .shadow_lg()
            .child(
                div()
                    .flex_none()
                    .mt(px(3.))
                    .size(px(CHECKBOX))
                    .rounded_full()
                    .border(px(1.5))
                    .border_color(palette.muted),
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
                            .truncate()
                            .text_size(px(TASK_TEXT))
                            .line_height(px(24.))
                            .text_color(palette.text)
                            .child(self.label.clone()),
                    )
                    .when(!meta.is_empty(), |d| {
                        d.child(super::list::meta_line(&palette, meta))
                    }),
            );
        div()
            .pl((self.inset - px(CARD_PADDING)).max(px(0.)))
            .map(|d| match self.size {
                Some(size) => d.w(size.width),
                None => d.max_w(px(480.)),
            })
            .child(card)
    }
}

/// Where the pointer is while tasks are dragged over the list: the gap before row `gap`, and how many levels
/// in it asks for. [`AppState::drop_target`] turns it into where they would land.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DropHover {
    pub ids: Vec<TaskId>,
    /// How tall a gap they need: the row they were picked up from.
    pub height: Pixels,
    pub gap: usize,
    pub depth: isize,
}

/// A row that has left the list, drawn closing up where it was. It shows the task as it is now, so a completed
/// one shows its tick.
pub struct Ghost {
    pub row: TaskRow,
    /// Where it was, relative to the list.
    pub bounds: Bounds<Pixels>,
    pub start: Instant,
    /// Tells this ghost from an earlier one of the same task.
    pub serial: usize,
}

impl Ghost {
    pub fn is_over(&self, now: Instant) -> bool {
        now >= self.start + super::motion::HOLD + super::motion::GLIDE
    }
}

/// Where the landing for dragged tasks is, by the row it stands before.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Landing {
    pub before: Option<TaskId>,
    /// Tells this landing from the last, so each grows open afresh.
    pub serial: usize,
    /// Whether it moved here from another gap, and so grows open, rather than appearing open.
    pub grows: bool,
}

/// The open task overview's inputs.
pub struct OverviewInputs {
    pub task: TaskId,
    /// The name and description, while they are open for editing.
    pub editor: Option<OverviewEditor>,
    /// How tall the description was last drawn outside the editor. The editor's description can't tell how many
    /// rows its text needs until it has been laid out once, so it opens this tall rather than one row.
    pub description_height: Rc<Cell<Pixels>>,
    pub picker: OverviewPicker,
    pub _subscriptions: Vec<Subscription>,
}

/// The overview's name and description fields, filled from the task when editing starts.
pub struct OverviewEditor {
    pub name: Entity<QuickAddInput>,
    pub description: Entity<TextareaState>,
    /// What they held then, to tell whether leaving would lose anything.
    baseline: (Draft, String),
    /// Whether the description has been laid out, and so can size itself to its text.
    pub description_sized: bool,
    _subscriptions: Vec<Subscription>,
}

impl OverviewEditor {
    pub fn has_changes(&self, cx: &App) -> bool {
        let (draft, description) = &self.baseline;
        self.name.read(cx).draft() != draft
            || self.description.read(cx).value() != description.as_str()
    }
}

pub enum OverviewPicker {
    Closed,
    Date(Entity<DatePicker>),
    Reminders(Entity<ReminderEditor>),
}

/// Overlays that aren't about tasks or projects, so they live here rather than in [`AppState`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Panel {
    #[default]
    None,
    Settings,
    /// Waiting to confirm restoring this backup.
    ConfirmRestore(PathBuf),
}

pub struct Workspace {
    pub state: AppState,
    pub notifier: Option<Notifier>,
    pub list_focus: FocusHandle,
    pub modal_focus: FocusHandle,
    pub composer: Option<Entity<ComposerView>>,
    pub overview: Option<OverviewInputs>,
    /// The project editor's name field, while it is open.
    pub project_name: Option<Entity<InputState>>,
    pub project_color: ProjectColor,
    pub panel: Panel,
    pub list_scroll: ScrollHandle,
    /// Where the last press on a row was, and that row's depth: dragging sideways from here nests or un-nests.
    pub drag_origin: Option<(Pixels, usize)>,
    /// Only meaningful while a drag is active; a drag that ends elsewhere leaves it behind.
    pub drop_hover: Option<DropHover>,
    /// How far the list scrolls each frame while a drag is held near its top (negative) or bottom edge.
    pub autoscroll_speed: f32,
    pub autoscrolling: bool,
    pub toast_timer: Option<(u64, Task<()>)>,
    pub sidebar_scroll: ScrollHandle,
    /// The task rows' description views, which the list keeps from one frame to the next.
    pub descriptions: RefCell<DescriptionViews>,
    /// The same for the overview's sub-task rows, which are narrower than their rows in the list.
    pub subtask_descriptions: RefCell<DescriptionViews>,
    pub motion: Motion,
    pub ghosts: Vec<Ghost>,
    next_ghost: usize,
    pub landing: Option<Landing>,
    pub next_landing: usize,
    _tasks: Vec<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl Workspace {
    pub fn new(
        state: AppState,
        notifier: Option<Notifier>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let list_focus = cx.focus_handle();
        let modal_focus = cx.focus_handle();
        let mut workspace = Workspace {
            state,
            notifier,
            list_focus,
            modal_focus,
            composer: None,
            overview: None,
            project_name: None,
            project_color: ProjectColor::Charcoal,
            panel: Panel::None,
            list_scroll: ScrollHandle::new(),
            drag_origin: None,
            drop_hover: None,
            autoscroll_speed: 0.,
            autoscrolling: false,
            toast_timer: None,
            sidebar_scroll: ScrollHandle::new(),
            descriptions: RefCell::default(),
            subtask_descriptions: RefCell::default(),
            motion: Motion::default(),
            ghosts: Vec::new(),
            next_ghost: 0,
            landing: None,
            next_landing: 0,
            _tasks: Vec::new(),
            _subscriptions: Vec::new(),
        };
        // Pick up changes from the CLI or MCP server, take backups, and hear back from notifications.
        workspace
            ._tasks
            .push(cx.spawn_in(window, async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(500))
                        .await;
                    if this
                        .update_in(cx, |this, window, cx| this.tick(window, cx))
                        .is_err()
                    {
                        break;
                    }
                }
            }));
        // Notification permission can change in System Settings while the app is in the background.
        workspace
            ._subscriptions
            .push(cx.observe_window_activation(window, |this, window, cx| {
                if window.is_window_active() {
                    if let Some(notifier) = &this.notifier {
                        notifier.refresh_permission();
                    }
                    cx.notify();
                }
            }));
        workspace._subscriptions.push(cx.on_app_quit(|this, _| {
            this.state.back_up_if_changed(false);
            async {}
        }));
        // Follows the system when the appearance setting says to.
        workspace
            ._subscriptions
            .push(cx.observe_window_appearance(window, |this, window, cx| {
                this.apply_appearance(window, cx);
            }));
        workspace.apply_appearance(window, cx);
        window.focus(&workspace.list_focus, cx);
        workspace.sync(window, cx);
        workspace
    }

    fn apply_appearance(&self, window: &mut Window, cx: &mut Context<Self>) {
        super::theme::Look::new(
            self.state.scheme,
            self.state.appearance,
            window.appearance(),
        )
        .apply(cx);
    }

    pub fn set_appearance(
        &mut self,
        appearance: Appearance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state.set_appearance(appearance);
        self.apply_appearance(window, cx);
        self.sync(window, cx);
    }

    pub fn set_scheme(&mut self, scheme: Scheme, window: &mut Window, cx: &mut Context<Self>) {
        self.state.set_scheme(scheme);
        self.apply_appearance(window, cx);
        self.sync(window, cx);
    }

    fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut changed = self.state.reload_if_changed_elsewhere();
        changed |= self.state.refresh_if_day_changed();
        let responses = self
            .notifier
            .as_ref()
            .map(Notifier::take_responses)
            .unwrap_or_default();
        for response in responses {
            match response {
                NotificationResponse::Open(id) => {
                    self.state.reveal(id);
                    cx.activate(true);
                }
                NotificationResponse::Complete(id) => self.state.complete_from_notification(id),
            }
            changed = true;
        }
        self.state.back_up_if_changed(true);
        if changed {
            self.sync(window, cx);
        }
    }

    pub fn notifications_blocked(&self) -> bool {
        self.notifier
            .as_ref()
            .is_some_and(|n| n.permission() == Permission::Denied)
    }

    /// Brings the views in line with the state after it changed.
    pub fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_composer(window, cx);
        self.sync_overview(window, cx);
        self.sync_project_editor(window, cx);
        if let Some(notifier) = &mut self.notifier {
            notifier.schedule(&self.state.notifications());
        }
        self.sync_toast(window, cx);
        self.scroll_to_selection();
        let modal = self.overview.is_some()
            || self.state.dialog != Dialog::None
            || self.panel != Panel::None;
        let composing = self.composer.is_some();
        if !modal && !composing && !self.list_focus.is_focused(window) {
            window.focus(&self.list_focus, cx);
        }
        cx.notify();
    }

    fn sync_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wanted = self.state.composer;
        let current = self.composer.as_ref().map(|c| c.read(cx).mode);
        if current == Some(wanted) {
            let projects = self.state.projects().to_vec();
            if let Some(composer) = &self.composer {
                composer.update(cx, |c, cx| c.set_projects(projects, cx));
            }
            return;
        }
        self.composer = None;
        let seed = match wanted {
            Composer::Closed => return,
            Composer::Adding { .. } | Composer::AddingInOverview { .. } => ComposerSeed {
                mode: wanted,
                draft: Draft::new(),
                description: String::new(),
                project: wanted
                    .parent()
                    .and_then(|p| self.state.task(p))
                    .map_or(self.state.home_project(), |t| t.project_id),
                due: if wanted.is_in_list() {
                    self.state.default_due()
                } else {
                    None
                },
                reminders: Vec::new(),
            },
            Composer::Editing { task } => {
                let Some(task) = self.state.task(task) else {
                    return;
                };
                ComposerSeed {
                    mode: wanted,
                    // An existing name is literal: it is never re-read for dates or projects.
                    draft: Draft::from_text(&task.name, true),
                    description: task.description.clone(),
                    project: task.project_id,
                    due: task.due,
                    reminders: task.reminders.clone(),
                }
            }
        };
        let projects = self.state.projects().to_vec();
        let composer = cx.new(|cx| ComposerView::new(seed, projects, window, cx));
        self._subscriptions.push(cx.subscribe_in(
            &composer,
            window,
            |this, composer, event, window, cx| match event {
                ComposerEvent::Submit => this.submit_composer(composer.clone(), window, cx),
                ComposerEvent::Cancel => {
                    this.state.close_composer();
                    if this.state.overview.is_some() {
                        // Focus was in the composer; the overview takes it back for Esc and the arrows.
                        window.focus(&this.modal_focus, cx);
                    }
                    this.sync(window, cx);
                }
            },
        ));
        composer.update(cx, |c, cx| c.focus(window, cx));
        self.composer = Some(composer);
    }

    fn submit_composer(
        &mut self,
        composer: Entity<ComposerView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (draft, description, project, due, reminders) = {
            let c = composer.read(cx);
            (
                c.draft(cx),
                c.description(cx),
                c.project(),
                c.due(),
                c.reminders().to_vec(),
            )
        };
        let adding = matches!(
            self.state.composer,
            Composer::Adding { .. } | Composer::AddingInOverview { .. }
        );
        if self
            .state
            .submit_composer(&draft, &description, project, due, &reminders)
            && adding
        {
            // Return saves and opens a fresh composer for the next task.
            composer.update(cx, |c, cx| c.reset_for_next(window, cx));
        }
        self.sync(window, cx);
    }

    fn sync_overview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wanted = self
            .state
            .overview
            .filter(|&id| self.state.task(id).is_some());
        if self.overview.as_ref().map(|o| o.task) != wanted {
            self.overview = wanted.map(|task| OverviewInputs {
                task,
                editor: None,
                description_height: Rc::default(),
                picker: OverviewPicker::Closed,
                _subscriptions: Vec::new(),
            });
            if wanted.is_some() {
                window.focus(&self.modal_focus, cx);
            }
        }
        let Some(overview) = &self.overview else {
            return;
        };
        let id = overview.task;
        match (&overview.editor, self.state.overview_editing) {
            (Some(editor), true) => {
                let projects = self.state.projects().to_vec();
                editor
                    .name
                    .update(cx, |name, _| name.set_projects(projects));
            }
            (None, false) => {}
            (Some(_), false) => {
                if let Some(overview) = &mut self.overview {
                    overview.editor = None;
                }
                // Focus was in the editor; the overview takes it back for Esc and the arrows.
                window.focus(&self.modal_focus, cx);
            }
            (None, true) => {
                let editor = self.new_overview_editor(id, window, cx);
                if let Some(overview) = &mut self.overview {
                    overview.editor = editor;
                }
            }
        }
    }

    fn new_overview_editor(
        &self,
        id: TaskId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<OverviewEditor> {
        let task = self.state.task(id)?;
        // An existing name is literal: only what is typed into it is read for projects and dates.
        let draft = Draft::from_text(&task.name, true);
        let projects = self.state.projects().to_vec();
        let name = cx.new(|cx| {
            QuickAddInput::new(draft.clone(), projects, "Task name", cx)
                .with_text_size(px(20.), px(28.))
        });
        let rows = self.overview.as_ref().map_or(1, |o| {
            let text = f32::from(o.description_height.get()) - 2. * DESCRIPTION_PAD_Y;
            (text / DESCRIPTION_LINE).round() as usize
        });
        let description = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(rows.clamp(1, DESCRIPTION_MAX_ROWS), DESCRIPTION_MAX_ROWS)
                .placeholder("Description")
                .default_value(task.description.clone())
        });
        let subscriptions = vec![
            cx.subscribe_in(&name, window, |this, _, event, window, cx| match event {
                QuickAddEvent::Submit => this.save_overview(window, cx),
                QuickAddEvent::Cancel => this.act(window, cx, AppState::cancel_editing_overview),
                QuickAddEvent::Changed => cx.notify(),
            }),
            // The description's icon shows only while it is empty.
            cx.subscribe_in(&description, window, |_, _, event, _, cx| {
                if let InputEvent::Change = event {
                    cx.notify();
                }
            }),
        ];
        window.focus(&name.focus_handle(cx), cx);
        Some(OverviewEditor {
            name,
            description,
            baseline: (draft, task.description.clone()),
            description_sized: false,
            _subscriptions: subscriptions,
        })
    }

    /// Opens the overview's name and description for editing, with the cursor in the name or the description.
    pub fn edit_overview(
        &mut self,
        description: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.act(window, cx, AppState::start_editing_overview);
        if description && let Some(editor) = self.overview.as_ref().and_then(|o| o.editor.as_ref())
        {
            let input = editor.description.clone();
            input.update(cx, |d, cx| d.focus(window, cx));
        }
    }

    /// Whether the overview's editor has a name to save. A name that is only a project or a date has none.
    pub fn can_save_overview(&self, cx: &App) -> bool {
        self.overview
            .as_ref()
            .and_then(|o| o.editor.as_ref())
            .is_some_and(|e| {
                !self
                    .state
                    .composer_result(e.name.read(cx).draft())
                    .name
                    .is_empty()
            })
    }

    /// The overview editor's Save.
    pub fn save_overview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_save_overview(cx) {
            return;
        }
        let Some((id, editor)) = self
            .overview
            .as_ref()
            .and_then(|o| Some((o.task, o.editor.as_ref()?)))
        else {
            return;
        };
        let name = editor.name.read(cx).draft().clone();
        let description = editor.description.read(cx).value().to_string();
        self.state.save_overview(id, &name, &description);
        self.sync(window, cx);
    }

    /// Leaves the overview's task to open `next`'s overview, or closes the overview when `None`. Unsaved
    /// changes in its editor are asked about first, as in Todoist.
    pub fn leave_overview(
        &mut self,
        next: Option<TaskId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let unsaved = self
            .overview
            .as_ref()
            .and_then(|o| o.editor.as_ref())
            .is_some_and(|e| e.has_changes(cx));
        if unsaved {
            self.act(window, cx, |s| s.request_discard_to_leave_overview(next));
            // The dialog takes the keyboard, so Return discards and Esc goes back to the editor.
            window.focus(&self.modal_focus, cx);
        } else {
            self.act(window, cx, |s| match next {
                Some(id) => s.open_overview(id),
                None => s.dismiss_overview(),
            });
        }
    }

    pub fn open_overview_picker(
        &mut self,
        date: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(overview) = &mut self.overview else {
            return;
        };
        let Some(task) = self.state.task(overview.task).cloned() else {
            return;
        };
        let already = matches!(
            (&overview.picker, date),
            (OverviewPicker::Date(_), true) | (OverviewPicker::Reminders(_), false)
        );
        if already {
            self.close_overview_picker(window, cx);
            return;
        }
        overview.picker = OverviewPicker::Closed;
        let id = task.id;
        if date {
            let picker = cx.new(|cx| DatePicker::new(task.due, window, cx));
            overview._subscriptions.push(cx.subscribe_in(
                &picker,
                window,
                move |this, _, event: &PickerEvent<Option<_>>, window, cx| {
                    let PickerEvent::Chosen(due) = event;
                    this.state.set_due_of_only(id, *due);
                    this.close_overview_picker(window, cx);
                    this.sync(window, cx);
                },
            ));
            picker.update(cx, |p, cx| p.focus(window, cx));
            overview.picker = OverviewPicker::Date(picker);
        } else {
            let editor =
                cx.new(|cx| ReminderEditor::new(task.reminders.clone(), task.due, window, cx));
            overview._subscriptions.push(cx.subscribe_in(
                &editor,
                window,
                move |this, _, event: &PickerEvent<Vec<_>>, window, cx| {
                    let PickerEvent::Chosen(reminders) = event;
                    this.state.set_reminders(id, reminders);
                    this.sync(window, cx);
                },
            ));
            editor.update(cx, |e, cx| e.focus(window, cx));
            overview.picker = OverviewPicker::Reminders(editor);
        }
        cx.notify();
    }

    /// Closes the overview's date or reminder picker. Focus was inside it, so it goes back to the overview,
    /// where Esc and the arrows keep working.
    pub fn close_overview_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(overview) = &mut self.overview {
            overview.picker = OverviewPicker::Closed;
        }
        window.focus(&self.modal_focus, cx);
        cx.notify();
    }

    fn sync_project_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &self.state.dialog {
            Dialog::ProjectEditor(draft) => {
                if self.project_name.is_none() {
                    let name = draft.name.clone();
                    self.project_color = draft.color;
                    let input = cx.new(|cx| {
                        InputState::new(window, cx)
                            .placeholder("Project name")
                            .default_value(name)
                    });
                    self._subscriptions.push(cx.subscribe_in(
                        &input,
                        window,
                        |this, _, event, window, cx| {
                            if let InputEvent::PressEnter { .. } = event {
                                this.save_project(window, cx);
                            }
                        },
                    ));
                    input.update(cx, |i, cx| i.focus(window, cx));
                    self.project_name = Some(input);
                }
            }
            Dialog::None => self.project_name = None,
            _ => {
                self.project_name = None;
                window.focus(&self.modal_focus, cx);
            }
        }
    }

    pub fn save_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Dialog::ProjectEditor(draft) = &self.state.dialog else {
            return;
        };
        let mut draft = draft.clone();
        draft.name = self
            .project_name
            .as_ref()
            .map(|i| i.read(cx).value().to_string())
            .unwrap_or_default();
        draft.color = self.project_color;
        self.state.save_project(&draft);
        self.sync(window, cx);
    }

    fn sync_toast(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.state.toast.as_ref().map(|t| t.id) else {
            self.toast_timer = None;
            return;
        };
        if self
            .toast_timer
            .as_ref()
            .is_some_and(|(timer_id, _)| *timer_id == id)
        {
            return;
        }
        let task = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(6)).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.state.dismiss_toast(id);
                this.sync(window, cx);
            });
        });
        self.toast_timer = Some((id, task));
    }

    fn scroll_to_selection(&self) {
        if let Some(index) = self
            .state
            .selection
            .anchor()
            .and_then(|a| self.state.rows().iter().position(|r| r.id() == a))
        {
            self.list_scroll.scroll_to_item(index);
        }
    }

    /// Runs `change` on the state, then syncs.
    pub fn act(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut AppState),
    ) {
        let (view, before) = (self.state.view, self.state.rows().to_vec());
        change(&mut self.state);
        self.close_up(view, &before, cx);
        self.sync(window, cx);
    }

    /// Leaves a ghost where each row that `change` took out of the list was, and holds the rows below it while
    /// it shows what happened.
    fn close_up(&mut self, view: View, before: &[TaskRow], cx: &App) {
        if cx.reduce_motion() {
            return;
        }
        let start = Instant::now();
        let mut left = false;
        for row in self.state.departed(view, before) {
            let Some(bounds) = self.motion.bounds_of(row.id()) else {
                continue;
            };
            let task = self.state.task(row.id()).cloned().unwrap_or(row.task);
            self.next_ghost += 1;
            self.ghosts.push(Ghost {
                row: TaskRow { task, ..row },
                bounds,
                start,
                serial: self.next_ghost,
            });
            left = true;
        }
        if left {
            self.motion.hold();
        }
    }

    pub fn choose_backup_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Back Up Here".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = paths.await
                && let Some(folder) = paths.into_iter().next()
            {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.act(window, cx, |s| s.set_backup_folder(Some(folder)))
                });
            }
        })
        .detach();
    }

    // Actions

    fn quit(&mut self, _: &Quit, _: &mut Window, cx: &mut Context<Self>) {
        cx.quit();
    }

    fn new_task(&mut self, _: &NewTask, window: &mut Window, cx: &mut Context<Self>) {
        self.panel = Panel::None;
        self.act(window, cx, AppState::start_adding);
    }

    /// Adds a subtask in the overview while it is open, otherwise to the selected task in the list.
    pub fn new_subtask(&mut self, _: &NewSubtask, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.overview.is_some() {
            self.act(window, cx, AppState::start_adding_subtask_in_overview);
        } else {
            self.act(window, cx, |s| s.start_adding_subtask(None));
        }
    }

    fn new_project(&mut self, _: &NewProject, window: &mut Window, cx: &mut Context<Self>) {
        self.act(window, cx, AppState::start_new_project);
    }

    fn toggle_show_completed(
        &mut self,
        _: &ToggleShowCompleted,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.act(window, cx, |s| s.set_show_completed(!s.show_completed));
    }

    fn open_overview(&mut self, _: &OpenOverview, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.state.selection.anchor() {
            self.act(window, cx, |s| s.open_overview(id));
        }
    }

    fn open_settings(&mut self, _: &OpenSettings, window: &mut Window, cx: &mut Context<Self>) {
        self.panel = Panel::Settings;
        window.focus(&self.modal_focus, cx);
        cx.notify();
    }

    fn undo(&mut self, _: &Undo, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.toast.as_ref().is_some_and(|t| t.undo.is_some()) {
            self.act(window, cx, AppState::undo_toast);
        }
    }

    fn go_to_today(&mut self, _: &GoToToday, window: &mut Window, cx: &mut Context<Self>) {
        self.act(window, cx, AppState::select_today);
    }

    fn select_project(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.act(window, cx, |s| s.select_project_at(index));
    }

    fn select_next(&mut self, _: &SelectNext, window: &mut Window, cx: &mut Context<Self>) {
        self.step(1, window, cx);
    }

    fn select_previous(&mut self, _: &SelectPrevious, window: &mut Window, cx: &mut Context<Self>) {
        self.step(-1, window, cx);
    }

    /// ↑/↓: in the list, move the selection; in the overview, step to the neighbouring task.
    pub fn step(&mut self, offset: isize, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.overview.is_some() {
            if let Some(id) = self.state.overview_neighbour(offset) {
                self.leave_overview(Some(id), window, cx);
            }
        } else {
            self.act(window, cx, |s| s.move_selection(offset));
        }
    }

    fn extend_next(&mut self, _: &ExtendNext, window: &mut Window, cx: &mut Context<Self>) {
        self.act(window, cx, |s| s.extend_selection_by(1));
    }

    fn extend_previous(&mut self, _: &ExtendPrevious, window: &mut Window, cx: &mut Context<Self>) {
        self.act(window, cx, |s| s.extend_selection_by(-1));
    }

    fn collapse(&mut self, _: &CollapseOrParent, window: &mut Window, cx: &mut Context<Self>) {
        self.act(window, cx, AppState::collapse_or_select_parent);
    }

    fn expand(&mut self, _: &Expand, window: &mut Window, cx: &mut Context<Self>) {
        self.act(window, cx, AppState::expand_selected);
    }

    fn complete(&mut self, _: &Complete, window: &mut Window, cx: &mut Context<Self>) {
        self.act(window, cx, |s| s.toggle_completed(None));
    }

    /// Edits the selected task in place, or the overview's name and description while it is open.
    fn edit(&mut self, _: &Edit, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.overview.is_some() {
            self.edit_overview(false, window, cx);
        } else {
            self.act(window, cx, |s| s.start_editing(None));
        }
    }

    fn indent(&mut self, _: &Indent, window: &mut Window, cx: &mut Context<Self>) {
        self.act(window, cx, |s| s.indent(None));
    }

    fn outdent(&mut self, _: &Outdent, window: &mut Window, cx: &mut Context<Self>) {
        self.act(window, cx, |s| s.outdent(None));
    }

    fn move_up(&mut self, _: &MoveUp, window: &mut Window, cx: &mut Context<Self>) {
        self.act(window, cx, |s| s.move_by(None, -1));
    }

    fn move_down(&mut self, _: &MoveDown, window: &mut Window, cx: &mut Context<Self>) {
        self.act(window, cx, |s| s.move_by(None, 1));
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        self.act(window, cx, |s| s.request_delete(None));
    }

    pub fn confirm(&mut self, _: &Confirm, window: &mut Window, cx: &mut Context<Self>) {
        if let Panel::ConfirmRestore(path) = &self.panel {
            let path = path.clone();
            self.panel = Panel::Settings;
            self.act(window, cx, |s| s.restore(&path));
            return;
        }
        match self.state.dialog {
            Dialog::ConfirmDeleteTasks(_)
            | Dialog::ConfirmDeleteProject(_)
            | Dialog::ConfirmDiscard(_) => self.act(window, cx, AppState::confirm_dialog),
            Dialog::ProjectEditor(_) => self.save_project(window, cx),
            Dialog::None => {}
        }
    }

    /// Esc closes the topmost layer: a picker, a confirmation, settings, a dialog, the overview's editor, the
    /// overview, the composer, then the selection.
    pub fn escape(&mut self, _: &Escape, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .overview
            .as_ref()
            .is_some_and(|o| !matches!(o.picker, OverviewPicker::Closed))
        {
            self.close_overview_picker(window, cx);
            return;
        }
        match &self.panel {
            Panel::ConfirmRestore(_) => {
                self.panel = Panel::Settings;
                cx.notify();
                return;
            }
            Panel::Settings => {
                self.panel = Panel::None;
                self.sync(window, cx);
                return;
            }
            Panel::None => {}
        }
        if self.state.dialog != Dialog::None {
            let discarding = matches!(self.state.dialog, Dialog::ConfirmDiscard(_));
            self.act(window, cx, AppState::cancel_dialog);
            // Back to the changes it kept.
            if discarding
                && let Some(editor) = self.overview.as_ref().and_then(|o| o.editor.as_ref())
            {
                window.focus(&editor.name.focus_handle(cx), cx);
            } else if discarding && let Some(composer) = &self.composer {
                composer.update(cx, |c, cx| c.focus(window, cx));
            }
        } else if self.state.overview_editing {
            self.act(window, cx, AppState::cancel_editing_overview);
        } else if self.state.overview.is_some() {
            self.act(window, cx, AppState::dismiss_overview);
        } else if self.state.composer.is_in_list() {
            // Focus has left the composer, say for a click in the list, so its own Esc can't close it.
            self.act(window, cx, AppState::close_composer);
        } else {
            self.act(window, cx, AppState::clear_selection);
        }
    }

    /// Hooks every action up to the root element.
    pub fn with_actions(&self, root: Div, cx: &mut Context<Self>) -> Div {
        root.on_action(cx.listener(Self::quit))
            .on_action(cx.listener(Self::new_task))
            .on_action(cx.listener(Self::new_subtask))
            .on_action(cx.listener(Self::new_project))
            .on_action(cx.listener(Self::toggle_show_completed))
            .on_action(cx.listener(Self::open_overview))
            .on_action(cx.listener(Self::open_settings))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::go_to_today))
            .on_action(cx.listener(|this, _: &Project1, w, cx| this.select_project(0, w, cx)))
            .on_action(cx.listener(|this, _: &Project2, w, cx| this.select_project(1, w, cx)))
            .on_action(cx.listener(|this, _: &Project3, w, cx| this.select_project(2, w, cx)))
            .on_action(cx.listener(|this, _: &Project4, w, cx| this.select_project(3, w, cx)))
            .on_action(cx.listener(|this, _: &Project5, w, cx| this.select_project(4, w, cx)))
            .on_action(cx.listener(|this, _: &Project6, w, cx| this.select_project(5, w, cx)))
            .on_action(cx.listener(|this, _: &Project7, w, cx| this.select_project(6, w, cx)))
            .on_action(cx.listener(|this, _: &Project8, w, cx| this.select_project(7, w, cx)))
            .on_action(cx.listener(|this, _: &Project9, w, cx| this.select_project(8, w, cx)))
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::select_previous))
            .on_action(cx.listener(Self::extend_next))
            .on_action(cx.listener(Self::extend_previous))
            .on_action(cx.listener(Self::collapse))
            .on_action(cx.listener(Self::expand))
            .on_action(cx.listener(Self::complete))
            .on_action(cx.listener(Self::edit))
            .on_action(cx.listener(Self::indent))
            .on_action(cx.listener(Self::outdent))
            .on_action(cx.listener(Self::move_up))
            .on_action(cx.listener(Self::move_down))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::confirm))
            .on_action(cx.listener(|this, _: &SaveOverview, w, cx| this.save_overview(w, cx)))
            .on_action(cx.listener(Self::escape))
    }
}
