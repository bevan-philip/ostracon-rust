//! The task list: a flat, Todoist-style outline with hairline dividers that start at the checkbox, disclosure
//! chevrons hanging in the left margin, and the composer inline where it belongs. Today's has no outline: its
//! overdue tasks and today's go under headings, each with its project.

use std::time::Duration;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use jiff::ZonedDateTime;
use ostracon_core::tree::TaskRow;
use ostracon_core::{Project, TaskId};

use super::actions::{Complete, Delete, Edit, NewSubtask, OpenOverview, shortcut};
use super::motion::{self, GLIDE, HOLD, task_key};
use super::theme::{self, CHECKBOX, INDENT, META_TEXT, Palette, TASK_TEXT};
use super::workspace::{DropHover, Ghost, Landing, Workspace};
use crate::format;
use crate::state::{AppState, DropTarget, ListItem, View};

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
        let palette = theme::palette(cx);
        let meta = self.row.as_ref().map_or_else(Vec::new, |row| {
            let now = ZonedDateTime::now();
            row_meta(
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
                    .when(!meta.is_empty(), |d| d.child(meta_line(&palette, meta))),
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

/// The list's left edge to the checkbox: room for the chevrons hanging in the margin.
const GUTTER: f32 = 40.;
const MAX_WIDTH: f32 = 820.;

impl Workspace {
    pub fn render_list(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let palette = theme::palette(cx);
        let now = ZonedDateTime::now();
        let items = self.state.list_items();
        let show_completed = self.state.show_completed;
        let empty = self.state.rows().is_empty() && !self.state.composer.is_in_list();
        let outline_len = self.state.outline().len();
        let lift = self.lift(cx);
        self.track_landing(lift.as_ref());
        let today = self.state.view == View::Today;
        self.descriptions.get_mut().start_frame();
        self.motion.show(self.state.view);
        let instant = cx.background_executor().now();
        let state = &self.state;
        self.ghosts
            .retain(|g| !g.is_over(instant) && !state.is_in_list(g.row.id()));
        let ghosts: Vec<AnyElement> = self
            .ghosts
            .iter()
            .map(|g| self.render_ghost(g, &now, &palette, cx))
            .collect();

        // Open tasks, with "Add task" after them, then completed ones, as in Todoist. Today puts the overdue
        // ones first, and when there are any, heads both sections.
        let mut rows = Vec::new();
        if !items.overdue.is_empty() {
            rows.push(
                self.motion
                    .slide(
                        "overdue-heading",
                        section_heading(&palette, "Overdue".into()),
                    )
                    .into_any_element(),
            );
            rows.extend(self.render_items(items.overdue, lift.as_ref(), &now, &palette, cx));
            let heading = section_heading(
                &palette,
                format!(
                    "{} · Today · {}",
                    now.strftime("%-d %b"),
                    now.strftime("%A")
                ),
            );
            rows.push(
                self.motion
                    .slide("today-heading", heading)
                    .into_any_element(),
            );
        }
        rows.extend(self.render_items(items.outline, lift.as_ref(), &now, &palette, cx));
        if let Some(lift) = lift.as_ref().filter(|l| l.target.before.is_none()) {
            rows.push(self.render_landing(lift, &palette, cx));
        }
        if !self.state.composer.is_in_list() {
            let add = div()
                .id("add-task")
                .on_drag_move(cx.listener(
                    move |this, event: &DragMoveEvent<DraggedTasks>, _, cx| {
                        this.hover_gap(event, outline_len, cx)
                    },
                ))
                .flex()
                .items_center()
                .gap_2p5()
                .pl(px(GUTTER))
                .py_2()
                .cursor_pointer()
                .text_size(px(TASK_TEXT))
                .text_color(palette.muted)
                .hover(|d| d.text_color(palette.accent))
                .child(Icon::new(Lucide::Plus).small().text_color(palette.accent))
                .child("Add task")
                .on_click(cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.act(window, cx, |s| s.start_adding())
                }));
            rows.push(self.motion.slide("add-task", add).into_any_element());
        }
        rows.extend(self.render_items(items.completed, lift.as_ref(), &now, &palette, cx));

        let column = div()
            .relative()
            .flex()
            .flex_col()
            .max_w(px(MAX_WIDTH))
            .mx_auto()
            .w_full()
            .px_6()
            .pt(px(44.))
            .pb(px(120.))
            .child(self.render_header(&palette, show_completed, cx))
            .children(self.render_banners(&palette, cx))
            // Before the rows, so the rows rising into a ghost's place draw over it.
            .children(ghosts)
            .children(rows)
            .when(empty, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap_1()
                        .mt(px(80.))
                        .child(
                            div()
                                .text_size(px(16.))
                                .text_color(palette.text)
                                .child("All clear"),
                        )
                        .child(div().text_size(px(13.5)).text_color(palette.muted).child(
                            if today {
                                "Nothing is due today. Press A or Q to add a task for today."
                            } else {
                                "Press A or Q to add a task. Try \"Pay rent tomorrow 9am #Home\"."
                            },
                        )),
                )
            });

        div()
            .flex()
            .flex_col()
            .flex_1()
            .h_full()
            .bg(palette.page)
            .child(
                div()
                    .id("task-list")
                    .on_drag_move(cx.listener(
                        |this, event: &DragMoveEvent<DraggedTasks>, window, cx| {
                            let position = event.event.position;
                            let inside = event.bounds.contains(&position);
                            if !inside && this.drop_hover.take().is_some() {
                                cx.notify();
                            }
                            this.autoscroll_speed = if inside {
                                autoscroll_speed(event.bounds, position.y)
                            } else {
                                0.
                            };
                            this.start_autoscroll(window, cx);
                        },
                    ))
                    .on_drop(cx.listener(|this, drag: &DraggedTasks, window, cx| {
                        let Some(hover) = this.drop_hover.take() else {
                            return;
                        };
                        let target = this.state.drop_target(&drag.ids, hover.gap, hover.depth);
                        this.act(window, cx, |s| s.drop_tasks(&drag.ids, target));
                    }))
                    // A click that reaches the list itself, outside any row or control, clears the selection.
                    .on_click(cx.listener(|this, _, window, cx| {
                        if !this.state.selection.is_empty() {
                            this.act(window, cx, AppState::clear_selection);
                        }
                    }))
                    .flex_1()
                    .overflow_y_scroll()
                    .track_scroll(&self.list_scroll)
                    .test_support()
                    .child(self.motion.scope(column)),
            )
    }

    /// One section of the list: its task rows, and the composer if it is there. While tasks are dragged over
    /// it, they leave their place for where they would land.
    fn render_items(
        &self,
        items: Vec<ListItem>,
        lift: Option<&Lift>,
        now: &ZonedDateTime,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut elements = Vec::new();
        for item in items {
            match item {
                ListItem::Task { row, index } => {
                    let id = row.id();
                    if let Some(lift) = lift {
                        if lift.target.before == Some(id) {
                            elements.push(self.render_landing(lift, palette, cx));
                        }
                        if lift.carried.iter().any(|r| r.id() == id) {
                            continue;
                        }
                    }
                    elements.push(
                        self.motion
                            .slide(
                                task_key(id),
                                self.render_row(&row, index, now, palette, false, cx),
                            )
                            .into_any_element(),
                    );
                }
                ListItem::Composer { depth, .. } => {
                    if let Some(composer) = &self.composer {
                        elements.push(
                            div()
                                .id("list-composer")
                                .on_click(|_, _, cx| cx.stop_propagation())
                                .pl(px(GUTTER + depth as f32 * INDENT - 4.))
                                .py_2()
                                .child(composer.clone())
                                .into_any_element(),
                        );
                    }
                }
            }
        }
        elements
    }

    /// Notes where the landing is. Moving to another gap makes it grow open there; appearing, as a drag starts
    /// or comes back over the list, it is open at once.
    fn track_landing(&mut self, lift: Option<&Lift>) {
        let before = lift.map(|l| l.target.before);
        self.landing = match (self.landing, before) {
            (_, None) => None,
            (Some(landing), Some(before)) if landing.before == before => Some(landing),
            (previous, Some(before)) => {
                self.next_landing += 1;
                Some(Landing {
                    before,
                    serial: self.next_landing,
                    grows: previous.is_some(),
                })
            }
        };
    }

    /// The tasks being dragged over the list, and where they would land.
    fn lift(&self, cx: &App) -> Option<Lift> {
        let hover = self.drop_hover.as_ref().filter(|_| cx.has_active_drag())?;
        Some(Lift {
            target: self.state.drop_target(&hover.ids, hover.gap, hover.depth),
            carried: self.state.carried(&hover.ids),
            gap: hover.gap,
            height: hover.height,
        })
    }

    /// Where the dragged tasks would land, as in Todoist: a grey gap as tall as the row picked up, as deep as
    /// they would go, under the drop line. A gap that opens somewhere new grows open while the rows below glide
    /// down in step, and the one it left closes as the rows below it glide up. While the pointer is over it, it
    /// holds the gap it stands for.
    fn render_landing(&self, lift: &Lift, palette: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let depth = lift.target.depth;
        let (gap, height) = (lift.gap, lift.height);
        let ground = div()
            .absolute()
            .top_0()
            .left(px(GUTTER + depth as f32 * INDENT - 4.))
            .right_0()
            .h(height)
            .rounded_md()
            .bg(palette.landing());
        let ground = match self.landing.filter(|l| l.grows) {
            Some(landing) => ground
                .with_animation(
                    ("landing", landing.serial),
                    Animation::new(GLIDE),
                    move |ground, delta| ground.h(height * motion::ease(delta)),
                )
                .into_any_element(),
            None => ground.into_any_element(),
        };
        div()
            .id("drop-landing")
            .relative()
            .h(height)
            .on_drag_move(
                cx.listener(move |this, event: &DragMoveEvent<DraggedTasks>, _, cx| {
                    this.hover_gap(event, gap, cx)
                }),
            )
            .child(ground)
            .child(drop_line(palette, depth))
            .test_support()
            .into_any_element()
    }

    /// While a drag is held near an edge of the list, scrolls it a step each frame, then replays the pointer
    /// where it is so the rows that scroll under it update the drop line.
    fn start_autoscroll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.autoscrolling || self.autoscroll_speed == 0. {
            return;
        }
        self.autoscrolling = true;
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                let Ok(scrolling) = this.update(cx, |this, cx| this.autoscroll_step(cx)) else {
                    break;
                };
                if !scrolling {
                    break;
                }
                // Outside the update, as the replayed move reaches this view's own listeners.
                let replayed = cx.update(|window, cx| {
                    let event = MouseMoveEvent {
                        position: window.mouse_position(),
                        pressed_button: Some(MouseButton::Left),
                        modifiers: window.modifiers(),
                    };
                    window.dispatch_event(event.to_platform_input(), cx);
                });
                if replayed.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// Scrolls the list one step for the drag in progress. Returns `false`, and stops, once there is no drag,
    /// the pointer has left the edges, or the list can't scroll further that way.
    fn autoscroll_step(&mut self, cx: &mut Context<Self>) -> bool {
        let offset = self.list_scroll.offset();
        let y =
            (offset.y - px(self.autoscroll_speed)).clamp(-self.list_scroll.max_offset().y, px(0.));
        if !cx.has_active_drag() || self.autoscroll_speed == 0. || y == offset.y {
            self.autoscrolling = false;
            return false;
        }
        self.list_scroll.set_offset(point(offset.x, y));
        cx.notify();
        true
    }

    /// Notes that the dragged tasks are over the gap before row `gap`. Dragging sideways from where the drag
    /// began asks for one level deeper or shallower for every indent's width. Only a project's outline takes
    /// dropped tasks; in Today they can only be dragged to the sidebar.
    fn hover_gap(
        &mut self,
        event: &DragMoveEvent<DraggedTasks>,
        gap: usize,
        cx: &mut Context<Self>,
    ) {
        let position = event.event.position;
        if !event.bounds.contains(&position) || self.state.view == View::Today {
            return;
        }
        let (start, depth) = self.drag_origin.unwrap_or((position.x, 0));
        let shift = ((position.x - start) / px(INDENT)).round() as isize;
        let drag = event.drag(cx);
        let hover = DropHover {
            ids: drag.ids.clone(),
            height: drag.size.map_or(px(42.), |s| s.height),
            gap,
            depth: depth as isize + shift,
        };
        if self.drop_hover.as_ref() != Some(&hover) {
            self.drop_hover = Some(hover);
            cx.notify();
        }
    }

    fn render_header(
        &self,
        palette: &Palette,
        show_completed: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let name = match self.state.view {
            View::Today => "Today".to_owned(),
            View::Project(_) => self
                .state
                .current_project()
                .map(|p| p.name.clone())
                .unwrap_or_default(),
        };
        div()
            .flex()
            .items_center()
            .justify_between()
            .pl(px(GUTTER))
            .mb_3()
            .child(
                div()
                    .text_size(px(26.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(palette.text)
                    .child(name),
            )
            .child(
                Button::new("show-completed")
                    .ghost()
                    .small()
                    .icon(Icon::new(if show_completed {
                        Lucide::EyeOff
                    } else {
                        Lucide::Eye
                    }))
                    .label(if show_completed {
                        "Hide completed"
                    } else {
                        "Show completed"
                    })
                    .tooltip(shortcut("shift-secondary-c", cx))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.act(window, cx, |s| s.set_show_completed(!s.show_completed))
                    })),
            )
    }

    fn render_banners(&self, palette: &Palette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut banners = Vec::new();
        if let Some(error) = self.state.error.clone() {
            banners.push(
                banner(palette, palette.overdue.opacity(0.1), palette.overdue)
                    .child(div().flex_1().child(error))
                    .child(
                        Button::new("dismiss-error")
                            .ghost()
                            .xsmall()
                            .icon(Icon::new(Lucide::X))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.state.error = None;
                                cx.notify();
                            })),
                    )
                    .into_any_element(),
            );
        }
        if self.notifications_blocked() {
            banners.push(
                banner(palette, palette.warning_bg, palette.warning_text)
                    .child(Icon::new(Lucide::BellOff).small())
                    .child(div().flex_1().child(
                        "Notifications are off for Ostracon, so reminders won't appear. Turn them on in System Settings → Notifications.",
                    ))
                    .into_any_element(),
            );
        }
        banners
    }

    /// A row that has left the list, where it was, closing up after a moment while it fades. It takes no
    /// clicks, and tests don't see it.
    fn render_ghost(
        &self,
        ghost: &Ghost,
        now: &ZonedDateTime,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let bounds = ghost.bounds;
        let height = bounds.size.height;
        let hold = HOLD.as_secs_f32() / (HOLD + GLIDE).as_secs_f32();
        div()
            .absolute()
            .left(bounds.origin.x)
            .top(bounds.origin.y)
            .w(bounds.size.width)
            .h(height)
            .overflow_hidden()
            .child(self.render_row(&ghost.row, 0, now, palette, true, cx))
            .child(div().absolute().size_full().top_0().left_0().occlude())
            .with_animation(
                ("ghost", ghost.serial),
                Animation::new(HOLD + GLIDE),
                move |ghost, delta| {
                    // The rows below wait out the hold too, then glide up in step with its bottom edge.
                    let closed = motion::ease((delta - hold) / (1. - hold));
                    ghost.h(height * (1. - closed)).opacity(1. - closed)
                },
            )
            .into_any_element()
    }

    /// A task's row. A `ghost` is only drawn: it takes no part in dragging, and tests don't see it.
    fn render_row(
        &self,
        row: &TaskRow,
        index: usize,
        now: &ZonedDateTime,
        palette: &Palette,
        ghost: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let task = &row.task;
        let id = task.id;
        let selected = self.state.selection.contains(id);
        let completed = task.is_completed();
        let indent = row.depth as f32 * INDENT;
        let depth = row.depth;

        let chevron = row.has_children().then(|| {
            let collapsed = task.collapsed;
            div()
                .id(("chevron", id.0 as usize))
                .absolute()
                .left(px(-26.))
                .top(px(11.))
                .size(px(22.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_md()
                .cursor_pointer()
                .text_color(palette.faint)
                .hover(|d| d.bg(palette.sidebar_hover).text_color(palette.text))
                .child(
                    Icon::new(if collapsed {
                        Lucide::ChevronRight
                    } else {
                        Lucide::ChevronDown
                    })
                    .small(),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.act(window, cx, |s| s.set_collapsed(id, !collapsed));
                }))
        });

        let checkbox = div()
            .id(("check", id.0 as usize))
            .group("check")
            .flex_none()
            .mt(px(3.))
            .size(px(CHECKBOX))
            .rounded_full()
            .border(px(1.5))
            .border_color(if completed {
                palette.faint
            } else {
                palette.muted
            })
            .when(completed, |d| d.bg(palette.faint))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .child(
                div()
                    .text_color(if completed {
                        palette.page
                    } else {
                        transparent_black()
                    })
                    .when(!completed, |d| {
                        d.group_hover("check", move |s| s.text_color(palette.muted))
                    })
                    .child(Icon::new(Lucide::Check).xsmall()),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.act(window, cx, |s| s.toggle_completed_of(&[id]));
            }));

        // Today gathers tasks from every project, so each says which it is in.
        let project = (self.state.view == View::Today)
            .then(|| self.state.project_by_id(task.project_id).cloned())
            .flatten();
        let meta = row_meta(
            row,
            project.as_ref(),
            self.state.show_completed,
            now,
            palette,
        );
        let description = self.descriptions.borrow_mut().preview(
            id,
            &task.description,
            "task-description-ellipsis",
            palette,
            cx,
        );
        let drag = {
            let ids = self.state.acting_on(Some(id));
            let single = ids.len() == 1;
            DraggedTasks {
                label: if single {
                    task.name.clone().into()
                } else {
                    format!("{} tasks", ids.len()).into()
                },
                ids,
                row: single.then(|| row.clone()),
                project,
                show_completed: self.state.show_completed,
                size: self.motion.bounds_of(id).map(|b| b.size),
                inset: px(GUTTER + indent),
            }
        };
        let row = div()
            .id(("task", id.0 as usize))
            .relative()
            .pl(px(GUTTER + indent))
            .cursor_pointer()
            .when(selected, |d| d.bg(palette.row_selected))
            .when(!selected, |d| d.hover(|d| d.bg(palette.row_hover)))
            .rounded_md()
            // The drop target receives this value, not the preview view, so it must carry the ids.
            // Completed tasks aren't part of the outline, so they can't be dragged into it.
            .when(!completed && !ghost, |d| {
                d.on_drag(drag, |drag: &DraggedTasks, _, _, cx| {
                    cx.new(|_| drag.clone())
                })
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, _| {
                    this.drag_origin = Some((event.position.x, depth));
                }),
            )
            // The lower half of a row is the gap below it.
            .when(!ghost, |d| {
                d.on_drag_move(cx.listener(
                    move |this, event: &DragMoveEvent<DraggedTasks>, _, cx| {
                        let lower = event.event.position.y > event.bounds.center().y;
                        this.hover_gap(event, index + usize::from(lower), cx)
                    },
                ))
            })
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                cx.stop_propagation();
                this.click_row(id, event, window, cx)
            }))
            // A right click acts on the selection if it lands inside it, otherwise selects just this row, as in
            // Finder. It runs before the context menu is built.
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _, window, cx| {
                    if !this.state.selection.contains(id) {
                        this.act(window, cx, |s| s.select_only(id));
                    }
                }),
            )
            .child(
                div()
                    .relative()
                    .flex()
                    .gap(px(10.))
                    .py(px(9.))
                    .border_b_1()
                    .border_color(palette.hairline)
                    .children(chevron)
                    .child(checkbox)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_size(px(TASK_TEXT))
                                    .line_height(px(24.))
                                    .text_color(if completed {
                                        palette.faint
                                    } else {
                                        palette.text
                                    })
                                    .when(completed, |d| d.line_through())
                                    .child(task.name.clone()),
                            )
                            .children(description)
                            .when(!meta.is_empty(), |d| d.child(meta_line(palette, meta))),
                    ),
            );

        // The menu lives on a wrapper so the row itself can be registered for UI tests.
        if ghost {
            return row.into_any_element();
        }
        div()
            .id(("task-menu", id.0 as usize))
            .child(row.test_support())
            .context_menu(self.task_menu(completed, cx.entity().downgrade()))
            .into_any_element()
    }

    /// The task context menu. Its items are the list's own actions, sent to the list, so they act on the
    /// selection (which the right click has just set) and show their shortcuts.
    fn task_menu(
        &self,
        completed: bool,
        workspace: WeakEntity<Workspace>,
    ) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static {
        let list_focus = self.list_focus.clone();
        move |menu, window, cx| {
            let Some(workspace) = workspace.upgrade() else {
                return menu;
            };
            let (count, projects) = workspace.read_with(cx, |w, _| {
                (w.state.acting_on(None).len(), w.state.projects().to_vec())
            });
            let many = count > 1;
            let move_target = workspace.downgrade();
            menu.action_context(list_focus.clone())
                .menu_with_disabled("Open", Box::new(OpenOverview), many)
                .menu_with_disabled("Edit", Box::new(Edit), many)
                .menu_with_disabled("Add sub-task", Box::new(NewSubtask), many)
                .separator()
                .menu(
                    if completed { "Reopen" } else { "Complete" },
                    Box::new(Complete),
                )
                .submenu("Move to", window, cx, move |mut menu, _, _| {
                    for project in &projects {
                        let (pid, target) = (project.id, move_target.clone());
                        menu = menu.item(PopupMenuItem::new(project.name.clone()).on_click(
                            move |_, window, cx| {
                                if let Some(target) = target.upgrade() {
                                    target.update(cx, |this, cx| {
                                        this.act(window, cx, |s| {
                                            let ids = s.acting_on(None);
                                            s.move_to_project(&ids, pid);
                                        })
                                    });
                                }
                            },
                        ));
                    }
                    menu
                })
                .separator()
                .menu(
                    if many {
                        format!("Delete {count} tasks…")
                    } else {
                        "Delete…".to_owned()
                    },
                    Box::new(Delete),
                )
        }
    }

    /// ⌘-click toggles, ⇧-click extends, and a plain click opens the overview, as in Todoist. An open composer
    /// closes for it, first asking whether to discard anything unsaved in it.
    fn click_row(
        &mut self,
        id: TaskId,
        event: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let modifiers = event.modifiers();
        if modifiers.secondary(cx) {
            self.act(window, cx, |s| s.toggle_selection(id));
        } else if modifiers.shift {
            self.act(window, cx, |s| s.extend_selection_to(id));
        } else if self.state.composer.is_in_list()
            && self
                .composer
                .as_ref()
                .is_some_and(|c| c.read(cx).has_changes(cx))
        {
            self.act(window, cx, |s| s.request_discard_to_open(id));
            // The dialog takes the keyboard, so Return discards and Esc goes back to the composer.
            window.focus(&self.modal_focus, cx);
        } else {
            self.act(window, cx, |s| {
                s.select_only(id);
                s.open_overview(id);
            });
        }
    }
}

