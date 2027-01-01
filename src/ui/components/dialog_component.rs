//! Modal dialog component for various user interactions.
//!
//! This component provides a flexible modal dialog system that handles different
//! types of user interactions including task creation/editing, project management,
//! label management, and system functions like search and debugging.

use crate::config::DisplayConfig;
use crate::constants::DESCRIPTION_FIELD_DEFAULT_HEIGHT;
use crate::entities::{label, project, task};
use crate::sync::SyncService;
use crate::theme::Theme;
use crate::ui::components::task_list_item_component::{ListItem as TaskListItem, TaskItem};
use crate::ui::core::{
    actions::{Action, DialogType},
    Component,
};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{
    layout::{Position, Rect},
    widgets::ScrollbarState,
    Frame,
};
use uuid::Uuid;

use crate::ui::components::dialogs::{
    common::DialogHitAreas, description, label_dialogs, project_dialogs, scroll_behavior, system_dialogs, task_dialogs,
};

/// Fallback Description field content width (in characters) for `↑`/`↓` before the
/// first render has populated `hit_areas.description` with the field's actual drawn
/// width. Arbitrary but generous - in practice no key reaches `handle_description_key`
/// before a dialog has rendered at least once, so this never actually gets used; it
/// exists purely so `description_field_width` has a well-defined answer instead of
/// an `Option`-shaped API for an edge case that can't occur.
const DEFAULT_DESCRIPTION_FIELD_WIDTH: usize = 60;

/// A field a multi-field dialog can put the keyboard focus on. `Tab`/`Shift+Tab` cycle
/// through whichever of these the open dialog actually has; a dialog with a single field
/// (label creation, for instance) has a cycle of one and `Tab` is a no-op.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DialogField {
    /// The free-text field: task content, project name, or label name depending on
    /// which dialog is open.
    Text,
    /// The task's (optional, multi-line) description. Only present in the task and
    /// subtask dialogs.
    Description,
    /// The task's project, or a new project's parent project. Stepped with `←`/`→`
    /// instead of typed into.
    Selector,
}

/// Modal dialog component that handles various user interactions.
///
/// This component serves as a container for different types of dialogs:
///
/// # Dialog Types
/// - **Task dialogs** - Create, edit, and manage tasks
/// - **Project dialogs** - Create and manage projects
/// - **Label dialogs** - Create and manage labels
/// - **System dialogs** - Search, logs, help, and confirmation dialogs
///
/// # Features
/// - Input handling with cursor management
/// - Scrolling support for long content
/// - Project/label selection interfaces
/// - Search functionality with live results
/// - Integration with sync service for immediate updates
/// - Configurable display options
///
/// The component delegates specific dialog rendering and logic to specialized
/// dialog modules while providing common infrastructure like input handling
/// and state management.
pub struct DialogComponent {
    pub dialog_type: Option<DialogType>,
    pub input_buffer: String,
    pub cursor_position: usize,
    /// The task dialog's Description field: a second, multi-line text buffer with its
    /// own cursor, entirely separate from `input_buffer`/`cursor_position` which hold
    /// the task's content. `cursor_position` here counts characters (newlines included)
    /// from the start, same convention as the single-line field.
    pub description_buffer: String,
    pub description_cursor: usize,
    /// First visible screen row of the Description field (after word-wrap, not the
    /// source line); scrolled by `render` to keep the cursor's row in view when the
    /// text overflows the field's height.
    pub description_scroll: usize,
    /// Visible lines of the Description field, from `config.ui.description_field_height`.
    pub description_field_height: u16,
    pub projects: Vec<project::Model>,
    pub labels: Vec<label::Model>,
    pub tasks: Vec<task::Model>,
    pub selected_project_index: usize,
    pub selected_parent_project_uuid: Option<Uuid>, // Selected parent in project creation (None = Root Project)
    pub selected_task_project_uuid: Option<Uuid>,   // Selected project in the task dialog (None = Inbox)
    pub task_project_touched: bool,                 // Track if the user stepped the project with ←/→
    /// Which field `Tab`/`Shift+Tab`/text input currently target. Reset to `Text`
    /// whenever a dialog opens.
    focused_field: DialogField,
    /// Where the open dialog's fields landed on screen, written every `render` call.
    /// Unlike `SidebarComponent`/`TaskListComponent`, which recompute their area from
    /// dimensions the caller already tracks, each dialog type lays its fields out
    /// differently inside the modal; recording what `render` actually drew is simpler
    /// than having `handle_mouse` duplicate that layout. Default until the first
    /// render, so a click before then just misses every hit-test and falls through to
    /// `Action::None`.
    pub hit_areas: DialogHitAreas,
    // Scrolling support for long content dialogs
    pub scroll_offset: usize,
    pub scrollbar_state: ScrollbarState,
    // Task search state
    pub search_results: Vec<task::Model>,
    pub sync_service: Option<SyncService>,
    pub display_config: DisplayConfig,
    pub theme: Theme,
}

impl Default for DialogComponent {
    fn default() -> Self {
        Self::new()
    }
}

