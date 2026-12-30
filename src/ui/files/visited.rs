//! The folder history: a button in the toolbar, and its popup.

use std::{io, ops::Range, time::Duration};

use gpui_kit::{
    Anchor, AnyElement, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Focusable, App,
    IntoElement, Render, ScrollStrategy, SharedString, Task, UniformListScrollHandle, Window,
    component::{
        ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _,
        button::{Button, ButtonVariants as _},
        h_flex,
        popover::Popover,
        scroll::ScrollableElement as _,
        tooltip::Tooltip,
        v_flex,
    },
    div, prelude::*, px, uniform_list,
};

use crate::{assets, folders::FolderStore, ui::{caption, dp, scaled}};

const ROW_HEIGHT: f32 = 26.;
const WIDTH: f32 = 420.;
const MAX_LIST_HEIGHT: f32 = 312.;
const EMPTY_HEIGHT: f32 = 78.;
/// What the window needs besides the list.
const OUTSIDE_LIST: f32 = 130.;
const COPIED_MARK: Duration = Duration::from_millis(1200);

/// Go to this folder.
pub struct Chosen(pub String);

pub struct Visited {
    store: FolderStore,
    folders: Vec<SharedString>,
    error: Option<String>,
    is_open: bool,
    is_offline: bool,
    focus_handle: FocusHandle,
    scroll: UniformListScrollHandle,
    /// Shows a check mark until the task ends.
    copied: Option<(SharedString, Task<()>)>,
}

impl EventEmitter<Chosen> for Visited {}

impl Focusable for Visited {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Visited {
    pub fn new(store: FolderStore, cx: &mut Context<Self>) -> Self {
        Self {
            store,
            folders: Vec::new(),
            error: None,
            is_open: false,
            is_offline: true,
            focus_handle: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
            copied: None,
        }
    }

    pub fn set_offline(&mut self, is_offline: bool, cx: &mut Context<Self>) {
        self.is_offline = is_offline;
        cx.notify();
    }

    pub fn visit(&mut self, folder: &str, cx: &mut Context<Self>) {
        let folders = self.store.visit(folder);
        self.apply(folders, cx);
    }

    /// A problem with the file is shown in the popup.
    fn apply(&mut self, folders: io::Result<Vec<String>>, cx: &mut Context<Self>) {
        match folders {
            Ok(folders) => {
                self.folders = folders.into_iter().map(SharedString::from).collect();
                self.error = None;
            }
            Err(error) => self.error = Some(format!("无法读写历史文件夹：{error}")),
        }
        cx.notify();
    }

    fn set_open(&mut self, is_open: bool, cx: &mut Context<Self>) {
        self.is_open = is_open;
        if is_open {
            self.scroll.scroll_to_item(0, ScrollStrategy::Top);
            let folders = self.store.load();
            self.apply(folders, cx);
        }
        cx.notify();
    }

    fn clear(&mut self, cx: &mut Context<Self>) {
        let folders = self.store.clear().map(|()| Vec::new());
        self.apply(folders, cx);
    }

    fn choose(&mut self, folder: &SharedString, cx: &mut Context<Self>) {
        self.set_open(false, cx);
        cx.emit(Chosen(folder.to_string()));
    }

