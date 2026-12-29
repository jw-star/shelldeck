//! Which panes are shown and how, shared by all tabs.

use std::io;

use gpui_kit::{Context, Entity, Window, component::resizable::ResizableState, prelude::*};

use crate::settings::{FileColumns, Settings, SettingsStore};

/// What to bring back after the terminal had the whole screen.
struct BeforeFullScreen {
    show_vitals: bool,
    show_files: bool,
    /// The window is there. Getting there takes a moment.
    has_entered: bool,
}

pub struct Layout {
    pub columns: Entity<ResizableState>,
    pub rows: Entity<ResizableState>,
    pub show_vitals: bool,
    pub show_files: bool,
    pub show_bar: bool,
    /// Whether the server address is readable, as opposed to masked.
    pub show_ip: bool,
    /// These two are still there after a restart, once saved.
    pub follow_terminal: bool,
    pub file_columns: FileColumns,
    store: SettingsStore,
    before_full_screen: Option<BeforeFullScreen>,
}

impl Layout {
    /// A file that cannot be read means the defaults; saving reports it.
    pub fn new(store: SettingsStore, cx: &mut Context<Self>) -> Self {
        let settings = store.load().unwrap_or_default();
        Self {
            columns: cx.new(|_| ResizableState::default()),
            rows: cx.new(|_| ResizableState::default()),
            show_vitals: true,
            show_files: true,
            show_bar: true,
            show_ip: true,
            follow_terminal: settings.follow_terminal,
            file_columns: settings.file_columns,
            store,
            before_full_screen: None,
        }
    }

    pub fn toggle_vitals(&mut self, cx: &mut Context<Self>) {
        self.show_vitals = !self.show_vitals;
        cx.notify();
    }

    pub fn toggle_files(&mut self, cx: &mut Context<Self>) {
        self.show_files = !self.show_files;
        cx.notify();
    }

    pub fn toggle_bar(&mut self, cx: &mut Context<Self>) {
        self.show_bar = !self.show_bar;
        cx.notify();
    }

    pub fn toggle_ip(&mut self, cx: &mut Context<Self>) {
        self.show_ip = !self.show_ip;
        cx.notify();
    }

    pub fn toggle_follow_terminal(&mut self, cx: &mut Context<Self>) {
        self.follow_terminal = !self.follow_terminal;
        cx.notify();
    }

    pub fn set_file_columns(&mut self, columns: FileColumns, cx: &mut Context<Self>) {
        if self.file_columns != columns {
            self.file_columns = columns;
            cx.notify();
        }
    }

    pub fn save(&self) -> io::Result<()> {
        let (follow_terminal, file_columns) = (self.follow_terminal, self.file_columns);
        self.store.update(|settings| Settings { follow_terminal, file_columns, ..settings })
    }

    pub fn is_full_screen(&self) -> bool {
        self.before_full_screen.is_some()
    }

    /// Gives the terminal the whole screen, or puts everything back.
    pub fn toggle_full_screen(&mut self, window: &Window, cx: &mut Context<Self>) {
        let is_window_full = window.is_fullscreen();
        if self.is_full_screen() {
            self.restore(cx);
            if is_window_full {
                window.toggle_fullscreen();
            }
            return;
        }
        self.before_full_screen = Some(BeforeFullScreen {
            show_vitals: self.show_vitals,
            show_files: self.show_files,
            has_entered: is_window_full,
        });
        self.show_vitals = false;
        self.show_files = false;
        if !is_window_full {
            window.toggle_fullscreen();
        }
        cx.notify();
    }

    /// Notices when the window left full screen some other way, such as its
    /// green button.
    pub fn window_changed(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(before) = &mut self.before_full_screen else {
            return;
        };
        if window.is_fullscreen() {
            before.has_entered = true;
        } else if before.has_entered {
            self.restore(cx);
        }
    }

    fn restore(&mut self, cx: &mut Context<Self>) {
        if let Some(before) = self.before_full_screen.take() {
            // A pane opened meanwhile stays.
            self.show_vitals |= before.show_vitals;
            self.show_files |= before.show_files;
        }
        cx.notify();
    }
}
