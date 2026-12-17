//! Headless GPUI tests: the real Workspace in a test window, driven with keystrokes.

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::component::{Root, Theme};
use gpui_kit::{AppContext as _, Entity, Hsla, TestAppContext, VisualTestContext, rgb};
use ostracon_app::state::{AppState, Composer, Dialog, View};
use ostracon_app::ui::motion::GLIDE;
use ostracon_app::ui::{theme, workspace::Workspace};
use ostracon_core::settings::{Appearance, Scheme};
use ostracon_core::{Due, NewTask, ProjectColor, Repository};

fn open(
    cx: &mut TestAppContext,
    seed: impl FnOnce(&Repository),
) -> (Entity<Workspace>, &mut VisualTestContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        ostracon_app::ui::bind_keys(cx);
    });
    let repo = Repository::in_memory().unwrap();
    seed(&repo);
    let state = AppState::new(repo, None);
    let slot: Rc<RefCell<Option<Entity<Workspace>>>> = Rc::default();
    let captured = slot.clone();
    let (_root, cx) = cx.add_window_view(move |window, cx| {
        let workspace = cx.new(|cx| Workspace::new(state, None, window, cx));
        *captured.borrow_mut() = Some(workspace.clone());
        Root::new(workspace, window, cx)
    });
    cx.run_until_parked();
    let workspace = slot.borrow().clone().unwrap();
    (workspace, cx)
}

fn names(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
    workspace.read_with(cx, |w, _| {
        w.state
            .rows()
            .iter()
            .map(|r| format!("{}{}", "  ".repeat(r.depth), r.task.name))
            .collect()
    })
}

#[gpui_kit::test]
fn quick_add_from_the_keyboard(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx, |repo| {
        repo.create_project("Home Admin", ProjectColor::Green)
            .unwrap();
    });
    cx.simulate_keystrokes("a");
    cx.run_until_parked();
    assert_eq!(
        workspace.read_with(cx, |w, _| w.state.composer),
        Composer::Adding { parent: None }
    );

    cx.simulate_input("Pay rent tomorrow 9am !1h ");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let task = workspace.read_with(cx, |w, _| w.state.rows()[0].task.clone());
    assert_eq!(task.name, "Pay rent");
    assert!(task.due.is_some_and(|d| d.has_time()));
    assert_eq!(task.reminders.len(), 1);
    assert_eq!(
        workspace.read_with(cx, |w, _| w.state.composer),
        Composer::Adding { parent: None },
        "Return leaves a fresh composer open"
    );

    // #project autocomplete: type a partial name, accept with Tab.
    cx.simulate_input("Fix boiler #hom");
    cx.simulate_keystrokes("tab enter");
    cx.run_until_parked();
    let toast = workspace.read_with(cx, |w, _| w.state.toast.as_ref().map(|t| t.message.clone()));
    assert_eq!(toast.as_deref(), Some("Task added to Home Admin"));

    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(
        workspace.read_with(cx, |w, _| w.state.composer),
        Composer::Closed
    );
}

#[gpui_kit::test]
fn backspace_over_a_block_keeps_the_word(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx, |_| {});
    cx.simulate_keystrokes("a");
    cx.simulate_input("Plan monday ");
    // Delete the space, then backspace over the "monday" block: it becomes plain text.
    cx.simulate_keystrokes("backspace backspace");
    cx.simulate_input("'s standup");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let task = workspace.read_with(cx, |w, _| w.state.rows()[0].task.clone());
    assert_eq!(task.name, "Plan monday's standup");
    assert_eq!(task.due, None);
}

#[gpui_kit::test]
fn list_keyboard_flow(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx, |repo| {
        for name in ["A", "B", "C"] {
            repo.add_task(NewTask {
                name: name.into(),
                ..Default::default()
            })
            .unwrap();
        }
    });
    cx.simulate_keystrokes("j j tab");
    cx.run_until_parked();
    assert_eq!(names(&workspace, cx), ["A", "  B", "C"]);
    cx.simulate_keystrokes("shift-tab k alt-secondary-down");
    cx.run_until_parked();
    assert_eq!(names(&workspace, cx), ["B", "A", "C"]);
    cx.simulate_keystrokes("space");
    cx.run_until_parked();
    assert_eq!(names(&workspace, cx), ["B", "C"]);
    cx.simulate_keystrokes("secondary-z");
    cx.run_until_parked();
    assert_eq!(names(&workspace, cx), ["B", "A", "C"]);
    cx.simulate_keystrokes("backspace");
    cx.run_until_parked();
    assert!(matches!(
        workspace.read_with(cx, |w, _| w.state.dialog.clone()),
        Dialog::ConfirmDeleteTasks(_)
    ));
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(
        names(&workspace, cx),
        ["B", "A"],
        "after undo the selection stayed on C"
    );
}

