//! Notices the commands a user runs, by reading what the shell echoed.
//!
//! Keystrokes alone would miss completion and recalled lines, and would pick up
//! passwords. The screen has the finished line, and never shows a password.

use alacritty_terminal::{
    grid::Dimensions as _,
    index::{Column, Line},
    term::{TermMode, cell::Flags},
};

use super::model::Model;

const MAX_LINES_SEARCHED: usize = 400;
/// A gap this wide before text at the right edge sets off a right-hand prompt.
const RIGHT_PROMPT_GAP: &str = "        ";

#[derive(Default)]
pub struct CommandTracker {
    /// Everything left of the cursor when the user began to type.
    prompt: Option<String>,
    /// The input cannot be read off one line, so it is left alone.
    unreadable: bool,
    submitted: Option<Submitted>,
}

struct Submitted {
    prompt: String,
    /// The line up to the cursor. The echo of the last keys may still be on its
    /// way, so the line is looked up again once the shell has answered.
    seen: String,
    /// Used when the line is gone by then, for instance after `clear`.
    fallback: Option<String>,
    /// Sent as a whole, and not yet seen on the prompt.
    awaits_echo: bool,
}

impl CommandTracker {
    /// Call before `bytes` typed by the user are sent.
    pub fn typed(&mut self, bytes: &[u8], model: &Model) {
        if model.mode().contains(TermMode::ALT_SCREEN) {
            self.forget_line();
            return;
        }
        match bytes {
            b"\r" => self.submit(model),
            // Ctrl-C, Ctrl-D and Ctrl-Z all lead to a new prompt.
            b"\x03" | b"\x04" | b"\x1a" => self.forget_line(),
            _ => {
                self.unreadable |= bytes.contains(&b'\r');
                if self.prompt.is_none() {
                    self.prompt = Some(model.line_before_cursor());
                }
            }
        }
    }

    /// Call before a whole command line is sent at once. It is reported only
    /// when the shell echoes it: at a password prompt it would be a password.
    pub fn sent(&mut self, command: &str, model: &Model) {
        let prompt = self.prompt.take().unwrap_or_else(|| model.line_before_cursor());
        self.forget_line();
        let command = command.trim_end();
        self.submitted = (!command.is_empty() && !prompt.trim().is_empty()).then(|| Submitted {
            seen: format!("{prompt}{command}"),
            prompt,
            fallback: None,
            awaits_echo: true,
        });
    }

    pub fn forget_line(&mut self) {
        self.prompt = None;
        self.unreadable = false;
    }

    fn submit(&mut self, model: &Model) {
        let prompt = self.prompt.take();
        let unreadable = std::mem::take(&mut self.unreadable);
        // Typed ahead of the prompt: there is no telling where the input starts.
        let Some(prompt) = prompt.filter(|prompt| !prompt.trim().is_empty() && !unreadable) else {
            return;
        };
        let line = model.line_before_cursor();
        self.submitted = match line.strip_prefix(&prompt) {
            // A bare Enter, or a password that was not echoed.
            Some(input) if input.trim().is_empty() => None,
            Some(input) => {
                let fallback = Some(input.trim().to_owned());
                Some(Submitted { prompt, seen: line, fallback, awaits_echo: false })
            }
            // Reverse search replaces the prompt until Enter puts it back.
            None => Some(Submitted {
                seen: prompt.clone(),
                prompt,
                fallback: None,
                awaits_echo: false,
            }),
        };
    }

    /// Call after output was drawn. Returns the command once it is known.
    pub fn drawn(&mut self, model: &Model) -> Option<String> {
        let submitted = self.submitted.as_mut()?;
        let on_screen = model
            .lines_above_cursor()
            .take(MAX_LINES_SEARCHED)
            .find(|line| line.starts_with(&submitted.seen))
            .map(|line| without_right_prompt(&line[submitted.prompt.len()..], &line, model));
        if on_screen.is_none() {
            let line = model.line_before_cursor();
            if line.starts_with(&submitted.seen) {
                // The shell has not moved on yet.
                if std::mem::take(&mut submitted.awaits_echo) {
                    submitted.fallback =
                        Some(submitted.seen[submitted.prompt.len()..].trim().to_owned());
                }
                return None;
            }
            if submitted.awaits_echo && submitted.seen.starts_with(&line) {
                return None;
            }
        }
        let submitted = self.submitted.take()?;
        on_screen.or(submitted.fallback).filter(|command| !command.is_empty())
    }
}

