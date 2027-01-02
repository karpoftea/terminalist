use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{backend::TestBackend, layout::Rect, Terminal};
use terminalist::entities::project;
use terminalist::ui::components::DialogComponent;
use terminalist::ui::core::{
    actions::{Action, DialogType},
    Component,
};
use uuid::Uuid;

fn project_model(uuid: Uuid, name: &str, is_inbox_project: bool) -> project::Model {
    project::Model {
        uuid,
        backend_uuid: Uuid::nil(),
        remote_id: name.to_string(),
        name: name.to_string(),
        is_favorite: false,
        is_inbox_project,
        order_index: 0,
        parent_uuid: None,
        is_deleted: false,
    }
}

fn nested_project_model(uuid: Uuid, name: &str, parent_uuid: Uuid) -> project::Model {
    let mut project = project_model(uuid, name, false);
    project.parent_uuid = Some(parent_uuid);
    project
}

fn press(dialog: &mut DialogComponent, code: KeyCode) -> Action {
    dialog.handle_key_events(KeyEvent::new(code, KeyModifiers::NONE))
}

/// Opens an edit dialog on a task living in `projects[0]`.
fn editing_dialog(projects: &[project::Model], task_uuid: Uuid) -> DialogComponent {
    let mut dialog = DialogComponent::new();
    dialog.update_data_with_tasks(projects.to_vec(), Vec::new(), Vec::new());
    dialog.update(Action::ShowDialog(DialogType::TaskEdit {
        task_uuid,
        content: "Buy milk".to_string(),
        description: None,
        project_uuid: projects[0].uuid,
    }));
    dialog
}

/// Tab moves the focus to the project selector without touching the selection; once
/// there, ←/→ must cycle the edit dialog through every project, inbox included, and
/// wrap around in both directions.
#[test]
fn test_task_edit_arrows_cycle_projects_once_tab_reaches_the_selector() {
    let inbox = project_model(Uuid::new_v4(), "Inbox", true);
    let work = project_model(Uuid::new_v4(), "Work", false);
    let home = project_model(Uuid::new_v4(), "Home", false);
    let projects = vec![inbox.clone(), work.clone(), home.clone()];

    let mut dialog = editing_dialog(&projects, Uuid::new_v4());
    assert_eq!(dialog.selected_task_project_uuid, Some(inbox.uuid));

    // Tab alone just moves focus; the selection is untouched until ←/→. Two presses:
    // Content -> Description -> Project.
    press(&mut dialog, KeyCode::Tab);
    press(&mut dialog, KeyCode::Tab);
    assert_eq!(dialog.selected_task_project_uuid, Some(inbox.uuid));

    press(&mut dialog, KeyCode::Right);
    assert_eq!(dialog.selected_task_project_uuid, Some(work.uuid));

    press(&mut dialog, KeyCode::Right);
    assert_eq!(dialog.selected_task_project_uuid, Some(home.uuid));

    press(&mut dialog, KeyCode::Right);
    assert_eq!(dialog.selected_task_project_uuid, Some(inbox.uuid));

    // ← wraps the other way.
    press(&mut dialog, KeyCode::Left);
    assert_eq!(dialog.selected_task_project_uuid, Some(home.uuid));
}

/// Saving after stepping the selector asks for the move; saving without touching it
/// does not, even if Tab moved the focus there and back.
#[test]
fn test_task_edit_submits_move_only_when_project_changed() {
    let inbox = project_model(Uuid::new_v4(), "Inbox", true);
    let work = project_model(Uuid::new_v4(), "Work", false);
    let projects = vec![inbox.clone(), work.clone()];
    let task_uuid = Uuid::new_v4();

    let mut untouched = editing_dialog(&projects, task_uuid);
    press(&mut untouched, KeyCode::Tab);
    press(&mut untouched, KeyCode::Tab);
    press(&mut untouched, KeyCode::BackTab);
    press(&mut untouched, KeyCode::BackTab);
    match press(&mut untouched, KeyCode::Enter) {
        Action::EditTask { move_to_project, .. } => assert_eq!(move_to_project, None),
        other => panic!("expected EditTask, got {other:?}"),
    }

    let mut moved = editing_dialog(&projects, task_uuid);
    press(&mut moved, KeyCode::Tab);
    press(&mut moved, KeyCode::Tab);
    press(&mut moved, KeyCode::Right);
    match press(&mut moved, KeyCode::Enter) {
        Action::EditTask { move_to_project, .. } => assert_eq!(move_to_project, Some(work.uuid)),
        other => panic!("expected EditTask, got {other:?}"),
    }
}