#[gpui_kit::test]
fn cmd_enter_saves_the_composer(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx, |_| {});
    cx.simulate_keystrokes("a");
    cx.simulate_input("A");
    cx.simulate_keystrokes("secondary-enter escape");
    cx.run_until_parked();
    assert_eq!(names(&workspace, cx), ["A"]);

    cx.simulate_keystrokes("j enter end");
    cx.simulate_input(" two");
    cx.simulate_keystrokes("secondary-enter");
    cx.run_until_parked();
    assert_eq!(names(&workspace, cx), ["A two"]);
    assert_eq!(
        workspace.read_with(cx, |w, _| w.state.composer),
        Composer::Closed
    );
}

#[gpui_kit::test]
fn typing_in_the_composer_never_triggers_list_shortcuts(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx, |_| {});
    cx.simulate_keystrokes("a");
    cx.simulate_input("aqjk");
    cx.simulate_keystrokes("space enter");
    cx.run_until_parked();
    assert_eq!(names(&workspace, cx), ["aqjk"]);
}

#[gpui_kit::test]
fn editing_in_place_and_the_overview(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx, |repo| {
        repo.add_task(NewTask {
            name: "Review friday notes".into(),
            ..Default::default()
        })
        .unwrap();
    });
    cx.simulate_keystrokes("j enter");
    cx.run_until_parked();
    assert!(matches!(
        workspace.read_with(cx, |w, _| w.state.composer),
        Composer::Editing { .. }
    ));
    cx.simulate_keystrokes("end");
    cx.simulate_input(" v2");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let task = workspace.read_with(cx, |w, _| w.state.rows()[0].task.clone());
    assert_eq!(
        task.name, "Review friday notes v2",
        "an existing name is never re-read"
    );
    assert_eq!(task.due, None);

    cx.simulate_keystrokes("secondary-o");
    cx.run_until_parked();
    assert_eq!(
        workspace.read_with(cx, |w, _| w.state.overview),
        Some(task.id)
    );
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(workspace.read_with(cx, |w, _| w.state.overview), None);
}

#[gpui_kit::test]
fn dragging_a_task_onto_a_project_moves_it(cx: &mut TestAppContext) {
    use gpui_kit::test::TestWindowExt as _;
    let mut garden = None;
    let (workspace, cx) = open(cx, |repo| {
        garden = Some(
            repo.create_project("Garden", ProjectColor::Green)
                .unwrap()
                .id,
        );
        repo.add_task(NewTask {
            name: "Water plants".into(),
            ..Default::default()
        })
        .unwrap();
    });
    let garden = garden.unwrap();
    let task = workspace.read_with(cx, |w, _| w.state.rows()[0].id());
    cx.update(|window, cx| {
        window.drag_to(
            ("task", task.0 as usize),
            ("project", garden.0 as usize),
            cx,
        )
    });
    cx.run_until_parked();
    let project = workspace.read_with(cx, |w, _| w.state.task(task).unwrap().project_id);
    assert_eq!(project, garden);
}

#[gpui_kit::test]
fn dragging_a_task_within_the_list_reorders_and_nests_it(cx: &mut TestAppContext) {
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{point, px};
    let (workspace, cx) = open(cx, |repo| {
        for name in ["A", "B", "C"] {
            repo.add_task(NewTask {
                name: name.into(),
                ..Default::default()
            })
            .unwrap();
        }
    });
    let ids = workspace.read_with(cx, |w, _| {
        w.state.rows().iter().map(|r| r.id()).collect::<Vec<_>>()
    });
    let row = |id: ostracon_core::TaskId| ("task", id.0 as usize);
    // Onto the top half of A: straight above it.
    cx.update(|window, cx| window.drag_to(row(ids[2]), row(ids[0]), cx));
    cx.run_until_parked();
    assert_eq!(names(&workspace, cx), ["C", "A", "B"]);

    // Onto the bottom half of A, and an indent's width to the right: a subtask of A.
    let (from, to) = cx.update(|window, _| {
        (
            window.find(row(ids[1])).bounds().center(),
            window.find(row(ids[0])).bounds(),
        )
    });
    let to = point(from.x + px(28.), to.bottom() - px(4.));
    cx.update(|window, cx| window.drag(from, to, cx));
    cx.run_until_parked();
    assert_eq!(names(&workspace, cx), ["C", "A", "  B"]);
}

