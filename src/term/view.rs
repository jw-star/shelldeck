//! The terminal as a GPUI view: painting, input method, mouse and scrolling.

use std::{ops::Range, time::Duration};

use alacritty_terminal::{
    index::Side,
    selection::SelectionType,
    term::TermMode,
    vte::ansi::{CursorShape, Rgb},
};
use gpui_kit::{
    App, Bounds, ClipboardItem, Context, ElementInputHandler, Entity, EntityInputHandler,
    EventEmitter, FocusHandle, Focusable, Font, FontFallbacks, FontStyle, FontWeight, Hsla,
    KeyBinding, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    Point, Rgba, ScrollEvent, ShapedLine, SharedString, StrikethroughStyle, Subscription, Task, TextAlign,
    TextRun, UTF16Selection, UnderlineStyle, Window, actions, canvas,
    component::{
        menu::{ContextMenuExt as _, PopupMenuItem},
    },
    div, fill, font, outline, point, prelude::*, px, size,
};

use super::{
    frame::{Cursor, Frame, TextStyle, Underline},
    keys,
    commands::CommandTracker,
    model::{MIN_COLUMNS, MIN_ROWS, Model, Signal, paste_bytes},
    mouse::{self, MouseAction},
    palette::{self, Palette},
};
use crate::{
    preferences::{self, Current, DEFAULT_FONT_SIZE, Preferences},
    shortcuts,
    ssh::{
        GridSize, ShellInput, ShellOutput,
        shell::{InputSender, OutputReceiver},
    },
};

mod paint;
mod search;

pub use paint::to_hsla;
use paint::{Face, cell_bounds, paint, palette, prepare, shape};

const KEY_CONTEXT: &str = "Terminal";
/// These come with the system, on Linux with most desktops.
const CJK_FALLBACKS: [&str; 3] = if cfg!(target_os = "macos") {
    ["PingFang SC", "Hiragino Sans GB", "Apple Color Emoji"]
} else if cfg!(target_os = "linux") {
    ["Noto Sans Mono CJK SC", "Noto Sans CJK SC", "Noto Color Emoji"]
} else {
    ["Microsoft YaHei UI", "Segoe UI Symbol", "Segoe UI Emoji"]
};
const PADDING: Pixels = px(8.);
/// Output is applied at most this often, however fast it arrives.
const REFRESH_INTERVAL: Duration = Duration::from_millis(8);
/// Most output parsed per refresh, so a flood cannot hold up input.
const MAX_BATCH_BYTES: usize = 512 * 1024;
const INITIAL_SIZE: GridSize = GridSize { columns: 80, rows: 24, cell_width: 8, cell_height: 18 };
const WHEEL_ARROW_LINES: i32 = 3;

actions!(
    terminal,
    [Copy, Paste, SelectAll, ClearHistory, SendTab, SendBackTab, ZoomIn, ZoomOut, ZoomReset]
);

pub fn init(cx: &mut App) {
    let context = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new(shortcuts::COPY.keys(), Copy, context),
        KeyBinding::new(shortcuts::PASTE.keys(), Paste, context),
        KeyBinding::new(shortcuts::SELECT_ALL.keys(), SelectAll, context),
        KeyBinding::new(shortcuts::CLEAR.keys(), ClearHistory, context),
        KeyBinding::new(shortcuts::ZOOM_IN.keys(), ZoomIn, context),
        KeyBinding::new(shortcuts::ZOOM_IN_SHIFTED.keys(), ZoomIn, context),
        KeyBinding::new(shortcuts::ZOOM_OUT.keys(), ZoomOut, context),
        KeyBinding::new(shortcuts::ZOOM_RESET.keys(), ZoomReset, context),
        // The window root moves focus on Tab; a shell needs it for completion.
        KeyBinding::new("tab", SendTab, context),
        KeyBinding::new("shift-tab", SendBackTab, context),
    ]);
}