/// Tab cycles the focus forward through every field the dialog has, and Shift+Tab
/// backward; both wrap around the task dialog's 3-field cycle (Content, Description,
/// Project).
#[test]
fn test_tab_and_shift_tab_cycle_focus_through_every_field() {
    let project_uuid = Uuid::new_v4();
    let work = project_model(project_uuid, "Work", false);
    let mut dialog = DialogComponent::new();
    dialog.update_data_with_tasks(vec![work], Vec::new(), Vec::new());
    dialog.update(Action::ShowDialog(DialogType::TaskCreation {
        default_project_uuid: None,
    }));

    // Freshly opened: the text field has focus, so ←/→ move the text cursor rather
    // than stepping the (unreachable) selector.
    for ch in "ab".chars() {
        press(&mut dialog, KeyCode::Char(ch));
    }
    press(&mut dialog, KeyCode::Left);
    assert_eq!(dialog.cursor_position, 1);

    // Tab reaches Description; typing lands there, not in the content buffer.
    press(&mut dialog, KeyCode::Tab);
    press(&mut dialog, KeyCode::Char('d'));
    assert_eq!(dialog.description_buffer, "d");
    assert_eq!(dialog.input_buffer, "ab");

    // A second Tab reaches the selector; ←/→ now step it instead of editing text.
    press(&mut dialog, KeyCode::Tab);
    press(&mut dialog, KeyCode::Right);
    assert_eq!(dialog.selected_task_project_uuid, Some(project_uuid));

    // A third Tab wraps back to the text field, with the cursor where it was left (1).
    press(&mut dialog, KeyCode::Tab);
    press(&mut dialog, KeyCode::Char('c'));
    assert_eq!(dialog.input_buffer, "acb");

    // Shift+Tab from the text field wraps backward, straight to the selector.
    press(&mut dialog, KeyCode::BackTab);
    press(&mut dialog, KeyCode::Left);
    assert_eq!(dialog.selected_task_project_uuid, None);
}

/// A single-field dialog (label creation) has nothing for Tab to move to, so it's a
/// pure no-op: the field stays focused and text input keeps landing in the buffer.
#[test]
fn test_tab_is_a_no_op_in_a_single_field_dialog() {
    let mut dialog = DialogComponent::new();
    dialog.update(Action::ShowDialog(DialogType::LabelCreation));

    press(&mut dialog, KeyCode::Tab);
    press(&mut dialog, KeyCode::Char('x'));
    assert_eq!(dialog.input_buffer, "x");
}

/// In project creation, Tab reaches the parent selector and ←/→ step it through every
/// root project plus the "none" slot, wrapping in both directions.
#[test]
fn test_project_creation_arrows_cycle_the_parent_selector() {
    let alpha = project_model(Uuid::new_v4(), "Alpha", false);
    let beta = project_model(Uuid::new_v4(), "Beta", false);
    let mut dialog = DialogComponent::new();
    dialog.update_data_with_tasks(vec![alpha.clone(), beta.clone()], Vec::new(), Vec::new());
    dialog.update(Action::ShowDialog(DialogType::ProjectCreation {
        default_parent_uuid: None,
    }));

    assert_eq!(dialog.selected_parent_project_uuid, None);

    press(&mut dialog, KeyCode::Tab);
    press(&mut dialog, KeyCode::Right);
    assert_eq!(dialog.selected_parent_project_uuid, Some(alpha.uuid));

    press(&mut dialog, KeyCode::Right);
    assert_eq!(dialog.selected_parent_project_uuid, Some(beta.uuid));

    // Past the last project it wraps to the "none" slot, then back to the first.
    press(&mut dialog, KeyCode::Right);
    assert_eq!(dialog.selected_parent_project_uuid, None);

    press(&mut dialog, KeyCode::Left);
    assert_eq!(dialog.selected_parent_project_uuid, Some(beta.uuid));
}

/// A project under the sidebar cursor when the dialog was opened is preselected as the
/// parent; ←/→ then step from that selection, not from "none".
#[test]
fn test_project_creation_preselects_the_default_parent() {
    let alpha = project_model(Uuid::new_v4(), "Alpha", false);
    let beta = project_model(Uuid::new_v4(), "Beta", false);
    let mut dialog = DialogComponent::new();
    dialog.update_data_with_tasks(vec![alpha.clone(), beta.clone()], Vec::new(), Vec::new());
    dialog.update(Action::ShowDialog(DialogType::ProjectCreation {
        default_parent_uuid: Some(alpha.uuid),
    }));

    assert_eq!(dialog.selected_parent_project_uuid, Some(alpha.uuid));

    // Submitting without touching the selector creates under the preselected parent.
    for ch in "New".chars() {
        press(&mut dialog, KeyCode::Char(ch));
    }
    match press(&mut dialog, KeyCode::Enter) {
        Action::CreateProject { parent_uuid, .. } => assert_eq!(parent_uuid, Some(alpha.uuid)),
        other => panic!("expected CreateProject, got {other:?}"),
    }
}

/// A default parent that no longer exists among the candidates (deleted since the
/// sidebar cursor was read) falls back to "None (Root Project)" instead of panicking or
/// silently keeping a dangling uuid.
#[test]
fn test_project_creation_falls_back_when_the_default_parent_is_not_a_candidate() {
    let unknown_uuid = Uuid::new_v4();
    let mut dialog = DialogComponent::new();
    dialog.update(Action::ShowDialog(DialogType::ProjectCreation {
        default_parent_uuid: Some(unknown_uuid),
    }));

    assert_eq!(dialog.selected_parent_project_uuid, None);
}

/// The project selector only shows its ←/→ chevrons while it has focus; the text field
/// never gets them, and the selector loses them again once focus moves away.
#[test]
fn test_selector_chevrons_only_show_while_focused() {
    let mut dialog = DialogComponent::new();
    dialog.update(Action::ShowDialog(DialogType::TaskCreation {
        default_project_uuid: None,
    }));

    let lines = rendered_lines(&mut dialog);
    assert!(
        !lines.iter().any(|line| line.contains('◂') || line.contains('▸')),
        "freshly opened dialog has no focused selector, so no chevrons: {lines:?}"
    );

    // Tab once: Description has focus, still no chevrons (it's not a selector).
    press(&mut dialog, KeyCode::Tab);
    let lines = rendered_lines(&mut dialog);
    assert!(
        !lines.iter().any(|line| line.contains('◂') || line.contains('▸')),
        "Description focused is not a selector, so still no chevrons: {lines:?}"
    );

    // Tab again: the selector has focus.
    press(&mut dialog, KeyCode::Tab);
    let lines = rendered_lines(&mut dialog);
    assert!(
        lines.iter().any(|line| line.contains('◂') && line.contains('▸')),
        "selector has focus, so its value should be wrapped in chevrons: {lines:?}"
    );

    press(&mut dialog, KeyCode::Tab);
    let lines = rendered_lines(&mut dialog);
    assert!(
        !lines.iter().any(|line| line.contains('◂') || line.contains('▸')),
        "focus moved back to the text field, chevrons should be gone: {lines:?}"
    );
}

