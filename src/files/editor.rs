//! Which program a copy of a remote text file is opened in.

#[cfg(not(target_os = "linux"))]
use std::process::Command;
use std::{io, path::Path, process::Child};

/// Opening these shows or installs them, or runs what is in them.
const NOT_EDITED: [&str; 11] = [
    "command", "tool", "terminal", "html", "htm", "shtml", "xhtml", "xht", "mhtml", "svg",
    "mobileconfig",
];

/// Opens a text file in the program the user has chosen for its type, unless
/// that would run the file, and in the system's text editor otherwise.
pub fn open_in_editor(path: &Path) -> io::Result<()> {
    let mut opener = spawn(path)?;
    // Collects the exit status, which would linger otherwise.
    std::thread::spawn(move || opener.wait());
    Ok(())
}

fn is_edited(path: &Path) -> bool {
    path.extension().is_none_or(|extension| {
        !NOT_EDITED.iter().any(|other| extension.eq_ignore_ascii_case(other))
    })
}

#[cfg(target_os = "macos")]
fn spawn(path: &Path) -> io::Result<Child> {
    let mut open = Command::new("/usr/bin/open");
    match macos::chosen_editor(path) {
        Some(app) => open.arg("-a").arg(app),
        None => open.arg("-t"),
    };
    open.arg(path).spawn()
}

#[cfg(windows)]
fn spawn(path: &Path) -> io::Result<Child> {
    if let Some(app) = windows::chosen_program(path)
        // It may be gone, or ask for administrator rights.
        && let Ok(program) = Command::new(app).arg(path).spawn()
    {
        return Ok(program);
    }
    Command::new("notepad.exe").arg(path).spawn()
}

#[cfg(target_os = "linux")]
fn spawn(path: &Path) -> io::Result<Child> {
    let editor = linux::chosen_editor(path)
        .ok_or_else(|| io::Error::other("没有找到文本编辑器，请先安装一个"))?;
    editor.command(path).spawn()
}

#[cfg(windows)]
mod windows;

/// The tests need no Linux.
#[cfg(any(target_os = "linux", all(test, unix)))]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
mod linux;

#[cfg(target_os = "macos")]
mod macos {
    use std::{
        path::{Path, PathBuf},
        ptr,
    };

    use objc2_core_foundation::CFURL;
    use objc2_core_services::LSRolesMask;

    /// They run the scripts they are given.
    const TERMINALS: [&str; 7] = [
        "Terminal.app", "iTerm.app", "Ghostty.app", "Warp.app", "WezTerm.app", "kitty.app",
        "Alacritty.app",
    ];

    pub fn chosen_editor(path: &Path) -> Option<PathBuf> {
        let app = default_app(path, LSRolesMask::All)?;
        // Python Launcher, for one, runs its files and does not claim to edit them.
        let is_editor = default_app(path, LSRolesMask::Editor)? == app;
        (is_editor && is_safe(path, &app)).then_some(app)
    }

    fn is_safe(path: &Path, app: &Path) -> bool {
        let is_terminal = app
            .file_name()
            .is_some_and(|name| TERMINALS.iter().any(|other| name.eq_ignore_ascii_case(other)));
        super::is_edited(path) && !is_terminal
    }

    /// `NSWorkspace`, which replaces this call, cannot be asked for editors only.
    #[allow(deprecated)]
    fn default_app(path: &Path, role: LSRolesMask) -> Option<PathBuf> {
        let url = CFURL::from_file_path(path)?;
        // SAFETY: the URL outlives the call, and a null error pointer is allowed.
        let app = unsafe {
            objc2_core_services::LSCopyDefaultApplicationURLForURL(&url, role, ptr::null_mut())
        }?;
        app.to_file_path()
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn scripts_and_pages_are_not_handed_to_what_runs_them() {
            let editor = Path::new("/Applications/PyCharm.app");
            for name in ["a.py", "a.sh", "a.json", "Makefile", ".bashrc"] {
                assert!(is_safe(Path::new(name), editor), "{name}");
            }
            for name in ["a.command", "a.TOOL", "a.terminal", "a.html", "a.mobileconfig"] {
                assert!(!is_safe(Path::new(name), editor), "{name}");
            }
            for app in ["/Applications/iTerm.app", "/System/Applications/Utilities/Terminal.app"] {
                assert!(!is_safe(Path::new("a.sh"), Path::new(app)), "{app}");
            }
        }

        #[test]
        fn the_system_is_asked_for_the_default_program() {
            let folder = tempfile::tempdir().unwrap();
            let text = folder.path().join("a.txt");
            std::fs::write(&text, "x").unwrap();
            assert!(default_app(&text, LSRolesMask::All).is_some_and(|app| app.exists()));
            assert_eq!(default_app(&folder.path().join("missing.txt"), LSRolesMask::All), None);
        }
    }
}