impl DialogComponent {
    pub fn new() -> Self {
        Self {
            dialog_type: None,
            input_buffer: String::new(),
            cursor_position: 0,
            description_buffer: String::new(),
            description_cursor: 0,
            description_scroll: 0,
            description_field_height: DESCRIPTION_FIELD_DEFAULT_HEIGHT,
            projects: Vec::new(),
            labels: Vec::new(),
            tasks: Vec::new(),
            selected_project_index: 0,
            selected_parent_project_uuid: None,
            selected_task_project_uuid: None, // No project selected initially (Inbox)
            task_project_touched: false,      // User hasn't stepped the project with ←/→ yet
            focused_field: DialogField::Text,
            hit_areas: DialogHitAreas::default(),
            scroll_offset: 0,
            scrollbar_state: ScrollbarState::new(0),
            search_results: Vec::new(),
            sync_service: None,
            display_config: DisplayConfig::default(),
            theme: Theme::default(),
        }
    }

    pub fn update_display_config(&mut self, display_config: DisplayConfig) {
        self.display_config = display_config;
    }

    pub fn update_theme(&mut self, theme: Theme) {
        self.theme = theme;
    }

    pub fn update_description_field_height(&mut self, height: u16) {
        self.description_field_height = height;
    }

    pub fn update_data_with_tasks(
        &mut self,
        projects: Vec<project::Model>,
        labels: Vec<label::Model>,
        tasks: Vec<task::Model>,
    ) {
        self.projects = projects;
        self.labels = labels;
        self.tasks = tasks;
    }

    pub fn set_sync_service(&mut self, sync_service: SyncService) {
        self.sync_service = Some(sync_service);
    }

    /// Get every project eligible as a parent for a new project: all of them (nesting
    /// depth is unlimited, the server is the source of truth for any limit) except a
    /// deleted one. The backend has already dropped a deleted project, so parenting a
    /// new project under it, or moving a task into it, would fail remotely.
    pub fn get_parent_candidates(&self) -> Vec<&project::Model> {
        self.projects.iter().filter(|project| !project.is_deleted).collect()
    }

    /// Get all non-inbox projects for task creation (excludes inbox project). Same
    /// exclusion as `get_parent_candidates`: a deleted project is gone on the backend.
    pub fn get_task_projects(&self) -> Vec<&project::Model> {
        self.projects
            .iter()
            .filter(|project| !project.is_inbox_project && !project.is_deleted)
            .collect()
    }

    /// Trigger a database search based on current input
    fn trigger_search(&mut self) -> Action {
        // Trigger background database search
        Action::SearchTasks(self.input_buffer.clone())
    }

    /// Update search results from database query results
    pub fn update_search_results(&mut self, query: &str, results: Vec<task::Model>) {
        // Only update if this is for the current query (avoid race conditions)
        if query == self.input_buffer {
            self.search_results = results;
        }
    }

    pub fn is_visible(&self) -> bool {
        self.dialog_type.is_some()
    }

    fn handle_submit(&mut self) -> Action {
        match &self.dialog_type {
            Some(DialogType::TaskCreation { default_project_uuid }) => {
                if !self.input_buffer.is_empty() {
                    // Determine the project UUID based on whether the user stepped the selector
                    let project_uuid = if self.task_project_touched {
                        // User pressed ←/→ - use their selection (could be None for Inbox or Some(uuid) for a project)
                        self.selected_task_project_uuid
                    } else {
                        // User never touched the selector - use default project
                        *default_project_uuid
                    };

                    // Debug logging
                    if let Some(ref pid) = project_uuid {
                        let proj_name = self
                            .projects
                            .iter()
                            .find(|p| &p.uuid == pid)
                            .map(|p| p.name.as_str())
                            .unwrap_or("unknown");
                        log::info!("Creating task in project: {} ({})", proj_name, pid);
                    } else {
                        log::info!("Creating task in inbox (no project)");
                    }

                    let action = Action::CreateTask {
                        content: self.input_buffer.clone(),
                        // An empty description is the same as never having typed one.
                        description: (!self.description_buffer.is_empty()).then(|| self.description_buffer.clone()),
                        project_uuid,
                    };
                    self.clear_dialog();
                    action
                } else {
                    Action::None
                }
            }
            Some(DialogType::SubtaskCreation {
                parent_uuid,
                project_uuid,
                ..
            }) => {
                if !self.input_buffer.is_empty() {
                    let action = Action::CreateSubtask {
                        content: self.input_buffer.clone(),
                        description: (!self.description_buffer.is_empty()).then(|| self.description_buffer.clone()),
                        parent_uuid: *parent_uuid,
                        project_uuid: *project_uuid,
                    };
                    self.clear_dialog();
                    action
                } else {
                    Action::None
                }
            }
            Some(DialogType::TaskEdit {
                task_uuid,
                project_uuid,
                description: original_description,
                ..
            }) => {
                if !self.input_buffer.is_empty() {
                    // Only move when Tab landed on a project other than the task's own
                    let move_to_project = self.selected_task_project_uuid.filter(|uuid| uuid != project_uuid);
                    // Only send a description if it actually changed: untouched, `None`
                    // leaves it alone; edited down to empty, `Some("")` clears it explicitly.
                    let original = original_description.clone().unwrap_or_default();
                    let description = (self.description_buffer != original).then(|| self.description_buffer.clone());
                    let action = Action::EditTask {
                        task_uuid: *task_uuid,
                        content: self.input_buffer.clone(),
                        description,
                        move_to_project,
                    };
                    self.clear_dialog();
                    action
                } else {
                    Action::None
                }
            }
            Some(DialogType::ProjectCreation { .. }) => {
                if !self.input_buffer.is_empty() {
                    let action = Action::CreateProject {
                        name: self.input_buffer.clone(),
                        parent_uuid: self.selected_parent_project_uuid,
                    };
                    self.clear_dialog();
                    action
                } else {
                    Action::None
                }
            }
            Some(DialogType::ProjectEdit { project_uuid, .. }) => {
                if !self.input_buffer.is_empty() {
                    let action = Action::EditProject {
                        project_uuid: *project_uuid,
                        name: self.input_buffer.clone(),
                    };
                    self.clear_dialog();
                    action
                } else {
                    Action::None
                }
            }
            Some(DialogType::LabelCreation) => {
                if !self.input_buffer.is_empty() {
                    let action = Action::CreateLabel {
                        name: self.input_buffer.clone(),
                    };
                    self.clear_dialog();
                    action
                } else {
                    Action::None
                }
            }
            Some(DialogType::LabelEdit { label_uuid, .. }) => {
                if !self.input_buffer.is_empty() {
                    let action = Action::EditLabel {
                        label_uuid: *label_uuid,
                        name: self.input_buffer.clone(),
                    };
                    self.clear_dialog();
                    action
                } else {
                    Action::None
                }
            }
            Some(DialogType::DeleteConfirmation { item_type, item_uuid }) => match item_type.as_str() {
                "task" => {
                    let action = Action::DeleteTask(*item_uuid);
                    self.clear_dialog();
                    action
                }
                "project" => {
                    let action = Action::DeleteProject(*item_uuid);
                    self.clear_dialog();
                    action
                }
                "label" => {
                    let action = Action::DeleteLabel(*item_uuid);
                    self.clear_dialog();
                    action
                }
                _ => Action::None,
            },
            _ => Action::None,
        }
    }

