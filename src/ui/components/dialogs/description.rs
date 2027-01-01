//! Word-wrap and cursor math for the task dialog's multi-line Description field.
//!
//! The field is a plain `String` with embedded `\n`s and a cursor that counts
//! characters (newlines included) from the start, same convention as the single-line
//! `input_buffer`/`cursor_position` pair elsewhere in the dialog. [`wrap_rows`] lays
//! that flat buffer out into the screen rows a renderer actually draws - explicit
//! `\n`s start a new row unconditionally, and each source line is additionally
//! word-wrapped to fit `width`, with a word longer than `width` hard-broken rather
//! than left to overflow.
//!
//! Wrapping is done once, here, rather than left to the widget library's own `Wrap`:
//! the cursor's row/column need to land on the exact same boundaries the renderer
//! drew, and two independent wrapping implementations (one for display, one for the
//! cursor) would have to agree on every edge case - trailing spaces, a word exactly
//! `width` long, and so on - to avoid the cursor drifting from the text it's meant to
//! sit in. A single `wrap_rows` call serves both.

/// One screen row: `start` is its first character's offset (counted in chars, `\n`
/// included, same as everywhere else in this module) from the start of the whole
/// text, and `len` is how many characters of the text it displays. A row never
/// includes the `\n` that ends it, nor the single space a word-wrap broke on (that
/// space is dropped rather than shown trailing one row or leading the next).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Row {
    pub start: usize,
    pub len: usize,
}

/// Byte offset of `cursor` (a char index) within `text`.
pub fn byte_pos(text: &str, cursor: usize) -> usize {
    text.chars().take(cursor).map(char::len_utf8).sum()
}

/// A run of non-space characters, plus however many spaces immediately preceded it
/// (possibly zero, for the first word of a line or right after another word's hard
/// break). A `len` of 0 is a sentinel used only for a line's trailing spaces when
/// nothing follows them - there to give those spaces somewhere to attach to, rather
/// than losing them from the layout entirely.
struct Word {
    space_before: usize,
    start: usize,
    len: usize,
}

/// Splits a single source line (already `\n`-free) into its words, each carrying the
/// run of spaces that came right before it.
fn split_words(chars: &[char]) -> Vec<Word> {
    let mut words = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let space_start = i;
        while i < chars.len() && chars[i] == ' ' {
            i += 1;
        }
        let space_before = i - space_start;

        if i >= chars.len() {
            // Nothing but spaces from here to the end of the line: keep them as a
            // zero-length word so they still occupy a position in the layout.
            if space_before > 0 {
                words.push(Word {
                    space_before,
                    start: i,
                    len: 0,
                });
            }
            break;
        }

        let word_start = i;
        while i < chars.len() && chars[i] != ' ' {
            i += 1;
        }
        words.push(Word {
            space_before,
            start: word_start,
            len: i - word_start,
        });
    }
    words
}

/// Appends `(start, len)` rows of `width` characters each, splitting a token too long
/// to fit a row on its own - the fallback for a word (or a line-leading run of spaces
/// glued to one) wider than the whole field. Leaves the final, possibly short, chunk
/// as the new current row rather than pushing it, so the caller can keep adding to it.
fn hard_break(rows: &mut Vec<(usize, usize)>, start: usize, mut len: usize, width: usize) -> (usize, usize) {
    let mut pos = start;
    while len > width {
        rows.push((pos, width));
        pos += width;
        len -= width;
    }
    (pos, len)
}