/// Submitting the subtask dialog carries the parent and its project through untouched;
/// there is nothing in this dialog that could change them.
#[test]
fn test_subtask_creation_submits_with_the_fixed_parent_and_project() {
    let parent_uuid = Uuid::new_v4();
    let project_uuid = Uuid::new_v4();
    let mut dialog = DialogComponent::new();
    dialog.update(Action::ShowDialog(DialogType::SubtaskCreation {
        parent_uuid,
        parent_content: "Buy milk".to_string(),
        project_uuid: Some(project_uuid),
    }));

    for ch in "Pick 2% milk".chars() {
        press(&mut dialog, KeyCode::Char(ch));
    }

    match press(&mut dialog, KeyCode::Enter) {
        Action::CreateSubtask {
            content,
            parent_uuid: submitted_parent,
            project_uuid: submitted_project,
            ..
        } => {
            assert_eq!(content, "Pick 2% milk");
            assert_eq!(submitted_parent, parent_uuid);
            assert_eq!(submitted_project, Some(project_uuid));
        }
        other => panic!("expected CreateSubtask, got {other:?}"),
    }
}

/// An empty subtask content does not submit, same as every other creation dialog.
#[test]
fn test_subtask_creation_with_empty_content_does_not_submit() {
    let mut dialog = DialogComponent::new();
    dialog.update(Action::ShowDialog(DialogType::SubtaskCreation {
        parent_uuid: Uuid::new_v4(),
        parent_content: "Buy milk".to_string(),
        project_uuid: None,
    }));

    assert!(matches!(press(&mut dialog, KeyCode::Enter), Action::None));
}

/// Tab has nothing to cycle in the subtask dialog: the project is inherited from the
/// parent, not picked, so the key is a no-op rather than touching unrelated state.
#[test]
fn test_subtask_creation_tab_does_nothing() {
    let parent_uuid = Uuid::new_v4();
    let mut dialog = DialogComponent::new();
    dialog.update(Action::ShowDialog(DialogType::SubtaskCreation {
        parent_uuid,
        parent_content: "Buy milk".to_string(),
        project_uuid: None,
    }));

    assert!(matches!(press(&mut dialog, KeyCode::Tab), Action::None));
    dialog.input_buffer = "content".to_string();
    match press(&mut dialog, KeyCode::Enter) {
        Action::CreateSubtask { project_uuid, .. } => assert_eq!(project_uuid, None),
        other => panic!("expected CreateSubtask, got {other:?}"),
    }
}

/// 'y' on an error dialog asks the app layer to copy its message, instead of the usual
/// any-key-dismisses behavior.
#[test]
fn test_error_dialog_y_requests_copy_of_the_message() {
    let mut dialog = DialogComponent::new();
    dialog.update(Action::ShowDialog(DialogType::Error("boom".to_string())));

    let action = press(&mut dialog, KeyCode::Char('y'));
    assert!(matches!(action, Action::CopyDialogMessageToClipboard(message) if message == "boom"));
}

/// Info and error dialogs share the same key handling, so 'y' copies there too.
#[test]
fn test_info_dialog_y_requests_copy_of_the_message() {
    let mut dialog = DialogComponent::new();
    dialog.update(Action::ShowDialog(DialogType::Info("fyi".to_string())));

    let action = press(&mut dialog, KeyCode::Char('y'));
    assert!(matches!(action, Action::CopyDialogMessageToClipboard(message) if message == "fyi"));
}

/// Scroll keys still scroll an error dialog instead of being swallowed by the copy key.
#[test]
fn test_error_dialog_scroll_keys_still_scroll() {
    let mut dialog = DialogComponent::new();
    dialog.update(Action::ShowDialog(DialogType::Error("boom".to_string())));

    assert!(matches!(press(&mut dialog, KeyCode::Down), Action::None));
    assert!(matches!(press(&mut dialog, KeyCode::Char('j')), Action::None));
}

/// Any other key still dismisses the error dialog, same as before the copy key was added.
#[test]
fn test_error_dialog_other_key_still_dismisses() {
    let mut dialog = DialogComponent::new();
    dialog.update(Action::ShowDialog(DialogType::Error("boom".to_string())));

    assert!(matches!(press(&mut dialog, KeyCode::Char('x')), Action::HideDialog));
}

/// Any other key still dismisses the info dialog, same as the error dialog.
#[test]
fn test_info_dialog_other_key_still_dismisses() {
    let mut dialog = DialogComponent::new();
    dialog.update(Action::ShowDialog(DialogType::Info("fyi".to_string())));

    assert!(matches!(press(&mut dialog, KeyCode::Char('x')), Action::HideDialog));
}