    fn clear_dialog(&mut self) {
        self.dialog_type = None;
        self.input_buffer.clear();
        self.cursor_position = 0;
        self.description_buffer.clear();
        self.description_cursor = 0;
        self.description_scroll = 0;
        self.selected_project_index = 0;
        self.selected_parent_project_uuid = None;
        self.selected_task_project_uuid = None; // Reset to Inbox for task creation
        self.task_project_touched = false; // Reset selector-touched flag
        self.focused_field = DialogField::Text;
        self.scroll_offset = 0;
        self.scrollbar_state = ScrollbarState::new(0);
        self.search_results.clear();
    }

    /// The fields the open dialog's `Tab` cycle actually has, in order. A dialog with a
    /// single field (label creation/edit, project edit) returns one entry, so `Tab` has
    /// nothing to move to and stays a no-op.
    fn dialog_fields(&self) -> &'static [DialogField] {
        match self.dialog_type {
            Some(DialogType::TaskCreation { .. } | DialogType::TaskEdit { .. }) => {
                &[DialogField::Text, DialogField::Description, DialogField::Selector]
            }
            // A subtask's project is inherited from its parent, so there is no selector
            // to cycle to - but it still has a description.
            Some(DialogType::SubtaskCreation { .. }) => &[DialogField::Text, DialogField::Description],
            Some(DialogType::ProjectCreation { .. }) => &[DialogField::Text, DialogField::Selector],
            _ => &[DialogField::Text],
        }
    }

    /// Whether `field` currently has the keyboard focus.
    fn is_focused(&self, field: DialogField) -> bool {
        self.focused_field == field
    }

    /// `Tab` steps to the next field in `dialog_fields()`, `Shift+Tab` to the previous;
    /// both wrap around. A single-field dialog cycles onto itself.
    fn cycle_focus(&mut self, backward: bool) {
        let fields = self.dialog_fields();
        let Some(current) = fields.iter().position(|field| *field == self.focused_field) else {
            // The focus was left on a field this dialog doesn't have (e.g. a dialog
            // switched since); fall back to the first one rather than panicking.
            self.focused_field = fields[0];
            return;
        };
        let next = if backward {
            (current + fields.len() - 1) % fields.len()
        } else {
            (current + 1) % fields.len()
        };
        self.focused_field = fields[next];
    }

    fn scroll_up(&mut self) {
        scroll_behavior::scroll_up(&mut self.scroll_offset, &mut self.scrollbar_state);
    }

    fn scroll_down(&mut self) {
        scroll_behavior::scroll_down(&mut self.scroll_offset, &mut self.scrollbar_state);
    }

    fn page_up(&mut self) {
        scroll_behavior::page_up(&mut self.scroll_offset, &mut self.scrollbar_state);
    }

    fn page_down(&mut self) {
        scroll_behavior::page_down(&mut self.scroll_offset, &mut self.scrollbar_state);
    }

    fn scroll_to_top(&mut self) {
        scroll_behavior::scroll_to_top(&mut self.scroll_offset, &mut self.scrollbar_state);
    }

    fn scroll_to_bottom(&mut self) {
        scroll_behavior::scroll_to_bottom(&mut self.scroll_offset, &mut self.scrollbar_state);
    }

    fn render_task_creation_dialog(&mut self, f: &mut Frame, area: Rect) {
        // Cloned rather than borrowed: `get_task_projects()` ties its return value's
        // lifetime to `&self`, which would keep the whole struct borrowed immutably for
        // as long as it's alive - conflicting with the `&mut self.description_scroll`
        // the render call below also needs.
        let task_projects: Vec<project::Model> = self.get_task_projects().into_iter().cloned().collect();
        let task_projects: Vec<&project::Model> = task_projects.iter().collect();
        let selected_project_index = self.selected_task_project_index();
        let content_focused = self.is_focused(DialogField::Text);
        let description_focused = self.is_focused(DialogField::Description);
        self.hit_areas = task_dialogs::render_task_dialog(
            f,
            area,
            &self.input_buffer,
            self.cursor_position,
            &self.description_buffer,
            self.description_cursor,
            &mut self.description_scroll,
            self.description_field_height,
            &task_projects,
            selected_project_index,
            false, // is_editing
            content_focused,
            description_focused,
            &self.theme,
        );
    }

    fn render_subtask_creation_dialog(&mut self, f: &mut Frame, area: Rect, parent_content: &str) {
        let description_focused = self.is_focused(DialogField::Description);
        self.hit_areas = task_dialogs::render_subtask_dialog(
            f,
            area,
            &self.input_buffer,
            self.cursor_position,
            &self.description_buffer,
            self.description_cursor,
            &mut self.description_scroll,
            self.description_field_height,
            description_focused,
            parent_content,
            &self.theme,
        );
    }

    /// Index of the selected task project within `get_task_projects()` (None = Inbox).
    fn selected_task_project_index(&self) -> Option<usize> {
        self.selected_task_project_uuid
            .and_then(|uuid| self.get_task_projects().iter().position(|p| p.uuid == uuid))
    }

    /// Index of the selected parent project within `get_parent_candidates()` (None = Root
    /// Project).
    fn selected_parent_index(&self) -> Option<usize> {
        self.selected_parent_project_uuid
            .and_then(|uuid| self.get_parent_candidates().iter().position(|p| p.uuid == uuid))
    }

    fn render_project_creation_dialog(&mut self, f: &mut Frame, area: Rect) {
        let parent_candidates = self.get_parent_candidates();
        self.hit_areas = project_dialogs::render_project_creation_dialog(
            f,
            area,
            &self.input_buffer,
            self.cursor_position,
            &parent_candidates,
            self.selected_parent_index(),
            self.is_focused(DialogField::Text),
            &self.theme,
        );
    }

    fn render_project_edit_dialog(&mut self, f: &mut Frame, area: Rect) {
        self.hit_areas =
            project_dialogs::render_project_edit_dialog(f, area, &self.input_buffer, self.cursor_position, &self.theme);
    }

    fn render_label_creation_dialog(&mut self, f: &mut Frame, area: Rect) {
        self.hit_areas = label_dialogs::render_label_dialog(
            f,
            area,
            &self.input_buffer,
            self.cursor_position,
            false, // is_editing
            &self.theme,
        );
    }

    fn render_label_edit_dialog(&mut self, f: &mut Frame, area: Rect) {
        self.hit_areas = label_dialogs::render_label_dialog(
            f,
            area,
            &self.input_buffer,
            self.cursor_position,
            true, // is_editing
            &self.theme,
        );
    }

    fn render_task_edit_dialog(&mut self, f: &mut Frame, area: Rect) {
        // Editing cycles through every project, inbox included
        let projects: Vec<&project::Model> = self.projects.iter().collect();
        let selected = self
            .selected_task_project_uuid
            .and_then(|uuid| projects.iter().position(|p| p.uuid == uuid));
        let content_focused = self.is_focused(DialogField::Text);
        let description_focused = self.is_focused(DialogField::Description);

        self.hit_areas = task_dialogs::render_task_dialog(
            f,
            area,
            &self.input_buffer,
            self.cursor_position,
            &self.description_buffer,
            self.description_cursor,
            &mut self.description_scroll,
            self.description_field_height,
            &projects,
            selected,
            true, // is_editing
            content_focused,
            description_focused,
            &self.theme,
        );
    }

    fn render_delete_confirmation_dialog(&mut self, f: &mut Frame, area: Rect, item_type: &str) {
        self.hit_areas = system_dialogs::render_delete_confirmation_dialog(f, area, item_type, &self.theme);
    }

    fn render_info_dialog(&mut self, f: &mut Frame, area: Rect, message: &str) {
        self.hit_areas = system_dialogs::render_info_dialog(
            f,
            area,
            message,
            self.scroll_offset,
            &mut self.scrollbar_state,
            &self.theme,
        );
    }

    fn render_error_dialog(&mut self, f: &mut Frame, area: Rect, message: &str) {
        self.hit_areas = system_dialogs::render_error_dialog(
            f,
            area,
            message,
            self.scroll_offset,
            &mut self.scrollbar_state,
            &self.theme,
        );
    }

    fn render_help_dialog(&mut self, f: &mut Frame, area: Rect) {
        self.hit_areas =
            system_dialogs::render_help_dialog(f, area, self.scroll_offset, &mut self.scrollbar_state, &self.theme);
    }

    fn render_task_search_dialog(&mut self, f: &mut Frame, area: Rect) {
        use ratatui::{
            layout::{Constraint, Layout, Margin},
            style::Style,
            widgets::{Block, Borders, Clear, List, ListItem, Paragraph},
        };

        // Create a centered popup area
        let popup_area = {
            let popup_layout =
                Layout::vertical([Constraint::Percentage(10), Constraint::Min(20), Constraint::Percentage(10)])
                    .split(area);

            Layout::horizontal([Constraint::Percentage(10), Constraint::Min(60), Constraint::Percentage(10)])
                .split(popup_layout[1])[1]
        };

        // Clear the area
        f.render_widget(Clear, popup_area);

        // Split into input area and results area
        let content_area = popup_area.inner(Margin {
            horizontal: 1,
            vertical: 1,
        });

        let layout = Layout::vertical([
            Constraint::Length(3), // Input area
            Constraint::Min(0),    // Results area
        ])
        .split(content_area);

        // Render the main block
        let main_block = Block::default()
            .title(" Search Tasks ")
            .borders(Borders::ALL)
            .style(Style::default().fg(self.theme.border_dim));
        f.render_widget(main_block, popup_area);

        // Render input field
        let input_paragraph = Paragraph::new(self.input_buffer.as_str()).block(
            Block::default()
                .borders(Borders::ALL)
                .title("Query")
                .style(Style::default().fg(self.theme.border_dim)),
        );
        f.render_widget(input_paragraph, layout[0]);

        // Set cursor position in input field
        f.set_cursor_position((layout[0].x + 1 + self.cursor_position as u16, layout[0].y + 1));

        // Render search results
        let results_text = if self.search_results.is_empty() {
            if self.input_buffer.is_empty() {
                "Start typing to search tasks…".to_string()
            } else {
                "No tasks found.".to_string()
            }
        } else {
            format!("{} tasks found", self.search_results.len())
        };

        let results_list: Vec<ListItem> = self
            .search_results
            .iter()
            .map(|task| {
                // Resolve the task's project name once, at build time
                let project_name = self
                    .projects
                    .iter()
                    .find(|p| p.uuid == task.project_uuid)
                    .map(|p| p.name.clone());

                // Create TaskItem with the same formatting as main task list
                // TODO: Load task-label relationships from database
                let task_item = TaskItem::new(
                    task.clone(),
                    0,     // depth: 0 for search results (no indentation)
                    0,     // child_count: 0 for search results
                    false, // expanded: search results never show a subtask list
                    project_name,
                    Vec::new(),
                );

                // Use the same render method as main task list
                TaskListItem::render(&task_item, false, &self.display_config, &self.theme)
            })
            .collect();

        let results_block = Block::default()
            .borders(Borders::ALL)
            .title(results_text)
            .style(Style::default().fg(self.theme.border_dim));

        let results_list_widget = List::new(results_list).block(results_block);
        f.render_widget(results_list_widget, layout[1]);

        self.hit_areas = DialogHitAreas {
            outer: popup_area,
            text: Some(layout[0]),
            description: None,
            selector: None,
            chevrons: None,
        };
    }

    fn render_logs_dialog(&mut self, f: &mut Frame, area: Rect) {
        self.hit_areas =
            system_dialogs::render_logs_dialog(f, area, self.scroll_offset, &mut self.scrollbar_state, &self.theme);
    }
}