/// Greedy word-wrap of a single source line into `(start, len)` rows, both counted in
/// chars from the start of `chars`. Spaces between two words that both fit on the
/// current row are kept as typed; a space a wrap point falls on is dropped instead of
/// trailing one row or leading the next, same as a word processor reflowing text.
/// Leading spaces at the very start of the line are real content, not a wrap
/// artifact, so they aren't dropped - only pulled onto their own row, with the rest of
/// the line, if they don't fit alongside the rest.
fn wrap_line(chars: &[char], width: usize) -> Vec<(usize, usize)> {
    if chars.is_empty() {
        // An empty line still occupies one (empty) row, or the cursor would have
        // nowhere to land on it.
        return vec![(0, 0)];
    }

    let words = split_words(chars);
    let mut rows = Vec::new();
    let mut row_start = 0;
    let mut row_len = 0;
    let mut row_has_content = false;

    for (index, word) in words.iter().enumerate() {
        if word.len == 0 {
            // Trailing spaces with nothing after them on this line - including, if
            // this is the line's only token, the entire line being whitespace. Real
            // content, not a wrap-point separator (there's no following word to wrap
            // for), so it's kept like any other token: appended if it fits the
            // current row, wrapped onto (and hard-broken across, if needed) a fresh
            // one otherwise. Unlike the word branch below, this doesn't special-case
            // `index == 0`: whether or not a row is already open, `word.space_before`
            // is this token's entire content either way.
            let total = word.space_before;
            if row_has_content && row_len + total <= width {
                row_len += total;
                continue;
            }
            if row_has_content {
                rows.push((row_start, row_len));
            }
            let (new_start, new_len) = hard_break(&mut rows, word.start - total, total, width);
            row_start = new_start;
            row_len = new_len;
            row_has_content = true;
            continue;
        }

        // A word's own leading spaces only count as a separator once there's a
        // previous word's content on the row to separate from; a row that's about to
        // start fresh has already dropped (or, for the very first word, never had)
        // anything to separate from - except the first word of the line, whose
        // leading spaces are folded into the word itself below instead.
        let separator = if row_has_content { word.space_before } else { 0 };

        if row_has_content && row_len + separator + word.len <= width {
            row_len += separator + word.len;
            continue;
        }

        if row_has_content {
            rows.push((row_start, row_len));
        }

        // Starting a fresh row with this word. The very first word of the line keeps
        // its leading spaces (real content the user typed); every later word starts
        // a new row only because it didn't fit after a wrap, so its leading spaces
        // were the wrap point and are dropped.
        let (start, len) = if index == 0 {
            (word.start - word.space_before, word.space_before + word.len)
        } else {
            (word.start, word.len)
        };
        let (new_start, new_len) = hard_break(&mut rows, start, len, width);
        row_start = new_start;
        row_len = new_len;
        row_has_content = true;
    }

    rows.push((row_start, row_len));
    rows
}

/// Lays out the whole (possibly multi-line) text into screen rows: explicit `\n`s
/// start a new row unconditionally, and each source line is word-wrapped to `width`
/// in between. `width` is floored at 1 so a pathologically narrow field still makes
/// progress instead of looping. Always returns at least one row, even for an empty
/// `text`, so a cursor at position 0 always has somewhere to land.
pub fn wrap_rows(text: &str, width: usize) -> Vec<Row> {
    let width = width.max(1);
    let mut rows = Vec::new();
    let mut line_start = 0;

    for line in text.split('\n') {
        let chars: Vec<char> = line.chars().collect();
        let line_char_count = chars.len();
        for (offset, len) in wrap_line(&chars, width) {
            rows.push(Row {
                start: line_start + offset,
                len,
            });
        }
        // +1 for the '\n' that ended this line. Harmless on the very last line, which
        // has none: there's no further row left to offset by the overcount.
        line_start += line_char_count + 1;
    }

    rows
}

/// The screen row and column `cursor` (a char index into the original text) falls on,
/// given the rows `wrap_rows` laid it out into. A cursor sitting in a dropped wrap
/// space resolves to the end of the row before it rather than the start of the row
/// after - the same place a typed character would still land before the next
/// keystroke pushes the wrap over.
pub fn row_col_from(rows: &[Row], cursor: usize) -> (usize, usize) {
    for (i, row) in rows.iter().enumerate() {
        let end = row.start + row.len;
        if cursor < end {
            return (i, cursor - row.start);
        }
        let is_last = i + 1 == rows.len();
        if cursor == end && (is_last || cursor < rows[i + 1].start) {
            return (i, row.len);
        }
    }
    // Cursor beyond every row (shouldn't happen for a cursor that's actually a valid
    // position in the text that produced `rows`); clamp to the end of the last one
    // rather than panicking on a position that slipped through unexpectedly.
    let last = rows.len() - 1;
    (last, rows[last].len)
}

