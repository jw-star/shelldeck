//! Which program a copy of a remote text file is opened in.

use std::{io, path::Path, process::Command};

/// Opens a text file in the program the user has chosen for its type, if that
/// is an editor, and in the system's text editor otherwise.
pub fn open_in_editor(path: &Path) -> io::Result<()> {
    let mut opener = command(path).arg(path).spawn()?;
    // Collects the exit status, which would linger otherwise.
    std::thread::spawn(move || opener.wait());
    Ok(())
}

#[cfg(target_os = "macos")]
fn command(path: &Path) -> Command {
    let mut open = Command::new("/usr/bin/open");
    match macos::chosen_editor(path) {
        Some(app) => open.arg("-a").arg(app),
        None => open.arg("-t"),
    };
    open
}

/// Never by its type: opening a script that way would run it.
#[cfg(not(target_os = "macos"))]
fn command(_: &Path) -> Command {
    Command::new("notepad.exe")
}

#[cfg(target_os = "macos")]
mod macos {
    use std::{
        path::{Path, PathBuf},
        ptr,
    };

    use objc2_core_foundation::CFURL;
    use objc2_core_services::LSRolesMask;

    /// Opening these runs, shows or installs them, whatever the program says of itself.
    const NOT_EDITED: [&str; 11] = [
        "command", "tool", "terminal", "html", "htm", "shtml", "xhtml", "xht", "mhtml", "svg",
        "mobileconfig",
    ];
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
        let is_edited = path.extension().is_none_or(|extension| {
            !NOT_EDITED.iter().any(|other| extension.eq_ignore_ascii_case(other))
        });
        let is_terminal = app
            .file_name()
            .is_some_and(|name| TERMINALS.iter().any(|other| name.eq_ignore_ascii_case(other)));
        is_edited && !is_terminal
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