/// Advance a cursor over `len` items, through a virtual "none" slot after the last one
/// (or before the first, going `backward`).
fn cycle(current: Option<usize>, len: usize, backward: bool) -> Option<usize> {
    let modulus = len + 1;
    // `current == None` sits at the virtual slot, position `len`, so stepping forward
    // from it lands on index 0 and stepping backward lands on the last real index.
    let position = current.unwrap_or(len);
    let next = if backward {
        (position + len) % modulus
    } else {
        (position + 1) % modulus
    };
    (next < len).then_some(next)
}

/// Byte offset of `cursor` (a char index) in `buffer`. Shared by every text field,
/// single- and multi-line alike.
fn cursor_byte_pos(buffer: &str, cursor: usize) -> usize {
    buffer.chars().take(cursor).map(char::len_utf8).sum()
}

/// Insert/delete/move-left-right editing, in terms of a char-counting cursor, shared by
/// every text buffer in the dialog (the single-line fields and the Description field's
/// within-line editing alike). Returns whether the buffer changed.
fn edit_text_buffer(buffer: &mut String, cursor: &mut usize, key: KeyCode) -> bool {
    match key {
        KeyCode::Char(c) => {
            let at = cursor_byte_pos(buffer, *cursor);
            buffer.insert(at, c);
            *cursor += 1;
            return true;
        }
        KeyCode::Backspace if *cursor > 0 => {
            let at = cursor_byte_pos(buffer, *cursor);
            let previous = buffer.chars().nth(*cursor - 1).map_or(1, char::len_utf8);
            buffer.remove(at - previous);
            *cursor -= 1;
            return true;
        }
        KeyCode::Delete if *cursor < buffer.chars().count() => {
            let at = cursor_byte_pos(buffer, *cursor);
            buffer.remove(at);
            return true;
        }
        KeyCode::Left if *cursor > 0 => *cursor -= 1,
        KeyCode::Right if *cursor < buffer.chars().count() => *cursor += 1,
        _ => {}
    }
    false
}

