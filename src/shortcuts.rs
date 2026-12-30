//! Keyboard shortcuts and the few names that differ between the systems.
//!
//! On Windows and Linux, Ctrl with a letter belongs to the shell (Ctrl-C interrupts), so
//! shortcuts that work in the terminal add Shift, as other terminals there do.

const IS_MAC: bool = cfg!(target_os = "macos");

pub const SECRET_STORE: &str = if IS_MAC {
    "系统钥匙串"
} else if cfg!(windows) {
    "Windows 凭据管理器"
} else {
    "系统密钥环"
};
pub const REVEAL_FILE: &str = if IS_MAC {
    "在访达中显示"
} else if cfg!(windows) {
    "在资源管理器中显示"
} else {
    "在文件管理器中显示"
};
/// Runs the selected command in the history popup.
pub const RUN_KEY: &str = if IS_MAC { "⌘回车" } else { "Ctrl+回车" };

/// The keys as GPUI reads them, and as people do.
struct Keys(&'static str, &'static str);

pub struct Shortcut {
    mac: Keys,
    /// Linux has the same.
    windows: Keys,
}

const fn shortcut(
    mac: &'static str,
    mac_label: &'static str,
    windows: &'static str,
    windows_label: &'static str,
) -> Shortcut {
    Shortcut { mac: Keys(mac, mac_label), windows: Keys(windows, windows_label) }
}

impl Shortcut {
    const fn native(&self) -> &Keys {
        if IS_MAC { &self.mac } else { &self.windows }
    }

    pub const fn keys(&self) -> &'static str {
        self.native().0
    }

    /// A tooltip that names the shortcut.
    pub fn tip(&self, text: &str) -> String {
        format!("{text}（{}）", self.native().1)
    }
}

pub const QUIT: Shortcut = shortcut("cmd-q", "⌘Q", "alt-f4", "Alt+F4");
pub const SETTINGS: Shortcut = shortcut("cmd-,", "⌘,", "ctrl-,", "Ctrl+,");
pub const NEW_CONNECTION: Shortcut = shortcut("cmd-n", "⌘N", "ctrl-shift-n", "Ctrl+Shift+N");
pub const CONNECTIONS: Shortcut = shortcut("cmd-t", "⌘T", "ctrl-shift-t", "Ctrl+Shift+T");
pub const CLOSE_TAB: Shortcut = shortcut("cmd-w", "⌘W", "ctrl-shift-w", "Ctrl+Shift+W");
pub const VITALS: Shortcut = shortcut("cmd-shift-m", "⇧⌘M", "ctrl-shift-m", "Ctrl+Shift+M");
pub const FILES: Shortcut = shortcut("cmd-shift-f", "⇧⌘F", "ctrl-shift-e", "Ctrl+Shift+E");
pub const HISTORY: Shortcut = shortcut("cmd-shift-h", "⇧⌘H", "ctrl-shift-h", "Ctrl+Shift+H");
pub const BAR: Shortcut = shortcut("cmd-shift-b", "⇧⌘B", "ctrl-shift-b", "Ctrl+Shift+B");
pub const FULL_SCREEN: Shortcut = shortcut("ctrl-cmd-f", "⌃⌘F", "f11", "F11");
pub const FIND: Shortcut = shortcut("cmd-f", "⌘F", "ctrl-shift-f", "Ctrl+Shift+F");

