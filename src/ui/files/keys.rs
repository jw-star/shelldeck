//! Moving through the file list with the arrow keys.

use super::*;

/// The row after one press. Without a row to start from, the nearest end.
fn next_row(from: Option<usize>, down: bool, count: usize) -> Option<usize> {
    let last = count.checked_sub(1)?;
    Some(match (from.filter(|row| *row <= last), down) {
        (Some(row), true) => last.min(row + 1),
        (Some(row), false) => row.saturating_sub(1),
        (None, true) => 0,
        (None, false) => last,
    })
}

impl FilesView {
    /// With `extend`, everything from where the selection started to the new row.
    pub(super) fn move_selection(&mut self, down: bool, extend: bool, cx: &mut Context<Self>) {
        let Some(row) = next_row(self.cursor, down, self.entries.len()) else {
            return;
        };
        let start = self.anchor.filter(|anchor| extend && *anchor < self.entries.len()).unwrap_or(row);
        self.anchor = Some(start);
        self.cursor = Some(row);
        self.selected = self.paths_between(start, row);
        self.list_scroll.scroll_to_item(row, gpui_kit::ScrollStrategy::Nearest);
        cx.notify();
    }

    pub(super) fn paths_between(&self, start: usize, end: usize) -> HashSet<RemotePath> {
        let range = start.min(end)..=start.max(end);
        self.entries[range].iter().map(|entry| entry.path.clone()).collect()
    }

    /// Replaces the rows. The keyboard goes on from the same files as before.
    pub(super) fn set_entries(&mut self, entries: Vec<Entry>) {
        let path = |row: Option<usize>| Some(self.entries.get(row?)?.path.clone());
        let (anchor, cursor) = (path(self.anchor), path(self.cursor));
        let row = |path: Option<RemotePath>| {
            let path = path?;
            entries.iter().position(|entry| entry.path == path)
        };
        (self.anchor, self.cursor) = (row(anchor), row(cursor));
        self.entries = entries;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrows_stop_at_the_ends() {
        assert_eq!(next_row(Some(1), true, 3), Some(2));
        assert_eq!(next_row(Some(2), true, 3), Some(2));
        assert_eq!(next_row(Some(1), false, 3), Some(0));
        assert_eq!(next_row(Some(0), false, 3), Some(0));
    }

    #[test]
    fn the_first_press_enters_the_list_from_the_nearest_end() {
        assert_eq!(next_row(None, true, 3), Some(0));
        assert_eq!(next_row(None, false, 3), Some(2));
        // The row is gone since.
        assert_eq!(next_row(Some(9), true, 3), Some(0));
        assert_eq!(next_row(None, true, 0), None);
    }
}
