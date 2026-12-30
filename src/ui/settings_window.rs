//! The settings window. What is chosen applies at once, so there is nothing
//! to save or cancel.

use std::path::PathBuf;

use gpui_kit::{
    AnyElement, App, Context, FontWeight, IntoElement, Render, SharedString, Subscription, Task,
    TextSystem, Window, font,
    component::{
        ActiveTheme as _, Disableable as _, IconName, Selectable as _, Sizable as _, WindowExt as _,
        button::{Button, ButtonGroup, ButtonVariants as _},
        h_flex,
        menu::{DropdownMenu as _, PopupMenuItem},
        scroll::ScrollableElement as _,
        switch::Switch,
        v_flex,
    },
    div, prelude::*, px,
};

use super::{caption, cut_name::cut_name, dp, notify_error, scaled};
use crate::{
    files::downloads_dir,
    preferences::{
        self, Current, CursorShape, InterfaceSize, LineSpacing, Preferences,
    },
    updates::Updates,
};

mod updates;

const WIDTH: f32 = 520.;
const FOLDER_WIDTH: f32 = 330.;
const FOLDER_TEXT: f32 = 12.5;
const FONT_MENU_HEIGHT: f32 = 320.;
/// What the window needs around the settings: the title and margins.
const OUTSIDE: f32 = 150.;

/// Each letter of these is a picture, which their widths do not tell.
const SYMBOL_FONTS: [&str; 5] = ["Webdings", "Wingdings", "Symbol", "Marlett", "Bookshelf Symbol"];

const SPACINGS: [(&str, LineSpacing); 3] =
    [("紧凑", LineSpacing::Tight), ("标准", LineSpacing::Normal), ("宽松", LineSpacing::Loose)];
const CURSORS: [(&str, CursorShape); 3] =
    [("方块", CursorShape::Block), ("竖线", CursorShape::Beam), ("下划线", CursorShape::Underline)];
const SCROLLBACKS: [(&str, usize); 3] = [("1 千", 1_000), ("1 万", 10_000), ("5 万", 50_000)];
const SIZES: [(&str, InterfaceSize); 3] =
    [("小", InterfaceSize::Small), ("标准", InterfaceSize::Standard), ("大", InterfaceSize::Large)];

pub struct SettingsView {
    /// None while they are being looked for.
    fonts: Option<Vec<SharedString>>,
    _search: Task<()>,
    _changes: [Subscription; 2],
}

/// Opens the window, unless there is something else to answer first.
pub fn open(window: &mut Window, cx: &mut App) {
    if window.has_active_dialog(cx) {
        return;
    }
    let view = cx.new(SettingsView::new);
    window.open_dialog(cx, move |dialog, _, cx| {
        dialog.title("设置").w(scaled(WIDTH, cx)).child(view.clone())
    });
}

/// Whether `name` suits a terminal, by giving every letter the same width.
fn is_monospaced(name: &str, text: &TextSystem) -> bool {
    if name.starts_with('.') || SYMBOL_FONTS.iter().any(|symbols| name.starts_with(symbols)) {
        return false;
    }
    let id = text.resolve_font(&font(name.to_owned()));
    let width = |letter| text.advance(id, px(100.), letter).ok().map(|size| size.width);
    // A font without these letters cannot show a terminal either.
    let Some(first) = width('i').filter(|width| *width > px(0.)) else {
        return false;
    };
    ['M', '0', '.'].into_iter().all(|letter| {
        width(letter).is_some_and(|width| (width - first).abs() < px(0.1))
    })
}

/// Changes the preferences and says so if they cannot be kept.
fn change(window: &mut Window, cx: &mut App, change: impl FnOnce(Preferences) -> Preferences) {
    if let Err(error) = preferences::change(cx, change) {
        notify_error(format!("设置已生效，但没能保存：{error}"), window, cx);
    }
}