/// Renders `dialog` on an 80x24 terminal and returns its lines, trailing spaces trimmed.
fn rendered_lines(dialog: &mut DialogComponent) -> Vec<String> {
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    let frame = terminal.draw(|f| dialog.render(f, f.area())).unwrap();
    (0..frame.buffer.area.height)
        .map(|row| {
            (0..frame.buffer.area.width)
                .map(|col| frame.buffer[(col, row)].symbol())
                .collect::<String>()
                .trim_end()
                .to_string()
        })
        .collect()
}

/// A soft-deleted project is still cached, visibly marked in the sidebar, but gone on the
/// backend: offering it as a destination for a new task or a new subproject would fail
/// remotely, so both pickers must leave it out.
#[test]
fn deleted_projects_are_excluded_from_both_pickers() {
    let mut inbox = project_model(Uuid::new_v4(), "Inbox", true);
    inbox.is_deleted = false;
    let work = project_model(Uuid::new_v4(), "Work", false);
    let mut archived = project_model(Uuid::new_v4(), "Archived", false);
    archived.is_deleted = true;

    let mut dialog = DialogComponent::new();
    dialog.update_data_with_tasks(
        vec![inbox.clone(), work.clone(), archived.clone()],
        Vec::new(),
        Vec::new(),
    );

    let task_projects = dialog.get_task_projects();
    assert!(
        task_projects.iter().any(|p| p.uuid == work.uuid),
        "a live project stays available for task creation"
    );
    assert!(
        !task_projects.iter().any(|p| p.uuid == archived.uuid),
        "a deleted project must not be offered for task creation"
    );

    let parent_candidates = dialog.get_parent_candidates();
    assert!(
        parent_candidates.iter().any(|p| p.uuid == work.uuid),
        "a live project stays available as a parent"
    );
    assert!(
        !parent_candidates.iter().any(|p| p.uuid == archived.uuid),
        "a deleted project must not be offered as a parent"
    );
}

/// The copy key has to be legible to be usable, and the dialog box is narrower than the
/// terminal: the whole hint, not a prefix of it, must survive at 80 columns.
#[test]
fn test_info_and_error_dialogs_show_the_whole_copy_hint() {
    for dialog_type in [DialogType::Info("fyi".to_string()), DialogType::Error("boom".to_string())] {
        let mut dialog = DialogComponent::new();
        dialog.update(Action::ShowDialog(dialog_type.clone()));

        let lines = rendered_lines(&mut dialog);
        let hint = lines
            .iter()
            .find(|line| line.contains("'y'"))
            .unwrap_or_else(|| panic!("{dialog_type:?} renders a hint naming the copy key"));

        // The hint sits inside the box, so the rendered row carries the borders too.
        for part in ["'y' copy", "j/k scroll", "any key closes"] {
            assert!(
                hint.contains(part),
                "{dialog_type:?} hint keeps {part:?} instead of truncating it, got {hint:?}"
            );
        }
    }
}

/// Regression test: creating a project under a project that itself has a parent used to be
/// impossible because the parent selector only offered root projects. Nesting depth is
/// unlimited, so a project with a parent must still be selectable as a parent itself.
#[test]
fn test_project_creation_parent_selector_offers_nested_projects() {
    let root = project_model(Uuid::new_v4(), "Test", false);
    let child = nested_project_model(Uuid::new_v4(), "Test Sub 1", root.uuid);
    let projects = vec![root.clone(), child.clone()];

    let mut dialog = DialogComponent::new();
    dialog.update_data_with_tasks(projects, Vec::new(), Vec::new());

    let candidates = dialog.get_parent_candidates();
    assert!(
        candidates.iter().any(|p| p.uuid == child.uuid),
        "a project with a parent must still be offered as a parent candidate"
    );
}

/// The parent selector must offer every project as a candidate, including ones that
/// themselves have a parent, and selecting one on Enter must create with that parent.
/// Tab reaches the selector (it doesn't cycle options by itself, that's ←/→'s job);
/// the regression this guards is a nested project being unreachable as a parent.
#[test]
fn test_project_creation_arrows_cycle_through_nested_parent_candidates() {
    let root = project_model(Uuid::new_v4(), "Test", false);
    let child = nested_project_model(Uuid::new_v4(), "Test Sub 1", root.uuid);
    let projects = vec![root.clone(), child.clone()];

    let mut dialog = DialogComponent::new();
    dialog.update_data_with_tasks(projects, Vec::new(), Vec::new());
    dialog.update(Action::ShowDialog(DialogType::ProjectCreation {
        default_parent_uuid: None,
    }));

    for code in [KeyCode::Char('n'), KeyCode::Char('e'), KeyCode::Char('w')] {
        press(&mut dialog, code);
    }

    press(&mut dialog, KeyCode::Tab);
    press(&mut dialog, KeyCode::Right);
    press(&mut dialog, KeyCode::Right);
    match press(&mut dialog, KeyCode::Enter) {
        Action::CreateProject { parent_uuid, .. } => assert_eq!(parent_uuid, Some(child.uuid)),
        other => panic!("expected CreateProject, got {other:?}"),
    }
}

/// Renders `dialog` on an 80x24 terminal, as `rendered_lines` does, but only for the
/// side effect: populating `hit_areas` so a test can click against real coordinates
/// instead of guessing the dialog's layout.
fn render(dialog: &mut DialogComponent) {
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    terminal.draw(|f| dialog.render(f, f.area())).unwrap();
}

/// A left click at an absolute (column, row), as if straight from crossterm.
fn click(dialog: &mut DialogComponent, column: u16, row: u16) -> Action {
    dialog.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column,
        row,
        modifiers: KeyModifiers::NONE,
    })
}

