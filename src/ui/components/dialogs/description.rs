//! Cursor math for the task dialog's multi-line Description field.
//!
//! The field is a plain `String` with embedded `\n`s and a cursor that counts
//! characters (newlines included) from the start, same convention as the single-line
//! `input_buffer`/`cursor_position` pair elsewhere in the dialog. These functions turn
//! that flat cursor into the row/column a renderer or a vertical cursor move needs.

/// Byte offset of `cursor` (a char index) within `text`.
pub fn byte_pos(text: &str, cursor: usize) -> usize {
    text.chars().take(cursor).map(char::len_utf8).sum()
}

/// 0-based (row, column) of `cursor`, both counted in characters, not bytes.
pub fn row_col(text: &str, cursor: usize) -> (usize, usize) {
    let mut row = 0;
    let mut col = 0;
    for c in text.chars().take(cursor) {
        if c == '\n' {
            row += 1;
            col = 0;
        } else {
            col += 1;
        }
    }
    (row, col)
}

/// The cursor position `↑`/`↓` lands on from `cursor`, preserving the column where the
/// target line is long enough and clamping to its end otherwise - the usual text editor
/// behavior. `None` when there is no line in that direction (cursor is already on the
/// first/last line), so the caller can leave the cursor untouched.
pub fn cursor_after_vertical_move(text: &str, cursor: usize, up: bool) -> Option<usize> {
    let lines: Vec<&str> = text.split('\n').collect();
    let (row, col) = row_col(text, cursor);

    let target_row = if up {
        row.checked_sub(1)?
    } else {
        let next = row + 1;
        (next < lines.len()).then_some(next)?
    };

    let target_col = col.min(lines[target_row].chars().count());
    // Characters before target_row's start: every earlier line plus the '\n' that ends it.
    let offset: usize = lines[..target_row].iter().map(|line| line.chars().count() + 1).sum();
    Some(offset + target_col)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_col_counts_lines_and_columns() {
        let text = "ab\ncde\nf";
        assert_eq!(row_col(text, 0), (0, 0));
        assert_eq!(row_col(text, 2), (0, 2));
        // Past the first '\n': row 1, column 0.
        assert_eq!(row_col(text, 3), (1, 0));
        assert_eq!(row_col(text, 5), (1, 2));
        // Past the second '\n' too (both newlines counted): row 2, column 0.
        assert_eq!(row_col(text, 7), (2, 0));
    }

    #[test]
    fn vertical_move_preserves_column_when_possible() {
        let text = "abcd\nxy\nefgh";
        // Cursor at column 3 of line 0 ('d').
        let cursor = 3;
        let down = cursor_after_vertical_move(text, cursor, false).unwrap();
        // Line 1 ("xy") only has 2 columns, so it clamps instead of landing past the end.
        assert_eq!(row_col(text, down), (1, 2));

        let back_up = cursor_after_vertical_move(text, down, true).unwrap();
        assert_eq!(row_col(text, back_up), (0, 2));
    }

    #[test]
    fn vertical_move_is_none_at_the_first_or_last_line() {
        let text = "only one line";
        assert_eq!(cursor_after_vertical_move(text, 4, true), None);
        assert_eq!(cursor_after_vertical_move(text, 4, false), None);
    }

    #[test]
    fn vertical_move_down_lands_on_a_longer_line_at_the_same_column() {
        let text = "ab\nwxyz";
        let cursor = 1; // column 1 of line 0
        let down = cursor_after_vertical_move(text, cursor, false).unwrap();
        assert_eq!(row_col(text, down), (1, 1));
    }
}
