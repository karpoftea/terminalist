use crate::icons::{SELECTOR_NEXT, SELECTOR_PREV};
use crate::theme::Theme;
use ratatui::{
    layout::Alignment,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Paragraph},
};

/// Creates a styled main dialog block
pub fn create_dialog_block<'a>(title: &'a str, theme_color: Color) -> Block<'a> {
    Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .title(title)
        .title_style(Style::default().fg(theme_color).add_modifier(Modifier::BOLD))
        .style(Style::default().fg(theme_color))
}

/// Creates an input field block with a visual cursor. `focused` draws the border in the
/// theme's accent color, same as a focused panel, so a multi-field dialog shows which
/// field keystrokes currently land in.
pub fn create_input_paragraph<'a>(
    input_buffer: &'a str,
    _cursor_position: usize,
    field_title: &str,
    focused: bool,
    theme: &Theme,
) -> Paragraph<'a> {
    let border_color = if focused { theme.accent } else { theme.border_dim };
    let input_block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .title(format!(" {} ", field_title))
        .title_style(Style::default().fg(theme.text))
        .style(Style::default().fg(border_color));

    Paragraph::new(input_buffer)
        .block(input_block)
        .style(Style::default().fg(theme.text))
}

/// Creates a selection field block (read-only display with title). `focused` draws the
/// border in the theme's accent color and wraps the value in `◂`/`▸` chevrons, hinting
/// that `←`/`→` step through its options; a field that can't be stepped (e.g. a subtask's
/// read-only parent) stays plain even while the dialog is open.
pub fn create_selection_paragraph(
    value: String,
    field_title: &str,
    focused: bool,
    theme: &Theme,
) -> Paragraph<'static> {
    let border_color = if focused { theme.accent } else { theme.border_dim };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .title(format!(" {} ", field_title))
        .title_style(Style::default().fg(theme.text))
        .style(Style::default().fg(border_color));

    let display_value = if focused {
        format!("{SELECTOR_PREV} {value} {SELECTOR_NEXT}")
    } else {
        value
    };

    Paragraph::new(display_value)
        .block(block)
        .style(Style::default().fg(theme.text))
}

/// Instruction shortcut definition: (key, color, description)
pub type InstructionShortcut = (&'static str, Color, &'static str);

/// Creates a paragraph with color-coded instruction shortcuts
pub fn create_instructions_paragraph<'a>(instructions: &[InstructionShortcut], theme: &Theme) -> Paragraph<'a> {
    let mut instruction_text = Vec::new();
    for (key, color, desc) in instructions {
        instruction_text.push(Span::styled(
            *key,
            Style::default().fg(*color).add_modifier(Modifier::BOLD),
        ));
        instruction_text.push(Span::styled(*desc, Style::default().fg(theme.border_dim)));
    }

    Paragraph::new(Line::from(instruction_text)).alignment(Alignment::Center)
}

/// Common instruction shortcuts used across dialogs
pub mod shortcuts {
    use super::*;

    pub fn separator(theme: &Theme) -> InstructionShortcut {
        (" • ", theme.border_dim, "")
    }

    pub fn esc_cancel(theme: &Theme) -> InstructionShortcut {
        ("Esc", theme.danger, " Cancel")
    }

    pub fn tab_field(theme: &Theme) -> InstructionShortcut {
        ("Tab", theme.info, " Field")
    }

    /// `←/→` steps through a selector field's options. Only relevant while that field
    /// has focus, so callers show it conditionally rather than always.
    pub fn arrows_select(theme: &Theme) -> InstructionShortcut {
        ("←/→", theme.info, " Select")
    }
}
