//! The order of the file list, changed by clicking the headings.

use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Column {
    Name,
    Size,
    Modified,
    Permissions,
    Owner,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Order {
    pub column: Column,
    pub is_descending: bool,
}

/// Up, then down, then back to how it was.
fn after_click(order: Option<Order>, column: Column) -> Option<Order> {
    match order.filter(|order| order.column == column) {
        None => Some(Order { column, is_descending: false }),
        Some(order) if !order.is_descending => Some(Order { is_descending: true, ..order }),
        Some(_) => None,
    }
}

/// By one column, folders among the files; without an order folders come first.
/// What is equal is by name.
pub(super) fn sorted(entries: Vec<Entry>, order: Option<Order>) -> Vec<Entry> {
    let mut keyed: Vec<(String, Entry)> = entries
        .into_iter()
        .map(|entry| (entry.name.to_string_lossy().to_lowercase(), entry))
        .collect();
    keyed.sort_by(|(left_name, left), (right_name, right)| {
        let by_name = (left_name, &left.name).cmp(&(right_name, &right.name));
        let Some(order) = order else {
            return right.is_directory().cmp(&left.is_directory()).then(by_name);
        };
        let by_column = match order.column {
            Column::Name => by_name,
            Column::Size => size(left).cmp(&size(right)),
            Column::Modified => left.modified.cmp(&right.modified),
            Column::Permissions => mode(left).cmp(&mode(right)),
            Column::Owner => names(left).cmp(&names(right)),
        };
        let by_column = if order.is_descending { by_column.reverse() } else { by_column };
        by_column.then(by_name)
    });
    keyed.into_iter().map(|(_, entry)| entry).collect()
}

/// As shown: folders have none.
fn size(entry: &Entry) -> Option<u64> {
    (!entry.is_directory()).then_some(entry.size)
}

/// Without the kind of file.
fn mode(entry: &Entry) -> Option<u32> {
    entry.permissions.map(|mode| mode & 0o7777)
}

fn names(entry: &Entry) -> Option<(&str, &str)> {
    entry.owner.as_ref().map(|owner| (owner.user.as_str(), owner.group.as_str()))
}

impl FilesView {
    pub(super) fn sort_by(&mut self, column: Column, cx: &mut Context<Self>) {
        self.order = after_click(self.order, column);
        // A shift-click range starts at the same file as before.
        let anchor = self.anchor.and_then(|index| self.entries.get(index)).map(|entry| entry.path.clone());
        self.entries = sorted(std::mem::take(&mut self.entries), self.order);
        self.anchor = anchor.and_then(|path| self.entries.iter().position(|entry| entry.path == path));
        self.list_scroll.scroll_to_item(0, gpui_kit::ScrollStrategy::Top);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh::sftp::Owner;

    fn entry(name: &str, kind: EntryKind, size: u64, modified: u32, mode: u32, user: &str) -> Entry {
        Entry {
            name: name.into(),
            path: name.into(),
            kind,
            size,
            modified: Some(modified),
            permissions: Some(mode),
            owner: Some(Owner { user: user.into(), group: "staff".into() }),
        }
    }

    fn sorted_names(order: Option<Order>) -> String {
        let entries = vec![
            entry("b", EntryKind::File, 10, 3, 0o100644, "root"),
            entry("docs", EntryKind::Directory, 4096, 1, 0o040755, "root"),
            entry("C", EntryKind::File, 200, 2, 0o100600, "jw"),
            entry("bin", EntryKind::Link { directory: true }, 7, 2, 0o120777, "jw"),
            entry("a", EntryKind::File, 10, 4, 0o100755, "root"),
        ];
        let sorted = sorted(entries, order);
        sorted.iter().map(|entry| entry.name.to_string()).collect::<Vec<_>>().join(" ")
    }

    fn order(column: Column, is_descending: bool) -> String {
        sorted_names(Some(Order { column, is_descending }))
    }

    #[test]
    fn folders_come_first_until_a_heading_is_clicked() {
        assert_eq!(sorted_names(None), "bin docs a b C");
    }

    #[test]
    fn every_column_sorts_folders_and_files_together() {
        assert_eq!(order(Column::Name, false), "a b bin C docs");
        assert_eq!(order(Column::Name, true), "docs C bin b a");
        assert_eq!(order(Column::Modified, false), "docs bin C b a");
        assert_eq!(order(Column::Modified, true), "a b bin C docs");
        assert_eq!(order(Column::Permissions, false), "C b a docs bin");
        assert_eq!(order(Column::Permissions, true), "bin a docs b C");
        assert_eq!(order(Column::Owner, false), "bin C a b docs");
        assert_eq!(order(Column::Owner, true), "a b docs bin C");
    }

    #[test]
    fn folders_have_no_size_and_equal_files_are_by_name() {
        assert_eq!(order(Column::Size, false), "bin docs a b C");
        assert_eq!(order(Column::Size, true), "C a b bin docs");
    }

    #[test]
    fn clicks_go_up_then_down_then_back() {
        let up = Some(Order { column: Column::Size, is_descending: false });
        let down = Some(Order { column: Column::Size, is_descending: true });
        assert_eq!(after_click(None, Column::Size), up);
        assert_eq!(after_click(up, Column::Size), down);
        assert_eq!(after_click(down, Column::Size), None);
        let other = Some(Order { column: Column::Name, is_descending: false });
        assert_eq!(after_click(down, Column::Name), other);
    }
}