/// How far the list scrolls each frame for a drag at `y`: faster the nearer it is to the top (negative) or
/// bottom edge, and not at all away from them.
fn autoscroll_speed(list: Bounds<Pixels>, y: Pixels) -> f32 {
    const EDGE: f32 = 56.;
    const FASTEST: f32 = 18.;
    let from_top = f32::from(y - list.top());
    let from_bottom = f32::from(list.bottom() - y);
    if from_top < EDGE {
        -FASTEST * (1. - from_top.max(0.) / EDGE)
    } else if from_bottom < EDGE {
        FASTEST * (1. - from_bottom.max(0.) / EDGE)
    } else {
        0.
    }
}

/// The details under a task's name: when it is due, its reminders and subtasks, and in Today (when `project`
/// is given) the project it is in, at the right as in Todoist.
pub fn row_meta(
    row: &TaskRow,
    project: Option<&Project>,
    show_completed: bool,
    now: &ZonedDateTime,
    palette: &Palette,
) -> Vec<AnyElement> {
    let task = &row.task;
    let today = project.is_some();
    let mut meta: Vec<AnyElement> = Vec::new();
    // Today's section needs no "Today" on every task, only the time of those that have one.
    let due_label = task.due.and_then(|due| match due.time {
        _ if !today || due.days_from(now) != 0 => Some(format::due_label(due, now)),
        Some(time) => Some(time.strftime("%H:%M").to_string()),
        None => None,
    });
    if let (Some(due), Some(label)) = (task.due, due_label) {
        let color = if task.is_completed() {
            palette.faint
        } else {
            palette.urgency(format::urgency(due, now))
        };
        meta.push(
            div()
                .flex()
                .items_center()
                .gap_1()
                .text_color(color)
                .child(Icon::new(Lucide::Calendar).xsmall())
                .child(label)
                .into_any_element(),
        );
    }
    if !task.reminders.is_empty() {
        meta.push(
            div()
                .flex()
                .items_center()
                .gap_0p5()
                .child(Icon::new(Lucide::Bell).xsmall())
                .when(task.reminders.len() > 1, |d| {
                    d.child(task.reminders.len().to_string())
                })
                .into_any_element(),
        );
    }
    if row.subtask_count > 0 {
        meta.push(
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(Icon::new(Lucide::GitBranch).xsmall())
                .child(format!(
                    "{}/{}",
                    row.completed_subtask_count, row.subtask_count
                ))
                .into_any_element(),
        );
    }
    // Today never shows subtasks beneath their parent, so none are hidden there.
    let hidden = row.hidden_completed_count();
    if hidden > 0 && !show_completed && !today {
        meta.push(
            div()
                .child(format!("{hidden} completed hidden"))
                .into_any_element(),
        );
    }
    if let Some(project) = project {
        meta.push(
            div()
                .ml_auto()
                .flex()
                .items_center()
                .gap_1()
                .child(project.name.clone())
                .child(
                    Icon::new(if project.is_inbox {
                        Lucide::Inbox
                    } else {
                        Lucide::Hash
                    })
                    .xsmall()
                    .text_color(theme::project_color(project.color)),
                )
                .into_any_element(),
        );
    }
    meta
}