/// The cursor position `↑`/`↓` lands on from `cursor`, preserving the column where the
/// target screen row is long enough and clamping to its end otherwise - the usual text
/// editor behavior. Moves by screen row, not source line, so a single long wrapped
/// line takes more than one press to cross. `None` when there is no row in that
/// direction (cursor is already on the first/last screen row), so the caller can leave
/// the cursor untouched.
pub fn cursor_after_vertical_move(text: &str, cursor: usize, up: bool, width: usize) -> Option<usize> {
    let rows = wrap_rows(text, width);
    let (row, col) = row_col_from(&rows, cursor);

    let target_row = if up {
        row.checked_sub(1)?
    } else {
        let next = row + 1;
        (next < rows.len()).then_some(next)?
    };

    let target_col = col.min(rows[target_row].len);
    Some(rows[target_row].start + target_col)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Test-only convenience combining `wrap_rows` and `row_col_from`, for assertions
    /// that don't otherwise need the intermediate rows. Not part of the public API:
    /// every real caller already has the rows on hand (the renderer, to draw them;
    /// `handle_description_key`, to step through them), so computing them twice would
    /// be wasted work outside tests.
    fn row_col(text: &str, cursor: usize, width: usize) -> (usize, usize) {
        row_col_from(&wrap_rows(text, width), cursor)
    }

    /// A width comfortably wider than every fixture text below, so nothing wraps and
    /// only the `\n`-splitting behavior is under test.
    const WIDE: usize = 1000;

    #[test]
    fn row_col_counts_explicit_lines_and_columns_when_nothing_wraps() {
        let text = "ab\ncde\nf";
        assert_eq!(row_col(text, 0, WIDE), (0, 0));
        assert_eq!(row_col(text, 2, WIDE), (0, 2));
        // Past the first '\n': row 1, column 0.
        assert_eq!(row_col(text, 3, WIDE), (1, 0));
        assert_eq!(row_col(text, 5, WIDE), (1, 2));
        // Past the second '\n' too (both newlines counted): row 2, column 0.
        assert_eq!(row_col(text, 7, WIDE), (2, 0));
    }

    #[test]
    fn vertical_move_preserves_column_when_possible() {
        let text = "abcd\nxy\nefgh";
        // Cursor at column 3 of line 0 ('d').
        let cursor = 3;
        let down = cursor_after_vertical_move(text, cursor, false, WIDE).unwrap();
        // Line 1 ("xy") only has 2 columns, so it clamps instead of landing past the end.
        assert_eq!(row_col(text, down, WIDE), (1, 2));

        let back_up = cursor_after_vertical_move(text, down, true, WIDE).unwrap();
        assert_eq!(row_col(text, back_up, WIDE), (0, 2));
    }

    #[test]
    fn vertical_move_is_none_at_the_first_or_last_row() {
        let text = "only one line";
        assert_eq!(cursor_after_vertical_move(text, 4, true, WIDE), None);
        assert_eq!(cursor_after_vertical_move(text, 4, false, WIDE), None);
    }

    #[test]
    fn vertical_move_down_lands_on_a_longer_line_at_the_same_column() {
        let text = "ab\nwxyz";
        let cursor = 1; // column 1 of line 0
        let down = cursor_after_vertical_move(text, cursor, false, WIDE).unwrap();
        assert_eq!(row_col(text, down, WIDE), (1, 1));
    }

    #[test]
    fn wrap_rows_of_empty_text_is_a_single_empty_row() {
        let rows = wrap_rows("", 10);
        assert_eq!(rows, vec![Row { start: 0, len: 0 }]);
    }

    #[test]
    fn wrap_rows_respects_explicit_newlines_before_wrapping() {
        // Neither line is anywhere near the width, so only the '\n' should split rows.
        let rows = wrap_rows("ab\ncde", 80);
        assert_eq!(rows, vec![Row { start: 0, len: 2 }, Row { start: 3, len: 3 }]);
    }

    #[test]
    fn wrap_rows_breaks_on_the_last_space_that_fits() {
        // "onetwo three" at width 7: "onetwo" (6) fits, adding " three" (1+5=6 more)
        // doesn't (6+6=12>7), so the row ends at "onetwo" and the space between is
        // dropped rather than carried over as a leading space on the next row.
        let text = "onetwo three";
        let rows = wrap_rows(text, 7);
        assert_eq!(rows, vec![Row { start: 0, len: 6 }, Row { start: 7, len: 5 }]);
        assert_eq!(&text[0..6], "onetwo");
        assert_eq!(&text[7..12], "three");
    }

    #[test]
    fn wrap_rows_keeps_a_leading_space_that_fits() {
        // Unlike a space at a wrap point, a line's own leading spaces are real
        // content and must survive into the first row.
        let rows = wrap_rows("  abc", 80);
        assert_eq!(rows, vec![Row { start: 0, len: 5 }]);
    }

    #[test]
    fn wrap_rows_hard_breaks_a_word_longer_than_the_width() {
        // "abcdefgh" alone is longer than width 3, so it must be split into
        // width-sized chunks rather than left to overflow.
        let rows = wrap_rows("abcdefgh", 3);
        assert_eq!(
            rows,
            vec![Row { start: 0, len: 3 }, Row { start: 3, len: 3 }, Row { start: 6, len: 2 },]
        );
    }

    #[test]
    fn wrap_rows_hard_breaks_mid_word_after_a_fitting_word_before_it() {
        // "a" fits on its own row; the next word "bcdefgh" doesn't fit next to it
        // (1+1+7=9>5) and is too long for a fresh row (7>5) either, so it must wrap
        // onto a new row and then hard-break there.
        let rows = wrap_rows("a bcdefgh", 5);
        assert_eq!(
            rows,
            vec![
                Row { start: 0, len: 1 }, // "a"
                Row { start: 2, len: 5 }, // "bcdef"
                Row { start: 7, len: 2 }, // "gh"
            ]
        );
    }

    #[test]
    fn row_col_from_a_dropped_wrap_space_resolves_to_the_end_of_its_row() {
        // Same text as the drop-the-space test above: the cursor sitting right at the
        // dropped space's position (char 6, between "onetwo" and "three") must land at
        // the end of the first row, not the start of the second.
        let rows = wrap_rows("onetwo three", 7);
        assert_eq!(row_col_from(&rows, 6), (0, 6));
        // One further (past the space entirely) lands at the start of the next row.
        assert_eq!(row_col_from(&rows, 7), (1, 0));
    }

    #[test]
    fn vertical_move_crosses_wrapped_rows_within_a_single_source_line() {
        // One long line with no '\n' at all, wrapped into three rows at width 4.
        let text = "aaaabbbbcccc";
        let rows = wrap_rows(text, 4);
        assert_eq!(rows.len(), 3);

        // From the first row, Down must reach the second wrapped row of the very same
        // source line - there is no second *source* line here at all.
        let down = cursor_after_vertical_move(text, 2, false, 4).unwrap();
        assert_eq!(row_col(text, down, 4), (1, 2));
    }

    #[test]
    fn cursor_column_never_exceeds_the_width_it_was_wrapped_to() {
        let text = "a very long description that will not fit on one narrow row";
        let width = 10;
        let rows = wrap_rows(text, width);
        for cursor in 0..=text.chars().count() {
            let (_, col) = row_col_from(&rows, cursor);
            assert!(col <= width, "cursor {cursor} produced column {col} > width {width}");
        }
    }

    /// Pathological all-whitespace input must not panic, even past the point where
    /// this module's handling of it stops being exact (a line of spaces wider than
    /// the field, with nothing else on it, has no word to hard-break it against).
    #[test]
    fn wrap_rows_does_not_panic_on_whitespace_only_lines() {
        wrap_rows("     ", 2);
        wrap_rows("   \n   ", 2);
        wrap_rows(" ", 1);
    }
}
