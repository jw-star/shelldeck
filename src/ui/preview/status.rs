//! The line below a file: what it is and where the cursor is.

use super::*;
use crate::preview::language_name;

pub(super) struct Details {
    language: String,
    encoding: &'static str,
    ending: &'static str,
}

impl Details {
    pub(super) fn new(path: &RemotePath, text: &Text) -> Self {
        let language = language(&file_name(path).to_string_lossy(), &text.text);
        Self { language: language_name(&language), encoding: text.encoding, ending: text.ending }
    }
}

impl PreviewView {
    pub(super) fn render_status(&self, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let (State::Text(_), Some(details)) = (&self.state, &self.details) else {
            return None;
        };
        let (line, column) = self.cursor;
        let part = |text: String| caption(text, cx).flex_none();
        Some(
            h_flex()
                .flex_none()
                .h(dp(26.))
                .px_3()
                .gap_4()
                .justify_end()
                .border_t_1()
                .border_color(cx.theme().border)
                .bg(cx.theme().sidebar)
                .child(caption(details.language.clone(), cx).min_w_0().truncate())
                .child(part(format!("行 {line}，列 {column}")))
                .child(part(details.encoding.into()))
                .child(part(details.ending.into())),
        )
    }
}