impl DialogComponent {
    /// The scroll keys shared by the info, error, help and logs dialogs. Returns whether the
    /// key was one of them.
    fn handle_scroll_key(&mut self, key: KeyCode) -> bool {
        match key {
            KeyCode::Up | KeyCode::Char('k') => self.scroll_up(),
            KeyCode::Down | KeyCode::Char('j') => self.scroll_down(),
            KeyCode::PageUp => self.page_up(),
            KeyCode::PageDown => self.page_down(),
            KeyCode::Home => self.scroll_to_top(),
            KeyCode::End => self.scroll_to_bottom(),
            _ => return false,
        }
        true
    }

    /// The single-line text-editing keys shared by every plain input dialog (task
    /// content, project/label name, search query). Returns whether the text changed,
    /// which is what tells the search dialog to run a new query. The Description field
    /// needs more than this (newlines, vertical movement), so it has its own
    /// `handle_description_key` instead of going through here.
    fn handle_input_key(&mut self, key: KeyCode) -> bool {
        edit_text_buffer(&mut self.input_buffer, &mut self.cursor_position, key)
    }

    /// The Description field's current content width in characters: the render-drawn
    /// rect, minus its border, which is exactly what it was last wrapped to. Falls
    /// back to a reasonable default before the first render has populated
    /// `hit_areas.description` - in practice there's no key to handle that early.
    fn description_field_width(&self) -> usize {
        self.hit_areas.description.map_or(DEFAULT_DESCRIPTION_FIELD_WIDTH, |rect| {
            rect.width.saturating_sub(2) as usize
        })
    }

