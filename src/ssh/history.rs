//! Commands from the history file of the user's login shell.

use std::time::Duration;

use super::client::{ConnectError, Session};

const READ_TIMEOUT: Duration = Duration::from_secs(15);

/// Prints the first history file it finds after a line naming its format.
const SCRIPT: &str = r#"
show() { [ -r "$2" ] && echo "$1" && tail -n 5000 "$2" && exit; }
case "${SHELL##*/}" in
  zsh) show zsh "${ZDOTDIR:-$HOME}/.zsh_history"; show zsh "$HOME/.zhistory"; show zsh "$HOME/.histfile" ;;
  fish) show fish "${XDG_DATA_HOME:-$HOME/.local/share}/fish/fish_history" ;;
esac
show bash "$HOME/.bash_history"
show zsh "$HOME/.zsh_history"
show bash "$HOME/.ash_history"
"#;

impl Session {
    /// Oldest first. Empty when the server keeps no history we can read.
    pub async fn shell_history(&self) -> Result<Vec<String>, ConnectError> {
        let output = tokio::time::timeout(READ_TIMEOUT, self.run_script(SCRIPT.as_bytes()))
            .await
            .map_err(|_| ConnectError::TimedOut)??;
        Ok(parse(&output))
    }
}

fn parse(output: &[u8]) -> Vec<String> {
    let split = output.iter().position(|byte| *byte == b'\n').unwrap_or(output.len());
    let (format, rest) = output.split_at(split);
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    let commands = match format {
        b"zsh" => parse_zsh(&text(&unmetafy(rest))),
        b"fish" => parse_fish(&text(rest)),
        b"bash" => parse_bash(&text(rest)),
        _ => Vec::new(),
    };
    commands.iter().map(|command| clean(command)).filter(|command| !command.is_empty()).collect()
}

/// These go back to a terminal later, where control characters would act as keys.
fn clean(command: &str) -> String {
    let is_text = |char: &char| !char.is_control() || matches!(char, '\n' | '\t');
    command.chars().filter(is_text).collect::<String>().trim().to_owned()
}

/// zsh stores some bytes, among them parts of most Chinese characters, as a
/// marker followed by the byte with one bit flipped.
fn unmetafy(bytes: &[u8]) -> Vec<u8> {
    const META: u8 = 0x83;
    let mut plain = Vec::with_capacity(bytes.len());
    let mut bytes = bytes.iter();
    while let Some(byte) = bytes.next() {
        plain.push(match byte {
            &META => bytes.next().map_or(META, |next| next ^ 0x20),
            byte => *byte,
        });
    }
    plain
}

fn parse_zsh(text: &str) -> Vec<String> {
    let mut commands = Vec::new();
    let mut lines = text.lines();
    while let Some(first) = lines.next() {
        // ": <start>:<duration>;<command>" with extended history.
        let mut command = first
            .strip_prefix(": ")
            .and_then(|rest| rest.split_once(';'))
            .filter(|(times, _)| times.chars().all(|char| char.is_ascii_digit() || char == ':'))
            .map_or(first, |(_, command)| command)
            .to_owned();
        while command.ends_with('\\') {
            let Some(next) = lines.next() else { break };
            command.pop();
            command.push('\n');
            command.push_str(next);
        }
        commands.push(command);
    }
    commands
}

fn parse_bash(text: &str) -> Vec<String> {
    let is_time = |line: &str| {
        line.strip_prefix('#')
            .is_some_and(|rest| !rest.is_empty() && rest.chars().all(|char| char.is_ascii_digit()))
    };
    // With timestamps, everything up to the next one is a single command.
    let mut commands: Vec<String> = Vec::new();
    let mut after_time = None;
    for line in text.lines() {
        if is_time(line) {
            after_time = Some(true);
        } else if after_time == Some(false) {
            if let Some(command) = commands.last_mut() {
                command.push('\n');
                command.push_str(line);
            }
        } else {
            commands.push(line.to_owned());
            after_time = after_time.map(|_| false);
        }
    }
    commands
}

fn parse_fish(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| line.strip_prefix("- cmd: "))
        .map(|command| {
            let mut plain = String::new();
            let mut chars = command.chars();
            while let Some(char) = chars.next() {
                match char {
                    '\\' => match chars.next() {
                        Some('n') => plain.push('\n'),
                        Some(other) => plain.push(other),
                        None => plain.push('\\'),
                    },
                    char => plain.push(char),
                }
            }
            plain
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zsh_history_keeps_times_out_and_lines_together() {
        let text = b"zsh\n: 1700000000:0;ls -la\nplain\n: 1700000001:3;for i in 1; do\\\necho $i\\\ndone\n";
        assert_eq!(parse(text), ["ls -la", "plain", "for i in 1; do\necho $i\ndone"]);
    }

    #[test]
    fn zsh_encoded_chinese_is_restored() {
        // "echo 你" as zsh writes it: the byte 0xa0 becomes 0x83 0x80.
        let text = b"zsh\necho \xe4\xbd\x83\x80\n";
        assert_eq!(parse(text), ["echo 你"]);
    }

    #[test]
    fn bash_history_is_read_with_and_without_times() {
        assert_eq!(parse(b"bash\nls\n# note\npwd\n"), ["ls", "# note", "pwd"]);
        let timed = b"bash\n#1700000000\ncat <<E\nhi\nE\n#1700000001\npwd\n";
        assert_eq!(parse(timed), ["cat <<E\nhi\nE", "pwd"]);
    }

    #[test]
    fn fish_history_is_unescaped() {
        let text = b"fish\n- cmd: echo a\\nb \\\\ c\n  when: 1700000000\n- cmd: pwd\n  when: 1\n";
        assert_eq!(parse(text), ["echo a\nb \\ c", "pwd"]);
    }

    #[test]
    fn control_characters_cannot_reach_the_terminal() {
        assert_eq!(parse(b"bash\nls\x1b[A\x03 -l\r\n\x07\n"), ["ls[A -l"]);
        assert!(parse(b"").is_empty());
    }
}