    fn copy(&mut self, folder: SharedString, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(folder.to_string()));
        let reset = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_MARK).await;
            // The tab may have been closed.
            let _ = this.update(cx, |this, cx| {
                this.copied = None;
                cx.notify();
            });
        });
        self.copied = Some((folder, reset));
        cx.notify();
    }

    fn render_row(&self, index: usize, cx: &Context<Self>) -> Option<AnyElement> {
        let folder = self.folders.get(index)?.clone();
        let is_copied = self.copied.as_ref().is_some_and(|(copied, _)| *copied == folder);
        let (full, chosen, opened) = (folder.clone(), folder.clone(), folder.clone());
        let copied = folder.clone();
        Some(
            h_flex()
                .id(("visited", index))
                .group("visited")
                .w_full()
                .h(scaled(ROW_HEIGHT, cx))
                .pl_3()
                // Clear of the scroll bar.
                .pr_6()
                .gap_1()
                .hover(|style| style.bg(cx.theme().list_hover))
                .child(
                    div()
                        .id(("visited-path", index))
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .cursor_pointer()
                        .text_size(dp(12.5))
                        .child(folder)
                        .tooltip(move |window, cx| Tooltip::new(full.clone()).build(window, cx))
                        .on_click(cx.listener(move |this, _, _, cx| this.choose(&chosen, cx))),
                )
                .child(
                    h_flex()
                        .flex_none()
                        .gap_1()
                        .when(!is_copied, |buttons| {
                            buttons.invisible().group_hover("visited", |style| style.visible())
                        })
                        .child(
                            Button::new(("open-visited", index))
                                .ghost()
                                .xsmall()
                                .icon(IconName::ArrowRight)
                                .tooltip("跳转")
                                .on_click(cx.listener(move |this, _, _, cx| this.choose(&opened, cx))),
                        )
                        .child(
                            Button::new(("copy-visited", index))
                                .ghost()
                                .xsmall()
                                .icon(if is_copied {
                                    Icon::new(IconName::Check).text_color(cx.theme().success)
                                } else {
                                    Icon::new(IconName::Copy)
                                })
                                .tooltip("复制路径")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.copy(copied.clone(), cx);
                                })),
                        ),
                )
                .into_any_element(),
        )
    }

    fn render_popup(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let room = window.viewport_size().height - scaled(OUTSIDE_LIST, cx);
        let list = if self.folders.is_empty() {
            div()
                .h(dp(EMPTY_HEIGHT))
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child("还没有打开过文件夹")
                .into_any_element()
        } else {
            div()
                .relative()
                .h((scaled(ROW_HEIGHT, cx) * self.folders.len()).min(room.min(scaled(MAX_LIST_HEIGHT, cx))))
                .child(
                    uniform_list(
                        "visited-folders",
                        self.folders.len(),
                        cx.processor(|this, range: Range<usize>, _, cx| {
                            range.filter_map(|index| this.render_row(index, cx)).collect()
                        }),
                    )
                    .size_full()
                    .track_scroll(&self.scroll),
                )
                .vertical_scrollbar(&self.scroll)
                .into_any_element()
        };
        v_flex()
            // Takes the keys while open, Esc among them.
            .track_focus(&self.focus_handle)
            .w(dp(WIDTH))
            .max_w(window.viewport_size().width - px(16.))
            .child(
                h_flex()
                    .h(dp(34.))
                    .pl_3()
                    .pr_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(caption("历史文件夹", cx).flex_1())
                    .child(
                        Button::new("clear-visited")
                            .ghost()
                            .xsmall()
                            .label("清空列表")
                            .disabled(self.folders.is_empty())
                            .on_click(cx.listener(|this, _, _, cx| this.clear(cx))),
                    ),
            )
            .child(list)
            .children(self.error.clone().map(|error| {
                div().px_3().py_1().text_size(dp(12.)).text_color(cx.theme().danger).child(error)
            }))
            .into_any_element()
    }
}

impl Render for Visited {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view: Entity<Self> = cx.entity();
        let weak = view.downgrade();
        Popover::new("visited-popup")
            // Above the button: the file pane is at the bottom of the window.
            .anchor(Anchor::BottomRight)
            .p_0()
            .overflow_hidden()
            .open(self.is_open)
            .track_focus(&self.focus_handle)
            .on_open_change(move |open, _, cx| {
                // The tab may be closing.
                let _ = weak.update(cx, |this, cx| this.set_open(*open, cx));
            })
            .trigger(
                Button::new("visited")
                    .ghost()
                    .small()
                    .icon(Icon::empty().path(assets::FOLDER_HISTORY))
                    .tooltip("历史文件夹")
                    .disabled(self.is_offline),
            )
            .content(move |_, window, cx| view.update(cx, |this, cx| this.render_popup(window, cx)))
    }
}