fn scroll(dialog: &mut DialogComponent, kind: MouseEventKind, column: u16, row: u16) -> Action {
    dialog.handle_mouse(MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    })
}

/// The midpoint of a rect's content row, one row below its top border - the spot a
/// real user would naturally click to hit a field without lining up on a border.
fn field_center(rect: Rect) -> (u16, u16) {
    (rect.x + rect.width / 2, rect.y + 1)
}

/// Clicking the project selector field (not yet focused) moves the focus there
/// without changing the selection - same as Tab, just with a mouse.
#[test]
fn test_mouse_click_on_selector_field_moves_focus_without_stepping() {
    let work = project_model(Uuid::new_v4(), "Work", false);
    let mut dialog = DialogComponent::new();
    dialog.update_data_with_tasks(vec![work], Vec::new(), Vec::new());
    dialog.update(Action::ShowDialog(DialogType::TaskCreation {
        default_project_uuid: None,
    }));

    render(&mut dialog);
    let selector_rect = dialog.hit_areas.selector.expect("task creation has a selector");
    let (column, row) = field_center(selector_rect);

    assert!(matches!(click(&mut dialog, column, row), Action::None));
    assert_eq!(
        dialog.selected_task_project_uuid, None,
        "the first click only focuses the selector, it must not step it"
    );

    // Now focused: the chevrons render, and the same spot can step it.
    render(&mut dialog);
    let lines = rendered_lines(&mut dialog);
    assert!(
        lines.iter().any(|line| line.contains('◂') && line.contains('▸')),
        "clicking the selector must focus it, same as Tab: {lines:?}"
    );
}

/// Once the selector has focus, clicking its content row steps it: left of its middle
/// goes backward, right of its middle goes forward.
#[test]
fn test_mouse_click_on_focused_selector_steps_it() {
    let work = project_model(Uuid::new_v4(), "Work", false);
    let home = project_model(Uuid::new_v4(), "Home", false);
    let mut dialog = DialogComponent::new();
    dialog.update_data_with_tasks(vec![work.clone(), home.clone()], Vec::new(), Vec::new());
    dialog.update(Action::ShowDialog(DialogType::TaskCreation {
        default_project_uuid: None,
    }));
    press(&mut dialog, KeyCode::Tab);
    press(&mut dialog, KeyCode::Tab);

    render(&mut dialog);
    let (row, _, right) = dialog
        .hit_areas
        .chevrons
        .expect("selector is focused, so its chevrons must be recorded");

    // Right of the middle: step forward.
    click(&mut dialog, right, row);
    assert_eq!(dialog.selected_task_project_uuid, Some(work.uuid));

    render(&mut dialog);
    let (row, _, right) = dialog.hit_areas.chevrons.unwrap();
    click(&mut dialog, right, row);
    assert_eq!(dialog.selected_task_project_uuid, Some(home.uuid));

    // Left of the middle: step backward.
    render(&mut dialog);
    let (row, left, _) = dialog.hit_areas.chevrons.unwrap();
    click(&mut dialog, left, row);
    assert_eq!(dialog.selected_task_project_uuid, Some(work.uuid));
}

/// Clicking the text field moves the focus back to it from the selector.
#[test]
fn test_mouse_click_on_text_field_moves_focus_there() {
    let work = project_model(Uuid::new_v4(), "Work", false);
    let mut dialog = DialogComponent::new();
    dialog.update_data_with_tasks(vec![work], Vec::new(), Vec::new());
    dialog.update(Action::ShowDialog(DialogType::TaskCreation {
        default_project_uuid: None,
    }));
    press(&mut dialog, KeyCode::Tab);

    render(&mut dialog);
    let text_rect = dialog.hit_areas.text.expect("task creation has a text field");
    let (column, row) = field_center(text_rect);
    click(&mut dialog, column, row);

    // Back on the text field: typing lands in the buffer, ←/→ move its cursor again
    // rather than stepping the selector.
    press(&mut dialog, KeyCode::Char('x'));
    assert_eq!(dialog.input_buffer, "x");
}

/// A click outside the dialog entirely (e.g. the sidebar or task list behind it) must
/// not change anything: it's not this component's to handle.
#[test]
fn test_mouse_click_outside_the_dialog_is_ignored() {
    let mut dialog = DialogComponent::new();
    dialog.update(Action::ShowDialog(DialogType::LabelCreation));
    render(&mut dialog);

    assert!(matches!(click(&mut dialog, 0, 0), Action::None));
    assert_eq!(dialog.input_buffer, "");
}

/// The scroll wheel scrolls the error dialog's message, same as `j`/`k`.
#[test]
fn test_mouse_wheel_scrolls_the_error_dialog() {
    let long_message = (0..50).map(|n| format!("line {n}")).collect::<Vec<_>>().join("\n");
    let mut dialog = DialogComponent::new();
    dialog.update(Action::ShowDialog(DialogType::Error(long_message)));
    render(&mut dialog);

    let outer = dialog.hit_areas.outer;
    assert_eq!(dialog.scroll_offset, 0);

    scroll(&mut dialog, MouseEventKind::ScrollDown, outer.x + 1, outer.y + 1);
    assert_eq!(dialog.scroll_offset, 1);

    scroll(&mut dialog, MouseEventKind::ScrollUp, outer.x + 1, outer.y + 1);
    assert_eq!(dialog.scroll_offset, 0);
}

