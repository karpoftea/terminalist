use super::common::{self, shortcuts, DialogHitAreas};
use crate::entities::project;
use crate::theme::Theme;
use crate::ui::layout::LayoutManager;
use ratatui::{
    layout::{Constraint, Direction, Layout, Rect},
    widgets::Clear,
    Frame,
};

/// Full path to a project, e.g. `Test / Test Sub 1`. Walks the parent chain through
/// `candidates`, which holds every project; a cycle in the data (broken sync, manual DB
/// edit) stops the walk instead of looping forever, since each UUID is visited once.
fn project_path(project: &project::Model, candidates: &[&project::Model]) -> String {
    let mut segments = vec![project.name.as_str()];
    let mut visited = std::collections::HashSet::new();
    visited.insert(project.uuid);
    let mut current = project;
    while let Some(parent_uuid) = current.parent_uuid {
        if !visited.insert(parent_uuid) {
            break;
        }
        match candidates.iter().find(|p| p.uuid == parent_uuid) {
            Some(parent) => {
                segments.push(parent.name.as_str());
                current = parent;
            }
            None => break,
        }
    }
    segments.reverse();
    segments.join(" / ")
}

/// Truncate a path on the left so the project's own name (the last segment) always
/// stays visible, e.g. `… / Test Sub 1`. A path already within `max_width` is untouched.
fn truncate_path_left(path: &str, max_width: usize) -> String {
    let chars: Vec<char> = path.chars().collect();
    if chars.len() <= max_width || max_width == 0 {
        return path.to_string();
    }
    if max_width == 1 {
        return "…".to_string();
    }
    let keep = max_width - 1;
    let tail: String = chars[chars.len() - keep..].iter().collect();
    format!("…{tail}")
}

#[allow(clippy::too_many_arguments)]
pub fn render_project_creation_dialog(
    f: &mut Frame,
    area: Rect,
    input_buffer: &str,
    cursor_position: usize,
    parent_candidates: &[&project::Model],
    selected_parent_index: Option<usize>,
    name_focused: bool,
    theme: &Theme,
) -> DialogHitAreas {
    let dialog_area = LayoutManager::centered_rect_lines(65, 12, area);
    f.render_widget(Clear, dialog_area);

    let main_block = common::create_dialog_block("New Project", theme.project_accent);

    // Create layout for content
    let inner_area = main_block.inner(dialog_area);
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .margin(1)
        .constraints([
            Constraint::Length(4), // Project name input field (borders + content)
            Constraint::Length(4), // Parent project field (borders + content)
            Constraint::Length(1), // Spacer
            Constraint::Length(1), // Instructions
        ])
        .split(inner_area);

    let input_paragraph =
        common::create_input_paragraph(input_buffer, cursor_position, "Project Name", name_focused, theme);

    // Parent project selection field: the full path, truncated on the left to fit the
    // field's inner width (its border eats 2 columns).
    let field_width = chunks[1].width.saturating_sub(2) as usize;
    let parent_project_name = match selected_parent_index {
        None => "None (Root Project)".to_string(),
        Some(index) => {
            if index < parent_candidates.len() {
                truncate_path_left(&project_path(parent_candidates[index], parent_candidates), field_width)
            } else {
                "None (Root Project)".to_string()
            }
        }
    };

    let parent_focused = !name_focused;
    let parent_paragraph =
        common::create_selection_paragraph(parent_project_name.clone(), "Parent Project", parent_focused, theme);

    let mut instructions = vec![
        ("Enter", theme.success, " Create Project"),
        shortcuts::separator(theme),
        shortcuts::tab_field(theme),
    ];
    if parent_focused {
        instructions.push(shortcuts::separator(theme));
        instructions.push(shortcuts::arrows_select(theme));
    }
    instructions.push(shortcuts::separator(theme));
    instructions.push(shortcuts::esc_cancel(theme));
    let instructions_paragraph = common::create_instructions_paragraph(&instructions, theme);

    // Render all components
    f.render_widget(main_block, dialog_area);
    f.render_widget(input_paragraph, chunks[0]);
    f.render_widget(parent_paragraph, chunks[1]);
    f.render_widget(instructions_paragraph, chunks[3]);

    // The terminal cursor only makes sense inside the text field.
    if name_focused {
        // Set terminal cursor position with safe u16 conversion and overflow protection
        let base_x = chunks[0].x.saturating_add(1);
        let cursor_u16 = u16::try_from(cursor_position).unwrap_or(u16::MAX.saturating_sub(base_x));
        let final_x = base_x.saturating_add(cursor_u16);
        let final_y = chunks[0].y.saturating_add(1);
        f.set_cursor_position((final_x, final_y));
    }

    DialogHitAreas {
        outer: dialog_area,
        text: Some(chunks[0]),
        description: None,
        selector: Some(chunks[1]),
        chevrons: common::selector_chevron_columns(chunks[1], &parent_project_name, parent_focused),
    }
}