fn without_right_prompt(input: &str, line: &str, model: &Model) -> String {
    let width = usize::from(model.size().columns);
    let reaches_edge = line.trim_end().chars().count() + 2 >= width;
    let input = match input.find(RIGHT_PROMPT_GAP) {
        Some(gap) if reaches_edge => &input[..gap],
        _ => input,
    };
    input.trim().to_owned()
}

impl Model {
    fn wraps(&self, line: Line) -> bool {
        let last = self.term().last_column();
        self.term().grid()[line][last].flags.contains(Flags::WRAPLINE)
    }

    fn row_text(&self, line: Line, columns: usize) -> String {
        let row = &self.term().grid()[line];
        let hidden = Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER;
        (0..columns)
            .map(|column| &row[Column(column)])
            .filter(|cell| !cell.flags.intersects(hidden))
            .flat_map(|cell| {
                std::iter::once(cell.c).chain(cell.zerowidth().unwrap_or_default().iter().copied())
            })
            .collect()
    }

    /// First row of the wrapped line that `line` belongs to.
    fn line_start(&self, line: Line) -> Line {
        let top = self.term().topmost_line();
        let mut start = line;
        while start > top && self.wraps(start - 1usize) {
            start -= 1usize;
        }
        start
    }

    fn line_before_cursor(&self) -> String {
        let cursor = self.term().grid().cursor.point;
        let columns = usize::from(self.size().columns);
        let mut text = String::new();
        let mut line = self.line_start(cursor.line);
        while line < cursor.line {
            text += &self.row_text(line, columns);
            line += 1usize;
        }
        text + &self.row_text(cursor.line, cursor.column.0)
    }

