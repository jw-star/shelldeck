//! What takes the terminal's place: the tables behind the rail.

use super::*;
use crate::{
    ssh::{
        ports::Port,
        processes::ProcessDetails,
    },
    ui::detail::{DetailView, Row},
};

impl SessionView {
    /// Switches to another table, or closes the one that is open already.
    pub(super) fn toggle_details(&mut self, details: Details, window: &mut Window, cx: &mut Context<Self>) {
        if self.details.as_ref().is_some_and(|open| open.details == details) {
            self.close_details(cx);
            self.focus_terminal(window, cx);
            return;
        }
        self.close_details(cx);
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
        let open = OpenDetails {
            details: R::DETAILS,
            view: view.into(),
            focus_handle,
            _closed: closed,
        };
        self.show_in_center(open, window, cx);
    }

    fn show_in_center(&mut self, open: OpenDetails, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&open.focus_handle, cx);
        self.vitals.update(cx, |vitals, cx| vitals.set_open_details(Some(open.details), cx));
        self.details = Some(open);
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
