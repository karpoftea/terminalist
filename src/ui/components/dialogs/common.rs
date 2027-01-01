use crate::icons::{SELECTOR_NEXT, SELECTOR_PREV};
use crate::theme::Theme;
use ratatui::{
    layout::{Alignment, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span, Text},
    widgets::{Block, BorderType, Borders, Paragraph},
};

/// Where a dialog's fields rendered this frame, for mouse hit-testing. Every `render_*`
/// function in the `dialogs` modules returns one, even a dialog with no selector (or no
/// fields at all, like the help dialog): the irrelevant parts are left `None`, and
/// `DialogComponent` always has exactly one of these to test a click or a scroll
/// against, for whichever dialog happens to be open.
#[derive(Debug, Clone, Copy, Default)]
pub struct DialogHitAreas {
    /// The whole modal's rect, as returned by `centered_rect*`. Used both to gate
    /// wheel scrolling on the info/error/help/log dialogs (which have nothing more
    /// specific to hit-test) and as a catch-all for "did this land on the dialog at
    /// all".
    pub outer: Rect,
    /// The free-text field's rect, if the open dialog has one.
    pub text: Option<Rect>,
    /// The Description field's rect, if the open dialog has one (task creation/edit).
    pub description: Option<Rect>,
    /// The selector field's rect, if the open dialog has one (task/project creation,
    /// task edit). A subtask dialog's read-only Parent field is deliberately left out,
    /// same as it's left out of the `Tab` cycle: there's nothing a click there could do.
    pub selector: Option<Rect>,
    /// Row and the left/right glyph columns of the selector's `◂`/`▸` chevrons, only
    /// while it has focus - the only time they're rendered at all, which makes "click
    /// to focus, click again to step" fall out of the hit-test for free: an unfocused
    /// selector has no chevron columns to match, so any click inside it just focuses it.
    pub chevrons: Option<(u16, u16, u16)>,
}

/// Row and the left/right chevron columns for a selector field rendered by
/// `create_selection_paragraph`, or `None` when `focused` is false - exactly when that
/// function renders no chevrons to click. Must mirror its rendering: content starts one
/// row and one column inside the field's border, and a focused value is wrapped
/// `◂ {value} ▸`.
pub fn selector_chevron_columns(field_rect: Rect, value: &str, focused: bool) -> Option<(u16, u16, u16)> {
    if !focused {
        return None;
    }
    let row = field_rect.y.saturating_add(1);
    let left = field_rect.x.saturating_add(1);
    // "◂ {value} ▸": the left glyph sits at `left`; a space, the value, another space
    // and the right glyph follow.
    let right = left.saturating_add(2).saturating_add(value.chars().count() as u16);
    Some((row, left, right))
}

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

/// Creates a multi-line input field block, used only by the Description field.
/// Unlike `create_input_paragraph`, it scrolls vertically: `scroll` is the first
/// visible screen row. Takes already-wrapped `lines` rather than raw text - the
/// Description field word-wraps via `dialogs::description::wrap_rows`, and the
/// caller builds `lines` from that same wrapping so what's drawn here lines up
/// exactly with where `dialogs::description` puts the cursor. No `Paragraph::wrap`
/// here: a second, independent wrapping pass could disagree with the first on an
/// edge case and draw the text one row off from the cursor.
pub fn create_multiline_input_paragraph<'a>(
    lines: Vec<Line<'a>>,
    field_title: &str,
    focused: bool,
    scroll: u16,
    theme: &Theme,
) -> Paragraph<'a> {
    let border_color = if focused { theme.accent } else { theme.border_dim };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .title(format!(" {} ", field_title))
        .title_style(Style::default().fg(theme.text))
        .style(Style::default().fg(border_color));

    Paragraph::new(Text::from(lines))
        .block(block)
        .style(Style::default().fg(theme.text))
        .scroll((scroll, 0))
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

    /// `Shift+Enter` inserts a newline in the Description field; `Enter` alone still
    /// submits the form. Shown only while that field has focus, same as `arrows_select`.
    pub fn shift_enter_newline(theme: &Theme) -> InstructionShortcut {
        ("Shift+Enter", theme.info, " Newline")
    }
}
