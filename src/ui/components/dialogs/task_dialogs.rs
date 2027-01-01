use super::common::{self, shortcuts, DialogHitAreas};
use super::description;
use crate::entities::project;
use crate::theme::Theme;
use crate::ui::layout::LayoutManager;
use ratatui::{
    layout::{Constraint, Direction, Layout, Rect},
    text::Line,
    widgets::Clear,
    Frame,
};

/// Non-`Description` lines the task dialog's layout takes up, border included: the
/// dialog's own border (2) plus its `.margin(1)` on each side (2), the content field
/// (3), the project field (3), a spacer and the instructions (1 each), plus the
/// Description field's own border (2). Added to `description_height` (the field's
/// visible content lines) to get the total `centered_rect_lines` height.
///
/// Was `10` until a terminal render caught it undercounting by 4 (the `.margin(1)`
/// and the Description field's own border weren't in the original tally), which left
/// the layout's constraints asking for more lines than `centered_rect_lines` actually
/// gave it - ratatui silently shrank every chunk to fit, and the Description field
/// collapsed to a single line regardless of the configured height.
const TASK_DIALOG_CHROME_LINES: u16 = 14;

/// Shrinks the configured Description height to whatever the terminal can actually fit
/// around the dialog's other chrome, floored at 1 so the field never disappears
/// outright. Shrinking the field (rather than clamping the dialog's total height, as
/// before) keeps the layout's constraints and the space `centered_rect_lines` actually
/// gives them in agreement - the previous clamp-the-dialog approach left them fighting
/// over space that wasn't there, which on a small terminal drew overlapping chunks.
fn fit_description_height(requested: u16, area_height: u16) -> u16 {
    let available = area_height.saturating_sub(TASK_DIALOG_CHROME_LINES);
    requested.min(available).max(1)
}

/// Scrolls `*scroll` just enough to keep `cursor_row` inside a field `visible_lines`
/// tall - the same clamp a text editor applies when the cursor moves past either edge
/// of the viewport. A no-op once the row is already visible.
fn keep_cursor_row_visible(scroll: &mut usize, cursor_row: usize, visible_lines: usize) {
    if visible_lines == 0 {
        return;
    }
    if cursor_row < *scroll {
        *scroll = cursor_row;
    } else if cursor_row >= scroll.saturating_add(visible_lines) {
        *scroll = cursor_row + 1 - visible_lines;
    }
}

/// Renders the Description field and positions the terminal cursor in it when focused.
/// Shared by the task and subtask dialogs, whose layouts differ only in what the second
/// field shows (a project selector vs. the read-only parent task).
fn render_description_field(
    f: &mut Frame,
    chunk: Rect,
    description_buffer: &str,
    description_cursor: usize,
    description_scroll: &mut usize,
    focused: bool,
    theme: &Theme,
) {
    let visible_lines = chunk.height.saturating_sub(2) as usize;
    // Minus the border on each side - the same width the text is actually wrapped to
    // and drawn within, so the cursor this produces can never land past it.
    let width = chunk.width.saturating_sub(2) as usize;
    let rows = description::wrap_rows(description_buffer, width);
    let (cursor_row, cursor_col) = description::row_col_from(&rows, description_cursor);
    keep_cursor_row_visible(description_scroll, cursor_row, visible_lines);

    let lines: Vec<Line> = rows
        .iter()
        .map(|row| {
            let start = description::byte_pos(description_buffer, row.start);
            let end = description::byte_pos(description_buffer, row.start + row.len);
            Line::from(&description_buffer[start..end])
        })
        .collect();
    let paragraph = common::create_multiline_input_paragraph(
        lines,
        "Description",
        focused,
        u16::try_from(*description_scroll).unwrap_or(u16::MAX),
        theme,
    );
    f.render_widget(paragraph, chunk);

    if focused {
        let screen_row = cursor_row.saturating_sub(*description_scroll);
        f.set_cursor_position((chunk.x + 1 + cursor_col as u16, chunk.y + 1 + screen_row as u16));
    }
}

