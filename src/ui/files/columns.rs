//! Column widths of the file list, changed by dragging the lines between the
//! headings. All tabs share them.

use gpui_kit::{DragMoveEvent, Empty, EntityId, MouseButton, MouseDownEvent};

use super::{
    sort::Column,
    *,
};
use crate::{settings::FileColumns, ui::scale};

const MIN_WIDTH: i32 = 40;
/// Between two columns, and on both sides of a row.
pub(super) const GAP: f32 = 12.;

/// The line on the left of a column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Border {
    Size,
    Modified,
    Permissions,
    Owner,
}

/// Where a drag started from.
pub(super) struct DragStart {
    border: Border,
    x: Pixels,
    columns: FileColumns,
}

/// What is dragged, for the window. Shows nothing at the pointer.
#[derive(Clone)]
struct DraggedBorder(EntityId);

impl Render for DraggedBorder {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

/// Moves a line by `delta` to the right: one neighbor gets what the other
/// loses, and the rest stay where they are. The name can lose up to `room`.
fn dragged(start: FileColumns, border: Border, delta: i32, room: i32) -> FileColumns {
    // Widths are small and never negative here.
    let width = |value: i32| value as u16;
    let share = |left: u16, right: u16| {
        let sum = i32::from(left) + i32::from(right);
        let left = (i32::from(left) + delta).min(sum - MIN_WIDTH).max(MIN_WIDTH);
        (width(left), width((sum - left).max(MIN_WIDTH)))
    };
    match border {
        Border::Size => {
            let most = i32::from(start.size) + room.max(0);
            let size = (i32::from(start.size) - delta).min(most).max(MIN_WIDTH);
            FileColumns { size: width(size), ..start }
        }
        Border::Modified => {
            let (size, modified) = share(start.size, start.modified);
            FileColumns { size, modified, ..start }
        }
        Border::Permissions => {
            let (modified, permissions) = share(start.modified, start.permissions);
            FileColumns { modified, permissions, ..start }
        }
        Border::Owner => {
            let (permissions, owner) = share(start.permissions, start.owner);
            FileColumns { permissions, owner, ..start }
        }
    }
}

impl FilesView {
    /// How much narrower the name can get.
    fn name_room(&self, columns: FileColumns, cx: &App) -> i32 {
        let list = self.list_scroll.0.borrow().base_handle.bounds().size.width;
        let widths = [columns.size, columns.modified, columns.permissions, columns.owner];
        // One between all columns, and one on both sides.
        let gaps = (widths.len() + 2) as f32 * GAP;
        let taken = widths.map(f32::from).iter().sum::<f32>() + NAME_MIN_WIDTH;
        ((f32::from(list) - gaps) / scale(cx) - taken) as i32
    }

    fn drag_border(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let Some(start) = &self.dragging else {
            return;
        };
        let delta = (f32::from(x - start.x) / scale(cx)).round() as i32;
        let columns = dragged(start.columns, start.border, delta, self.name_room(start.columns, cx));
        self.layout.update(cx, |layout, cx| layout.set_file_columns(columns, cx));
    }

    fn drop_border(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let columns = self.layout.read(cx).file_columns;
        if self.dragging.take().is_some_and(|start| start.columns != columns) {
            self.save_columns(window, cx);
        }
    }

    fn save_columns(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(error) = self.layout.read(cx).save() {
            notify_error(format!("列宽已调整，但没能保存：{error}"), window, cx);
        }
    }

    pub(super) fn render_headings(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let FileColumns { size, modified, permissions, owner } = self.layout.read(cx).file_columns;
        let heading = |text: &'static str, width: u16, border: Border, column: Column| {
            // Not a cell, which cuts off what is outside: the line is in the gap.
            div()
                .flex_none()
                .w(dp(width.into()))
                .relative()
                .h_full()
                .child(self.render_border(border, cx))
                .child(self.render_title(text, column, cx))
        };
        columns()
            .flex_none()
            .h(dp(24.))
            .text_size(dp(12.))
            .text_color(cx.theme().muted_foreground)
            .border_b_1()
            .border_color(cx.theme().border)
            .child(div().flex_1().h_full().min_w(dp(NAME_MIN_WIDTH)).child(self.render_title("名称", Column::Name, cx)))
            .child(heading("大小", size, Border::Size, Column::Size))
            .child(heading("修改时间", modified, Border::Modified, Column::Modified))
            .child(heading("权限", permissions, Border::Permissions, Column::Permissions))
            .child(heading("用户/用户组", owner, Border::Owner, Column::Owner))
    }

