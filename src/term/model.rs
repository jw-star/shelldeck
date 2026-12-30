//! alacritty_terminal wrapped so the view deals in bytes, cells and signals.

use std::{cell::RefCell, rc::Rc, time::Instant};

use alacritty_terminal::{
    event::{Event, EventListener, WindowSize},
    grid::{Dimensions, Scroll},
    index::{Column, Line, Point, Side},
    selection::{Selection, SelectionType},
    term::{Config, Term, TermMode, viewport_to_point},
    vte::ansi::{CursorShape, CursorStyle, Processor},
};

use super::palette::Palette;
use crate::ssh::GridSize;

pub const MIN_COLUMNS: u16 = 2;
pub const MIN_ROWS: u16 = 1;

/// What the emulator wants done outside the grid.
#[derive(Debug, PartialEq, Eq)]
pub enum Signal {
    /// Bytes to send back to the remote program.
    Reply(Vec<u8>),
    Title(Option<String>),
    CopyToClipboard(String),
    Bell,
}

#[derive(Clone, Default)]
pub struct EventQueue(Rc<RefCell<Vec<Event>>>);

impl EventListener for EventQueue {
    fn send_event(&self, event: Event) {
        self.0.borrow_mut().push(event);
    }
}

struct Size(GridSize);

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.screen_lines()
    }

    fn screen_lines(&self) -> usize {
        self.0.rows.max(MIN_ROWS).into()
    }

    fn columns(&self) -> usize {
        self.0.columns.max(MIN_COLUMNS).into()
    }
}

pub struct Model {
    term: Term<EventQueue>,
    parser: Processor,
    events: EventQueue,
    size: GridSize,
    config: Config,
}

impl Model {
    /// Keeps `scrollback` lines above the screen.
    pub fn new(size: GridSize, scrollback: usize) -> Self {
        let events = EventQueue::default();
        let config = Config { scrolling_history: scrollback, ..Config::default() };
        Self {
            term: Term::new(config.clone(), &Size(size), events.clone()),
            parser: Processor::new(),
            events,
            size,
            config,
        }
    }

    /// The cursor where the remote program has not asked for another one.
    pub fn set_default_cursor(&mut self, shape: CursorShape) {
        let default_cursor_style = CursorStyle { shape, blinking: false };
        if self.config.default_cursor_style != default_cursor_style {
            self.config = Config { default_cursor_style, ..self.config.clone() };
            self.term.set_options(self.config.clone());
        }
    }

    pub fn term(&self) -> &Term<EventQueue> {
        &self.term
    }

    pub(super) fn term_mut(&mut self) -> &mut Term<EventQueue> {
        &mut self.term
    }

    pub fn size(&self) -> GridSize {
        self.size
    }

    pub fn mode(&self) -> TermMode {
        *self.term.mode()
    }

    pub fn feed(&mut self, bytes: &[u8], palette: &Palette) -> Vec<Signal> {
        self.parser.advance(&mut self.term, bytes);
        self.take_signals(palette)
    }

    /// When a program opened a synchronized update and has not finished it, the
    /// moment after which we show what we have.
    pub fn sync_deadline(&self) -> Option<Instant> {
        self.parser.sync_timeout().sync_timeout()
    }

    pub fn end_sync(&mut self, palette: &Palette) -> Vec<Signal> {
        self.parser.stop_sync(&mut self.term);
        self.take_signals(palette)
    }

    /// Returns whether the grid changed size.
    pub fn resize(&mut self, size: GridSize) -> bool {
        if size == self.size {
            return false;
        }
        self.size = size;
        self.term.resize(Size(size));
        true
    }

    pub fn scroll_lines(&mut self, lines: i32) {
        self.term.scroll_display(Scroll::Delta(lines));
    }

    pub fn scroll_page(&mut self, up: bool) {
        self.term.scroll_display(if up { Scroll::PageUp } else { Scroll::PageDown });
    }

    pub fn scroll_to_bottom(&mut self) {
        self.term.scroll_display(Scroll::Bottom);
    }

