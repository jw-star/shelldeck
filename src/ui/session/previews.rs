//! Files open for reading and editing. Each has a window of its own, so that
//! closing one leaves the terminal alone.

use gpui_kit::{Bounds, WindowBounds, WindowOptions, component::TitleBar, point, size};

use super::*;
use crate::{ssh::sftp::Entry, ui::preview::PreviewEvent};

/// Each window opens this much further down, so that none hides another.
const STEP: f32 = 28.;
const STEPS: usize = 6;

pub(super) struct OpenPreview {
    view: Entity<PreviewView>,
    _events: Subscription,
    _opening: Task<()>,
}

impl SessionView {
    /// Opens a window for the file, or brings the one it has to the front.
    pub(super) fn open_preview(&mut self, entry: Entry, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(open) = self.previews.iter().find(|open| open.view.read(cx).path() == &entry.path) {
            return open.view.read(cx).window_handle().into_iter().for_each(|handle| {
                // It may be closing.
                let _ = handle.update(cx, |_, window, _| window.activate_window());
            });
        }
        let server = self.title();
        let view = cx.new(|cx| PreviewView::new(self.files.clone(), server, entry, cx));
        let events = cx.subscribe_in(&view, window, |this, view, event, window, cx| match event {
            PreviewEvent::Closed => this.previews.retain(|open| open.view != *view),
            // Its size and time are in the list.
            PreviewEvent::Saved => this.files.update(cx, |files, cx| files.reload(window, cx)),
        });
        let opened = gpui_kit::open_window(self.preview_window(window, cx), cx, {
            let view = view.clone();
            move |window, cx| {
                view.update(cx, |view, cx| view.start(window, cx));
                view
            }
        });
        let opening = cx.spawn_in(window, {
            let view = view.downgrade();
            async move |this, cx| {
                let Err(error) = opened.await else {
                    return;
                };
                // The tab may have been closed.
                let _ = this.update_in(cx, |this, window, cx| {
                    this.previews.retain(|open| open.view.downgrade() != view);
                    notify_error(format!("无法打开新窗口：{error}"), window, cx);
                });
            }
        });
        self.previews.push(OpenPreview { view, _events: events, _opening: opening });
    }

    /// On the screen this window is on.
    fn preview_window(&self, window: &Window, cx: &App) -> WindowOptions {
        let display = window.display(cx).map(|display| display.id());
        let step = px((self.previews.len() % STEPS) as f32 * STEP);
        let centered = Bounds::centered(display, size(px(900.), px(680.)), cx);
        let bounds = Bounds::new(centered.origin + point(step, step), centered.size);
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(480.), px(320.))),
            display_id: display,
            ..TitleBar::window_options()
        }
    }

    /// The names of all files with changes that are not on the server, also
    /// those open in other programs.
    pub fn unsaved(&self, cx: &App) -> Vec<String> {
        let here = self.previews.iter().filter_map(|open| open.view.read(cx).unsaved());
        here.chain(self.files.read(cx).unsent()).collect()
    }

    /// They cannot do anything without this tab.
    pub(super) fn close_previews(&mut self, cx: &mut App) {
        for open in self.previews.drain(..) {
            let Some(handle) = open.view.read(cx).window_handle() else {
                continue;
            };
            // It may be the window that asked for this.
            cx.defer(move |cx| {
                // It may be closed already.
                let _ = handle.update(cx, |_, window, _| window.remove_window());
            });
        }
    }
}
