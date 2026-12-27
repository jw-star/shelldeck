//! What takes the terminal's place: the tables behind the rail, and files.

use super::*;
use crate::{
    ssh::{
        ports::Port,
        processes::ProcessDetails,
        sftp::{Entry, RemoteFiles},
    },
    ui::{
        detail::{DetailView, Row},
        preview::{PreviewEvent, PreviewView},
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
        let Phase::Connected(session) = &self.phase else {
            return;
        };
        let session = session.clone();
        match details {
            Details::Network => self.open_details::<Port>(session, window, cx),
            Details::Processes => self.open_details::<ProcessDetails>(session, window, cx),
        }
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
        self.show_in_center(Some(R::DETAILS), view.into(), focus_handle, closed, window, cx);
    }

    pub(super) fn open_preview(
        &mut self,
        files: RemoteFiles,
        entry: Entry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = cx.new(|cx| PreviewView::new(files, entry, window, cx));
        let events = cx.subscribe_in(&view, window, |this, _, event, window, cx| match event {
            PreviewEvent::Closed => {
                this.close_details(cx);
                this.focus_terminal(window, cx);
            }
            PreviewEvent::Download(entry) => {
                this.files.update(cx, |files, cx| files.download_here(entry.clone(), cx));
            }
        });
        let focus_handle = view.focus_handle(cx);
        self.show_in_center(None, view.into(), focus_handle, events, window, cx);
    }

    fn show_in_center(
        &mut self,
        details: Option<Details>,
        view: AnyView,
        focus_handle: FocusHandle,
        events: Subscription,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&focus_handle, cx);
        self.details = Some(OpenDetails { details, view, focus_handle, _closed: events });
        self.vitals.update(cx, |vitals, cx| vitals.set_open_details(details, cx));
        cx.notify();
    }

    /// Brings the terminal back. Call before anything that acts on it.
    pub(super) fn close_details(&mut self, cx: &mut Context<Self>) {
        if self.details.take().is_some() {
            self.vitals.update(cx, |vitals, cx| vitals.set_open_details(None, cx));
            cx.notify();
        }
    }
}
