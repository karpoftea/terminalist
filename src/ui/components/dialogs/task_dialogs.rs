use super::common::{self, shortcuts, DialogHitAreas};
use crate::entities::project;
use crate::theme::Theme;
use crate::ui::layout::LayoutManager;
use ratatui::{
    layout::{Constraint, Direction, Layout, Rect},
    widgets::Clear,
    Frame,
};

#[allow(clippy::too_many_arguments)]
pub fn render_task_dialog(
    f: &mut Frame,
    area: Rect,
    input_buffer: &str,
    cursor_position: usize,
    task_projects: &[&project::Model],
    selected_project_index: Option<usize>,
    is_editing: bool,
    content_focused: bool,
    theme: &Theme,
) -> DialogHitAreas {
    let title = if is_editing { "Edit Task" } else { "New Task" };
    let dialog_area = LayoutManager::centered_rect_lines(65, 12, area);
    f.render_widget(Clear, dialog_area);

    let main_block = common::create_dialog_block(title, theme.info);

    // Create layout for content
    let inner_area = main_block.inner(dialog_area);
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .margin(1)
        .constraints([
            Constraint::Length(4), // Task content input field (borders + content)
            Constraint::Length(4), // Project selection field (borders + content)
            Constraint::Length(1), // Spacer
            Constraint::Length(1), // Instructions
        ])
        .split(inner_area);

    let input_paragraph =
        common::create_input_paragraph(input_buffer, cursor_position, "Task Content", content_focused, theme);

    // Project selection field
    let project_name = match selected_project_index {
        None => "None (Inbox)".to_string(),
        Some(index) => {
            if index < task_projects.len() {
                task_projects[index].name.clone()
            } else {
                "None (Inbox)".to_string()
            }
        }
    };

    let selector_focused = !content_focused;
    let project_paragraph =
        common::create_selection_paragraph(project_name.clone(), "Project", selector_focused, theme);

    // Instructions based on mode
    let action = if is_editing {
        ("Enter", theme.success, " Save Task")
    } else {
        ("Enter", theme.success, " Create Task")
    };

    let mut instructions = vec![action, shortcuts::separator(theme), shortcuts::tab_field(theme)];
    if selector_focused {
        instructions.push(shortcuts::separator(theme));
        instructions.push(shortcuts::arrows_select(theme));
    }
    instructions.push(shortcuts::separator(theme));
    instructions.push(shortcuts::esc_cancel(theme));
    let instructions_paragraph = common::create_instructions_paragraph(&instructions, theme);

    // Render all components
    f.render_widget(main_block, dialog_area);
    f.render_widget(input_paragraph, chunks[0]);
    f.render_widget(project_paragraph, chunks[1]);
    f.render_widget(instructions_paragraph, chunks[3]);

    // The terminal cursor only makes sense inside the text field; the selection field
    // has nothing to position a text cursor on.
    if content_focused {
        f.set_cursor_position((chunks[0].x + 1 + cursor_position as u16, chunks[0].y + 1));
    }

    DialogHitAreas {
        outer: dialog_area,
        text: Some(chunks[0]),
        selector: Some(chunks[1]),
        chevrons: common::selector_chevron_columns(chunks[1], &project_name, selector_focused),
    }
}

/// Renders the subtask creation dialog.
///
/// Shares its layout with `render_task_dialog`, but the second field shows the
/// parent task's content read-only instead of a project selector: a subtask
/// always lands in its parent's project, so there is nothing to pick, and the
/// field is left out of the `Tab` cycle entirely — it never takes focus.
pub fn render_subtask_dialog(
    f: &mut Frame,
    area: Rect,
    input_buffer: &str,
    cursor_position: usize,
    parent_content: &str,
    theme: &Theme,
) -> DialogHitAreas {
    let dialog_area = LayoutManager::centered_rect_lines(65, 12, area);
    f.render_widget(Clear, dialog_area);

    let main_block = common::create_dialog_block("New Subtask", theme.info);

    let inner_area = main_block.inner(dialog_area);
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .margin(1)
        .constraints([
            Constraint::Length(4), // Subtask content input field (borders + content)
            Constraint::Length(4), // Parent task field (borders + content)
            Constraint::Length(1), // Spacer
            Constraint::Length(1), // Instructions
        ])
        .split(inner_area);

    // The only field in this dialog's cycle, so it always has focus.
    let input_paragraph = common::create_input_paragraph(input_buffer, cursor_position, "Subtask Content", true, theme);
    let parent_paragraph = common::create_selection_paragraph(parent_content.to_string(), "Parent", false, theme);

    let instructions = [
        ("Enter", theme.success, " Create Subtask"),
        shortcuts::separator(theme),
        shortcuts::esc_cancel(theme),
    ];
    let instructions_paragraph = common::create_instructions_paragraph(&instructions, theme);

    f.render_widget(main_block, dialog_area);
    f.render_widget(input_paragraph, chunks[0]);
    f.render_widget(parent_paragraph, chunks[1]);
    f.render_widget(instructions_paragraph, chunks[3]);

    f.set_cursor_position((chunks[0].x + 1 + cursor_position as u16, chunks[0].y + 1));

    // The Parent field is read-only and out of the Tab cycle; no selector to click.
    DialogHitAreas {
        outer: dialog_area,
        text: Some(chunks[0]),
        selector: None,
        chevrons: None,
    }
}