pub const COPY: Shortcut = shortcut("cmd-c", "⌘C", "ctrl-shift-c", "Ctrl+Shift+C");
pub const PASTE: Shortcut = shortcut("cmd-v", "⌘V", "ctrl-shift-v", "Ctrl+Shift+V");
pub const SELECT_ALL: Shortcut = shortcut("cmd-a", "⌘A", "ctrl-shift-a", "Ctrl+Shift+A");
pub const CLEAR: Shortcut = shortcut("cmd-k", "⌘K", "ctrl-shift-k", "Ctrl+Shift+K");
pub const ZOOM_IN: Shortcut = shortcut("cmd-=", "⌘+", "ctrl-=", "Ctrl+=");
pub const ZOOM_IN_SHIFTED: Shortcut = shortcut("cmd-+", "⌘+", "ctrl-+", "Ctrl++");
pub const ZOOM_OUT: Shortcut = shortcut("cmd--", "⌘−", "ctrl--", "Ctrl+-");
pub const ZOOM_RESET: Shortcut = shortcut("cmd-0", "⌘0", "ctrl-0", "Ctrl+0");

/// Works only in a preview, where there is no shell either.
pub const SAVE: Shortcut = shortcut("cmd-s", "⌘S", "ctrl-s", "Ctrl+S");

/// These work only in the file list, where there is no shell to disturb.
pub const FILE_RENAME: Shortcut = shortcut("enter", "↩", "f2", "F2");
pub const FILE_OPEN: Shortcut = shortcut("cmd-down", "⌘↓", "enter", "回车");
pub const FILE_UP: Shortcut = shortcut("cmd-up", "⌘↑", "alt-up", "Alt+↑");
pub const FILE_DELETE: Shortcut = shortcut("cmd-backspace", "⌘⌫", "delete", "Delete");
pub const FILE_RELOAD: Shortcut = shortcut("cmd-r", "⌘R", "f5", "F5");
pub const FILE_SELECT_ALL: Shortcut = shortcut("cmd-a", "⌘A", "ctrl-a", "Ctrl+A");

/// Ctrl or Alt alone with a number would reach the shell.
pub const TABS: [&str; 9] = if IS_MAC {
    ["cmd-1", "cmd-2", "cmd-3", "cmd-4", "cmd-5", "cmd-6", "cmd-7", "cmd-8", "cmd-9"]
} else {
    [
        "ctrl-alt-1", "ctrl-alt-2", "ctrl-alt-3", "ctrl-alt-4", "ctrl-alt-5", "ctrl-alt-6",
        "ctrl-alt-7", "ctrl-alt-8", "ctrl-alt-9",
    ]
};

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::Keystroke;
    use std::collections::HashSet;

    /// Everything that takes keys away from the terminal.
    const OVER_TERMINAL: [Shortcut; 19] = [
        SETTINGS, QUIT, NEW_CONNECTION, CONNECTIONS, CLOSE_TAB, VITALS, FILES, HISTORY, BAR, FULL_SCREEN, FIND,
        COPY, PASTE, SELECT_ALL, CLEAR, ZOOM_IN, ZOOM_IN_SHIFTED, ZOOM_OUT, ZOOM_RESET,
    ];
    const IN_FILES: [Shortcut; 6] =
        [FILE_RENAME, FILE_OPEN, FILE_UP, FILE_DELETE, FILE_RELOAD, FILE_SELECT_ALL];

    #[test]
    fn every_shortcut_is_valid_and_distinct_on_both_systems() {
        for system in [|keys: &Shortcut| keys.mac.0, |keys: &Shortcut| keys.windows.0] {
            for group in [&OVER_TERMINAL[..], &IN_FILES[..]] {
                let keys: HashSet<&str> = group.iter().map(system).collect();
                assert_eq!(keys.len(), group.len());
                keys.iter().for_each(|keys| assert!(Keystroke::parse(keys).is_ok(), "{keys}"));
            }
        }
    }

    #[test]
    fn control_letters_stay_with_the_shell_on_windows() {
        for shortcut in &OVER_TERMINAL {
            let keystroke = Keystroke::parse(shortcut.windows.0).unwrap();
            let is_letter = keystroke.key.chars().all(|key| key.is_ascii_lowercase());
            let modifiers = keystroke.modifiers;
            assert!(!(is_letter && modifiers.control && !modifiers.shift), "{}", shortcut.windows.0);
        }
    }
}