    /// The text of a heading, with an arrow if the list is sorted by it.
    fn render_title(
        &self,
        text: &'static str,
        column: Column,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let order = self.order.filter(|order| order.column == column);
        let arrow = order.map(|order| {
            let icon = if order.is_descending { IconName::ChevronDown } else { IconName::ChevronUp };
            Icon::new(icon).size(dp(12.)).flex_none()
        });
        h_flex()
            .id(("column-title", column as usize))
            .size_full()
            .gap_1()
            .overflow_hidden()
            .whitespace_nowrap()
            .cursor_pointer()
            .hover(|title| title.text_color(cx.theme().foreground))
            .when(order.is_some(), |title| title.text_color(cx.theme().foreground))
            .map(|title| match column {
                // On the left, so that the text stays above the numbers.
                Column::Size => title.justify_end().children(arrow).child(text),
                _ => title.child(text).children(arrow),
            })
            .on_click(cx.listener(move |this, _, _, cx| this.sort_by(column, cx)))
    }

    fn render_border(&self, border: Border, cx: &Context<Self>) -> impl IntoElement + use<> {
        let is_dragged = self.dragging.as_ref().is_some_and(|start| start.border == border);
        let view = cx.entity_id();
        h_flex()
            .id(("column-border", border as usize))
            .group("column-border")
            .absolute()
            .top_0()
            .bottom_0()
            .left(px(-GAP))
            .w(px(GAP))
            .justify_center()
            .occlude()
            .cursor_col_resize()
            .child(
                div()
                    .w(px(1.))
                    .h(dp(12.))
                    .bg(if is_dragged { cx.theme().ring } else { cx.theme().border })
                    .group_hover("column-border", |line| line.bg(cx.theme().ring).h_full()),
            )
            .tooltip(|window, cx| Tooltip::new("拖动调整列宽，双击恢复默认").build(window, cx))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    if event.click_count == 2 {
                        this.dragging = None;
                        this.layout.update(cx, |layout, cx| {
                            layout.set_file_columns(FileColumns::default(), cx);
                        });
                        this.save_columns(window, cx);
                        return;
                    }
                    let columns = this.layout.read(cx).file_columns;
                    this.dragging = Some(DragStart { border, x: event.position.x, columns });
                    cx.notify();
                }),
            )
            .on_drag(DraggedBorder(view), |border, _, _, cx| {
                cx.stop_propagation();
                cx.new(|_| border.clone())
            })
            .on_drag_move(cx.listener(move |this, event: &DragMoveEvent<DraggedBorder>, _, cx| {
                // All lines hear of it, and those of other tabs.
                let is_ours = event.drag(cx).0 == view
                    && this.dragging.as_ref().is_some_and(|start| start.border == border);
                if is_ours {
                    this.drag_border(event.event.position.x, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.drop_border(window, cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.drop_border(window, cx)),
            )
    }
}

/// A cell of a fixed width.
pub(super) fn cell(width: u16) -> gpui_kit::Div {
    div().flex_none().w(dp(width.into())).truncate()
}

pub(super) fn columns() -> gpui_kit::Div {
    h_flex().w_full().overflow_hidden().px(px(GAP)).gap(px(GAP))
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: FileColumns = FileColumns { size: 70, modified: 120, permissions: 80, owner: 100 };

    fn widths(border: Border, delta: i32, room: i32) -> (u16, u16, u16, u16) {
        let columns = dragged(START, border, delta, room);
        (columns.size, columns.modified, columns.permissions, columns.owner)
    }

    #[test]
    fn a_line_moves_between_its_neighbors_only() {
        assert_eq!(widths(Border::Size, -30, 500), (100, 120, 80, 100));
        assert_eq!(widths(Border::Modified, 30, 500), (100, 90, 80, 100));
        assert_eq!(widths(Border::Permissions, -30, 500), (70, 90, 110, 100));
        assert_eq!(widths(Border::Owner, 30, 500), (70, 120, 110, 70));
    }

    #[test]
    fn no_column_disappears() {
        assert_eq!(widths(Border::Size, 900, 500), (40, 120, 80, 100));
        assert_eq!(widths(Border::Size, -900, 50), (120, 120, 80, 100));
        assert_eq!(widths(Border::Size, -900, -50), (70, 120, 80, 100));
        assert_eq!(widths(Border::Modified, 900, 500), (150, 40, 80, 100));
        assert_eq!(widths(Border::Permissions, -900, 500), (70, 40, 160, 100));
        assert_eq!(widths(Border::Owner, 900, 500), (70, 120, 140, 40));
    }
}