#[gpui_kit::test]
fn holding_a_drag_at_the_bottom_edge_scrolls_the_list(cx: &mut TestAppContext) {
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        InputEvent as _, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
        point, px,
    };
    let (workspace, cx) = open(cx, |repo| {
        for i in 0..80 {
            repo.add_task(NewTask {
                name: format!("Task {i}"),
                ..Default::default()
            })
            .unwrap();
        }
    });
    let first = workspace.read_with(cx, |w, _| w.state.rows()[0].id());
    let (from, bottom) = cx.update(|window, _| {
        (
            window.find(("task", first.0 as usize)).bounds().center(),
            window.viewport_size().height,
        )
    });
    let edge = point(from.x, bottom - px(8.));
    let pointer = |position| MouseMoveEvent {
        position,
        pressed_button: Some(MouseButton::Left),
        modifiers: Modifiers::default(),
    };
    cx.update(|window, cx| {
        window.dispatch_event(pointer(from).to_platform_input(), cx);
        window.dispatch_event(
            MouseDownEvent {
                button: MouseButton::Left,
                position: from,
                click_count: 1,
                ..Default::default()
            }
            .to_platform_input(),
            cx,
        );
        window.render_frame(cx);
        for y in [from.y + px(20.), edge.y] {
            window.dispatch_event(pointer(point(from.x, y)).to_platform_input(), cx);
            window.render_frame(cx);
        }
    });
    for _ in 0..200 {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(16));
        cx.update(|window, cx| window.render_frame(cx));
    }
    cx.run_until_parked();
    let offset = workspace.read_with(cx, |w, _| w.list_scroll.offset().y);
    assert!(offset < px(0.), "the list scrolled down, to {offset:?}");

    cx.update(|window, cx| {
        window.dispatch_event(
            MouseUpEvent {
                button: MouseButton::Left,
                position: edge,
                click_count: 1,
                ..Default::default()
            }
            .to_platform_input(),
            cx,
        )
    });
    cx.run_until_parked();
    let names = names(&workspace, cx);
    assert_eq!(
        names.last().map(String::as_str),
        Some("Task 0"),
        "scrolled to the end, so the task drops last: {names:?}"
    );
}

#[gpui_kit::test]
fn right_click_menu_selects_the_row_and_deletes_it(cx: &mut TestAppContext) {
    use gpui_kit::test::TestWindowExt as _;
    let (workspace, cx) = open(cx, |repo| {
        for name in ["A", "B"] {
            repo.add_task(NewTask {
                name: name.into(),
                ..Default::default()
            })
            .unwrap();
        }
    });
    let (a, b) = workspace.read_with(cx, |w, _| (w.state.rows()[0].id(), w.state.rows()[1].id()));
    cx.simulate_keystrokes("j");
    cx.run_until_parked();
    assert!(workspace.read_with(cx, |w, _| w.state.selection.contains(a)));

    cx.update(|window, cx| window.right_click(("task", b.0 as usize), cx));
    cx.run_until_parked();
    assert_eq!(
        workspace.read_with(cx, |w, _| w.state.acting_on(None)),
        [b],
        "a right click outside the selection selects that row"
    );
    // Open, Edit, Add sub-task, —, Complete, Move to, —, Delete…
    cx.update(|window, cx| window.within("popup-menu").click(7usize, cx));
    cx.run_until_parked();
    assert_eq!(
        workspace.read_with(cx, |w, _| w.state.dialog.clone()),
        Dialog::ConfirmDeleteTasks(vec![b])
    );
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(names(&workspace, cx), ["A"]);
}

#[gpui_kit::test]
fn clicking_the_list_outside_the_rows_clears_the_selection(cx: &mut TestAppContext) {
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{Modifiers, point, px};
    let (workspace, cx) = open(cx, |repo| {
        for name in ["A", "B"] {
            repo.add_task(NewTask {
                name: name.into(),
                ..Default::default()
            })
            .unwrap();
        }
    });
    let (a, b) = workspace.read_with(cx, |w, _| (w.state.rows()[0].id(), w.state.rows()[1].id()));
    cx.simulate_keystrokes("j shift-down");
    cx.run_until_parked();
    assert_eq!(
        workspace.read_with(cx, |w, _| w.state.acting_on(None)),
        [a, b]
    );

    // ⌘-clicking a row changes the selection rather than clearing it.
    cx.update(|window, cx| {
        window.click_with_modifiers(("task", b.0 as usize), Modifiers::secondary_key(cx), cx)
    });
    cx.run_until_parked();
    assert_eq!(workspace.read_with(cx, |w, _| w.state.acting_on(None)), [a]);

    // The padding above the header.
    cx.update(|window, cx| window.click_at("task-list", point(px(8.), px(8.)), cx));
    cx.run_until_parked();
    assert!(workspace.read_with(cx, |w, _| w.state.selection.is_empty()));
}

