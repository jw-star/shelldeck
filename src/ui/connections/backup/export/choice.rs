//! Which connections go into the file: a list to tick, group by group.

use std::collections::HashSet;

use gpui_kit::{
    Context, Div, IntoElement, ScrollHandle, SharedString,
    component::{
        ActiveTheme as _, Disableable as _, checkbox::Checkbox, h_flex, scroll::ScrollableElement as _, v_flex,
    },
    div, prelude::*,
};

use super::ExportForm;
use crate::{
    store::{Book, Profile},
    ui::{
        caption,
        connections::{UNGROUPED, address, groups},
        dp,
    },
};

const LIST_HEIGHT: f32 = 220.;

pub(super) struct Choice {
    /// The ids of the ticked connections.
    ids: HashSet<String>,
    scroll: ScrollHandle,
}

/// How many of several are ticked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ticked {
    None,
    Some,
    All,
}

fn ticked(chosen: &HashSet<String>, ids: &[String]) -> Ticked {
    match ids.iter().filter(|id| chosen.contains(*id)).count() {
        0 => Ticked::None,
        count if count == ids.len() => Ticked::All,
        _ => Ticked::Some,
    }
}

/// Ticks all of them, or none if they all are already.
fn toggled(chosen: &HashSet<String>, ids: &[String]) -> HashSet<String> {
    let ids: HashSet<String> = ids.iter().cloned().collect();
    if ids.is_subset(chosen) { chosen - &ids } else { chosen | &ids }
}

fn ids<'a>(profiles: impl Iterator<Item = &'a Profile>) -> Vec<String> {
    profiles.map(|profile| profile.id.clone()).collect()
}

impl Choice {
    pub(super) fn all(book: &Book) -> Self {
        Self { ids: ids(book.profiles.iter()).into_iter().collect(), scroll: ScrollHandle::new() }
    }

    pub(super) fn ids(&self) -> &HashSet<String> {
        &self.ids
    }
}

impl ExportForm {
    /// A box for one or several connections.
    fn tick_box(&self, id: String, label: String, ids: Vec<String>, cx: &Context<Self>) -> Checkbox {
        let ticked = ticked(&self.choice.ids, &ids);
        Checkbox::new(SharedString::from(id))
            .label(label)
            .checked(ticked == Ticked::All)
            .indeterminate(ticked == Ticked::Some)
            .disabled(self.is_busy)
            .on_change(cx.listener(move |this, _: &bool, _, cx| {
                this.choice.ids = toggled(&this.choice.ids, &ids);
                this.error = None;
                cx.notify();
            }))
    }

    fn render_choice(&self, profile: &Profile, cx: &Context<Self>) -> Div {
        let id = format!("export-{}", profile.id);
        h_flex()
            .gap_3()
            .child(div().flex_1().min_w_0().overflow_hidden().child(self.tick_box(
                id,
                profile.title().to_owned(),
                vec![profile.id.clone()],
                cx,
            )))
            .child(
                caption(address(profile), cx)
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family(cx.theme().mono_font_family.clone()),
            )
    }

    pub(super) fn render_choices(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let book = &self.backup.book;
        let (count, total) = (self.choice.ids.len(), book.profiles.len());
        let has_groups = book.profiles.iter().any(|profile| !profile.group.is_empty());
        let groups = groups(book).into_iter().filter_map(|group| {
            let profiles: Vec<&Profile> = book.in_group(group).collect();
            if profiles.is_empty() {
                return None;
            }
            let rows: Vec<_> = profiles.iter().map(|profile| self.render_choice(profile, cx)).collect();
            if !has_groups {
                return Some(v_flex().gap_2().children(rows));
            }
            let name = if group.is_empty() { UNGROUPED } else { group };
            let heading =
                self.tick_box(format!("export-group-{group}"), name.to_owned(), ids(profiles.into_iter()), cx);
            Some(v_flex().gap_2().child(heading).child(v_flex().gap_2().pl(dp(24.)).children(rows)))
        });
        let groups: Vec<_> = groups.collect();
        let all = self.tick_box("export-all".into(), "全部连接".into(), ids(book.profiles.iter()), cx);
        v_flex()
            .gap_2()
            .child(h_flex().justify_between().child(all).child(caption(format!("已选 {count} / {total}"), cx)))
            .child(
                div()
                    .relative()
                    .rounded(cx.theme().radius)
                    .border_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .id("export-choices")
                            .max_h(dp(LIST_HEIGHT))
                            .overflow_y_scroll()
                            .track_scroll(&self.choice.scroll)
                            .child(v_flex().p_3().gap_3().children(groups)),
                    )
                    .vertical_scrollbar(&self.choice.scroll),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(ids: &[&str]) -> HashSet<String> {
        ids.iter().map(|id| (*id).to_owned()).collect()
    }

    #[test]
    fn a_group_is_ticked_as_a_whole() {
        let group = ["a".to_owned(), "b".to_owned()];
        assert_eq!(ticked(&set(&["c"]), &group), Ticked::None);
        assert_eq!(ticked(&set(&["a", "c"]), &group), Ticked::Some);
        assert_eq!(ticked(&set(&["a", "b"]), &group), Ticked::All);
        assert_eq!(toggled(&set(&["a", "c"]), &group), set(&["a", "b", "c"]));
        assert_eq!(toggled(&set(&["a", "b", "c"]), &group), set(&["c"]));
    }
}