pub fn meta_line(palette: &Palette, meta: Vec<AnyElement>) -> Div {
    div()
        .flex()
        .items_center()
        .gap_3()
        .text_size(px(META_TEXT))
        .text_color(palette.muted)
        .children(meta)
}

/// Tasks dragged over the list: where they would land, the rows they take along, and how tall a gap they need.
struct Lift {
    target: DropTarget,
    carried: Vec<TaskRow>,
    /// The gap the pointer is over, which the landing holds while the pointer is over it.
    gap: usize,
    height: Pixels,
}

/// Where dropped tasks would go: a line along the top of the row they would go above, `depth` levels in,
/// starting from a ring as in Todoist.
fn drop_line(palette: &Palette, depth: usize) -> Div {
    const RING: f32 = 8.;
    div()
        .absolute()
        .top(px(-1.))
        .left(px(GUTTER + depth as f32 * INDENT - 4.))
        .right_0()
        .h(px(2.))
        .rounded_full()
        .bg(palette.accent)
        .child(
            div()
                .absolute()
                .top(px(1. - RING / 2.))
                .left(px(-RING / 2.))
                .size(px(RING))
                .rounded_full()
                .border(px(2.))
                .border_color(palette.accent)
                .bg(palette.page),
        )
}

/// A heading over a section of Today's list.
fn section_heading(palette: &Palette, text: String) -> Div {
    div()
        .ml(px(GUTTER))
        .mt_4()
        .pb_1p5()
        .border_b_1()
        .border_color(palette.hairline)
        .text_size(px(14.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(palette.text)
        .child(text)
}

fn banner(palette: &Palette, background: Hsla, text: Hsla) -> Div {
    let _ = palette;
    div()
        .flex()
        .items_center()
        .gap_2()
        .ml(px(GUTTER))
        .mb_3()
        .px_3()
        .py_2()
        .rounded_lg()
        .bg(background)
        .text_color(text)
        .text_size(px(13.))
}
