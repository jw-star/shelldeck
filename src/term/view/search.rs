//! Search state of a terminal: the query, what it found, and where we are.

use super::*;
use crate::term::search::{Match, Query};

/// Counting goes through the whole scrollback, so not on every refresh.
const RECOUNT_INTERVAL: Duration = Duration::from_millis(300);

pub(super) struct Search {
    query: Query,
    matches: Vec<Match>,
    recount: Option<Task<()>>,
}

impl TerminalView {
    /// Looks for `text` and shows the nearest match. Empty text ends the search.
    pub fn search(&mut self, text: &str, cx: &mut Context<Self>) {
        self.search = Query::new(text).map(|mut query| Search {
            matches: self.model.find_all(&mut query),
            query,
            recount: None,
        });
        match &self.search {
            Some(search) => {
                if let Some(index) = self.model.nearest_match(&search.matches) {
                    self.model.select_match(&search.matches[index]);
                }
            }
            None => self.model.clear_selection(),
        }
        cx.notify();
    }

    /// Goes to the next match up or down, around the ends.
    pub fn search_step(&mut self, up: bool, cx: &mut Context<Self>) {
        let Some(search) = &mut self.search else {
            return;
        };
        search.matches = self.model.find_all(&mut search.query);
        let count = search.matches.len();
        let Some(nearest) = self.model.nearest_match(&search.matches) else {
            cx.notify();
            return;
        };
        let index = match (self.model.is_selected(&search.matches[nearest]), up) {
            (false, true) => nearest,
            (true, true) => (nearest + count - 1) % count,
            (_, false) => (nearest + 1) % count,
        };
        self.model.select_match(&search.matches[index]);
        cx.notify();
    }

    /// Which match is current, counted from the oldest, and how many there are.
    pub fn search_position(&self) -> Option<(Option<usize>, usize)> {
        let search = self.search.as_ref()?;
        let current = self
            .model
            .nearest_match(&search.matches)
            .filter(|index| self.model.is_selected(&search.matches[*index]));
        Some((current.map(|index| index + 1), search.matches.len()))
    }

    /// What to highlight in this frame.
    pub(super) fn visible_matches(&mut self) -> Vec<Match> {
        match &mut self.search {
            Some(search) => self.model.find_visible(&mut search.query),
            None => Vec::new(),
        }
    }

    /// Call after output: old matches have moved and new ones may be there.
    pub(super) fn schedule_recount(&mut self, cx: &mut Context<Self>) {
        let Some(search) = self.search.as_mut().filter(|search| search.recount.is_none()) else {
            return;
        };
        search.recount = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(RECOUNT_INTERVAL).await;
            // The view may have closed while we waited.
            let _ = this.update(cx, |this, cx| {
                if let Some(search) = &mut this.search {
                    search.matches = this.model.find_all(&mut search.query);
                    search.recount = None;
                    cx.notify();
                }
            });
        }));
    }
}