    /// The editing keys for the Description field: everything `edit_text_buffer` covers,
    /// plus `↑`/`↓` to move across wrapped screen rows and a newline on `Enter` - but
    /// only when `insert_newline` says the key arrived with `Shift` or `Alt`, since a
    /// bare `Enter` must still submit the form. Returns whether the text changed.
    fn handle_description_key(&mut self, key: KeyCode, insert_newline: bool) -> bool {
        match key {
            KeyCode::Enter if insert_newline => {
                let at = description::byte_pos(&self.description_buffer, self.description_cursor);
                self.description_buffer.insert(at, '\n');
                self.description_cursor += 1;
                true
            }
            KeyCode::Up => {
                let width = self.description_field_width();
                if let Some(next) = description::cursor_after_vertical_move(
                    &self.description_buffer,
                    self.description_cursor,
                    true,
                    width,
                ) {
                    self.description_cursor = next;
                }
                false
            }
            KeyCode::Down => {
                let width = self.description_field_width();
                if let Some(next) = description::cursor_after_vertical_move(
                    &self.description_buffer,
                    self.description_cursor,
                    false,
                    width,
                ) {
                    self.description_cursor = next;
                }
                false
            }
            _ => edit_text_buffer(&mut self.description_buffer, &mut self.description_cursor, key),
        }
    }

    /// `←`/`→` steps the focused selector field of whichever dialog is open. A no-op
    /// unless `DialogField::Selector` currently has the focus.
    fn step_selector(&mut self, backward: bool) {
        if !self.is_focused(DialogField::Selector) {
            return;
        }
        match self.dialog_type {
            // Editing: every project is a valid destination, inbox included, and the task
            // always sits in one of them. No "none" slot, so a plain modulo cycle.
            Some(DialogType::TaskEdit { .. }) if !self.projects.is_empty() => {
                let len = self.projects.len();
                let current = self
                    .selected_task_project_uuid
                    .and_then(|uuid| self.projects.iter().position(|project| project.uuid == uuid))
                    .unwrap_or(0);
                let next = if backward {
                    (current + len - 1) % len
                } else {
                    (current + 1) % len
                };
                self.selected_task_project_uuid = Some(self.projects[next].uuid);
            }
            // Creating: the inbox is the "none" slot at the end of the cycle.
            Some(DialogType::TaskCreation { .. }) => {
                let uuids: Vec<Uuid> = self.get_task_projects().iter().map(|project| project.uuid).collect();
                self.task_project_touched = true;
                let current = self
                    .selected_task_project_uuid
                    .and_then(|uuid| uuids.iter().position(|candidate| *candidate == uuid));
                self.selected_task_project_uuid = cycle(current, uuids.len(), backward).map(|next| uuids[next]);
            }
            // Creating: "None (Root Project)" is the "none" slot at the end of the cycle.
            Some(DialogType::ProjectCreation { .. }) => {
                let uuids: Vec<Uuid> = self.get_parent_candidates().iter().map(|project| project.uuid).collect();
                let current = self.selected_parent_index();
                self.selected_parent_project_uuid = cycle(current, uuids.len(), backward).map(|next| uuids[next]);
            }
            _ => {}
        }
    }