/// The help dialog renders through a different path than the error/info dialogs
/// (`render_help_dialog`, not `render_scrollable_message_dialog`) and gets the wheel
/// for free the same way: scrolling through `hit_areas.outer` is dialog-agnostic.
#[test]
fn test_mouse_wheel_scrolls_the_help_dialog() {
    let mut dialog = DialogComponent::new();
    dialog.update(Action::ShowDialog(DialogType::Help));
    render(&mut dialog);

    let outer = dialog.hit_areas.outer;
    assert_eq!(dialog.scroll_offset, 0);

    scroll(&mut dialog, MouseEventKind::ScrollDown, outer.x + 1, outer.y + 1);
    assert_eq!(dialog.scroll_offset, 1);
}

/// The parent selector in project creation is clickable the same way as the task
/// dialog's project selector - this exercises the other `render_*` call site that
/// returns chevron coordinates, not just `render_task_dialog`'s.
#[test]
fn test_mouse_click_on_project_creation_parent_selector_steps_it() {
    let alpha = project_model(Uuid::new_v4(), "Alpha", false);
    let mut dialog = DialogComponent::new();
    dialog.update_data_with_tasks(vec![alpha.clone()], Vec::new(), Vec::new());
    dialog.update(Action::ShowDialog(DialogType::ProjectCreation {
        default_parent_uuid: None,
    }));
    press(&mut dialog, KeyCode::Tab);

    render(&mut dialog);
    let (row, _, right) = dialog
        .hit_areas
        .chevrons
        .expect("parent selector is focused, so its chevrons must be recorded");
    click(&mut dialog, right, row);

    assert_eq!(dialog.selected_parent_project_uuid, Some(alpha.uuid));
}

/// The subtask dialog's Parent field is read-only and never focused, so it has no
/// selector to click - same as it has no chevrons to show and is left out of Tab.
#[test]
fn test_subtask_dialog_has_no_clickable_selector() {
    let mut dialog = DialogComponent::new();
    dialog.update(Action::ShowDialog(DialogType::SubtaskCreation {
        parent_uuid: Uuid::new_v4(),
        parent_content: "Buy milk".to_string(),
        project_uuid: None,
    }));
    render(&mut dialog);

    assert!(dialog.hit_areas.selector.is_none());
    assert!(dialog.hit_areas.chevrons.is_none());
}

/// A dialog with a single field (label creation) still records that field's rect, so
/// clicking it is a no-op rather than a dead spot: there's nowhere else the focus
/// could go, but the click must not be swallowed as "outside the dialog".
#[test]
fn test_mouse_click_on_single_field_dialog_stays_on_its_only_field() {
    let mut dialog = DialogComponent::new();
    dialog.update(Action::ShowDialog(DialogType::LabelCreation));
    render(&mut dialog);

    let text_rect = dialog.hit_areas.text.expect("label creation has a text field");
    let (column, row) = field_center(text_rect);
    click(&mut dialog, column, row);

    press(&mut dialog, KeyCode::Char('x'));
    assert_eq!(dialog.input_buffer, "x");
}

/// Typing while Description has focus lands in `description_buffer`, not
/// `input_buffer`; submitting carries it along as the task's description.
#[test]
fn test_typing_in_description_field() {
    let mut dialog = DialogComponent::new();
    dialog.update(Action::ShowDialog(DialogType::TaskCreation {
        default_project_uuid: None,
    }));
    for ch in "Buy milk".chars() {
        press(&mut dialog, KeyCode::Char(ch));
    }

    press(&mut dialog, KeyCode::Tab); // Content -> Description
    for ch in "2% milk, please".chars() {
        press(&mut dialog, KeyCode::Char(ch));
    }

    assert_eq!(dialog.input_buffer, "Buy milk");
    assert_eq!(dialog.description_buffer, "2% milk, please");

    match press(&mut dialog, KeyCode::Enter) {
        Action::CreateTask {
            content, description, ..
        } => {
            assert_eq!(content, "Buy milk");
            assert_eq!(description, Some("2% milk, please".to_string()));
        }
        other => panic!("expected CreateTask, got {other:?}"),
    }
}

/// `Shift+Enter` and `Alt+Enter` both insert a newline in the Description field
/// instead of submitting - the former is the kitty-protocol path, the latter the
/// fallback for a terminal that can't tell a plain `Enter` from a `Shift`'d one.
#[test]
fn test_shift_and_alt_enter_insert_a_newline_in_description() {
    let mut dialog = DialogComponent::new();
    dialog.update(Action::ShowDialog(DialogType::TaskCreation {
        default_project_uuid: None,
    }));
    press(&mut dialog, KeyCode::Tab); // Content -> Description

    for ch in "line one".chars() {
        press(&mut dialog, KeyCode::Char(ch));
    }
    let action = dialog.handle_key_events(KeyEvent::new(KeyCode::Enter, KeyModifiers::SHIFT));
    assert!(matches!(action, Action::None), "Shift+Enter must not submit the form");
    for ch in "line two".chars() {
        press(&mut dialog, KeyCode::Char(ch));
    }
    let action = dialog.handle_key_events(KeyEvent::new(KeyCode::Enter, KeyModifiers::ALT));
    assert!(matches!(action, Action::None), "Alt+Enter must not submit the form");
    for ch in "line three".chars() {
        press(&mut dialog, KeyCode::Char(ch));
    }

    assert_eq!(dialog.description_buffer, "line one\nline two\nline three");
}