    pub fn display_offset(&self) -> usize {
        self.term.grid().display_offset()
    }

    pub fn history_lines(&self) -> usize {
        self.term.grid().history_size()
    }

    pub fn clear_history(&mut self) {
        self.term.selection = None;
        self.term.grid_mut().clear_history();
    }

    pub fn start_selection(&mut self, kind: SelectionType, cell: (usize, usize), side: Side) {
        self.term.selection = Some(Selection::new(kind, self.grid_point(cell), side));
    }

    pub fn update_selection(&mut self, cell: (usize, usize), side: Side) {
        let point = self.grid_point(cell);
        if let Some(selection) = &mut self.term.selection {
            selection.update(point, side);
        }
    }

    pub fn select_all(&mut self) {
        let start = Point::new(self.term.topmost_line(), Column(0));
        let end = Point::new(self.term.bottommost_line(), self.term.last_column());
        let mut selection = Selection::new(SelectionType::Simple, start, Side::Left);
        selection.update(end, Side::Right);
        self.term.selection = Some(selection);
    }

    pub fn clear_selection(&mut self) {
        self.term.selection = None;
    }

    pub fn has_selection(&self) -> bool {
        self.term.selection.as_ref().is_some_and(|selection| !selection.is_empty())
    }

    pub fn selected_text(&self) -> Option<String> {
        self.term.selection_to_string().filter(|text| !text.is_empty())
    }

    /// Cursor cell in the viewport, or `None` when scrolled out of view.
    pub fn cursor_cell(&self) -> Option<(usize, usize)> {
        let point = self.term.renderable_content().cursor.point;
        let row = usize::try_from(point.line.0 + self.display_offset() as i32).ok()?;
        (row < self.term.screen_lines()).then_some((point.column.0, row))
    }

    pub fn screen_text(&self) -> String {
        let start = Point::new(Line(0), Column(0));
        let end = Point::new(self.term.bottommost_line(), self.term.last_column());
        self.term.bounds_to_string(start, end)
    }

    fn grid_point(&self, (column, row): (usize, usize)) -> Point {
        let row = row.min(self.term.screen_lines() - 1);
        let column = Column(column.min(self.term.columns() - 1));
        viewport_to_point(self.display_offset(), Point::new(row, column))
    }

    fn take_signals(&self, palette: &Palette) -> Vec<Signal> {
        let events = self.events.0.take();
        events.into_iter().filter_map(|event| self.signal(event, palette)).collect()
    }

    fn signal(&self, event: Event, palette: &Palette) -> Option<Signal> {
        match event {
            Event::PtyWrite(text) => Some(Signal::Reply(text.into_bytes())),
            Event::ColorRequest(index, format) => {
                let color = palette.indexed(index, self.term.colors());
                Some(Signal::Reply(format(color).into_bytes()))
            }
            Event::TextAreaSizeRequest(format) => {
                let size = WindowSize {
                    num_lines: self.size.rows,
                    num_cols: self.size.columns,
                    cell_width: self.size.cell_width,
                    cell_height: self.size.cell_height,
                };
                Some(Signal::Reply(format(size).into_bytes()))
            }
            Event::Title(title) => Some(Signal::Title(Some(title))),
            Event::ResetTitle => Some(Signal::Title(None)),
            Event::ClipboardStore(_, text) => Some(Signal::CopyToClipboard(text)),
            Event::Bell => Some(Signal::Bell),
            // A remote program never gets to read the clipboard.
            Event::ClipboardLoad(..) => None,
            Event::MouseCursorDirty
            | Event::CursorBlinkingChange
            | Event::Wakeup
            | Event::Exit
            | Event::ChildExit(_) => None,
        }
    }
}

