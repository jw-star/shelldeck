//! Finds text on the screen and in the scrollback.

use alacritty_terminal::{
    grid::{Dimensions as _, Scroll},
    index::{Column, Direction, Line, Point, Side},
    selection::{Selection, SelectionType},
    term::search::{RegexIter, RegexSearch},
};

use super::model::Model;

pub use alacritty_terminal::term::search::Match;

/// A match can begin this far above the viewport, on a line that wraps into it.
const MAX_WRAPPED_LINES: i32 = 100;
/// Matches this close to an edge are moved to the middle, clear of the search bar.
const EDGE_ROWS: i32 = 2;

/// Literal text to look for. Upper case letters make it case sensitive.
pub struct Query(RegexSearch);

impl Query {
    /// `None` when the text is empty or too long to search for.
    pub fn new(text: &str) -> Option<Self> {
        if text.is_empty() {
            return None;
        }
        RegexSearch::new(&escape(text)).ok().map(Self)
    }
}

fn escape(text: &str) -> String {
    text.chars()
        .flat_map(|character| {
            let is_syntax = r"\.+*?()|[]{}^$#&-~".contains(character);
            is_syntax.then_some('\\').into_iter().chain([character])
        })
        .collect()
}

impl Model {
    /// Oldest first.
    pub fn find_all(&self, query: &mut Query) -> Vec<Match> {
        let start = Point::new(self.term().topmost_line(), Column(0));
        let end = Point::new(self.term().bottommost_line(), self.term().last_column());
        self.find(query, start, end)
    }

    pub fn find_visible(&self, query: &mut Query) -> Vec<Match> {
        let term = self.term();
        let top = Line(-(self.display_offset() as i32));
        let bottom = top + (term.screen_lines() as i32 - 1);
        let highest = (top - MAX_WRAPPED_LINES).max(term.topmost_line());
        let start = term.line_search_left(Point::new(top, Column(0)));
        let start = if start.line < highest { Point::new(highest, Column(0)) } else { start };
        self.find(query, start, Point::new(bottom, term.last_column()))
    }

    fn find(&self, query: &mut Query, start: Point, end: Point) -> Vec<Match> {
        RegexIter::new(start, end, Direction::Right, self.term(), &mut query.0).collect()
    }

    /// The selection marks the current match, because the emulator keeps it in
    /// place while new output scrolls by.
    pub fn select_match(&mut self, found: &Match) {
        let mut selection = Selection::new(SelectionType::Simple, *found.start(), Side::Left);
        selection.update(*found.end(), Side::Right);
        self.term_mut().selection = Some(selection);

        let rows = self.term().screen_lines() as i32;
        let offset = self.display_offset() as i32;
        let row = found.start().line.0 + offset;
        let edge = EDGE_ROWS.min((rows - 1) / 2);
        if row < edge || row >= rows - edge {
            self.term_mut().scroll_display(Scroll::Delta(rows / 2 - row));
        }
    }

    pub fn is_selected(&self, found: &Match) -> bool {
        self.selected_points().is_some_and(|(start, end)| (start, end) == (*found.start(), *found.end()))
    }

    /// The match to show first: the current one if it still matches, else the
    /// nearest above it, else above the bottom of the viewport.
    pub fn nearest_match(&self, matches: &[Match]) -> Option<usize> {
        let bottom = Line(self.term().screen_lines() as i32 - 1 - self.display_offset() as i32);
        let origin = self
            .selected_points()
            .map_or(Point::new(bottom, self.term().last_column()), |(start, _)| start);
        let last = matches.len().checked_sub(1)?;
        Some(matches.partition_point(|found| *found.start() <= origin).checked_sub(1).unwrap_or(last))
    }

    fn selected_points(&self) -> Option<(Point, Point)> {
        let range = self.term().selection.as_ref()?.to_range(self.term())?;
        Some((range.start, range.end))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::term::model::tests::model;

    fn found(model: &Model, text: &str) -> Vec<(i32, usize, usize)> {
        let mut query = Query::new(text).unwrap();
        model
            .find_all(&mut query)
            .iter()
            .map(|m| (m.start().line.0, m.start().column.0, m.end().column.0))
            .collect()
    }

    #[test]
    fn finds_every_match_including_the_scrollback() {
        let model = model(20, 2, "err a err\r\nok\r\nERR\r\nend");
        assert_eq!(found(&model, "err"), [(-2, 0, 2), (-2, 6, 8), (0, 0, 2)]);
    }

    #[test]
    fn upper_case_makes_it_case_sensitive() {
        assert_eq!(found(&model(20, 3, "err\r\nERR"), "ERR"), [(1, 0, 2)]);
    }

    #[test]
    fn the_text_is_taken_literally() {
        assert_eq!(found(&model(20, 3, "abc\r\na.c [x]*"), "a.c"), [(1, 0, 2)]);
        assert_eq!(found(&model(20, 3, "abc\r\na.c [x]*"), "[x]*"), [(1, 4, 7)]);
    }

    #[test]
    fn finds_wide_characters_and_wrapped_text() {
        assert_eq!(found(&model(20, 2, "ab中文cd"), "文c").len(), 1);
        assert_eq!(found(&model(4, 4, "abcdef"), "cde"), [(0, 2, 0)]);
    }

    #[test]
    fn a_selected_match_is_recognized_and_copied_whole() {
        for (text, wanted) in [("ab中文cd", "中文"), ("one two", "two"), ("a b", "b")] {
            let mut model = model(20, 2, text);
            let matches = model.find_all(&mut Query::new(wanted).unwrap());
            model.select_match(&matches[0]);
            assert!(model.is_selected(&matches[0]), "{wanted}");
            assert_eq!(model.selected_text().as_deref(), Some(wanted));
        }
    }

    #[test]
    fn starts_from_the_newest_and_scrolls_to_a_match() {
        let lines: Vec<String> = (0..50).map(|n| format!("line{n}")).collect();
        let mut model = model(20, 6, &lines.join("\r\n"));
        let all = model.find_all(&mut Query::new("line").unwrap());
        assert_eq!(model.nearest_match(&all), Some(49));
        model.select_match(&all[10]);
        assert!(model.display_offset() > 0);
        assert_eq!(model.nearest_match(&all), Some(10));
        let visible = model.find_visible(&mut Query::new("line").unwrap());
        assert_eq!(visible.len(), 6);
        assert!(visible.contains(&all[10]));
    }

    #[test]
    fn nothing_to_look_for() {
        assert!(Query::new("").is_none());
        let model = model(20, 2, "abc");
        assert_eq!(model.nearest_match(&[]), None);
    }
}
