//! Windows knows the default program of a type, but not whether it is an editor.

use std::{
    ffi::OsString,
    os::windows::ffi::{OsStrExt as _, OsStringExt as _},
    path::{Path, PathBuf},
    ptr,
};

use windows_sys::Win32::UI::Shell::{
    ASSOCF_INIT_IGNOREUNKNOWN, ASSOCF_NOTRUNCATE, ASSOCSTR_EXECUTABLE, AssocQueryStringW,
};

use super::is_edited;

/// These run the file they are given, or import it. Without the version some
/// have at the end of their name.
const RUNNERS: [&str; 40] = [
    "autohotkey", "autohotkeyu", "bash", "bun", "cmd", "cscript", "deno", "explorer", "git-bash",
    "java", "javaw", "julia", "lua", "mintty", "mmc", "mshta", "msiexec", "node", "openwith",
    "perl", "php", "php-win", "powershell", "pwsh", "py", "python", "pythonw", "pyw", "reg",
    "regedit", "rscript", "ruby", "rubyw", "rundll", "sh", "tclsh", "windowsterminal", "wperl",
    "wscript", "wsl",
];
const LONGEST_PATH: usize = 32 * 1024;

pub fn chosen_program(path: &Path) -> Option<PathBuf> {
    let program = default_program(path)?;
    (is_edited(path) && !runs_files(&program)).then_some(program)
}

/// Anything but the full path of a program counts as well: a batch file's
/// "program" is the file itself.
fn runs_files(program: &Path) -> bool {
    let is_program = program.is_absolute()
        && program.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("exe"));
    let name = program.file_stem().unwrap_or_default().to_string_lossy().to_lowercase();
    let name = name.trim_end_matches(|end: char| end.is_ascii_digit() || end == '.');
    !is_program || RUNNERS.contains(&name)
}

fn default_program(path: &Path) -> Option<PathBuf> {
    let extension = path.extension()?;
    let kind: Vec<u16> =
        ".".encode_utf16().chain(extension.encode_wide()).chain(std::iter::once(0)).collect();
    let mut program = vec![0u16; LONGEST_PATH];
    let mut length = LONGEST_PATH as u32;
    // SAFETY: `kind` ends with a zero, `length` is the size of `program`, and
    // both outlive the call. The verb may be null.
    let result = unsafe {
        AssocQueryStringW(
            ASSOCF_INIT_IGNOREUNKNOWN | ASSOCF_NOTRUNCATE,
            ASSOCSTR_EXECUTABLE,
            kind.as_ptr(),
            ptr::null(),
            program.as_mut_ptr(),
            &mut length,
        )
    };
    if result != 0 {
        return None;
    }
    let end = program.iter().position(|unit| *unit == 0)?;
    let program = OsString::from_wide(&program[..end]);
    (!program.is_empty()).then(|| program.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_runs_a_file_is_not_an_editor() {
        for program in [
            r"C:\Program Files\JetBrains\PyCharm\bin\pycharm64.exe",
            r"C:\Users\a b\AppData\Local\Programs\Microsoft VS Code\Code.exe",
            r"C:\Program Files\Notepad++\notepad++.exe",
            r"C:\Windows\System32\notepad.exe",
        ] {
            assert!(!runs_files(Path::new(program)), "{program}");
        }
        for program in [
            r"C:\Windows\py.exe",
            r"C:\Python314\Python.exe",
            r"C:\Python\python3.14.exe",
            r"C:\Windows\System32\WScript.exe",
            r"C:\Windows\System32\rundll32.exe",
            r"C:\Program Files\Git\git-bash.exe",
            r"C:\tools\edit.cmd",
            "%1",
        ] {
            assert!(runs_files(Path::new(program)), "{program}");
        }
    }

    #[test]
    fn scripts_go_to_notepad_on_a_plain_system() {
        for name in ["a.bat", "a.cmd", "a.vbs", "a.reg", "a.html", "a.shelldeck-unknown", "Makefile"] {
            assert_eq!(chosen_program(Path::new(name)), None, "{name}");
        }
    }

    #[test]
    fn the_system_is_asked_for_the_default_program() {
        // Every Windows has one for programs' settings, and it is a plain program.
        let program = default_program(Path::new("a.reg"));
        assert!(program.as_ref().is_some_and(|program| program.is_file()), "{program:?}");
    }
}
