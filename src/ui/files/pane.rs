//! How the file pane is drawn.

use super::{
    columns::{cell, columns},
    *,
};

/// Around the rows of the tree.
pub(super) const TREE_PADDING: Pixels = px(4.);

/// Leaves room for a few letters several levels deep.
const TREE_MIN_WIDTH: Pixels = px(160.);

impl FilesView {
    fn row_menu(
        view: &Entity<Self>,
        index: Option<usize>,
        menu: PopupMenu,
        window: &mut Window,
        cx: &mut Context<PopupMenu>,
    ) -> PopupMenu {
        // Right-clicking outside the selection acts on the clicked row alone.
        let entries = view.update(cx, |this, cx| {
            let clicked = index.and_then(|index| this.entries.get(index)).cloned();
            match clicked {
                Some(entry) if !this.selected.contains(&entry.path) => {
                    this.selected = HashSet::from([entry.path]);
                    this.anchor = index;
                    this.cursor = index;
                    cx.notify();
                }
                Some(_) => {}
                None => {
                    this.selected.clear();
                    cx.notify();
                }
            }
            this.selection()
        });
        let folder = view.read(cx).folder.clone();
        let item = |label: &str, action: fn(&mut Self, Vec<Entry>, &mut Window, &mut Context<Self>)| {
            let (view, entries) = (view.clone(), entries.clone());
            PopupMenuItem::new(SharedString::from(label.to_owned())).on_click(move |_, window, cx| {
                view.update(cx, |this, cx| action(this, entries.clone(), window, cx));
            })
        };
        let single = entries.len() == 1;
        let terminal_command = entries
            .first()
            .filter(|entry| single && entry.is_directory())
            .and_then(|entry| cd_command(&entry.path));
        let menu = if entries.is_empty() {
            menu
        } else {
            let is_elsewhere = is_document(&entries[0].name.to_string_lossy());
            let open = if entries[0].is_directory() || is_elsewhere { "打开" } else { "预览" };
            menu.when(single, |menu| {
                menu.item(item(open, |this, entries, window, cx| this.open(&entries[0], window, cx)))
            })
            .when(single && !entries[0].is_directory() && !is_elsewhere, |menu| {
                menu.item(item("用系统编辑器打开", |this, entries, window, cx| {
                    this.open_in_editor(&entries[0], window, cx);
                }))
            })
            .when_some(terminal_command, |menu, command| {
                let view = view.clone();
                menu.item(PopupMenuItem::new("在终端中进入").on_click(move |_, _, cx| {
                    let command = command.clone();
                    view.update(cx, |_, cx| cx.emit(FilesEvent::OpenInTerminal(command)));
                }))
            })
            .item(item("下载", |this, entries, window, cx| {
                this.download_here(entries, window, cx);
            }))
            .item(item("下载到…", Self::download_to))
            .separator()
            .item(
                item("重命名…", |this, entries, window, cx| {
                    this.ask_rename(entries[0].path.clone(), window, cx);
                })
                .disabled(!single),
            )
            .item(item("复制路径", |_, entries, _, cx| {
                let paths: Vec<_> =
                    entries.iter().map(|entry| entry.path.to_string_lossy().into_owned()).collect();
                cx.write_to_clipboard(ClipboardItem::new_string(paths.join("\n")));
            }))
            .item(
                item("文件权限…", |this, entries, window, cx| {
                    this.ask_permissions(entries[0].path.clone(), window, cx);
                })
                .disabled(!single),
            )
            .item(item("删除…", |this, entries, window, cx| this.ask_delete(paths(entries), window, cx)).danger())
            .separator()
        };
        menu.item(item("上传文件…", |this, _, window, cx| this.pick_uploads(false, this.folder.clone(), window, cx)))
            .item(item("上传文件夹…", |this, _, window, cx| this.pick_uploads(true, this.folder.clone(), window, cx)))
            .map(|menu| Self::new_menu(view, folder, menu, window, cx))
            .separator()
            .item(item("刷新", |this, _, window, cx| this.reload(window, cx)))
    }

    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let offline = !matches!(self.state, State::Ready(_));
        let selection_empty = self.selected.is_empty();
        let view = cx.entity();
        let button = |id: &'static str, icon: IconName, tip: &'static str| {
            Button::new(id).ghost().small().icon(icon).tooltip(tip).disabled(offline)
        };
        h_flex()
            .flex_none()
            .h(dp(36.))
            .px_2()
            .gap_1()
            .border_b_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().sidebar)
            .child(
                button("go-up", IconName::ArrowUp, "上级目录")
                    .on_click(cx.listener(|this, _, window, cx| this.go_up(window, cx))),
            )
            .child(
                button("reload-files", IconName::RefreshCw, "刷新")
                    .loading(self.opening.as_ref().is_some_and(|path| self.is_slow(path)))
                    .on_click(cx.listener(|this, _, window, cx| this.reload(window, cx))),
            )
            .child(div().flex_1().child(Input::new(&self.address).small().disabled(offline)))
            .child(self.render_follow_switch(offline, cx))
            .child(self.visited.clone())
            .child(
                button("new-entry", IconName::Plus, "新建").dropdown_menu(move |menu, _, cx| {
                    let folder = view.read(cx).folder.clone();
                    Self::new_items(&view, &folder, menu)
                }),
            )
            .child(self.transfers.clone())
            .child(
                Button::new("upload")
                    .small()
                    .label("上传")
                    .disabled(offline)
                    .on_click(cx.listener(|this, _, window, cx| this.pick_uploads(false, this.folder.clone(), window, cx))),
            )
            .child(
                Button::new("download")
                    .small()
                    .label("下载")
                    .disabled(offline || selection_empty)
                    .on_click(cx.listener(|this, _, window, cx| {
                        let entries = this.selection();
                        this.download_here(entries, window, cx);
                    })),
            )
    }

    fn render_tree(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let count = self.tree_rows().len();
        let view = cx.entity();
        div()
            .id("tree-area")
            .size_full()
            .bg(cx.theme().sidebar)
            .child(
                uniform_list(
                    "folder-tree",
                    count,
                    cx.processor(|this, range: Range<usize>, _, cx| {
                        let rows = this.tree_rows();
                        let end = range.end.min(rows.len());
                        rows[range.start.min(end)..end]
                            .iter()
                            .enumerate()
                            .map(|(offset, row)| this.render_branch(range.start + offset, row, cx))
                            .collect()
                    }),
                )
                .size_full()
                .py(TREE_PADDING)
                .track_scroll(&self.tree_scroll),
            )
            .vertical_scrollbar(&self.tree_scroll)
            .context_menu(move |menu, window, cx| Self::tree_menu(&view, menu, window, cx))
    }

    fn render_branch(&self, index: usize, row: &TreeRow, cx: &Context<Self>) -> AnyElement {
        let name = file_name(&row.path).to_string_lossy().into_owned();
        let name = if name.is_empty() { "/".to_owned() } else { name };
        let is_leaf = self.branches.get(&row.path).is_some_and(Vec::is_empty);
        let current = row.path == self.folder;
        let (toggle, open) = (row.path.clone(), row.path.clone());
        let chevron = if row.expanded { IconName::ChevronDown } else { IconName::ChevronRight };
        h_flex()
            .id(("branch", index))
            .h(scaled(ROW_HEIGHT, cx))
            .w_full()
            .pl(dp(6. + row.depth as f32 * 14.))
            .pr_2()
            .gap_1()
            .text_size(dp(ROW_TEXT))
            .cursor_pointer()
            .when(current, |row| row.bg(cx.theme().selection))
            .when(!current, |row| row.hover(|style| style.bg(cx.theme().list_hover)))
            .child(
                h_flex()
                    .id(("toggle-branch", index))
                    .justify_center()
                    .size(dp(16.))
                    .flex_none()
                    .text_color(cx.theme().muted_foreground)
                    .map(|toggle| {
                        if self.is_slow(&row.path) {
                            toggle.child(spinner(cx))
                        } else if is_leaf {
                            toggle
                        } else {
                            toggle.child(Icon::new(chevron).xsmall())
                        }
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.toggle_branch(toggle.clone(), cx);
                    })),
            )
            .child(
                Icon::new(if row.expanded { IconName::FolderOpen } else { IconName::Folder })
                    .xsmall()
                    .text_color(cx.theme().warning),
            )
            .child(cut_name("name", name, ROW_TEXT))
            .on_click(cx.listener(move |this, _, window, cx| this.go_to(open.clone(), window, cx)))
            .into_any_element()
    }

    fn render_list(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let view = cx.entity();
        // The rows on screen are about to be replaced by another folder's.
        let next = self.opening.as_ref().filter(|path| **path != self.folder);
        let is_leaving = next.is_some_and(|path| self.is_slow(path));
        let is_current = next.is_none();
        v_flex()
            .size_full()
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .bg(cx.theme().background)
            .on_action(cx.listener(|this, _: &GoUp, window, cx| this.go_up(window, cx)))
            .on_action(cx.listener(|this, _: &Reload, window, cx| this.reload(window, cx)))
            .on_action(cx.listener(|this, _: &SelectUp, _, cx| this.move_selection(false, false, cx)))
            .on_action(cx.listener(|this, _: &SelectDown, _, cx| this.move_selection(true, false, cx)))
            .on_action(cx.listener(|this, _: &ExtendUp, _, cx| this.move_selection(false, true, cx)))
            .on_action(cx.listener(|this, _: &ExtendDown, _, cx| this.move_selection(true, true, cx)))
            .on_action(cx.listener(|this, _: &SelectAllFiles, _, cx| {
                this.selected = this.entries.iter().map(|entry| entry.path.clone()).collect();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &OpenSelected, window, cx| {
                if let [entry] = this.selection().as_slice() {
                    this.open(entry, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &RenameSelected, window, cx| {
                if let [entry] = this.selection().as_slice() {
                    this.ask_rename(entry.path.clone(), window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &DeleteSelected, window, cx| {
                this.ask_delete(paths(this.selection()), window, cx);
            }))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.upload(paths.paths().to_vec(), this.folder.clone(), cx);
            }))
            .drag_over::<ExternalPaths>(|style, _, _, cx| style.bg(cx.theme().drop_target))
            .child(self.render_headings(cx))
            .child(
                div()
                    .id("file-area")
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        uniform_list(
                            "file-list",
                            self.entries.len(),
                            cx.processor(|this, range: Range<usize>, _, cx| {
                                range.filter_map(|index| this.render_entry(index, cx)).collect()
                            }),
                        )
                        .size_full()
                        .when(is_leaving, |list| list.opacity(0.45))
                        .track_scroll(&self.list_scroll),
                    )
                    .vertical_scrollbar(&self.list_scroll)
                    .when(self.entries.is_empty(), |area| {
                        area.child(
                            div()
                                .absolute()
                                .inset_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .map(|note| match (is_current, is_leaving) {
                                    (true, _) => note.child("空文件夹，可以把文件拖到这里上传"),
                                    (false, true) => note.child(loading_note("正在加载…", cx)),
                                    (false, false) => note,
                                }),
                        )
                    })
                    .context_menu(move |menu, window, cx| {
                        let this = view.read(cx);
                        let index = row_under_mouse(&this.list_scroll, px(0.), window, cx)
                            .filter(|index| *index < this.entries.len());
                        Self::row_menu(&view, index, menu, window, cx)
                    }),
            )
            .child(self.render_count(cx))
    }

    fn render_entry(&self, index: usize, cx: &Context<Self>) -> Option<AnyElement> {
        let entry = self.entries.get(index)?;
        let selected = self.selected.contains(&entry.path);
        let widths = self.layout.read(cx).file_columns;
        let muted = cx.theme().muted_foreground;
        let icon = match entry.kind {
            _ if entry.is_directory() => {
                Icon::new(IconName::Folder).text_color(cx.theme().warning)
            }
            EntryKind::Link { .. } => Icon::new(IconName::ExternalLink).text_color(muted),
            _ => Icon::new(IconName::File).text_color(muted),
        };
        let size = if entry.is_directory() { String::new() } else { format::bytes(entry.size) };
        Some(
            columns()
                .id(("entry", index))
                .h(scaled(ROW_HEIGHT, cx))
                .text_size(dp(ROW_TEXT))
                .when(selected, |row| row.bg(cx.theme().selection))
                .when(!selected, |row| row.hover(|style| style.bg(cx.theme().list_hover)))
                .child(
                    h_flex()
                        .flex_1()
                        .min_w(dp(NAME_MIN_WIDTH))
                        .gap_2()
                        .child(if self.is_slow(&entry.path) {
                            spinner(cx).into_any_element()
                        } else {
                            icon.xsmall().into_any_element()
                        })
                        .child(cut_name("name", entry.name.to_string_lossy().into_owned(), ROW_TEXT)),
                )
                .child(cell(widths.size).text_right().text_color(muted).child(size))
                .child(
                    cell(widths.modified)
                        .text_color(muted)
                        .child(entry.modified.map(format::date).unwrap_or_default()),
                )
                .child(
                    cell(widths.permissions)
                        .text_size(dp(12.))
                        .font_family(cx.theme().mono_font_family.clone())
                        .text_color(muted)
                        .child(entry.permissions.map(format::permissions).unwrap_or_default()),
                )
                .child(cell(widths.owner).text_color(muted).child(match &entry.owner {
                    Some(owner) => format!("{}/{}", owner.user, owner.group),
                    None => String::new(),
                }))
                .on_click(cx.listener(move |this, event, window, cx| {
                    this.on_row_click(index, event, window, cx);
                }))
                .into_any_element(),
        )
    }
}

fn paths(entries: Vec<Entry>) -> Vec<RemotePath> {
    entries.into_iter().map(|entry| entry.path).collect()
}

/// There may be no such row, if the list ends above the mouse.
pub(super) fn row_under_mouse(scroll: &UniformListScrollHandle, padding: Pixels, window: &Window, cx: &App) -> Option<usize> {
    let state = scroll.0.borrow();
    let top = state.base_handle.bounds().top() + state.base_handle.offset().y + padding;
    let row = ((window.mouse_position().y - top) / scaled(ROW_HEIGHT, cx)).floor();
    (row >= 0.).then_some(row as usize)
}

fn spinner(cx: &App) -> Spinner {
    Spinner::new().icon(IconName::LoaderCircle).xsmall().color(cx.theme().ring)
}

fn loading_note(text: &'static str, cx: &App) -> gpui_kit::Div {
    h_flex().gap_2().child(spinner(cx)).child(text)
}

impl Render for FilesView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let notice = match &self.state {
            State::Ready(_) => None,
            State::Offline => Some(div().child("连接后在这里管理远程文件")),
            State::Lost => Some(div().child("连接已断开，重新连接后会回到原来的文件夹")),
            State::Opening => Some(loading_note("正在打开 SFTP…", cx)),
            State::Failed(error) => Some(div().child(format!("无法打开 SFTP：{error}"))),
        };
        let body = match notice {
            Some(notice) => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(cx.theme().background)
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(notice)
                .into_any_element(),
            None => h_resizable("files-split")
                .child(
                    // In a narrow window the list gives way, whose name column is wider.
                    resizable_panel()
                        .size(px(210.))
                        .size_range(TREE_MIN_WIDTH..px(420.))
                        .fixed()
                        .child(self.render_tree(cx)),
                )
                .child(resizable_panel().child(self.render_list(cx)))
                .into_any_element(),
        };
        v_flex()
            .size_full()
            .child(self.render_toolbar(cx))
            .child(div().flex_1().min_h_0().child(body))
    }
}