#[gpui_kit::test]
fn escape_closes_an_overview_picker_then_the_overview(cx: &mut TestAppContext) {
    use gpui_kit::test::TestWindowExt as _;
    let (workspace, cx) = open(cx, |repo| {
        repo.add_task(NewTask {
            name: "A".into(),
            ..Default::default()
        })
        .unwrap();
    });
    cx.simulate_keystrokes("j secondary-o");
    cx.run_until_parked();
    for button in ["overview-date", "overview-reminders"] {
        cx.update(|window, cx| window.click(button, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(
            workspace.read_with(cx, |w, _| w.state.overview.is_some()),
            "the first Esc closes only the picker"
        );
    }
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(workspace.read_with(cx, |w, _| w.state.overview), None);
}

#[gpui_kit::test]
fn the_overview_adds_subtasks_with_the_full_composer(cx: &mut TestAppContext) {
    use gpui_kit::test::TestWindowExt as _;
    let (workspace, cx) = open(cx, |repo| {
        repo.add_task(NewTask {
            name: "A".into(),
            ..Default::default()
        })
        .unwrap();
    });
    cx.simulate_keystrokes("j secondary-o");
    cx.run_until_parked();
    cx.update(|window, cx| window.click("overview-add-subtask", cx));
    cx.run_until_parked();
    assert!(matches!(
        workspace.read_with(cx, |w, _| w.state.composer),
        Composer::AddingInOverview { .. }
    ));

    cx.simulate_input("B tomorrow ");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(names(&workspace, cx), ["A", "  B"]);
    assert!(workspace.read_with(cx, |w, _| w.state.rows()[1].task.due.is_some()));

    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(
        workspace.read_with(cx, |w, _| (w.state.composer, w.state.overview.is_some())),
        (Composer::Closed, true),
        "the first Esc closes only the composer"
    );
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(workspace.read_with(cx, |w, _| w.state.overview), None);
}

#[gpui_kit::test]
fn a_subtask_overview_opens_its_parent(cx: &mut TestAppContext) {
    use gpui_kit::test::TestWindowExt as _;
    let (workspace, cx) = open(cx, |repo| {
        let a = repo
            .add_task(NewTask {
                name: "A".into(),
                ..Default::default()
            })
            .unwrap();
        repo.add_task(NewTask {
            name: "B".into(),
            parent_id: Some(a.id),
            ..Default::default()
        })
        .unwrap();
    });
    let (a, b) = workspace.read_with(cx, |w, _| {
        (w.state.rows()[0].task.id, w.state.rows()[1].task.id)
    });
    cx.simulate_keystrokes("j j secondary-o");
    cx.run_until_parked();
    assert_eq!(workspace.read_with(cx, |w, _| w.state.overview), Some(b));
    cx.update(|window, cx| window.click("overview-parent", cx));
    cx.run_until_parked();
    assert_eq!(workspace.read_with(cx, |w, _| w.state.overview), Some(a));
}

#[gpui_kit::test]
fn deleting_from_the_overview(cx: &mut TestAppContext) {
    use gpui_kit::test::TestWindowExt as _;
    let (workspace, cx) = open(cx, |repo| {
        for name in ["A", "B"] {
            repo.add_task(NewTask {
                name: name.into(),
                ..Default::default()
            })
            .unwrap();
        }
    });
    cx.simulate_keystrokes("j secondary-o");
    cx.run_until_parked();
    cx.update(|window, cx| window.click("overview-more", cx));
    cx.run_until_parked();
    cx.update(|window, cx| window.within("popup-menu").click(0usize, cx));
    cx.run_until_parked();
    assert!(matches!(
        workspace.read_with(cx, |w, _| w.state.dialog.clone()),
        Dialog::ConfirmDeleteTasks(_)
    ));
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(names(&workspace, cx), ["B"]);
    assert_eq!(workspace.read_with(cx, |w, _| w.state.overview), None);
}

#[gpui_kit::test]
fn the_overview_name_reads_a_project_typed_into_it(cx: &mut TestAppContext) {
    use gpui_kit::test::TestWindowExt as _;
    let (workspace, cx) = open(cx, |repo| {
        repo.create_project("Garden", ProjectColor::Green).unwrap();
        for name in ["A", "B"] {
            repo.add_task(NewTask {
                name: name.into(),
                ..Default::default()
            })
            .unwrap();
        }
    });
    cx.simulate_keystrokes("j secondary-o");
    cx.run_until_parked();
    cx.update(|window, cx| window.click("overview-name", cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("end");
    cx.simulate_input(" two #Garden ");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let (task, garden) = workspace.read_with(cx, |w, _| {
        let task = w.state.task(w.state.overview.unwrap()).unwrap().clone();
        let garden = w
            .state
            .projects()
            .iter()
            .find(|p| p.name == "Garden")
            .unwrap()
            .id;
        (task, garden)
    });
    assert_eq!(task.name, "A two");
    assert_eq!(task.project_id, garden);
    assert_eq!(
        names(&workspace, cx),
        ["A two", "B"],
        "it stays in the list"
    );
    assert!(
        workspace.read_with(cx, |w, _| w.overview.as_ref().unwrap().editor.is_none()),
        "Return saves and closes the editor"
    );

    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(names(&workspace, cx), ["B"]);
}

#[gpui_kit::test]
fn the_overview_removes_a_tasks_date(cx: &mut TestAppContext) {
    use gpui_kit::test::TestWindowExt as _;
    let (workspace, cx) = open(cx, |repo| {
        repo.add_task(NewTask {
            name: "A".into(),
            due: Some(Due::day(jiff::civil::date(2026, 11, 20))),
            ..Default::default()
        })
        .unwrap();
    });
    cx.simulate_keystrokes("j secondary-o");
    cx.run_until_parked();
    cx.update(|window, cx| window.click("overview-date-clear", cx));
    cx.run_until_parked();
    assert_eq!(workspace.read_with(cx, |w, _| w.state.tasks()[0].due), None);
}

#[gpui_kit::test]
fn overview_side_values_sit_flush_with_their_labels(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx, |repo| {
        let project = repo
            .create_project("close to the edge", ProjectColor::Blue)
            .unwrap();
        repo.add_task(NewTask {
            name: "Siberian Khatru".into(),
            project_id: Some(project.id),
            due: Some(Due::day(jiff::civil::date(2026, 11, 20))),
            ..Default::default()
        })
        .unwrap();
    });
    let id = workspace.read_with(cx, |w, _| w.state.tasks()[0].id);
    workspace.update_in(cx, |w, window, cx| {
        w.act(window, cx, |s| s.open_overview(id))
    });
    cx.run_until_parked();
    // The project value is wrapped in a dropdown menu and the date's isn't. Stretched across the side panel,
    // either button would centre its icon and text instead of lining them up with the label.
    for (label, value) in [
        ("overview-label-Project", "overview-project"),
        ("overview-label-Date", "overview-date"),
    ] {
        let label = cx.debug_bounds(label).expect(label);
        let value = cx.debug_bounds(value).expect(value);
        assert_eq!(value.left(), label.left(), "{value:?} under {label:?}");
    }
}

#[gpui_kit::test]
fn the_overview_edits_only_on_save(cx: &mut TestAppContext) {
    use gpui_kit::test::TestWindowExt as _;
    let (workspace, cx) = open(cx, |repo| {
        repo.add_task(NewTask {
            name: "A".into(),
            ..Default::default()
        })
        .unwrap();
    });
    let name = |workspace: &Entity<Workspace>, cx: &mut VisualTestContext| {
        workspace.read_with(cx, |w, _| w.state.rows()[0].task.name.clone())
    };
    let editing = |workspace: &Entity<Workspace>, cx: &mut VisualTestContext| {
        workspace.read_with(cx, |w, _| w.overview.as_ref().unwrap().editor.is_some())
    };
    cx.simulate_keystrokes("j secondary-o");
    cx.run_until_parked();
    assert!(
        !editing(&workspace, cx),
        "it opens showing the name, not editing it"
    );

    // Cancel throws the edit away.
    cx.update(|window, cx| window.click("overview-name", cx));
    cx.run_until_parked();
    assert!(editing(&workspace, cx));
    cx.simulate_keystrokes("end");
    cx.simulate_input(" two");
    cx.update(|window, cx| window.click("overview-cancel", cx));
    cx.run_until_parked();
    assert!(!editing(&workspace, cx));
    assert_eq!(name(&workspace, cx), "A");

    // So does Esc, and the overview stays open for the next.
    cx.simulate_keystrokes("enter end");
    cx.simulate_input(" two");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(name(&workspace, cx), "A");
    assert!(workspace.read_with(cx, |w, _| w.state.overview.is_some()));

    // Save writes it.
    cx.update(|window, cx| window.click("overview-description", cx));
    cx.run_until_parked();
    cx.simulate_input("Notes");
    cx.update(|window, cx| window.click("overview-save", cx));
    cx.run_until_parked();
    assert!(!editing(&workspace, cx));
    assert_eq!(
        workspace.read_with(cx, |w, _| w.state.rows()[0].task.description.clone()),
        "Notes"
    );

    // So does Cmd/Ctrl-Enter, from the description without adding a line, and from the name.
    cx.update(|window, cx| window.click("overview-description", cx));
    cx.run_until_parked();
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-down"
    } else {
        "ctrl-end"
    });
    cx.simulate_input(" more");
    cx.simulate_keystrokes("secondary-enter");
    cx.run_until_parked();
    assert!(!editing(&workspace, cx));
    assert_eq!(
        workspace.read_with(cx, |w, _| w.state.rows()[0].task.description.clone()),
        "Notes more"
    );
    cx.simulate_keystrokes("enter end");
    cx.simulate_input(" two");
    cx.simulate_keystrokes("secondary-enter");
    cx.run_until_parked();
    assert!(!editing(&workspace, cx));
    assert_eq!(name(&workspace, cx), "A two");
}

#[gpui_kit::test]
fn closing_the_overview_asks_before_discarding_an_edit(cx: &mut TestAppContext) {
    use gpui_kit::test::TestWindowExt as _;
    let (workspace, cx) = open(cx, |repo| {
        for name in ["A", "B"] {
            repo.add_task(NewTask {
                name: name.into(),
                ..Default::default()
            })
            .unwrap();
        }
    });
    cx.simulate_keystrokes("j secondary-o");
    cx.run_until_parked();
    cx.update(|window, cx| window.click("overview-name", cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("end");
    cx.simulate_input(" two");

    cx.update(|window, cx| window.click("overview-close", cx));
    cx.run_until_parked();
    assert_eq!(
        workspace.read_with(cx, |w, _| w.state.dialog.clone()),
        Dialog::ConfirmDiscard(None)
    );
    // Esc goes back to the edit, which is still there to save.
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(
        workspace.read_with(cx, |w, _| w.state.dialog.clone()),
        Dialog::None
    );
    cx.simulate_input("!");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(names(&workspace, cx), ["A two!", "B"]);

    // Stepping away from an unsaved edit asks too; discarding moves on without it.
    cx.simulate_keystrokes("enter");
    cx.simulate_input("?");
    cx.update(|window, cx| window.click("overview-next", cx));
    cx.run_until_parked();
    let b = workspace.read_with(cx, |w, _| w.state.rows()[1].task.id);
    assert_eq!(
        workspace.read_with(cx, |w, _| w.state.dialog.clone()),
        Dialog::ConfirmDiscard(Some(b))
    );
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(workspace.read_with(cx, |w, _| w.state.overview), Some(b));
    assert_eq!(names(&workspace, cx), ["A two!", "B"]);

    // Without changes, it closes straight away.
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    cx.update(|window, cx| window.click("overview-close", cx));
    cx.run_until_parked();
    assert_eq!(workspace.read_with(cx, |w, _| w.state.overview), None);
}

#[gpui_kit::test]
fn an_overview_description_lines_up_with_the_name(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx, |repo| {
        repo.add_task(NewTask {
            name: "A".into(),
            description: "Notes".into(),
            ..Default::default()
        })
        .unwrap();
    });
    let id = workspace.read_with(cx, |w, _| w.state.tasks()[0].id);
    workspace.update_in(cx, |w, window, cx| {
        w.act(window, cx, |s| s.open_overview(id))
    });
    cx.run_until_parked();
    // Both sit in the same padding, so with no icon before it the description's text starts with the name's.
    let name = cx.debug_bounds("overview-name").expect("name");
    let text = cx
        .debug_bounds("overview-description-text")
        .expect("description");
    assert_eq!(text.left(), name.left() + gpui_kit::px(8.));
}

#[gpui_kit::test]
fn a_row_ends_its_description_in_an_ellipsis_only_when_it_is_cut_short(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx, |repo| {
        for (name, description) in [
            ("Short", "Notes".to_owned()),
            (
                "Long",
                "A description much too long for one row. ".repeat(20),
            ),
        ] {
            repo.add_task(NewTask {
                name: name.into(),
                description,
                ..Default::default()
            })
            .unwrap();
        }
    });
    let ids = workspace.read_with(cx, |w, _| {
        w.state
            .rows()
            .iter()
            .map(|r| r.task.id.0)
            .collect::<Vec<_>>()
    });
    assert_eq!(ids, [1, 2]);
    // The view only knows it cut the text short once it has been drawn.
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    assert_eq!(cx.debug_bounds("task-description-ellipsis-1"), None);
    assert!(cx.debug_bounds("task-description-ellipsis-2").is_some());
}

#[gpui_kit::test]
fn the_overview_shows_its_subtasks_descriptions(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx, |repo| {
        let a = repo
            .add_task(NewTask {
                name: "A".into(),
                ..Default::default()
            })
            .unwrap();
        repo.add_task(NewTask {
            name: "B".into(),
            parent_id: Some(a.id),
            description: "A description much too long for one row. ".repeat(20),
            ..Default::default()
        })
        .unwrap();
    });
    let a = workspace.read_with(cx, |w, _| w.state.rows()[0].task.id);
    workspace.update_in(cx, |w, window, cx| {
        w.act(window, cx, |s| s.open_overview(a))
    });
    cx.run_until_parked();
    // As in the list, it is cut to one row, which the view only knows once it has been drawn.
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    assert!(cx.debug_bounds("subtask-description-ellipsis-2").is_some());
}

