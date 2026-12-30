//! What takes the terminal's place: the tables behind the rail, and files.

use super::*;
use crate::{
    ssh::{
        ports::Port,
        processes::ProcessDetails,
        sftp::Entry,
    },
    ui::{
        detail::{DetailView, Row},
        confirm_discard,
        preview::PreviewEvent,
    },
};

impl SessionView {
    /// Switches to another table, or closes the one that is open already.
    pub(super) fn toggle_details(&mut self, details: Details, window: &mut Window, cx: &mut Context<Self>) {
        if self.details.as_ref().is_some_and(|open| open.details == Some(details)) {
            self.close_details(cx);
            self.focus_terminal(window, cx);
            return;
        }
        self.leave_details(window, cx, move |this, window, cx| {
            let Phase::Connected(session) = &this.phase else {
                return;
            };
            let session = session.clone();
            match details {
                Details::Network => this.open_details::<Port>(session, window, cx),
                Details::Processes => this.open_details::<ProcessDetails>(session, window, cx),
            }
        });
    }

    fn open_details<R: Row>(
        &mut self,
        session: Session,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = cx.new(|cx| DetailView::<R>::new(session, cx));
        let closed = cx.subscribe_in(&view, window, |this, _, _, window, cx| {
            this.close_details(cx);
            this.focus_terminal(window, cx);
        });
        let focus_handle = view.focus_handle(cx);
        let open = OpenDetails {
            details: Some(R::DETAILS),
            view: view.into(),
            preview: None,
            focus_handle,
            _closed: closed,
        };
        self.show_in_center(open, window, cx);
    }

    pub(super) fn open_preview(&mut self, entry: Entry, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.new(|cx| PreviewView::new(self.files.clone(), entry, window, cx));
        let events = cx.subscribe_in(&view, window, |this, _, event, window, cx| match event {
            PreviewEvent::Closed => {
                this.leave_details(window, cx, |this, window, cx| this.focus_terminal(window, cx));
            }
            // Its size and time are in the list.
            PreviewEvent::Saved => this.files.update(cx, |files, cx| files.reload(window, cx)),
            PreviewEvent::Download(entry) => {
                this.files.update(cx, |files, cx| files.download_here(vec![entry.clone()], window, cx));
            }
        });
        let focus_handle = view.focus_handle(cx);
        let open = OpenDetails {
            details: None,
            view: view.clone().into(),
            preview: Some(view),
            focus_handle,
            _closed: events,
        };
        self.show_in_center(open, window, cx);
    }

    fn show_in_center(&mut self, open: OpenDetails, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&open.focus_handle, cx);
        self.vitals.update(cx, |vitals, cx| vitals.set_open_details(open.details, cx));
        self.details = Some(open);
        cx.notify();
    }

    /// The name of a file that was changed here and not saved.
    pub fn unsaved(&self, cx: &App) -> Option<String> {
        self.details.as_ref()?.preview.as_ref()?.read(cx).unsaved()
    }

    /// The same for the whole tab, with the copies open in other programs.
    pub fn unsaved_anywhere(&self, cx: &App) -> Option<String> {
        self.unsaved(cx).or_else(|| self.files.read(cx).unsent())
    }

    /// Brings the terminal back and goes on with `then`. Call before anything
    /// that acts on the terminal. Asks first if changes would be lost.
    pub(super) fn leave_details(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let Some(name) = self.unsaved(cx) else {
            self.close_details(cx);
            return then(self, window, cx);
        };
        let view = cx.weak_entity();
        confirm_discard(name, window, cx, move |window, cx| {
            // The tab may have been closed.
            let _ = view.update(cx, |this, cx| {
                this.close_details(cx);
                then(this, window, cx);
            });
        });
    }

    pub(super) fn close_details(&mut self, cx: &mut Context<Self>) {
        if self.details.take().is_some() {
            self.vitals.update(cx, |vitals, cx| vitals.set_open_details(None, cx));
            cx.notify();
        }
    }
}
