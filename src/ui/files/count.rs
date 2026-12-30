//! The line below the list: how much there is, and how much is selected.

use super::*;
use crate::ui::{caption, dp};

fn summary(entries: &[Entry], selected: &HashSet<RemotePath>) -> String {
    let total = format!("{} 项", entries.len());
    if selected.is_empty() {
        return total;
    }
    let chosen = || entries.iter().filter(|entry| selected.contains(&entry.path));
    let total = format!("{total} · 已选 {} 项", chosen().count());
    // The list knows no size of folders, and only the wrong one of links.
    let mut files = chosen().filter(|entry| entry.kind == EntryKind::File).peekable();
    if files.peek().is_none() {
        return total;
    }
    let bytes = files.fold(0_u64, |sum, entry| sum.saturating_add(entry.size));
    format!("{total} · 文件共 {}", format::bytes(bytes))
}

impl FilesView {
    pub(super) fn render_count(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        h_flex()
            .flex_none()
            .h(dp(20.))
            .px_2()
            .border_t_1()
            .border_color(cx.theme().border)
            .child(caption(summary(&self.entries, &self.selected), cx).truncate())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, kind: EntryKind, size: u64) -> Entry {
        Entry {
            name: name.into(),
            path: name.into(),
            kind,
            size,
            modified: None,
            permissions: None,
            owner: None,
        }
    }

    #[test]
    fn only_files_count_towards_the_size() {
        let entries = [
            entry("docs", EntryKind::Directory, 4096),
            entry("a", EntryKind::File, 1024),
            entry("b", EntryKind::File, 1024),
            entry("link", EntryKind::Link { directory: false }, 7),
        ];
        let summary = |names: &[&str]| {
            super::summary(&entries, &names.iter().map(|name| RemotePath::from(*name)).collect())
        };
        assert_eq!(summary(&[]), "4 项");
        assert_eq!(summary(&["docs"]), "4 项 · 已选 1 项");
        assert_eq!(summary(&["docs", "a", "b", "link"]), "4 项 · 已选 4 项 · 文件共 2.0 K");
    }
}