#[gpui_kit::test]
fn the_overview_editor_shows_the_description_icon_only_while_it_is_empty(cx: &mut TestAppContext) {
    use gpui_kit::test::TestWindowExt as _;
    let (_workspace, cx) = open(cx, |repo| {
        repo.add_task(NewTask {
            name: "A".into(),
            ..Default::default()
        })
        .unwrap();
    });
    cx.simulate_keystrokes("j secondary-o");
    cx.run_until_parked();
    cx.update(|window, cx| window.click("overview-description", cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("overview-editor-icon").is_some());
    cx.simulate_input("N");
    cx.run_until_parked();
    assert!(cx.debug_bounds("overview-editor-icon").is_none());
    cx.simulate_keystrokes("backspace");
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("overview-editor-icon").is_some(),
        "it comes back once the description is empty again"
    );
}

#[gpui_kit::test]
fn the_overview_description_keeps_its_size_when_editing_starts(cx: &mut TestAppContext) {
    // The editor opens its description as many rows tall as it was drawn outside it, as it can't measure its
    // own text until it has been laid out; that only holds while both wrap and space their lines alike.
    let (workspace, cx) = open(cx, |repo| {
        repo.add_task(NewTask {
            name: "A".into(),
            description: "Bring the agenda, the minutes and the budget. ".repeat(10),
            ..Default::default()
        })
        .unwrap();
    });
    cx.simulate_keystrokes("j secondary-o");
    cx.run_until_parked();
    let shown = cx.debug_bounds("overview-description").unwrap();
    workspace.update_in(cx, |w, window, cx| w.edit_overview(true, window, cx));
    cx.run_until_parked();
    let editing = cx.debug_bounds("overview-editor-description").unwrap();
    assert!(
        shown.size.height > gpui_kit::px(100.),
        "it wraps: {shown:?}"
    );
    assert_eq!(editing.size, shown.size);
}

