//! The visible grid, reduced to what has to be painted.

use alacritty_terminal::{
    term::cell::{Cell, Flags},
    vte::ansi::{Color, CursorShape, NamedColor, Rgb},
};

use super::{model::Model, palette::Palette, search::Match};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Underline {
    #[default]
    None,
    Straight,
    Wavy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextStyle {
    pub color: Rgb,
    pub bold: bool,
    pub italic: bool,
    pub underline: Underline,
    pub strikeout: bool,
}

/// Text that starts at `column`. ASCII is batched; everything else stands alone
/// so a fallback glyph of the wrong width cannot shift its neighbors.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Segment {
    pub row: usize,
    pub column: usize,
    pub cells: usize,
    pub text: String,
    pub style: TextStyle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fill {
    pub row: usize,
    pub column: usize,
    pub cells: usize,
    pub color: Rgb,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cursor {
    pub row: usize,
    pub column: usize,
    pub cells: usize,
    pub shape: CursorShape,
    pub color: Rgb,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Frame {
    pub fills: Vec<Fill>,
    pub segments: Vec<Segment>,
    pub cursor: Option<Cursor>,
}

impl Frame {
    /// `solid_cursor` paints the text under a block cursor in reverse.
    /// `matches` are the search results to highlight, in order.
    pub fn new(model: &Model, palette: &Palette, solid_cursor: bool, matches: &[Match]) -> Self {
        let mut matches =
            matches.iter().map(|found| (found, model.is_selected(found))).peekable();
        let content = model.term().renderable_content();
        let colors = content.colors;
        let cursor = visible_cursor(model, palette);
        let mut frame = Self { cursor, ..Self::default() };
        for indexed in content.display_iter {
            let Ok(row) = usize::try_from(indexed.point.line.0 + content.display_offset as i32)
            else {
                continue;
            };
            let column = indexed.point.column.0;
            let cell = indexed.cell;
            if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                continue;
            }
            let cells = if cell.flags.contains(Flags::WIDE_CHAR) { 2 } else { 1 };
            while matches.next_if(|(found, _)| *found.end() < indexed.point).is_some() {}
            let found = matches.peek().filter(|(found, _)| found.contains(&indexed.point));
            let selected = content
                .selection
                .is_some_and(|range| range.contains_cell(&indexed, content.cursor.point, content.cursor.shape));
            let under_cursor = solid_cursor
                && cursor.is_some_and(|cursor| {
                    cursor.shape == CursorShape::Block && (cursor.row, cursor.column) == (row, column)
                });
            let (mut foreground, background) = cell_colors(cell, palette, |color| {
                palette.resolve(color, colors)
            });
            let fill = match found {
                Some((_, true)) => {
                    foreground = palette.on_current_match;
                    Some(palette.current_match)
                }
                _ if selected => Some(palette.selection),
                Some((_, false)) => Some(palette.found),
                None => background,
            };
            if let Some(color) = fill {
                frame.push_fill(Fill { row, column, cells, color });
            }
            if under_cursor {
                foreground = palette.background;
            }
            frame.push_text(row, column, cells, cell, foreground);
        }
        frame
    }

    fn push_fill(&mut self, fill: Fill) {
        if let Some(last) = self.fills.last_mut()
            && last.row == fill.row
            && last.color == fill.color
            && last.column + last.cells == fill.column
        {
            last.cells += fill.cells;
            return;
        }
        self.fills.push(fill);
    }

    fn push_text(&mut self, row: usize, column: usize, cells: usize, cell: &Cell, color: Rgb) {
        let style = text_style(cell, color);
        let decorated = style.underline != Underline::None || style.strikeout;
        let blank = matches!(cell.c, ' ' | '\t' | '\0') || cell.flags.contains(Flags::HIDDEN);
        if blank && !decorated {
            return;
        }
        let character = if blank { ' ' } else { cell.c };
        let combining = cell.zerowidth().filter(|_| !blank).unwrap_or_default();
        let ascii = character.is_ascii() && combining.is_empty();
        if ascii
            && let Some(last) = self.segments.last_mut()
            && last.row == row
            && last.column + last.cells == column
            && last.style == style
            && last.text.is_ascii()
        {
            last.text.push(character);
            last.cells += 1;
            return;
        }
        let text = std::iter::once(character).chain(combining.iter().copied()).collect();
        self.segments.push(Segment { row, column, cells, text, style });
    }
}

fn visible_cursor(model: &Model, palette: &Palette) -> Option<Cursor> {
    let content = model.term().renderable_content();
    let shape = content.cursor.shape;
    if shape == CursorShape::Hidden {
        return None;
    }
    let (column, row) = model.cursor_cell()?;
    let wide = model.term().grid()[content.cursor.point].flags.contains(Flags::WIDE_CHAR);
    Some(Cursor {
        row,
        column,
        cells: if wide { 2 } else { 1 },
        shape,
        color: palette.indexed(super::palette::CURSOR, content.colors),
    })
}

/// Foreground, and background when it differs from the terminal's own.
fn cell_colors(
    cell: &Cell,
    palette: &Palette,
    resolve: impl Fn(Color) -> Rgb,
) -> (Rgb, Option<Rgb>) {
    let foreground = match cell.fg {
        // Bold text in one of the eight base colors uses the bright variant.
        Color::Named(name) if cell.flags.contains(Flags::BOLD) && (name as usize) < 8 => {
            resolve(Color::Named(name.to_bright()))
        }
        color => resolve(color),
    };
    let foreground =
        if cell.flags.contains(Flags::DIM) { palette.dim(foreground) } else { foreground };
    let background = resolve(cell.bg);
    if cell.flags.contains(Flags::INVERSE) {
        return (background, Some(foreground));
    }
    let is_default = cell.bg == Color::Named(NamedColor::Background);
    let overridden = background != palette.background;
    (foreground, (!is_default || overridden).then_some(background))
}

fn text_style(cell: &Cell, color: Rgb) -> TextStyle {
    let underline = if cell.flags.contains(Flags::UNDERCURL) {
        Underline::Wavy
    } else if cell.flags.intersects(Flags::ALL_UNDERLINES) {
        Underline::Straight
    } else {
        Underline::None
    };
    TextStyle {
        color,
        bold: cell.flags.contains(Flags::BOLD),
        italic: cell.flags.contains(Flags::ITALIC),
        underline,
        strikeout: cell.flags.contains(Flags::STRIKEOUT),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::term::{model::tests::model, palette::DARK, search::Query};
    use alacritty_terminal::{index::Side, selection::SelectionType};

    fn places(frame: &Frame) -> Vec<(usize, usize, &str)> {
        frame.segments.iter().map(|s| (s.column, s.cells, s.text.as_str())).collect()
    }

    #[test]
    fn wide_characters_take_two_cells_and_keep_neighbors_aligned() {
        let model = model(20, 2, "ab中文cd");
        let frame = Frame::new(&model, &DARK, false, &[]);
        assert_eq!(places(&frame), [(0, 2, "ab"), (2, 2, "中"), (4, 2, "文"), (6, 2, "cd")]);
    }

    #[test]
    fn style_changes_split_the_text() {
        let model = model(20, 2, "a\x1b[31mb\x1b[0mc");
        let frame = Frame::new(&model, &DARK, false, &[]);
        assert_eq!(places(&frame), [(0, 1, "a"), (1, 1, "b"), (2, 1, "c")]);
        assert_eq!(frame.segments[1].style.color, DARK.ansi[1]);
    }

    #[test]
    fn combining_marks_stay_with_their_letter() {
        let model = model(20, 2, "e\u{301}x");
        let frame = Frame::new(&model, &DARK, false, &[]);
        assert_eq!(places(&frame), [(0, 1, "e\u{301}"), (1, 1, "x")]);
    }

    #[test]
    fn reverse_video_swaps_colors_and_merges_fills() {
        let model = model(20, 2, "\x1b[7mabc\x1b[0m");
        let frame = Frame::new(&model, &DARK, false, &[]);
        assert_eq!(
            frame.fills,
            [Fill { row: 0, column: 0, cells: 3, color: DARK.foreground }]
        );
        assert_eq!(frame.segments[0].style.color, DARK.background);
    }

    #[test]
    fn the_selection_is_one_continuous_fill() {
        let mut model = model(20, 2, "a中b");
        model.start_selection(SelectionType::Simple, (0, 0), Side::Left);
        model.update_selection((3, 0), Side::Right);
        let frame = Frame::new(&model, &DARK, false, &[]);
        assert_eq!(frame.fills, [Fill { row: 0, column: 0, cells: 4, color: DARK.selection }]);
    }

    #[test]
    fn matches_are_highlighted_and_the_current_one_stands_out() {
        let mut model = model(20, 2, "ab ab");
        let matches = model.find_all(&mut Query::new("ab").unwrap());
        model.select_match(&matches[1]);
        let frame = Frame::new(&model, &DARK, false, &matches);
        assert_eq!(
            frame.fills,
            [
                Fill { row: 0, column: 0, cells: 2, color: DARK.found },
                Fill { row: 0, column: 3, cells: 2, color: DARK.current_match },
            ]
        );
    }

    #[test]
    fn a_hidden_cursor_is_not_painted() {
        assert!(Frame::new(&model(20, 2, "a"), &DARK, true, &[]).cursor.is_some());
        assert!(Frame::new(&model(20, 2, "a\x1b[?25l"), &DARK, true, &[]).cursor.is_none());
    }
}
