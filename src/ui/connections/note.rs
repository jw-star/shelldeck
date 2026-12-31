//! What the user has noted about a connection: a line under the name, and
//! the rest under the mouse.

use gpui_kit::{App, IntoElement, SharedString, component::tooltip::Tooltip, div, prelude::*};

use crate::{
    store::Profile,
    ui::{caption, dp},
};

/// The library takes full-width punctuation for narrower than it is, and would
/// cut off the "…" of a long line.
const SLACK: f32 = 24.;
const TIP_WIDTH: f32 = 360.;
/// More would not fit on a small screen. The form shows all of them.
const TIP_LINES: usize = 16;

pub(super) fn render(profile: &Profile, cx: &App) -> Option<impl IntoElement + use<>> {
    let first = first_line(&profile.note)?.to_owned();
    let lines = shown(&profile.note);
    Some(
        caption(first, cx)
            .id(SharedString::from(format!("note-{}", profile.id)))
            .pr(dp(SLACK))
            .truncate()
            .tooltip(move |window, cx| {
                let lines = lines.clone();
                Tooltip::element(move |_, _| {
                    div().max_w(dp(TIP_WIDTH)).children(lines.iter().map(|line| {
                        // An empty line has no height of its own.
                        div().child(if line.is_empty() { SharedString::from(" ") } else { line.clone() })
                    }))
                })
                .build(window, cx)
            }),
    )
}

fn first_line(note: &str) -> Option<&str> {
    note.lines().map(str::trim).find(|line| !line.is_empty())
}

fn shown(note: &str) -> Vec<SharedString> {
    let more = (note.lines().count() > TIP_LINES).then(|| SharedString::from("…"));
    note.lines().take(TIP_LINES).map(|line| line.to_owned().into()).chain(more).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_shows_the_first_line_with_text() {
        assert_eq!(first_line("\n  主库  \n每天备份"), Some("主库"));
        assert_eq!(first_line(" \n"), None);
    }

    #[test]
    fn a_long_note_is_cut_under_the_mouse() {
        assert_eq!(shown("a\n\nb"), ["a", "", "b"]);
        let long = vec!["x"; TIP_LINES + 1].join("\n");
        assert_eq!(shown(&long).len(), TIP_LINES + 1);
        assert_eq!(shown(&long).last().unwrap(), "…");
    }
}