/// `↑`/`↓` move the Description cursor by a line, preserving the column where the
/// target line is long enough and clamping it otherwise.
#[test]
fn test_up_and_down_move_the_description_cursor_across_lines() {
    let mut dialog = DialogComponent::new();
    dialog.update(Action::ShowDialog(DialogType::TaskCreation {
        default_project_uuid: None,
    }));
    press(&mut dialog, KeyCode::Tab); // Content -> Description

    for ch in "abcd".chars() {
        press(&mut dialog, KeyCode::Char(ch));
    }
    dialog.handle_key_events(KeyEvent::new(KeyCode::Enter, KeyModifiers::SHIFT));
    for ch in "xy".chars() {
        press(&mut dialog, KeyCode::Char(ch));
    }
    // Cursor sits after "xy" on the second (shorter) line.
    assert_eq!(dialog.description_buffer, "abcd\nxy");
    assert_eq!(dialog.description_cursor, 7);

    press(&mut dialog, KeyCode::Up);
    // Column 2 on "abcd" puts the cursor right after "ab".
    press(&mut dialog, KeyCode::Char('Z'));
    assert_eq!(dialog.description_buffer, "abZcd\nxy");

    press(&mut dialog, KeyCode::Down);
    press(&mut dialog, KeyCode::Char('!'));
    assert_eq!(dialog.description_buffer, "abZcd\nxy!");
}

/// Tab's cycle in the task dialog runs Content -> Description -> Project -> Content,
/// landing on every field exactly once per lap.
#[test]
fn test_tab_cycle_passes_through_description() {
    let work = project_model(Uuid::new_v4(), "Work", false);
    let mut dialog = DialogComponent::new();
    dialog.update_data_with_tasks(vec![work], Vec::new(), Vec::new());
    dialog.update(Action::ShowDialog(DialogType::TaskCreation {
        default_project_uuid: None,
    }));

    // Content: typing lands in input_buffer.
    press(&mut dialog, KeyCode::Char('a'));
    assert_eq!(dialog.input_buffer, "a");

    // Description: typing lands in description_buffer.
    press(&mut dialog, KeyCode::Tab);
    press(&mut dialog, KeyCode::Char('b'));
    assert_eq!(dialog.description_buffer, "b");

    // Project: ←/→ steps the selector instead of typing anywhere.
    press(&mut dialog, KeyCode::Tab);
    press(&mut dialog, KeyCode::Right);
    assert!(dialog.selected_task_project_uuid.is_some());

    // Back to Content, lap complete.
    press(&mut dialog, KeyCode::Tab);
    press(&mut dialog, KeyCode::Char('c'));
    assert_eq!(dialog.input_buffer, "ac");
}

/// Clicking the Description field moves the keyboard focus there, same as clicking any
/// other field.
#[test]
fn test_mouse_click_on_description_field_focuses_it() {
    let mut dialog = DialogComponent::new();
    dialog.update(Action::ShowDialog(DialogType::TaskCreation {
        default_project_uuid: None,
    }));

    render(&mut dialog);
    let description_rect = dialog.hit_areas.description.expect("task creation has a description field");
    let (column, row) = field_center(description_rect);
    click(&mut dialog, column, row);

    press(&mut dialog, KeyCode::Char('x'));
    assert_eq!(dialog.description_buffer, "x");
    assert_eq!(dialog.input_buffer, "");
}

/// Creating a task with the Description field left empty sends `None`, not `Some("")` -
/// the same "never touched" semantics as every other optional field.
#[test]
fn test_empty_description_on_creation_sends_none() {
    let mut dialog = DialogComponent::new();
    dialog.update(Action::ShowDialog(DialogType::TaskCreation {
        default_project_uuid: None,
    }));
    press(&mut dialog, KeyCode::Char('x'));

    match press(&mut dialog, KeyCode::Enter) {
        Action::CreateTask { description, .. } => assert_eq!(description, None),
        other => panic!("expected CreateTask, got {other:?}"),
    }
}

/// Editing a task down to an empty description sends `Some("")`, an explicit clear -
/// distinct from never having touched the field, which would send `None` and leave the
/// task's existing description alone.
#[test]
fn test_clearing_description_on_edit_sends_explicit_empty_string() {
    let project_uuid = Uuid::new_v4();
    let projects = vec![project_model(project_uuid, "Work", false)];
    let mut dialog = DialogComponent::new();
    dialog.update_data_with_tasks(projects, Vec::new(), Vec::new());
    dialog.update(Action::ShowDialog(DialogType::TaskEdit {
        task_uuid: Uuid::new_v4(),
        content: "Buy milk".to_string(),
        description: Some("2% milk".to_string()),
        project_uuid,
    }));
    assert_eq!(dialog.description_buffer, "2% milk");

    // Move focus to Description, then erase the whole thing.
    press(&mut dialog, KeyCode::Tab);
    for _ in 0.."2% milk".chars().count() {
        press(&mut dialog, KeyCode::Backspace);
    }
    assert_eq!(dialog.description_buffer, "");

    match press(&mut dialog, KeyCode::Enter) {
        Action::EditTask { description, .. } => assert_eq!(description, Some(String::new())),
        other => panic!("expected EditTask, got {other:?}"),
    }
}