    /// Handle a mouse event. Unlike `SidebarComponent`/`TaskListComponent`, this takes
    /// no `area`: `render` already recorded exactly where each field landed in
    /// `hit_areas`, which a click is tested against directly. A click outside the
    /// dialog (`hit_areas.outer`) falls through to `Action::None`, same as every other
    /// miss here - there's nothing in the dialog's own state for it to do.
    pub fn handle_mouse(&mut self, mouse: MouseEvent) -> Action {
        let position = Position::new(mouse.column, mouse.row);
        if !self.hit_areas.outer.contains(position) {
            return Action::None;
        }

        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => self.handle_mouse_click(position),
            // The wheel mirrors j/k; harmless on a dialog with nothing to scroll, since
            // scroll_offset just sits unused without a scrollbar to show for it.
            MouseEventKind::ScrollUp => {
                self.scroll_up();
                Action::None
            }
            MouseEventKind::ScrollDown => {
                self.scroll_down();
                Action::None
            }
            _ => Action::None,
        }
    }

    /// A left click inside the dialog: step the selector if it already has focus and
    /// the click landed on its content row, move the focus to whichever field was
    /// clicked otherwise. Checked in that order, since the selector's `rect` in
    /// `hit_areas` contains its content row too - a click meant to step it would
    /// otherwise just re-focus a field that already has the focus.
    fn handle_mouse_click(&mut self, position: Position) -> Action {
        // Focused selector: clicking anywhere on its content row steps it, left of
        // center for backward (the `◂` side) and right of center for forward (the `▸`
        // side) - easier to hit than the single glyph column, and the glyphs already
        // mark which side is which.
        if let Some((row, left, right)) = self.hit_areas.chevrons {
            if position.y == row {
                let midpoint = left + (right.saturating_sub(left)) / 2;
                self.step_selector(position.x <= midpoint);
                return Action::None;
            }
        }

        if self.hit_areas.selector.is_some_and(|rect| rect.contains(position)) {
            self.focused_field = DialogField::Selector;
            return Action::None;
        }

        if self.hit_areas.description.is_some_and(|rect| rect.contains(position)) {
            self.focused_field = DialogField::Description;
            return Action::None;
        }

        if self.hit_areas.text.is_some_and(|rect| rect.contains(position)) {
            self.focused_field = DialogField::Text;
        }

        Action::None
    }
}

impl Component for DialogComponent {
    fn handle_key_events(&mut self, key: KeyEvent) -> Action {
        match &self.dialog_type {
            None => Action::None,
            // 'y' copies the message instead of dismissing the dialog; everything else
            // follows the same scroll-or-dismiss rule as the other scrollable dialogs.
            Some(DialogType::Info(message) | DialogType::Error(message)) => {
                if key.code == KeyCode::Char('y') {
                    Action::CopyDialogMessageToClipboard(message.clone())
                } else if self.handle_scroll_key(key.code) {
                    Action::None
                } else {
                    Action::HideDialog
                }
            }
            Some(DialogType::Help) => match key.code {
                KeyCode::Esc | KeyCode::Char('?') | KeyCode::Char('h') => Action::HideDialog,
                code => {
                    self.handle_scroll_key(code);
                    Action::None
                }
            },
            Some(DialogType::Logs) => match key.code {
                KeyCode::Esc | KeyCode::Char('G') | KeyCode::Char('q') => Action::HideDialog,
                code => {
                    self.handle_scroll_key(code);
                    Action::None
                }
            },
            Some(DialogType::DeleteConfirmation { .. }) => match key.code {
                KeyCode::Esc => Action::HideDialog,
                KeyCode::Enter => self.handle_submit(),
                _ => Action::None,
            },
            // The search dialog edits text like the input dialogs, but every change runs a
            // new query instead of waiting for Enter.
            Some(DialogType::TaskSearch) => match key.code {
                KeyCode::Esc | KeyCode::Enter => Action::HideDialog,
                code if self.handle_input_key(code) => self.trigger_search(),
                _ => Action::None,
            },
            // Input dialogs: task, project and label creation and editing.
            _ => match key.code {
                KeyCode::Esc => Action::HideDialog,
                // A bare Enter always submits, even with the Description field focused;
                // Shift+Enter (and Alt+Enter, the fallback on a terminal that doesn't
                // speak the kitty keyboard protocol and so can't tell a plain Enter from
                // a Shift'd one) inserts a newline there instead.
                KeyCode::Enter
                    if self.is_focused(DialogField::Description)
                        && key.modifiers.intersects(KeyModifiers::SHIFT | KeyModifiers::ALT) =>
                {
                    self.handle_description_key(key.code, true);
                    Action::None
                }
                KeyCode::Enter => self.handle_submit(),
                KeyCode::Tab => {
                    self.cycle_focus(false);
                    Action::None
                }
                KeyCode::BackTab => {
                    self.cycle_focus(true);
                    Action::None
                }
                // Left/Right mean different things depending on which field has focus:
                // stepping the selector's options, or moving the text cursor. Routed here
                // rather than in handle_input_key, which only ever sees the text field.
                KeyCode::Left if self.is_focused(DialogField::Selector) => {
                    self.step_selector(true);
                    Action::None
                }
                KeyCode::Right if self.is_focused(DialogField::Selector) => {
                    self.step_selector(false);
                    Action::None
                }
                // Every other key is text editing, which only makes sense while a text
                // field has focus; the selector has nothing to type into. The Description
                // field alone reacts to ↑/↓, moving the cursor a line at a time.
                code if self.is_focused(DialogField::Description) => {
                    self.handle_description_key(code, false);
                    Action::None
                }
                code if self.is_focused(DialogField::Text) => {
                    self.handle_input_key(code);
                    Action::None
                }
                _ => Action::None,
            },
        }
    }