#[gpui_kit::test]
fn a_long_name_wraps_when_editing_as_it_does_when_shown(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx, |repo| {
        repo.add_task(NewTask {
            name: "Bring the agenda, the minutes and the budget ".repeat(4),
            ..Default::default()
        })
        .unwrap();
    });
    cx.simulate_keystrokes("j secondary-o");
    cx.run_until_parked();
    let shown = cx.debug_bounds("overview-name").unwrap();
    workspace.update_in(cx, |w, window, cx| w.edit_overview(false, window, cx));
    cx.run_until_parked();
    let editing = cx.debug_bounds("overview-editor-name").unwrap();
    assert!(shown.size.height > gpui_kit::px(28.), "it wraps: {shown:?}");
    assert_eq!(editing.size.height, shown.size.height);
}

#[gpui_kit::test]
fn schemes_recolour_the_app_and_its_components(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx, |_| {});
    let flexoki_paper = Hsla::from(rgb(0xfffcf0));
    let flexoki_black = Hsla::from(rgb(0x100f0f));
    let colours = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| (theme::palette(cx).page, Theme::global(cx).background))
    };

    workspace.update_in(cx, |w, window, cx| {
        w.set_appearance(Appearance::Light, window, cx);
        w.set_scheme(Scheme::Flexoki, window, cx);
    });
    assert_eq!(colours(cx), (flexoki_paper, flexoki_paper));

    workspace.update_in(cx, |w, window, cx| {
        w.set_appearance(Appearance::Dark, window, cx)
    });
    assert_eq!(colours(cx), (flexoki_black, flexoki_black));

    workspace.update_in(cx, |w, window, cx| {
        w.set_scheme(Scheme::Classic, window, cx)
    });
    let (page, background) = colours(cx);
    assert_ne!(page, flexoki_black);
    assert_ne!(background, flexoki_black);
}