pub fn render_project_edit_dialog(
    f: &mut Frame,
    area: Rect,
    input_buffer: &str,
    cursor_position: usize,
    theme: &Theme,
) -> DialogHitAreas {
    let dialog_area = LayoutManager::centered_rect_lines(65, 9, area);
    f.render_widget(Clear, dialog_area);

    let main_block = common::create_dialog_block("Edit Project", theme.warning);

    // Create layout for content
    let inner_area = main_block.inner(dialog_area);
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .margin(1)
        .constraints([
            Constraint::Length(4), // Input field (borders + content)
            Constraint::Length(1), // Spacer
            Constraint::Length(1), // Instructions
        ])
        .split(inner_area);

    // The only field in this dialog's cycle, so it always has focus.
    let input_paragraph = common::create_input_paragraph(input_buffer, cursor_position, "Project Name", true, theme);

    let instructions = [
        ("Enter", theme.success, " Save Changes"),
        shortcuts::separator(theme),
        shortcuts::esc_cancel(theme),
    ];
    let instructions_paragraph = common::create_instructions_paragraph(&instructions, theme);

    // Render all components
    f.render_widget(main_block, dialog_area);
    f.render_widget(input_paragraph, chunks[0]);
    f.render_widget(instructions_paragraph, chunks[2]);

    // Set terminal cursor position with safe u16 conversion and overflow protection
    let base_x = chunks[0].x.saturating_add(1);
    let cursor_u16 = u16::try_from(cursor_position).unwrap_or(u16::MAX.saturating_sub(base_x));
    let final_x = base_x.saturating_add(cursor_u16);
    let final_y = chunks[0].y.saturating_add(1);
    f.set_cursor_position((final_x, final_y));

    DialogHitAreas {
        outer: dialog_area,
        text: Some(chunks[0]),
        description: None,
        selector: None,
        chevrons: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    fn project(name: &str, parent_uuid: Option<Uuid>) -> project::Model {
        project::Model {
            uuid: Uuid::new_v4(),
            backend_uuid: Uuid::nil(),
            remote_id: name.to_string(),
            name: name.to_string(),
            is_favorite: false,
            is_inbox_project: false,
            is_deleted: false,
            order_index: 0,
            parent_uuid,
        }
    }

    #[test]
    fn project_path_joins_ancestor_names() {
        let root = project("Test", None);
        let child = project("Test Sub 1", Some(root.uuid));
        let candidates = vec![&root, &child];

        assert_eq!(project_path(&root, &candidates), "Test");
        assert_eq!(project_path(&child, &candidates), "Test / Test Sub 1");
    }

    /// A cycle in the parent chain (corrupt data) must not hang the dialog.
    #[test]
    fn project_path_stops_on_a_cycle() {
        let mut a = project("A", None);
        let mut b = project("B", None);
        a.parent_uuid = Some(b.uuid);
        b.parent_uuid = Some(a.uuid);
        let candidates = vec![&a, &b];

        // Termination is the point of the test; the exact string is secondary.
        let path = project_path(&a, &candidates);
        assert!(path.contains('A'));
    }

    #[test]
    fn truncate_path_left_keeps_short_paths_untouched() {
        assert_eq!(truncate_path_left("Test / Test Sub 1", 65), "Test / Test Sub 1");
    }

    /// A path longer than the field width is cut on the left, keeping the project's own
    /// name (the last segment) visible.
    #[test]
    fn truncate_path_left_cuts_the_left_side_when_too_long() {
        let path = "Test / Test Sub 1 / Test Sub 2 / Test Sub 3";
        let truncated = truncate_path_left(path, 20);

        assert_eq!(truncated.chars().count(), 20);
        assert!(truncated.starts_with('…'));
        assert!(
            truncated.ends_with("Test Sub 3"),
            "the project's own name must stay visible: {truncated}"
        );
    }
}