#[derive(Debug)]
pub enum TerminalEvent {
    TitleChanged(Option<String>),
    /// The user typed and ran this at a prompt.
    CommandRun(String),
    /// The text size has changed, but will not be the same after a restart.
    SizeNotSaved(std::io::Error),
    /// The shell is gone; the payload says how.
    Ended(ShellOutput),
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Metrics {
    cell_width: Pixels,
    line_height: Pixels,
}

pub struct TerminalView {
    model: Model,
    commands: CommandTracker,
    focus_handle: FocusHandle,
    input: Option<InputSender>,
    pump: Option<Task<()>>,
    sync_timer: Option<Task<()>>,
    /// Text the input method is still composing.
    preedit: String,
    metrics: Option<Metrics>,
    bounds: Bounds<Pixels>,
    selecting: bool,
    pressed: Option<MouseButton>,
    last_reported_cell: Option<(usize, usize)>,
    scroll_remainder: f32,
    search: Option<search::Search>,
    _preferences: Subscription,
}

impl EventEmitter<TerminalEvent> for TerminalView {}

impl Focusable for TerminalView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl TerminalView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let preferences = preferences::current(cx);
        let mut model = Model::new(INITIAL_SIZE, preferences.scrollback);
        model.set_default_cursor(cursor_shape(preferences));
        let changes = cx.observe_global::<Current>(|this, cx| {
            this.metrics = None;
            this.model.set_default_cursor(cursor_shape(preferences::current(cx)));
            cx.notify();
        });
        Self {
            model,
            commands: CommandTracker::default(),
            focus_handle: cx.focus_handle(),
            input: None,
            pump: None,
            sync_timer: None,
            preedit: String::new(),
            metrics: None,
            bounds: Bounds::default(),
            selecting: false,
            pressed: None,
            last_reported_cell: None,
            scroll_remainder: 0.,
            search: None,
            _preferences: changes,
        }
    }

    pub fn size(&self) -> GridSize {
        self.model.size()
    }

    pub fn screen_text(&self) -> String {
        self.model.screen_text()
    }

    /// Connects the view to a running shell.
    pub fn attach(&mut self, input: InputSender, mut output: OutputReceiver, cx: &mut Context<Self>) {
        self.input = Some(input);
        // The window may have been resized while the shell was starting.
        self.send(ShellInput::Resize(self.model.size()));
        self.pump = Some(cx.spawn(async move |this, cx| {
            while let Some(first) = output.recv().await {
                let mut batch = Vec::new();
                let mut next = Some(first);
                let mut ended = None;
                while let Some(message) = next {
                    match message {
                        ShellOutput::Data(data) => batch.extend_from_slice(&data),
                        end => {
                            ended = Some(end);
                            break;
                        }
                    }
                    if batch.len() >= MAX_BATCH_BYTES {
                        break;
                    }
                    next = output.try_recv().ok();
                }
                let is_over = ended.is_some();
                let applied = this.update(cx, |this, cx| {
                    this.apply(&batch, cx);
                    if let Some(end) = ended {
                        this.input = None;
                        cx.emit(TerminalEvent::Ended(end));
                    }
                });
                if applied.is_err() || is_over {
                    return;
                }
                cx.background_executor().timer(REFRESH_INTERVAL).await;
            }
        }));
        cx.notify();
    }

    /// Lets go of the shell without waiting for its end.
    pub fn detach(&mut self) {
        self.input = None;
        self.pump = None;
    }

    /// Text shown by ShellDeck itself, between shells.
    pub fn print_notice(&mut self, text: &str, cx: &mut Context<Self>) {
        // Leave full-screen mode, restore the cursor and stop mouse reports:
        // the program that set them is not there to clean up.
        let reset = "\x1b[?1049l\x1b[?25h\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?2004l\x1b[0m";
        self.apply(format!("{reset}\r\n\x1b[2m{text}\x1b[0m\r\n").as_bytes(), cx);
    }

    fn apply(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        let signals = self.model.feed(bytes, palette(cx));
        self.handle(signals, cx);
        if let Some(command) = self.commands.drawn(&self.model) {
            cx.emit(TerminalEvent::CommandRun(command));
        }
        self.schedule_sync_end(cx);
        self.schedule_recount(cx);
        cx.notify();
    }

    fn schedule_sync_end(&mut self, cx: &mut Context<Self>) {
        let Some(deadline) = self.model.sync_deadline() else {
            self.sync_timer = None;
            return;
        };
        let wait = deadline.saturating_duration_since(std::time::Instant::now());
        self.sync_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            // The view may have closed while we waited.
            let _ = this.update(cx, |this, cx| {
                let signals = this.model.end_sync(palette(cx));
                this.handle(signals, cx);
                cx.notify();
            });
        }));
    }

    fn handle(&mut self, signals: Vec<Signal>, cx: &mut Context<Self>) {
        for signal in signals {
            match signal {
                Signal::Reply(bytes) => self.send(ShellInput::Data(bytes)),
                Signal::Title(title) => cx.emit(TerminalEvent::TitleChanged(title)),
                Signal::CopyToClipboard(text) => {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                }
                Signal::Bell => {}
            }
        }
    }

    fn send(&self, message: ShellInput) {
        if let Some(input) = &self.input {
            // A closed channel is reported through the output side.
            let _ = input.send(message);
        }
    }

    /// Input from the user, as opposed to replies from the emulator.
    fn type_bytes(&mut self, bytes: Vec<u8>, cx: &mut Context<Self>) {
        self.model.scroll_to_bottom();
        self.model.clear_selection();
        self.commands.typed(&bytes, &self.model);
        self.send(ShellInput::Data(bytes));
        cx.notify();
    }

    /// Replaces whatever is on the prompt with `command`, and runs it if asked.
    /// Refuses when the text would land somewhere other than a prompt.
    /// `CommandRun` follows once the shell has echoed the command.
    pub fn enter_command(
        &mut self,
        command: &str,
        run: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let mode = self.model.mode();
        if self.input.is_none() {
            return Err("终端未连接");
        }
        if mode.contains(TermMode::ALT_SCREEN) {
            return Err("终端里正在运行全屏程序，请先退出它");
        }
        let is_bracketed = mode.contains(TermMode::BRACKETED_PASTE);
        if !run && !is_bracketed && command.contains('\n') {
            return Err("这条命令有多行，填入时会直接执行，请改用复制或运行");
        }
        // Outside a bracketed paste a tab would trigger completion.
        let command = if is_bracketed { command.to_owned() } else { command.replace('\t', " ") };
        // Ctrl-U: drop what was half typed.
        let mut bytes = vec![0x15];
        bytes.extend(paste_bytes(&command, mode));
        if !run {
            self.type_bytes(bytes, cx);
            return Ok(());
        }
        bytes.push(b'\r');
        self.model.scroll_to_bottom();
        self.model.clear_selection();
        self.commands.sent(&command, &self.model);
        self.send(ShellInput::Data(bytes));
        cx.notify();
        Ok(())
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let modifiers = event.keystroke.modifiers;
        if modifiers.shift && !modifiers.control && !modifiers.alt {
            let up = match event.keystroke.key.as_str() {
                "pageup" => Some(true),
                "pagedown" => Some(false),
                _ => None,
            };
            if let Some(up) = up {
                self.model.scroll_page(up);
                cx.stop_propagation();
                cx.notify();
                return;
            }
        }
        // AltGr arrives as Ctrl+Alt; on many layouts it types "@" or "\\".
        let types_character = modifiers.control
            && modifiers.alt
            && event.prefer_character_input
            && event.keystroke.key_char.is_some();
        if types_character {
            return;
        }
        if let Some(bytes) = keys::encode(&event.keystroke, self.model.mode()) {
            self.type_bytes(bytes, cx);
            cx.stop_propagation();
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        self.copy_selection(cx);
    }

    fn copy_selection(&self, cx: &mut Context<Self>) {
        if let Some(text) = self.model.selected_text() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.type_bytes(paste_bytes(&text, self.model.mode()), cx);
        }
    }

    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.model.select_all();
        cx.notify();
    }

    fn clear_history(&mut self, _: &ClearHistory, _: &mut Window, cx: &mut Context<Self>) {
        self.model.clear_history();
        // Ctrl-L: the shell redraws its prompt on a clean screen.
        self.type_bytes(vec![0x0c], cx);
    }

    /// In all tabs, as from the settings.
    fn zoom(&mut self, size: impl FnOnce(u8) -> u8, cx: &mut Context<Self>) {
        let change = |old: Preferences| Preferences { font_size: size(old.font_size), ..old };
        if let Err(error) = preferences::change(cx, change) {
            cx.emit(TerminalEvent::SizeNotSaved(error));
        }
    }

    /// The cell under `position`, clamped to the grid, and which half of it.
    fn cell_at(&self, position: Point<Pixels>) -> Option<((usize, usize), Side)> {
        let metrics = self.metrics?;
        let size = self.model.size();
        let x = ((position.x - self.bounds.left()) / metrics.cell_width).max(0.);
        let y = ((position.y - self.bounds.top()) / metrics.line_height).max(0.);
        let last_column = usize::from(size.columns) - 1;
        let column = (x as usize).min(last_column);
        let row = (y as usize).min(usize::from(size.rows) - 1);
        let right = x.fract() >= 0.5 || x as usize > last_column;
        Some(((column, row), if right { Side::Right } else { Side::Left }))
    }

    /// Sends a mouse report if the program wants one. Shift keeps the mouse for
    /// selecting text.
    fn report_mouse(
        &mut self,
        action: MouseAction,
        position: Point<Pixels>,
        modifiers: gpui_kit::Modifiers,
    ) -> bool {
        if modifiers.shift || self.model.display_offset() > 0 {
            return false;
        }
        let Some(((column, row), _)) = self.cell_at(position) else {
            return false;
        };
        let Some(bytes) = mouse::report(action, column, row, modifiers, self.model.mode()) else {
            return false;
        };
        self.send(ShellInput::Data(bytes));
        true
    }

    fn on_mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        if self.report_mouse(MouseAction::Press(event.button), event.position, event.modifiers) {
            self.pressed = Some(event.button);
            self.last_reported_cell = self.cell_at(event.position).map(|(cell, _)| cell);
            if event.button == MouseButton::Right {
                // The program gets the click, so no context menu on top of it.
                cx.stop_propagation();
            }
            return;
        }
        match event.button {
            MouseButton::Left => {
                let Some((cell, side)) = self.cell_at(event.position) else {
                    return;
                };
                if event.modifiers.shift && self.model.has_selection() {
                    self.model.update_selection(cell, side);
                } else {
                    let kind = match event.click_count {
                        1 => SelectionType::Simple,
                        2 => SelectionType::Semantic,
                        _ => SelectionType::Lines,
                    };
                    self.model.start_selection(kind, cell, side);
                }
                self.selecting = true;
                cx.notify();
            }
            MouseButton::Middle => self.paste(&Paste, window, cx),
            _ => {}
        }
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.selecting {
            if event.pressed_button != Some(MouseButton::Left) {
                self.selecting = false;
                return;
            }
            // Dragging past an edge scrolls, so a selection can exceed the screen.
            if event.position.y < self.bounds.top() {
                self.model.scroll_lines(1);
            } else if event.position.y > self.bounds.bottom() {
                self.model.scroll_lines(-1);
            }
            if let Some((cell, side)) = self.cell_at(event.position) {
                self.model.update_selection(cell, side);
                cx.notify();
            }
            return;
        }
        if self.pressed.is_none() && !self.bounds.contains(&event.position) {
            return;
        }
        let cell = self.cell_at(event.position).map(|(cell, _)| cell);
        if cell == self.last_reported_cell {
            return;
        }
        let action = self.pressed.map_or(MouseAction::Move, MouseAction::Drag);
        if self.report_mouse(action, event.position, event.modifiers) {
            self.last_reported_cell = cell;
        }
    }

    fn on_mouse_up(&mut self, event: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.selecting && event.button == MouseButton::Left {
            self.selecting = false;
            if !self.model.has_selection() {
                self.model.clear_selection();
            } else if preferences::current(cx).copy_on_select {
                self.copy_selection(cx);
            }
            cx.notify();
        }
        if self.pressed == Some(event.button) {
            self.pressed = None;
            self.report_mouse(MouseAction::Release(event.button), event.position, event.modifiers);
        }
    }

    fn on_scroll(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(metrics) = self.metrics else {
            return;
        };
        let delta = event.delta.pixel_delta(metrics.line_height).y / metrics.line_height;
        // Trackpads report fractions of a line; keep what is left over.
        self.scroll_remainder += delta;
        let lines = self.scroll_remainder.trunc() as i32;
        if lines == 0 {
            return;
        }
        self.scroll_remainder -= lines as f32;
        let action = if lines > 0 { MouseAction::WheelUp } else { MouseAction::WheelDown };
        if self.report_mouse(action, event.position, event.modifiers) {
            for _ in 1..lines.abs() {
                self.report_mouse(action, event.position, event.modifiers);
            }
            return;
        }
        let mode = self.model.mode();
        if mode.contains(TermMode::ALT_SCREEN) {
            if mode.contains(TermMode::ALTERNATE_SCROLL) {
                self.send_wheel_as_arrows(lines);
            }
            return;
        }
        self.model.scroll_lines(lines);
        cx.notify();
    }

    /// Full-screen programs have no scrollback; `less` and `man` expect arrows.
    fn send_wheel_as_arrows(&self, lines: i32) {
        let application = self.model.mode().contains(TermMode::APP_CURSOR);
        let arrow: &[u8] = match (lines > 0, application) {
            (true, true) => b"\x1bOA",
            (true, false) => b"\x1b[A",
            (false, true) => b"\x1bOB",
            (false, false) => b"\x1b[B",
        };
        let count = lines.abs().min(WHEEL_ARROW_LINES * 4) as usize;
        self.send(ShellInput::Data(arrow.repeat(count)));
    }

    fn measure(&mut self, window: &mut Window, cx: &App) -> Metrics {
        *self.metrics.get_or_insert_with(|| {
            let text = window.text_system();
            let face = Face::current(cx);
            let font_id = text.resolve_font(&face.font(false, false));
            let cell_width = text.ch_advance(font_id, face.size).unwrap_or(face.size * 0.6);
            let spacing = preferences::current(cx).line_spacing.factor();
            Metrics { cell_width, line_height: (face.size * spacing).round() }
        })
    }

    /// Fits the grid to the element. Runs on every layout, so the remote side
    /// follows window, panel and font size changes.
    fn fit(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &App) -> Metrics {
        let metrics = self.measure(window, cx);
        self.bounds = bounds;
        let columns = (bounds.size.width / metrics.cell_width).floor() as u16;
        let rows = (bounds.size.height / metrics.line_height).floor() as u16;
        let scale = window.scale_factor();
        let size = GridSize {
            columns: columns.max(MIN_COLUMNS),
            rows: rows.max(MIN_ROWS),
            cell_width: (f32::from(metrics.cell_width) * scale).round() as u16,
            cell_height: (f32::from(metrics.line_height) * scale).round() as u16,
        };
        if self.model.resize(size) {
            self.send(ShellInput::Resize(size));
        }
        metrics
    }

    fn cell_bounds(&self, column: usize, row: usize, cells: usize) -> Option<Bounds<Pixels>> {
        let metrics = self.metrics?;
        Some(cell_bounds(self.bounds, metrics, column, row, cells))
    }
}