#[gpui_kit::test]
fn every_vendored_scheme_has_a_light_and_a_dark_theme(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx, |_| {});
    for scheme in [
        Scheme::Flexoki,
        Scheme::Merino,
        Scheme::MadoromiHaru,
        Scheme::MadoromiNatsu,
        Scheme::MadoromiAki,
        Scheme::MadoromiFuyu,
    ] {
        for appearance in [Appearance::Light, Appearance::Dark] {
            workspace.update_in(cx, |w, window, cx| {
                w.set_appearance(appearance, window, cx);
                w.set_scheme(scheme, window, cx);
            });
            let (palette, background) =
                cx.update(|_, cx| (theme::palette(cx), Theme::global(cx).background));
            assert_eq!(palette.dark, appearance == Appearance::Dark, "{scheme:?}");
            assert_eq!(palette.page, background, "{scheme:?} {appearance:?}");
        }
    }
}

#[gpui_kit::test]
fn today_from_the_keyboard_adds_tasks_due_today(cx: &mut TestAppContext) {
    let (workspace, cx) = open(cx, |_| {});
    cx.simulate_keystrokes("g t");
    cx.run_until_parked();
    assert_eq!(workspace.read_with(cx, |w, _| w.state.view), View::Today);

    cx.simulate_keystrokes("a");
    cx.simulate_input("Call mum");
    cx.simulate_keystrokes("enter");
    cx.simulate_input("Water plants");
    cx.simulate_keystrokes("enter escape");
    cx.run_until_parked();
    assert_eq!(
        names(&workspace, cx),
        ["Call mum", "Water plants"],
        "the next task is due today too"
    );
}