    fn update(&mut self, action: Action) -> Action {
        match action {
            Action::ShowDialog(dialog_type) => {
                // Check if this is a task creation dialog before moving the value
                let is_task_creation = matches!(dialog_type, DialogType::TaskCreation { .. });

                // Pre-populate input for edit dialogs
                match &dialog_type {
                    DialogType::TaskEdit {
                        content,
                        description,
                        project_uuid,
                        ..
                    } => {
                        self.input_buffer = content.clone();
                        self.cursor_position = content.chars().count();
                        self.description_buffer = description.clone().unwrap_or_default();
                        self.description_cursor = self.description_buffer.chars().count();
                        self.description_scroll = 0;
                        self.selected_task_project_uuid = Some(*project_uuid);
                    }
                    DialogType::ProjectEdit { name, .. } => {
                        self.input_buffer = name.clone();
                        self.cursor_position = name.chars().count();
                    }
                    DialogType::LabelEdit { name, .. } => {
                        self.input_buffer = name.clone();
                        self.cursor_position = name.chars().count();
                    }
                    DialogType::TaskCreation { default_project_uuid } => {
                        self.input_buffer.clear();
                        self.cursor_position = 0;
                        self.description_buffer.clear();
                        self.description_cursor = 0;
                        self.description_scroll = 0;
                        // Preselect the default project when one is provided
                        if let Some(project_uuid) = default_project_uuid {
                            let task_projects = self.get_task_projects();
                            if task_projects.iter().any(|p| &p.uuid == project_uuid) {
                                self.selected_task_project_uuid = Some(*project_uuid);
                                let proj_name = self
                                    .projects
                                    .iter()
                                    .find(|p| &p.uuid == project_uuid)
                                    .map(|p| p.name.as_str())
                                    .unwrap_or("unknown");
                                log::info!("Dialog opened with default project: {} ({})", proj_name, project_uuid);
                            }
                        } else {
                            log::info!("Dialog opened with no default project (inbox)");
                        }
                    }
                    DialogType::ProjectCreation { default_parent_uuid } => {
                        self.input_buffer.clear();
                        self.cursor_position = 0;
                        // Preselect the project under the sidebar cursor as the parent, if
                        // it's actually a valid candidate (not deleted in the meantime).
                        self.selected_parent_project_uuid = default_parent_uuid
                            .filter(|uuid| self.get_parent_candidates().iter().any(|p| &p.uuid == uuid));
                    }
                    DialogType::TaskSearch => {
                        self.input_buffer.clear();
                        self.cursor_position = 0;
                        self.search_results.clear();
                    }
                    // SubtaskCreation falls here too: it starts with a blank description,
                    // same as task creation.
                    _ => {
                        self.input_buffer.clear();
                        self.cursor_position = 0;
                        self.description_buffer.clear();
                        self.description_cursor = 0;
                        self.description_scroll = 0;
                    }
                }
                self.dialog_type = Some(dialog_type.clone());
                // Every dialog opens with the text field focused, never the selector.
                self.focused_field = DialogField::Text;
                // Only reset project index for non-task-creation dialogs
                if !is_task_creation {
                    self.selected_project_index = 0;
                }

                // Trigger initial search for TaskSearch dialog
                if matches!(dialog_type, DialogType::TaskSearch) {
                    return self.trigger_search();
                }

                Action::None
            }
            Action::HideDialog => {
                self.clear_dialog();
                Action::None
            }
            _ => action,
        }
    }

    fn render(&mut self, f: &mut Frame, rect: Rect) {
        if let Some(dialog_type) = self.dialog_type.clone() {
            match dialog_type {
                DialogType::TaskCreation { .. } => self.render_task_creation_dialog(f, rect),
                DialogType::SubtaskCreation { parent_content, .. } => {
                    self.render_subtask_creation_dialog(f, rect, &parent_content);
                }
                DialogType::TaskEdit { .. } => self.render_task_edit_dialog(f, rect),
                DialogType::ProjectCreation { .. } => {
                    self.render_project_creation_dialog(f, rect);
                }
                DialogType::ProjectEdit { .. } => {
                    self.render_project_edit_dialog(f, rect);
                }
                DialogType::LabelCreation => {
                    self.render_label_creation_dialog(f, rect);
                }
                DialogType::LabelEdit { .. } => {
                    self.render_label_edit_dialog(f, rect);
                }
                DialogType::DeleteConfirmation { item_type, .. } => {
                    self.render_delete_confirmation_dialog(f, rect, &item_type);
                }
                DialogType::Info(message) => {
                    self.render_info_dialog(f, rect, &message);
                }
                DialogType::Error(message) => {
                    self.render_error_dialog(f, rect, &message);
                }
                DialogType::Help => {
                    self.render_help_dialog(f, rect);
                }
                DialogType::Logs => {
                    self.render_logs_dialog(f, rect);
                }
                DialogType::TaskSearch => {
                    self.render_task_search_dialog(f, rect);
                }
            }
        }
    }
}