fn cursor_shape(preferences: &Preferences) -> CursorShape {
    match preferences.cursor {
        preferences::CursorShape::Block => CursorShape::Block,
        preferences::CursorShape::Beam => CursorShape::Beam,
        preferences::CursorShape::Underline => CursorShape::Underline,
    }
}

impl Render for TerminalView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let prepaint_view = cx.entity();
        let paint_view = cx.entity();
        let menu_view = cx.entity();
        div()
            .id("terminal")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .size_full()
            .p(PADDING)
            .overflow_hidden()
            .bg(to_hsla(palette(cx).background))
            .cursor_text()
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::clear_history))
            .on_action(cx.listener(|this, _: &SendTab, _, cx| this.type_bytes(b"\t".to_vec(), cx)))
            .on_action(cx.listener(|this, _: &SendBackTab, _, cx| {
                this.type_bytes(b"\x1b[Z".to_vec(), cx);
            }))
            .on_action(cx.listener(|this, _: &ZoomIn, _, cx| this.zoom(|size| size + 1, cx)))
            .on_action(cx.listener(|this, _: &ZoomOut, _, cx| this.zoom(|size| size - 1, cx)))
            .on_action(cx.listener(|this, _: &ZoomReset, _, cx| this.zoom(|_| DEFAULT_FONT_SIZE, cx)))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::on_mouse_down))
            .on_scroll(cx.listener(Self::on_scroll))
            .child(
                canvas(
                    move |bounds, window, cx| prepare(&prepaint_view, bounds, window, cx),
                    move |bounds, painted, window, cx| {
                        paint(&paint_view, bounds, painted, window, cx);
                    },
                )
                .size_full(),
            )
            .context_menu(move |menu, _, cx| {
                let has_selection = menu_view.read(cx).model.has_selection();
                menu.action_context(menu_view.focus_handle(cx))
                    .item(PopupMenuItem::new("复制").action(Box::new(Copy)).disabled(!has_selection))
                    .item(PopupMenuItem::new("粘贴").action(Box::new(Paste)))
                    .item(PopupMenuItem::new("全选").action(Box::new(SelectAll)))
                    .separator()
                    .item(PopupMenuItem::new("清屏").action(Box::new(ClearHistory)))
            })
    }
}