/// Buttons of which one is chosen.
fn choice<T: Copy + PartialEq + 'static>(
    id: &'static str,
    options: [(&'static str, T); 3],
    chosen: T,
    apply: fn(Preferences, T) -> Preferences,
) -> ButtonGroup {
    let buttons = options.iter().enumerate().map(|(index, (label, value))| {
        Button::new((id, index)).label(*label).selected(*value == chosen)
    });
    ButtonGroup::new(id).outline().small().children(buttons).on_click(move |clicked, window, cx| {
        if let Some((_, value)) = clicked.first().and_then(|index| options.get(*index)) {
            change(window, cx, |preferences| apply(preferences, *value));
        }
    })
}

fn section(title: &'static str, rows: Vec<AnyElement>, cx: &App) -> impl IntoElement + use<> {
    v_flex()
        .child(
            div()
                .pb_1()
                .text_size(dp(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(cx.theme().muted_foreground)
                .child(title),
        )
        .children(rows.into_iter().map(|row| {
            div().border_t_1().border_color(cx.theme().border).child(row)
        }))
}

fn row(
    label: impl Into<SharedString>,
    note: Option<SharedString>,
    control: impl IntoElement,
    cx: &App,
) -> AnyElement {
    h_flex()
        .min_h(dp(44.))
        .py_1p5()
        .gap_4()
        .child(
            v_flex()
                .flex_1()
                .min_w(dp(120.))
                .text_sm()
                .child(label.into())
                .children(note.map(|note| caption(note, cx))),
        )
        .child(control)
        .into_any_element()
}

impl SettingsView {
    fn new(cx: &mut Context<Self>) -> Self {
        let text = cx.text_system().clone();
        let search = cx.spawn(async move |this, cx| {
            // Looking into every font takes a moment.
            let found = cx.background_spawn(async move {
                let names = text.all_font_names().into_iter();
                names
                    .filter(|name| is_monospaced(name, &text))
                    .map(SharedString::from)
                    .collect::<Vec<_>>()
            });
            let fonts = found.await;
            // The window may have been closed.
            let _ = this.update(cx, |this, cx| {
                this.fonts = Some(fonts);
                cx.notify();
            });
        });
        let changes = [
            cx.observe_global::<Current>(|_, cx| cx.notify()),
            cx.observe_global::<Updates>(|_, cx| cx.notify()),
        ];
        Self { fonts: None, _search: search, _changes: changes }
    }

    fn render_font(&self, cx: &App) -> impl IntoElement + use<> {
        let (chosen, default) = (preferences::font(cx).clone(), preferences::default_font(cx).clone());
        let fonts = self.fonts.clone();
        let height = scaled(FONT_MENU_HEIGHT, cx);
        Button::new("font")
            .outline()
            .small()
            .label(chosen.clone())
            .dropdown_caret(true)
            .loading(fonts.is_none())
            .dropdown_menu(move |menu, _, _| {
                let fonts = fonts.iter().flatten().cloned();
                fonts.fold(menu.scrollable(true).max_h(height), |menu, name| {
                    let (shown, picked) = (name.clone(), name.clone());
                    let is_default = name == default;
                    let item = PopupMenuItem::element(move |_, cx| {
                        h_flex()
                            .gap_2()
                            .child(div().font_family(shown.clone()).child(shown.clone()))
                            .when(is_default, |row| row.child(caption("默认", cx)))
                    });
                    menu.item(item.checked(name == chosen).on_click(move |_, window, cx| {
                        let font = (!is_default).then(|| picked.to_string());
                        change(window, cx, |old| Preferences { font, ..old });
                    }))
                })
            })
    }

    fn render_size(&self, preferences: &Preferences) -> impl IntoElement + use<> {
        let step = |id: &'static str, icon: IconName, tip: &'static str, step: fn(u8) -> u8| {
            Button::new(id).outline().small().icon(icon).tooltip(tip).on_click(move |_, window, cx| {
                change(window, cx, |old| Preferences { font_size: step(old.font_size), ..old });
            })
        };
        h_flex()
            .gap_1()
            .child(
                step("smaller", IconName::Minus, "缩小", |size| size - 1)
                    .disabled(!preferences.can_shrink()),
            )
            .child(
                div().w(dp(32.)).text_center().text_sm().child(preferences.font_size.to_string()),
            )
            .child(
                step("larger", IconName::Plus, "放大", |size| size + 1)
                    .disabled(!preferences.can_grow()),
            )
    }

    fn render_folder(&self, preferences: &Preferences, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let folder = preferences.downloads().to_string_lossy().into_owned();
        h_flex()
            // An equal share with the label would cut paths that have room.
            .flex_none()
            .w(dp(FOLDER_WIDTH))
            .gap_2()
            .justify_end()
            .text_size(dp(FOLDER_TEXT))
            .child(cut_name("download-folder", folder, FOLDER_TEXT))
            .when(preferences.download_folder.is_some(), |row| {
                row.child(Button::new("reset-folder").ghost().small().label("恢复默认").on_click(
                    |_, window, cx| {
                        change(window, cx, |old| Preferences { download_folder: None, ..old });
                    },
                ))
            })
            .child(
                Button::new("pick-folder")
                    .outline()
                    .small()
                    .label("选择…")
                    .on_click(cx.listener(|this, _, window, cx| this.pick_folder(window, cx))),
            )
    }

    fn pick_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = preferences::current(cx).downloads();
        let start = if now.is_dir() { now } else { downloads_dir() };
        let dialog = rfd::AsyncFileDialog::new().set_title("默认下载位置").set_directory(start);
        cx.spawn_in(window, async move |this, cx| {
            let Some(folder) = dialog.pick_folder().await else {
                return;
            };
            let folder: PathBuf = folder.path().to_owned();
            // The settings may have been closed.
            let _ = this.update_in(cx, |_, window, cx| {
                change(window, cx, |old| Preferences { download_folder: Some(folder), ..old });
            });
        })
        .detach();
    }
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let preferences = preferences::current(cx).clone();
        let terminal = vec![
            row("字体", Some("文件预览也用它".into()), self.render_font(cx), cx),
            row("字号", Some("终端里也可以用快捷键放大、缩小".into()), self.render_size(&preferences), cx),
            row(
                "行距",
                None,
                choice("spacing", SPACINGS, preferences.line_spacing, |old, line_spacing| {
                    Preferences { line_spacing, ..old }
                }),
                cx,
            ),
            row(
                "光标样式",
                Some("程序自己指定时，以程序的为准".into()),
                choice("cursor", CURSORS, preferences.cursor, |old, cursor| Preferences { cursor, ..old }),
                cx,
            ),
            row(
                "选中即复制",
                None,
                Switch::new("copy-on-select")
                    .small()
                    .checked(preferences.copy_on_select)
                    .accessibility_label("选中即复制")
                    .on_change(|checked: &bool, window, cx| {
                        let copy_on_select = *checked;
                        change(window, cx, |old| Preferences { copy_on_select, ..old });
                    }),
                cx,
            ),
            row(
                "保留行数",
                Some("越多越占内存，新开的标签生效".into()),
                choice("scrollback", SCROLLBACKS, preferences.scrollback, |old, scrollback| {
                    Preferences { scrollback, ..old }
                }),
                cx,
            ),
        ];
        let interface = vec![row(
            "界面字号",
            Some("菜单、文件列表和监控栏".into()),
            choice("interface", SIZES, preferences.interface_size, |old, interface_size| {
                Preferences { interface_size, ..old }
            }),
            cx,
        )];
        let files = vec![row("默认下载位置", None, self.render_folder(&preferences, cx), cx)];
        let news = crate::updates::news(cx).map(|release| updates::news(release, cx));
        let room = window.viewport_size().height - scaled(OUTSIDE, cx);
        div().max_h(room.max(px(160.))).child(
            v_flex()
                .gap_5()
                // Clear of the scroll bar.
                .pr_5()
                .children(news.map(|news| section("新版本", vec![news], cx)))
                .child(section("终端", terminal, cx))
                .child(section("界面", interface, cx))
                .child(section("文件", files, cx))
                .child(section("更新", updates::rows(&preferences, cx), cx)),
        )
        .overflow_y_scrollbar()
    }
}
