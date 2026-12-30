use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{backend::TestBackend, Terminal};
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
        project_uuid: projects[0].uuid,
    }));
    dialog
}

/// Tab must cycle the edit dialog through every project, inbox included, and wrap around.
#[test]
fn test_task_edit_tab_cycles_projects() {
    let inbox = project_model(Uuid::new_v4(), "Inbox", true);
    let work = project_model(Uuid::new_v4(), "Work", false);
    let home = project_model(Uuid::new_v4(), "Home", false);
    let projects = vec![inbox.clone(), work.clone(), home.clone()];

    let mut dialog = editing_dialog(&projects, Uuid::new_v4());
    assert_eq!(dialog.selected_task_project_uuid, Some(inbox.uuid));

    press(&mut dialog, KeyCode::Tab);
    assert_eq!(dialog.selected_task_project_uuid, Some(work.uuid));

    press(&mut dialog, KeyCode::Tab);
    assert_eq!(dialog.selected_task_project_uuid, Some(home.uuid));

    press(&mut dialog, KeyCode::Tab);
    assert_eq!(dialog.selected_task_project_uuid, Some(inbox.uuid));
}

/// Saving after Tab asks for the move; saving without Tab does not.
#[test]
fn test_task_edit_submits_move_only_when_project_changed() {
    let inbox = project_model(Uuid::new_v4(), "Inbox", true);
    let work = project_model(Uuid::new_v4(), "Work", false);
    let projects = vec![inbox.clone(), work.clone()];
    let task_uuid = Uuid::new_v4();

    let mut untouched = editing_dialog(&projects, task_uuid);
    match press(&mut untouched, KeyCode::Enter) {
        Action::EditTask { move_to_project, .. } => assert_eq!(move_to_project, None),
        other => panic!("expected EditTask, got {other:?}"),
    }

    let mut moved = editing_dialog(&projects, task_uuid);
    press(&mut moved, KeyCode::Tab);
    match press(&mut moved, KeyCode::Enter) {
        Action::EditTask { move_to_project, .. } => assert_eq!(move_to_project, Some(work.uuid)),
        other => panic!("expected EditTask, got {other:?}"),
    }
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

/// Tab must cycle through every project as a parent candidate, including ones that
/// themselves have a parent, and selecting one on Enter must create with that parent.
#[test]
fn test_project_creation_tab_cycles_through_nested_parent_candidates() {
    let root = project_model(Uuid::new_v4(), "Test", false);
    let child = nested_project_model(Uuid::new_v4(), "Test Sub 1", root.uuid);
    let projects = vec![root.clone(), child.clone()];

    let mut dialog = DialogComponent::new();
    dialog.update_data_with_tasks(projects, Vec::new(), Vec::new());
    dialog.update(Action::ShowDialog(DialogType::ProjectCreation));

    for code in [KeyCode::Char('n'), KeyCode::Char('e'), KeyCode::Char('w')] {
        press(&mut dialog, code);
    }

    press(&mut dialog, KeyCode::Tab);
    press(&mut dialog, KeyCode::Tab);
    match press(&mut dialog, KeyCode::Enter) {
        Action::CreateProject { parent_uuid, .. } => assert_eq!(parent_uuid, Some(child.uuid)),
        other => panic!("expected CreateProject, got {other:?}"),
    }
}