/// The input method sees an empty document that only ever holds its own
/// composition; committed text goes straight to the shell.
impl EntityInputHandler for TerminalView {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let units: Vec<u16> = self.preedit.encode_utf16().collect();
        let end = range.end.min(units.len());
        let start = range.start.min(end);
        *adjusted = Some(start..end);
        Some(String::from_utf16_lossy(&units[start..end]))
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let end = self.preedit.encode_utf16().count();
        Some(UTF16Selection { range: end..end, reversed: false })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        (!self.preedit.is_empty()).then(|| 0..self.preedit.encode_utf16().count())
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.preedit.clear();
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.preedit.clear();
        if text.is_empty() {
            cx.notify();
            return;
        }
        self.type_bytes(text.replace('\n', "\r").into_bytes(), cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.preedit = text.to_owned();
        self.model.scroll_to_bottom();
        cx.notify();
    }

    /// Where the candidate window goes: at the cursor, past what is composed.
    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let (column, row) = self.model.cursor_cell()?;
        let mut bounds = self.cell_bounds(column, row, 1)?;
        let before: Vec<u16> = self.preedit.encode_utf16().take(range.start).collect();
        if !before.is_empty() {
            let style = TextStyle {
                color: palette::DARK.foreground,
                bold: false,
                italic: false,
                underline: Underline::None,
                strikeout: false,
            };
            let text = String::from_utf16_lossy(&before);
            bounds.origin.x += shape(&text, style, &Face::current(cx), None, window).width();
        }
        Some(bounds)
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}
