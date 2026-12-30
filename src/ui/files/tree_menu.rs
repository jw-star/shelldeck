//! The menu of a folder in the tree.

use super::*;

impl FilesView {
    /// "New", with what can be made in `folder` in a menu of its own.
    pub(super) fn new_menu(
        view: &Entity<Self>,
        folder: RemotePath,
        menu: PopupMenu,
        window: &mut Window,
        cx: &mut Context<PopupMenu>,
    ) -> PopupMenu {
        let view = view.clone();
        menu.submenu("新建", window, cx, move |menu, _, _| Self::new_items(&view, &folder, menu))
    }

    pub(super) fn new_items(view: &Entity<Self>, folder: &RemotePath, menu: PopupMenu) -> PopupMenu {
        let item = |label: &'static str, new: New| {
            let (view, folder) = (view.clone(), folder.clone());
            PopupMenuItem::new(label).on_click(move |_, window, cx| {
                view.update(cx, |this, cx| this.ask_new(new, folder.clone(), window, cx));
            })
        };
        menu.item(item("文件夹…", New::Folder)).item(item("文件…", New::File))
    }

    pub(super) fn tree_menu(view: &Entity<Self>, menu: PopupMenu, window: &mut Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
        let this = view.read(cx);
        let row = pane::row_under_mouse(&this.tree_scroll, pane::TREE_PADDING, window, cx);
        let Some(path) = row.and_then(|row| this.tree_rows().into_iter().nth(row)).map(|row| row.path) else {
            return menu;
        };
        let is_root = parent(&path).is_none();
        let item = |label: &'static str, act: fn(&mut Self, RemotePath, &mut Window, &mut Context<Self>)| {
            let (view, path) = (view.clone(), path.clone());
            PopupMenuItem::new(label).on_click(move |_, window, cx| {
                view.update(cx, |this, cx| act(this, path.clone(), window, cx));
            })
        };
        let terminal_command = cd_command(&path);
        let terminal = view.clone();
        menu.when_some(terminal_command, |menu, command| {
            menu.item(PopupMenuItem::new("在终端中进入").on_click(move |_, _, cx| {
                let command = command.clone();
                terminal.update(cx, |_, cx| cx.emit(FilesEvent::OpenInTerminal(command)));
            }))
        })
        .item(item("刷新", |this, path, window, cx| {
            this.list_branch(path.clone(), cx);
            if path == this.folder {
                this.reload(window, cx);
            }
        }))
        .separator()
        .map(|menu| Self::new_menu(view, path.clone(), menu, window, cx))
        .item(item("重命名…", Self::ask_rename).disabled(is_root))
        .item(
            item("删除…", |this, path, window, cx| this.ask_delete(vec![path], window, cx))
                .danger()
                .disabled(is_root),
        )
        .separator()
        .item(item("复制路径", |_, path, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(path.to_string_lossy().into_owned()));
        }))
        .separator()
        .item(
            item("下载", |this, path, window, cx| {
                if let Some(folder) = this.download_folder(window, cx) {
                    this.start(Job::Download { source: path, folder }, cx);
                }
            })
            .disabled(is_root),
        )
        .item(item("上传文件…", |this, path, window, cx| this.pick_uploads(false, path, window, cx)))
        .item(item("上传文件夹…", |this, path, window, cx| this.pick_uploads(true, path, window, cx)))
        .separator()
        .item(item("文件权限…", Self::ask_permissions))
    }
}