/// Editing a task without touching the Description field at all must not send a
/// description update, even though it was pre-populated from the task - `None` means
/// "leave it alone", distinct from an explicit clear.
#[test]
fn test_editing_without_touching_description_sends_none() {
    let project_uuid = Uuid::new_v4();
    let projects = vec![project_model(project_uuid, "Work", false)];
    let mut dialog = DialogComponent::new();
    dialog.update_data_with_tasks(projects, Vec::new(), Vec::new());
    dialog.update(Action::ShowDialog(DialogType::TaskEdit {
        task_uuid: Uuid::new_v4(),
        content: "Buy milk".to_string(),
        description: Some("2% milk".to_string()),
        project_uuid,
    }));
    press(&mut dialog, KeyCode::Char('!')); // Edit the content, not the description.

    match press(&mut dialog, KeyCode::Enter) {
        Action::EditTask { description, .. } => assert_eq!(description, None),
        other => panic!("expected EditTask, got {other:?}"),
    }
}

/// The Description field's rendered height must track `description_field_height`
/// exactly (its configured content lines, plus the 2 lines of its own border) - a
/// regression test for a bug where the dialog's chrome budget undercounted by 4
/// lines, leaving the field squeezed down to a single line regardless of what was
/// configured.
#[test]
fn test_description_field_height_matches_configured_height() {
    let mut dialog = DialogComponent::new();
    dialog.update_description_field_height(5);
    dialog.update(Action::ShowDialog(DialogType::TaskCreation {
        default_project_uuid: None,
    }));

    render(&mut dialog);
    let description_rect = dialog.hit_areas.description.expect("task creation has a description field");
    assert_eq!(description_rect.height, 5 + 2, "5 content lines plus top/bottom border");
}

/// Every field rect the dialog reports sits inside the dialog's own outer rect and
/// doesn't overlap any other field's - on a terminal tall enough that nothing should
/// need to be squeezed. Guards against the dialog's chrome budget and its layout
/// constraints disagreeing on how much space each other's chunks take.
#[test]
fn test_task_dialog_fields_do_not_overlap() {
    let work = project_model(Uuid::new_v4(), "Work", false);
    let mut dialog = DialogComponent::new();
    dialog.update_data_with_tasks(vec![work], Vec::new(), Vec::new());
    dialog.update_description_field_height(5);
    dialog.update(Action::ShowDialog(DialogType::TaskCreation {
        default_project_uuid: None,
    }));
    render(&mut dialog);

    let outer = dialog.hit_areas.outer;
    let fields = [
        dialog.hit_areas.text.expect("text field"),
        dialog.hit_areas.description.expect("description field"),
        dialog.hit_areas.selector.expect("selector field"),
    ];

    for field in fields {
        assert!(
            outer.x <= field.x
                && outer.y <= field.y
                && field.x + field.width <= outer.x + outer.width
                && field.y + field.height <= outer.y + outer.height,
            "field {field:?} must sit inside the dialog's outer rect {outer:?}"
        );
    }
    for i in 0..fields.len() {
        for j in (i + 1)..fields.len() {
            assert!(
                !fields[i].intersects(fields[j]),
                "fields {:?} and {:?} must not overlap",
                fields[i],
                fields[j]
            );
        }
    }
}

/// On a terminal too short to fit the configured Description height alongside the
/// dialog's other chrome, the field shrinks instead of the layout overflowing into
/// overlapping chunks - the fix for a bug where a tall configured height on a short
/// terminal drew the Description and Project fields on top of each other.
#[test]
fn test_description_field_shrinks_on_a_short_terminal_instead_of_overlapping() {
    let mut dialog = DialogComponent::new();
    dialog.update_description_field_height(20); // far more than a 10-row terminal can fit
    dialog.update(Action::ShowDialog(DialogType::TaskCreation {
        default_project_uuid: None,
    }));

    let mut terminal = Terminal::new(TestBackend::new(80, 10)).unwrap();
    terminal.draw(|f| dialog.render(f, f.area())).unwrap();

    let description = dialog.hit_areas.description.expect("description field");
    let selector = dialog.hit_areas.selector.expect("selector field");
    assert!(
        description.height < 20 + 2,
        "the field must shrink to fit rather than request its full configured height"
    );
    assert!(
        !description.intersects(selector),
        "a shrunk field must still not overlap its neighbor: {description:?} vs {selector:?}"
    );
}

/// A long line with no explicit newline word-wraps within the field's width rather
/// than running off its edge - the fix for a bug where the Description field had no
/// word-wrap at all and simply clipped (and let the terminal cursor run past) any
/// line wider than the field.
#[test]
fn test_long_description_line_wraps_within_the_field_width() {
    let mut dialog = DialogComponent::new();
    dialog.update(Action::ShowDialog(DialogType::TaskCreation {
        default_project_uuid: None,
    }));
    press(&mut dialog, KeyCode::Tab); // Content -> Description

    let long_line = "this is a long description that is wider than the field and must wrap";
    for ch in long_line.chars() {
        press(&mut dialog, KeyCode::Char(ch));
    }

    // Re-render with the text in place so `hit_areas` reflects the field the cursor
    // actually lands in, then read the terminal's own idea of where the cursor is -
    // not just the dialog's internal `description_cursor`, to also catch the other
    // half of the original bug: `set_cursor_position` running past the field's
    // right edge for a line that was never actually wrapped.
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    terminal.draw(|f| dialog.render(f, f.area())).unwrap();
    let description_rect = dialog.hit_areas.description.expect("description field");
    let cursor = terminal.backend().cursor_position();
    assert!(
        cursor.x < description_rect.x + description_rect.width,
        "the cursor must stay inside the field's right border, not run past it: \
         cursor {cursor:?}, field {description_rect:?}"
    );
    assert!(
        cursor.y > description_rect.y,
        "a line this long at this field width must have wrapped onto at least a \
         second screen row, putting the cursor below the field's top border: \
         cursor {cursor:?}, field {description_rect:?}"
    );
}