    /// Whole lines, the nearest first.
    fn lines_above_cursor(&self) -> impl Iterator<Item = String> {
        let top = self.term().topmost_line();
        let columns = usize::from(self.size().columns);
        let mut below = self.line_start(self.term().grid().cursor.point.line);
        std::iter::from_fn(move || {
            if below <= top {
                return None;
            }
            let last = below - 1usize;
            let start = self.line_start(last);
            let mut text = String::new();
            let mut line = start;
            while line <= last {
                text += &self.row_text(line, columns);
                line += 1usize;
            }
            below = start;
            Some(text)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::term::{
        model::tests::{model, size},
        palette::DARK,
    };

    /// Types `keys`, each echoed at once unless `echo` is off.
    fn type_text(tracker: &mut CommandTracker, model: &mut Model, text: &str, echo: bool) {
        for key in text.chars() {
            let key = key.to_string();
            tracker.typed(key.as_bytes(), model);
            if echo {
                model.feed(key.as_bytes(), &DARK);
            }
        }
    }

    fn answer(tracker: &mut CommandTracker, model: &mut Model, output: &str) -> Option<String> {
        model.feed(output.as_bytes(), &DARK);
        tracker.drawn(model)
    }

    #[test]
    fn a_command_is_read_without_its_prompt() {
        let mut model = model(40, 6, "me@web:~$ ");
        let mut tracker = CommandTracker::default();
        type_text(&mut tracker, &mut model, "echo 你好", true);
        tracker.typed(b"\r", &model);
        let command = answer(&mut tracker, &mut model, "\r\n你好\r\nme@web:~$ ");
        assert_eq!(command.as_deref(), Some("echo 你好"));
        assert_eq!(answer(&mut tracker, &mut model, "more"), None);
    }

    #[test]
    fn passwords_and_empty_lines_are_never_read() {
        let mut model = model(40, 6, "[sudo] password for me: ");
        let mut tracker = CommandTracker::default();
        type_text(&mut tracker, &mut model, "hunter2", false);
        tracker.typed(b"\r", &model);
        assert_eq!(answer(&mut tracker, &mut model, "\r\nme$ "), None);
        tracker.typed(b"\r", &model);
        assert_eq!(answer(&mut tracker, &mut model, "\r\nme$ "), None);
    }

    #[test]
    fn a_late_echo_still_gives_the_whole_command() {
        let mut model = model(40, 6, "me$ ");
        let mut tracker = CommandTracker::default();
        type_text(&mut tracker, &mut model, "ls -", true);
        type_text(&mut tracker, &mut model, "la", false);
        tracker.typed(b"\r", &model);
        assert_eq!(answer(&mut tracker, &mut model, "l"), None);
        let command = answer(&mut tracker, &mut model, "a\r\ntotal 0\r\nme$ ");
        assert_eq!(command.as_deref(), Some("ls -la"));
    }

    #[test]
    fn long_commands_are_joined_across_rows() {
        let mut model = model(10, 6, "me$ ");
        let mut tracker = CommandTracker::default();
        type_text(&mut tracker, &mut model, "cat abcdefghijkl", true);
        tracker.typed(b"\r", &model);
        let command = answer(&mut tracker, &mut model, "\r\nme$ ");
        assert_eq!(command.as_deref(), Some("cat abcdefghijkl"));
    }

    #[test]
    fn clearing_or_leaving_the_screen_keeps_the_command() {
        for (text, output) in [("clear", "\r\n\x1b[H\x1b[2Jme$ "), ("vim a", "\x1b[?1049h\x1b[H~")] {
            let mut model = model(40, 6, "me$ ");
            let mut tracker = CommandTracker::default();
            type_text(&mut tracker, &mut model, text, true);
            tracker.typed(b"\r", &model);
            assert_eq!(answer(&mut tracker, &mut model, output).as_deref(), Some(text));
        }
    }

    #[test]
    fn suggestions_and_right_prompts_are_left_out() {
        let mut model = model(40, 6, "me$ \x1b7\x1b[36G12:30\x1b8");
        let mut tracker = CommandTracker::default();
        type_text(&mut tracker, &mut model, "ls", true);
        // A suggestion is drawn after the cursor and wiped on Enter.
        model.feed(b"\x1b7 -l /tmp\x1b8", &DARK);
        tracker.typed(b"\r", &model);
        let command = answer(&mut tracker, &mut model, "         \r\nme$ ");
        assert_eq!(command.as_deref(), Some("ls"));
    }

    #[test]
    fn a_reverse_search_gives_the_command_it_found() {
        let mut model = model(60, 6, "me$ ");
        let mut tracker = CommandTracker::default();
        tracker.typed(b"\x12", &model);
        model.feed(b"\r\x1b[K(reverse-i-search)`df': df -h", &DARK);
        tracker.typed(b"\r", &model);
        let command = answer(&mut tracker, &mut model, "\r\x1b[Kme$ df -h\r\nFilesystem\r\nme$ ");
        assert_eq!(command.as_deref(), Some("df -h"));
    }

    #[test]
    fn a_line_sent_at_once_is_read_once_echoed() {
        let mut model = model(40, 6, "me$ ");
        let mut tracker = CommandTracker::default();
        tracker.sent("df -h ", &model);
        assert_eq!(answer(&mut tracker, &mut model, "df"), None);
        let command = answer(&mut tracker, &mut model, " -h\r\nFilesystem\r\nme$ ");
        assert_eq!(command.as_deref(), Some("df -h"));

        tracker.sent("clear", &model);
        assert_eq!(answer(&mut tracker, &mut model, "clear"), None);
        let command = answer(&mut tracker, &mut model, "\r\n\x1b[H\x1b[2Jme$ ");
        assert_eq!(command.as_deref(), Some("clear"));
    }

    #[test]
    fn a_password_sent_at_once_is_never_read() {
        let mut model = model(40, 6, "[sudo] password for me: ");
        let mut tracker = CommandTracker::default();
        tracker.sent("hunter2", &model);
        assert_eq!(answer(&mut tracker, &mut model, "\r\n"), None);
        assert_eq!(answer(&mut tracker, &mut model, "Sorry.\r\n[sudo] password for me: "), None);
        assert_eq!(answer(&mut tracker, &mut model, "\r\nme$ "), None);
    }

    #[test]
    fn full_screen_programs_and_pasted_blocks_are_ignored() {
        let mut model = Model::new(size(40, 6), 100);
        model.feed(b"\x1b[?1049h:", &DARK);
        let mut tracker = CommandTracker::default();
        type_text(&mut tracker, &mut model, "wq", true);
        tracker.typed(b"\r", &model);
        assert_eq!(answer(&mut tracker, &mut model, "\x1b[?1049l\r\nme$ "), None);

        tracker.typed(b"\x1b[200~a\rb\x1b[201~", &model);
        model.feed(b"a\r\nb", &DARK);
        tracker.typed(b"\r", &model);
        assert_eq!(answer(&mut tracker, &mut model, "\r\nme$ "), None);
    }
}