#[gpui_kit::test]
fn dragging_a_task_onto_today_schedules_it(cx: &mut TestAppContext) {
    use gpui_kit::test::TestWindowExt as _;
    let (workspace, cx) = open(cx, |repo| {
        repo.add_task(NewTask {
            name: "Water plants".into(),
            ..Default::default()
        })
        .unwrap();
    });
    let task = workspace.read_with(cx, |w, _| w.state.rows()[0].id());
    cx.update(|window, cx| window.drag_to(("task", task.0 as usize), "today", cx));
    cx.run_until_parked();
    let (due, today) = workspace.read_with(cx, |w, _| {
        (w.state.task(task).unwrap().due, w.state.now().date())
    });
    assert_eq!(due, Some(Due::day(today)));
}

#[gpui_kit::test]
fn a_completed_row_closes_up_where_it_was(cx: &mut TestAppContext) {
    use gpui_kit::test::TestWindowExt as _;
    let (workspace, cx) = open(cx, |repo| {
        for name in ["A", "B", "C"] {
            repo.add_task(NewTask {
                name: name.into(),
                ..Default::default()
            })
            .unwrap();
        }
    });
    let b = workspace.read_with(cx, |w, _| w.state.rows()[1].id());
    let was = cx.update(|window, _| window.find(("task", b.0 as usize)).bounds());
    cx.simulate_keystrokes("down down space");
    cx.run_until_parked();
    assert_eq!(names(&workspace, cx), ["A", "C"]);
    let ghost = workspace.read_with(cx, |w, _| {
        let [ghost] = &w.ghosts[..] else {
            panic!("one ghost");
        };
        (
            ghost.row.id(),
            ghost.row.task.is_completed(),
            ghost.bounds.size,
        )
    });
    assert_eq!(
        ghost,
        (b, true, was.size),
        "B, ticked, as tall as its row was"
    );
}

#[gpui_kit::test]
fn a_dragged_task_leaves_its_place_for_where_it_would_land(cx: &mut TestAppContext) {
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        InputEvent as _, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, point, px,
    };
    let (workspace, cx) = open(cx, |repo| {
        for name in ["A", "B", "C"] {
            repo.add_task(NewTask {
                name: name.into(),
                ..Default::default()
            })
            .unwrap();
        }
    });
    let ids = workspace.read_with(cx, |w, _| {
        w.state.rows().iter().map(|r| r.id()).collect::<Vec<_>>()
    });
    let row = |id: ostracon_core::TaskId| ("task", id.0 as usize);
    let (from, a) = cx.update(|window, _| {
        (
            window.find(row(ids[2])).bounds().center(),
            window.find(row(ids[0])).bounds(),
        )
    });
    let pointer = |position| MouseMoveEvent {
        position,
        pressed_button: Some(MouseButton::Left),
        modifiers: Modifiers::default(),
    };
    // Picked up from C and held over the top of A.
    cx.update(|window, cx| {
        window.dispatch_event(pointer(from).to_platform_input(), cx);
        window.dispatch_event(
            MouseDownEvent {
                button: MouseButton::Left,
                position: from,
                click_count: 1,
                ..Default::default()
            }
            .to_platform_input(),
            cx,
        );
        window.render_frame(cx);
        for to in [
            point(from.x, from.y - px(10.)),
            point(from.x, from.y - px(12.)),
            point(from.x, a.top() + px(4.)),
        ] {
            window.dispatch_event(pointer(to).to_platform_input(), cx);
            window.render_frame(cx);
        }
    });
    // Past the glide to the landing.
    cx.executor().advance_clock(GLIDE);
    cx.update(|window, cx| window.render_frame(cx));
    let (c, landing, a_now) = cx.update(|window, _| {
        (
            window.try_find(row(ids[2])),
            window.try_find("drop-landing").map(|l| l.bounds()),
            window.find(row(ids[0])).bounds(),
        )
    });
    assert!(c.is_none(), "C has left its place");
    let landing = landing.expect("C is shown where it would land");
    assert_eq!(landing.top(), a.top(), "in A's place");
    assert_eq!(a_now.top(), landing.bottom(), "with A moved down below it");
    let landing = workspace.read_with(cx, |w, _| w.landing).unwrap();
    assert_eq!(landing.before, Some(ids[0]));
    assert!(
        landing.grows,
        "it grew open there, having opened at C's place first"
    );
}
