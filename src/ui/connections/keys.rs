//! Choosing a connection with the keyboard, which stays in the search field.

use gpui_kit::{Bounds, Context, Pixels, Point, Window, point, px};

use super::{ConnectionsEvent, ConnectionsView, groups, matches};
use crate::store::Profile;

/// The connection after one press. Without one to start from, the nearest end.
fn next<'a>(shown: &[&'a Profile], from: Option<&str>, down: bool) -> Option<&'a Profile> {
    let last = shown.len().checked_sub(1)?;
    let current = from.and_then(|id| shown.iter().position(|profile| profile.id == id));
    let row = match (current, down) {
        (Some(row), true) => last.min(row + 1),
        (Some(row), false) => row.saturating_sub(1),
        (None, true) => 0,
        (None, false) => last,
    };
    Some(shown[row])
}

/// What Enter connects to: the marked connection, or the only one there is.
fn chosen<'a>(shown: &[&'a Profile], selected: Option<&str>) -> Option<&'a Profile> {
    let marked = shown.iter().find(|profile| Some(profile.id.as_str()) == selected);
    marked.or(if let [only] = shown { Some(only) } else { None }).copied()
}

/// How far to scroll so that `row` is in `view`.
fn scroll_into_view(row: Bounds<Pixels>, view: Bounds<Pixels>) -> Pixels {
    if row.top() < view.top() {
        view.top() - row.top()
    } else if row.bottom() > view.bottom() {
        view.bottom() - row.bottom()
    } else {
        px(0.)
    }
}

impl ConnectionsView {
    /// The connections on the page, from top to bottom.
    fn shown(&self, needle: &str) -> Vec<&Profile> {
        groups(&self.book)
            .into_iter()
            .filter(|group| !needle.is_empty() || !self.collapsed.contains(*group))
            .flat_map(|group| self.book.in_group(group))
            .filter(|profile| matches(profile, needle))
            .collect()
    }

    pub(super) fn move_selection(&mut self, down: bool, cx: &mut Context<Self>) {
        let shown = self.shown(&self.needle(cx));
        let Some(id) = next(&shown, self.selected.as_deref(), down).map(|profile| profile.id.clone()) else {
            return;
        };
        if shown.first().is_some_and(|first| first.id == id) {
            // With the search field, which has the keyboard.
            self.scroll.set_offset(Point::default());
        } else {
            self.reveal.set(true);
        }
        self.selected = Some(id);
        cx.notify();
    }

    pub(super) fn connect_chosen(&mut self, cx: &mut Context<Self>) {
        let needle = self.needle(cx);
        let chosen = chosen(&self.shown(&needle), self.selected.as_deref()).cloned();
        if let Some(profile) = chosen {
            cx.emit(ConnectionsEvent::Connect(profile));
        }
    }

    /// Call with the place of the marked row, whenever it is drawn.
    pub(super) fn reveal_row(&self) -> impl FnOnce(Bounds<Pixels>, &mut Window) + 'static {
        let (reveal, scroll) = (self.reveal.clone(), self.scroll.clone());
        move |row, window| {
            // Only after a key: the wheel may take the row out of sight.
            let by = if reveal.take() { scroll_into_view(row, scroll.bounds()) } else { px(0.) };
            if by != px(0.) {
                window.on_next_frame(move |window, _| {
                    scroll.set_offset(scroll.offset() + point(px(0.), by));
                    window.refresh();
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::size;

    fn profile(id: &str) -> Profile {
        Profile {
            id: id.into(),
            name: id.into(),
            group: String::new(),
            host: "h".into(),
            port: 22,
            user: "root".into(),
            key_file: None,
            proxy: None,
            note: String::new(),
        }
    }

    #[test]
    fn arrows_move_among_what_is_shown() {
        let (a, b) = (profile("a"), profile("b"));
        let shown = [&a, &b];
        let go = |from, down| next(&shown, from, down).map(|profile| profile.id.as_str());
        assert_eq!(go(None, true), Some("a"));
        assert_eq!(go(None, false), Some("b"));
        assert_eq!(go(Some("a"), true), Some("b"));
        assert_eq!(go(Some("b"), true), Some("b"));
        // Marked, but filtered out since.
        assert_eq!(go(Some("gone"), true), Some("a"));
        assert!(next(&[], None, true).is_none());
    }

    #[test]
    fn enter_never_guesses_between_several() {
        let (a, b) = (profile("a"), profile("b"));
        let choose = |shown: &[&Profile], selected| chosen(shown, selected).map(|profile| profile.id.clone());
        assert_eq!(choose(&[&a, &b], None), None);
        assert_eq!(choose(&[&a, &b], Some("b")).as_deref(), Some("b"));
        assert_eq!(choose(&[&a, &b], Some("gone")), None);
        assert_eq!(choose(&[&a], Some("gone")).as_deref(), Some("a"));
    }

    #[test]
    fn the_page_scrolls_no_further_than_needed() {
        let area = |top: f32, height: f32| Bounds::new(point(px(0.), px(top)), size(px(10.), px(height)));
        let view = area(100., 200.);
        assert_eq!(scroll_into_view(area(150., 40.), view), px(0.));
        assert_eq!(scroll_into_view(area(80., 40.), view), px(20.));
        assert_eq!(scroll_into_view(area(290., 40.), view), px(-30.));
    }
}