/// Turns clipboard text into input. Escape characters are dropped so pasted
/// text cannot end the bracket early and run as commands.
pub fn paste_bytes(text: &str, mode: TermMode) -> Vec<u8> {
    let text = text.replace("\r\n", "\r").replace('\n', "\r").replace('\x1b', "");
    if mode.contains(TermMode::BRACKETED_PASTE) {
        format!("\x1b[200~{text}\x1b[201~").into_bytes()
    } else {
        text.into_bytes()
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::term::palette::DARK;

    pub fn size(columns: u16, rows: u16) -> GridSize {
        GridSize { columns, rows, cell_width: 8, cell_height: 18 }
    }

    pub fn model(columns: u16, rows: u16, text: &str) -> Model {
        let mut model = Model::new(size(columns, rows), 100);
        model.feed(text.as_bytes(), &DARK);
        model
    }

    #[test]
    fn selecting_wide_characters_copies_them_once() {
        let mut model = model(20, 3, "ab中文cd");
        model.start_selection(SelectionType::Simple, (0, 0), Side::Left);
        model.update_selection((7, 0), Side::Right);
        assert_eq!(model.selected_text().as_deref(), Some("ab中文cd"));
    }

    #[test]
    fn a_character_split_between_packets_survives() {
        let mut model = Model::new(size(20, 3), 100);
        let bytes = "中文".as_bytes();
        for byte in bytes {
            model.feed(&[*byte], &DARK);
        }
        assert_eq!(model.screen_text().trim_end(), "中文");
    }

    #[test]
    fn status_reports_are_answered() {
        let mut model = Model::new(size(20, 3), 100);
        assert_eq!(model.feed(b"ab\x1b[6n", &DARK), [Signal::Reply(b"\x1b[1;3R".to_vec())]);
    }

    #[test]
    fn the_clipboard_can_be_set_but_not_read() {
        let mut model = Model::new(size(20, 3), 100);
        assert_eq!(
            model.feed(b"\x1b]52;c;aGk=\x07", &DARK),
            [Signal::CopyToClipboard("hi".into())]
        );
        assert_eq!(model.feed(b"\x1b]52;c;?\x07", &DARK), []);
    }

    #[test]
    fn scrolling_moves_the_view_and_the_cursor_out_of_it() {
        let mut model = model(20, 3, "1\r\n2\r\n3\r\n4\r\n5\r\n6");
        assert_eq!(model.history_lines(), 3);
        model.scroll_lines(3);
        assert_eq!(model.display_offset(), 3);
        assert_eq!(model.cursor_cell(), None);
        model.scroll_to_bottom();
        assert_eq!(model.cursor_cell(), Some((1, 2)));
    }

    #[test]
    fn resizing_rewraps_long_lines() {
        let mut model = model(10, 4, "abcdefghijklmno");
        assert!(model.resize(size(20, 4)));
        assert!(!model.resize(size(20, 4)));
        assert_eq!(model.screen_text().lines().next(), Some("abcdefghijklmno"));
    }

    #[test]
    fn pasting_cannot_escape_the_bracket() {
        let pasted = paste_bytes("a\nb\x1b[201~c", TermMode::BRACKETED_PASTE);
        assert_eq!(pasted, b"\x1b[200~a\rb[201~c\x1b[201~");
        assert_eq!(paste_bytes("a\r\nb", TermMode::NONE), b"a\rb");
    }

    #[test]
    fn a_program_can_ask_for_its_own_cursor() {
        let mut model = Model::new(size(20, 3), 100);
        let shape = |model: &Model| model.term().cursor_style().shape;
        model.set_default_cursor(CursorShape::Beam);
        assert_eq!(shape(&model), CursorShape::Beam);
        model.feed(b"\x1b[4 q", &DARK);
        assert_eq!(shape(&model), CursorShape::Underline);
        model.feed(b"\x1b[0 q", &DARK);
        assert_eq!(shape(&model), CursorShape::Beam);
    }

    #[test]
    fn no_more_lines_are_kept_than_asked_for() {
        let mut model = Model::new(size(20, 3), 5);
        model.feed("a\r\n".repeat(50).as_bytes(), &DARK);
        model.set_default_cursor(CursorShape::Beam);
        assert_eq!(model.term().grid().history_size(), 5);
    }
}
