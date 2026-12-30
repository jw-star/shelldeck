//! Which language a file is in, by its name or first line.

use std::sync::LazyLock;

use two_face::re_exports::syntect::parsing::SyntaxSet;

/// Whole names that say more than what is behind their last dot.
const NAMES: [&str; 14] = [
    "cmakelists.txt", "cmakecache.txt", "requirements.txt", "requirements.in", "resolv.conf",
    "cargo.lock", "poetry.lock", "uv.lock", "pdm.lock", "gopkg.lock", "pipfile.lock",
    "makefile.am", "makefile.in", "config.ru",
];
/// Endings of copies; what is before them counts.
const COPIES: [&str; 7] = ["bak", "old", "orig", "save", "example", "sample", "default"];

/// Coloring a longer line takes gigabytes of memory.
const LONGEST_LINE: usize = 256 * 1024;

/// A name the editor knows, by which it colors the text, or "text" for none.
pub fn language(name: &str, text: &str) -> String {
    if text.split('\n').any(|line| line.len() > LONGEST_LINE) {
        return "text".into();
    }
    let name = name.to_lowercase();
    match script(text.lines().next().unwrap_or_default()) {
        Some("javascript") if name.ends_with("ts") => "ts".into(),
        Some(language) => language.into(),
        None => by_name(&name).to_owned(),
    }
}

/// What to call a result of [`language`], looked up the way the editor does.
pub fn language_name(language: &str) -> String {
    static SYNTAXES: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);
    match SYNTAXES.find_syntax_by_token(language).map(|syntax| syntax.name.as_str()) {
        None | Some("Plain Text") => "纯文本".into(),
        Some("Bourne Again Shell (bash)") => "Bash".into(),
        Some("log") => "日志".into(),
        Some(name) => name.into(),
    }
}

fn by_name(name: &str) -> &str {
    if NAMES.contains(&name) {
        return name;
    }
    if super::text::is_log(name) {
        return "log";
    }
    if name == ".env" || name.starts_with(".env.") {
        return ".env";
    }
    if name.starts_with("dockerfile") || name.starts_with("containerfile") {
        return "dockerfile";
    }
    // A dot in front only hides the file.
    let Some((stem, extension)) = name.rsplit_once('.').filter(|(stem, _)| !stem.is_empty()) else {
        return match name {
            "bashrc" | "zshrc" | "profile" => "bash",
            _ => name,
        };
    };
    match extension {
        _ if COPIES.contains(&extension) => by_name(stem),
        "txt" => "text",
        "jsonl" | "map" | "jsonc" => "json",
        "mjs" | "cjs" | "jsx" => "js",
        "env" => ".env",
        "bashrc" | "ksh" | "bats" => "bash",
        "service" | "socket" | "timer" | "mount" | "target" | "repo" | "cnf" => "ini",
        "xsl" | "plist" | "csproj" | "pom" => "xml",
        // As in "nginx.conf.1", not a page of a manual.
        _ if extension.bytes().all(|byte| byte.is_ascii_digit()) => by_name(stem),
        _ => extension,
    }
}

/// The language of a script, from its `#!` line.
fn script(first_line: &str) -> Option<&'static str> {
    let interpreter = first_line.strip_prefix("#!")?;
    let is_version = |character: char| character.is_ascii_digit() || character == '.';
    interpreter
        .split(['/', ' '])
        .rev()
        .filter(|word| !word.is_empty() && !word.starts_with('-'))
        .find_map(|word| match word.trim_end_matches(is_version) {
            "sh" | "bash" | "zsh" | "dash" | "ash" | "ksh" => Some("bash"),
            "python" => Some("python"),
            "node" => Some("javascript"),
            "perl" => Some("perl"),
            "ruby" => Some("ruby"),
            "php" => Some("php"),
            "lua" => Some("lua"),
            _ => None,
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_huge_line_is_not_colored() {
        let short = "{}\n".repeat(LONGEST_LINE);
        assert_eq!(language("a.json", &short), "json");
        assert_eq!(language("a.json", &"1".repeat(LONGEST_LINE + 1)), "text");
    }

    #[test]
    fn files_on_servers_have_colors() {
        for (name, expected) in [
            ("CMakeLists.txt", "CMake"),
            ("FindZLIB.cmake", "CMake"),
            ("Dockerfile", "Dockerfile"),
            ("Dockerfile.prod", "Dockerfile"),
            ("nginx.conf", "nginx"),
            ("nginx.conf.bak", "nginx"),
            ("nginx.conf.1", "nginx"),
            ("Makefile", "Makefile"),
            ("php.ini", "INI"),
            ("shop.service", "INI"),
            ("my.cnf", "INI"),
            ("sshd_config", "SSHD Config"),
            (".gitignore", "Git Ignore"),
            (".env.production", "DotENV"),
            ("Config.YML", "YAML"),
            ("app.json", "JSON"),
            ("events.jsonl", "JSON"),
            ("Cargo.lock", "TOML"),
            ("main.go", "Go"),
            ("main.rs", "Rust"),
            ("main.cpp", "C++"),
            ("Main.java", "Java"),
            ("index.html", "HTML"),
            ("style.css", "CSS"),
            ("app.jsx", "JavaScript"),
            ("app.ts", "TypeScript"),
            ("App.vue", "Vue Component"),
            ("schema.sql", "SQL"),
            ("main.tf", "Terraform"),
            ("pom.xml", "XML"),
            ("README.md", "Markdown"),
            (".bashrc", "Bash"),
            ("profile", "Bash"),
            ("deploy.sh", "Bash"),
            ("app.log.1", "日志"),
            ("notes.txt", "纯文本"),
            ("what.is-this", "纯文本"),
        ] {
            assert_eq!(language_name(&language(name, "")), expected, "{name}");
        }
    }

    #[test]
    fn the_first_line_of_a_script_comes_first() {
        assert_eq!(language("deploy", "#!/usr/bin/env -S python3.12 -u\n"), "python");
        assert_eq!(language("run", "#!/bin/sh -e\n"), "bash");
        assert_eq!(language("tool.ts", "#!/usr/bin/env node\n"), "ts");
        assert_eq!(language("notes.txt", "#!/opt/unknown\n"), "text");
    }
}
