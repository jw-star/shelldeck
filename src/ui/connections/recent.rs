//! The servers used last, above the groups: one click connects again.

use gpui_kit::{
    Context, FontWeight, IntoElement, SharedString, Window,
    component::{
        ActiveTheme as _, Sizable as _,
        button::{Button, ButtonVariants as _},
        h_flex,
        tooltip::Tooltip,
        v_flex,
    },
    div, prelude::*,
};

use super::{ConnectionsEvent, ConnectionsView, address};
use crate::{
    recent::{RecentStore, Visit, now},
    store::{Book, Profile},
    ui::{caption, dp, format, notify_error},
};

/// One row of cards in a window of the usual size.
const MAX_CARDS: usize = 4;

/// Three fill the row. One or two do not become wider than that.
fn columns(cards: usize, is_narrow: bool) -> u16 {
    match (cards, is_narrow) {
        (0..=3, _) => 3,
        (_, true) => 2,
        (_, false) => 4,
    }
}

pub(super) struct Recent {
    store: RecentStore,
    /// Or why the file could not be read.
    visits: Result<Vec<Visit>, String>,
}

impl Recent {
    pub(super) fn new(store: RecentStore) -> Self {
        let visits = store.load().map_err(|error| error.to_string());
        Self { store, visits }
    }
}

/// Without the ones deleted since.
fn select<'a>(visits: &[Visit], book: &'a Book) -> Vec<(&'a Profile, u64)> {
    visits
        .iter()
        .filter_map(|visit| {
            let profile = book.profiles.iter().find(|profile| profile.id == visit.id)?;
            Some((profile, visit.at))
        })
        .take(MAX_CARDS)
        .collect()
}

impl ConnectionsView {
    /// Call when a saved connection has been made.
    pub fn connected(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        // The page says already that the file is damaged.
        if self.recent.visits.is_err() {
            return;
        }
        match self.recent.store.visit(id, now()) {
            Ok(visits) => self.recent.visits = Ok(visits),
            Err(error) => notify_error(format!("无法保存最近连接：{error}"), window, cx),
        }
        cx.notify();
    }

    fn clear_recent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.recent.store.clear() {
            Ok(()) => self.recent.visits = Ok(Vec::new()),
            Err(error) => notify_error(format!("无法清空最近连接：{error}"), window, cx),
        }
        cx.notify();
    }

    pub(super) fn render_recent(&self, is_narrow: bool, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let (cards, error) = match &self.recent.visits {
            Ok(visits) => (select(visits, &self.book), None),
            Err(error) => (Vec::new(), Some(format!("最近连接无法读取（{error}），清空后可以重新记录"))),
        };
        if cards.is_empty() && error.is_none() {
            return None;
        }
        let columns = columns(cards.len(), is_narrow);
        let now = now();
        let cards: Vec<_> =
            cards.into_iter().map(|(profile, at)| Self::render_card(profile, at, now, cx)).collect();
        let heading = h_flex()
            .h(dp(28.))
            .justify_between()
            .text_color(cx.theme().muted_foreground)
            .child(div().text_sm().font_weight(FontWeight::MEDIUM).child("最近连接"))
            .child(
                Button::new("clear-recent")
                    .ghost()
                    .xsmall()
                    .label("清空")
                    .tooltip("只清空记录，不删除连接")
                    .on_click(cx.listener(|this, _, window, cx| this.clear_recent(window, cx))),
            );
        Some(
            v_flex()
                .gap_1()
                .child(heading)
                .children(error.map(|error| caption(error, cx).text_color(cx.theme().danger)))
                .child(div().grid().grid_cols(columns).gap_2().children(cards)),
        )
    }

    fn render_card(profile: &Profile, at: u64, now: u64, cx: &Context<Self>) -> impl IntoElement + use<> {
        let address = SharedString::from(address(profile));
        let (full, clicked) = (address.clone(), profile.clone());
        v_flex()
            .id(SharedString::from(format!("recent-{}", profile.id)))
            .min_w_0()
            .px_3()
            .py_2()
            .gap_0p5()
            .rounded(cx.theme().radius_lg)
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().secondary)
            .cursor_pointer()
            .hover(|style| style.border_color(cx.theme().ring).bg(cx.theme().list_hover))
            .active(|style| style.bg(cx.theme().selection))
            .child(div().truncate().child(profile.title().to_owned()))
            .child(
                div()
                    .truncate()
                    .text_size(dp(12.))
                    .font_family(cx.theme().mono_font_family.clone())
                    .text_color(cx.theme().muted_foreground)
                    .child(address),
            )
            .child(caption(format::ago(now.saturating_sub(at)), cx))
            .tooltip(move |window, cx| Tooltip::new(format!("连接 {full}")).build(window, cx))
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.emit(ConnectionsEvent::Connect(clicked.clone()));
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn the_cards_fit_the_window() {
        assert_eq!([1, 3, 4].map(|cards| columns(cards, false)), [3, 3, 4]);
        assert_eq!([1, 3, 4].map(|cards| columns(cards, true)), [3, 3, 2]);
    }

    #[test]
    fn deleted_connections_leave_no_gap() {
        let book = Book {
            groups: Vec::new(),
            profiles: ["a", "b", "c", "d", "e"].map(profile).to_vec(),
        };
        let visits = ["e", "gone", "a", "b", "c", "d"]
            .map(|id| Visit { id: id.into(), at: 7 })
            .to_vec();
        let ids: Vec<&str> =
            select(&visits, &book).into_iter().map(|(profile, _)| profile.id.as_str()).collect();
        assert_eq!(ids, ["e", "a", "b", "c"]);
    }
}