#[allow(clippy::too_many_arguments)]
pub fn render_task_dialog(
    f: &mut Frame,
    area: Rect,
    input_buffer: &str,
    cursor_position: usize,
    description_buffer: &str,
    description_cursor: usize,
    description_scroll: &mut usize,
    description_height: u16,
    task_projects: &[&project::Model],
    selected_project_index: Option<usize>,
    is_editing: bool,
    content_focused: bool,
    description_focused: bool,
    theme: &Theme,
) -> DialogHitAreas {
    let title = if is_editing { "Edit Task" } else { "New Task" };
    // The dialog grows with the configured description height, which itself shrinks
    // first if the terminal is too small to fit it - see `fit_description_height`.
    let description_height = fit_description_height(description_height, area.height);
    let total_height = description_height + TASK_DIALOG_CHROME_LINES;
    let dialog_area = LayoutManager::centered_rect_lines(65, total_height, area);
    f.render_widget(Clear, dialog_area);

    let main_block = common::create_dialog_block(title, theme.info);
    let selector_focused = !content_focused && !description_focused;

    // Create layout for content
    let inner_area = main_block.inner(dialog_area);
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .margin(1)
        .constraints([
            Constraint::Length(3),                      // Task content input field (borders + content)
            Constraint::Length(description_height + 2), // Description field (borders + content)
            Constraint::Length(3),                      // Project selection field (borders + content)
            Constraint::Length(1),                      // Spacer
            Constraint::Length(1),                      // Instructions
        ])
        .split(inner_area);
    let content_chunk = chunks[0];
    let description_chunk = chunks[1];
    let project_chunk = chunks[2];
    let instructions_chunk = chunks[4];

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

    let project_paragraph =
        common::create_selection_paragraph(project_name.clone(), "Project", selector_focused, theme);

    // Instructions based on mode
    let action = if is_editing {
        ("Enter", theme.success, " Save Task")
    } else {
        ("Enter", theme.success, " Create Task")
    };

    let mut instructions = vec![action, shortcuts::separator(theme), shortcuts::tab_field(theme)];
    if description_focused {
        instructions.push(shortcuts::separator(theme));
        instructions.push(shortcuts::shift_enter_newline(theme));
    }
    if selector_focused {
        instructions.push(shortcuts::separator(theme));
        instructions.push(shortcuts::arrows_select(theme));
    }
    instructions.push(shortcuts::separator(theme));
    instructions.push(shortcuts::esc_cancel(theme));
    let instructions_paragraph = common::create_instructions_paragraph(&instructions, theme);

    // Render all components
    f.render_widget(main_block, dialog_area);
    f.render_widget(input_paragraph, content_chunk);
    render_description_field(
        f,
        description_chunk,
        description_buffer,
        description_cursor,
        description_scroll,
        description_focused,
        theme,
    );
    f.render_widget(project_paragraph, project_chunk);
    f.render_widget(instructions_paragraph, instructions_chunk);

    // The terminal cursor only makes sense inside a text field; the selection field has
    // nothing to position a text cursor on. `render_description_field` positions its own.
    if content_focused {
        f.set_cursor_position((content_chunk.x + 1 + cursor_position as u16, content_chunk.y + 1));
    }

    DialogHitAreas {
        outer: dialog_area,
        text: Some(content_chunk),
        description: Some(description_chunk),
        selector: Some(project_chunk),
        chevrons: common::selector_chevron_columns(project_chunk, &project_name, selector_focused),
    }
}

/// Renders the subtask creation dialog.
///
/// Shares its layout with `render_task_dialog`, but the second field shows the
/// parent task's content read-only instead of a project selector: a subtask
/// always lands in its parent's project, so there is nothing to pick, and the
/// field is left out of the `Tab` cycle entirely — it never takes focus.
#[allow(clippy::too_many_arguments)]
pub fn render_subtask_dialog(
    f: &mut Frame,
    area: Rect,
    input_buffer: &str,
    cursor_position: usize,
    description_buffer: &str,
    description_cursor: usize,
    description_scroll: &mut usize,
    description_height: u16,
    description_focused: bool,
    parent_content: &str,
    theme: &Theme,
) -> DialogHitAreas {
    let description_height = fit_description_height(description_height, area.height);
    let total_height = description_height + TASK_DIALOG_CHROME_LINES;
    let dialog_area = LayoutManager::centered_rect_lines(65, total_height, area);
    f.render_widget(Clear, dialog_area);

    let main_block = common::create_dialog_block("New Subtask", theme.info);

    let inner_area = main_block.inner(dialog_area);
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .margin(1)
        .constraints([
            Constraint::Length(3),                      // Subtask content input field (borders + content)
            Constraint::Length(description_height + 2), // Description field (borders + content)
            Constraint::Length(3),                      // Parent task field (borders + content)
            Constraint::Length(1),                      // Spacer
            Constraint::Length(1),                      // Instructions
        ])
        .split(inner_area);
    let content_chunk = chunks[0];
    let description_chunk = chunks[1];
    let parent_chunk = chunks[2];
    let instructions_chunk = chunks[4];

    let content_focused = !description_focused;
    let input_paragraph =
        common::create_input_paragraph(input_buffer, cursor_position, "Subtask Content", content_focused, theme);
    let parent_paragraph = common::create_selection_paragraph(parent_content.to_string(), "Parent", false, theme);

    let mut instructions = vec![
        ("Enter", theme.success, " Create Subtask"),
        shortcuts::separator(theme),
        shortcuts::tab_field(theme),
    ];
    if description_focused {
        instructions.push(shortcuts::separator(theme));
        instructions.push(shortcuts::shift_enter_newline(theme));
    }
    instructions.push(shortcuts::separator(theme));
    instructions.push(shortcuts::esc_cancel(theme));
    let instructions_paragraph = common::create_instructions_paragraph(&instructions, theme);

    f.render_widget(main_block, dialog_area);
    f.render_widget(input_paragraph, content_chunk);
    render_description_field(
        f,
        description_chunk,
        description_buffer,
        description_cursor,
        description_scroll,
        description_focused,
        theme,
    );
    f.render_widget(parent_paragraph, parent_chunk);
    f.render_widget(instructions_paragraph, instructions_chunk);

    if content_focused {
        f.set_cursor_position((content_chunk.x + 1 + cursor_position as u16, content_chunk.y + 1));
    }

    // The Parent field is read-only and out of the Tab cycle; no selector to click.
    DialogHitAreas {
        outer: dialog_area,
        text: Some(content_chunk),
        description: Some(description_chunk),
        selector: None,
        chevrons: None,
    }
}
