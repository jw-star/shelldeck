//! Turns the grid into text, boxes and a cursor.

use super::*;

pub(super) fn palette(cx: &App) -> &'static Palette {
    &crate::themes::current(cx).terminal
}

pub(super) struct Face {
    family: SharedString,
    pub size: Pixels,
}

impl Face {
    pub fn current(cx: &App) -> Self {
        let size = preferences::current(cx).font_size;
        Self { family: preferences::font(cx).clone(), size: px(size.into()) }
    }

    pub fn font(&self, bold: bool, italic: bool) -> Font {
        Font {
            fallbacks: Some(FontFallbacks::from_fonts(CJK_FALLBACKS.map(String::from).to_vec())),
            weight: if bold { FontWeight::BOLD } else { FontWeight::NORMAL },
            style: if italic { FontStyle::Italic } else { FontStyle::Normal },
            ..font(self.family.clone())
        }
    }
}

pub fn to_hsla(color: Rgb) -> Hsla {
    Rgba {
        r: f32::from(color.r) / 255.,
        g: f32::from(color.g) / 255.,
        b: f32::from(color.b) / 255.,
        a: 1.,
    }
    .into()
}

pub(super) fn cell_bounds(
    origin: Bounds<Pixels>,
    metrics: Metrics,
    column: usize,
    row: usize,
    cells: usize,
) -> Bounds<Pixels> {
    Bounds::new(
        origin.origin + point(metrics.cell_width * column as f32, metrics.line_height * row as f32),
        size(metrics.cell_width * cells as f32, metrics.line_height),
    )
}

pub(super) struct Painted {
    metrics: Metrics,
    frame: Frame,
    text: Vec<(Point<Pixels>, ShapedLine)>,
    preedit: Option<(Bounds<Pixels>, ShapedLine)>,
}

pub(super) fn shape(
    text: &str,
    style: TextStyle,
    face: &Face,
    cell_width: Option<Pixels>,
    window: &Window,
) -> ShapedLine {
    let color = to_hsla(style.color);
    let run = TextRun {
        len: text.len(),
        font: face.font(style.bold, style.italic),
        color,
        background_color: None,
        underline: (style.underline != Underline::None).then(|| UnderlineStyle {
            thickness: px(1.),
            color: Some(color),
            wavy: style.underline == Underline::Wavy,
        }),
        strikethrough: style
            .strikeout
            .then(|| StrikethroughStyle { thickness: px(1.), color: Some(color) }),
    };
    window
        .text_system()
        .shape_line(SharedString::from(text.to_owned()), face.size, &[run], cell_width)
}

pub(super) fn prepare(view: &Entity<TerminalView>, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) -> Painted {
    let palette = palette(cx);
    let (metrics, matches) =
        view.update(cx, |view, cx| (view.fit(bounds, window, cx), view.visible_matches()));
    let view = view.read(cx);
    let focused = view.focus_handle.is_focused(window) && window.is_window_active();
    let frame = Frame::new(&view.model, palette, focused && view.preedit.is_empty(), &matches);
    let face = Face::current(cx);
    let text = frame
        .segments
        .iter()
        .map(|segment| {
            let cell = cell_bounds(bounds, metrics, segment.column, segment.row, segment.cells);
            let batched = segment.text.is_ascii();
            let line = shape(
                &segment.text,
                segment.style,
                &face,
                batched.then_some(metrics.cell_width),
                window,
            );
            // Fallback glyphs are narrower than their two cells: center them.
            let slack = if batched { px(0.) } else { (cell.size.width - line.width()).max(px(0.)) };
            (cell.origin + point(slack / 2., px(0.)), line)
        })
        .collect();
    let preedit = (!view.preedit.is_empty())
        .then(|| {
            let (column, row) = view.model.cursor_cell()?;
            let style = TextStyle {
                color: palette.foreground,
                bold: false,
                italic: false,
                underline: Underline::Straight,
                strikeout: false,
            };
            let line = shape(&view.preedit, style, &face, None, window);
            let mut area = cell_bounds(bounds, metrics, column, row, 1);
            area.size.width = line.width();
            // Near the right edge, slide left rather than run off the grid.
            area.origin.x = area.origin.x.min(bounds.right() - line.width()).max(bounds.left());
            Some((area, line))
        })
        .flatten();
    Painted { metrics, frame, text, preedit }
}

pub(super) fn paint(
    view: &Entity<TerminalView>,
    bounds: Bounds<Pixels>,
    painted: Painted,
    window: &mut Window,
    cx: &mut App,
) {
    let Painted { metrics, frame, text, preedit } = painted;
    let focus_handle = view.read(cx).focus_handle.clone();
    let focused = focus_handle.is_focused(window) && window.is_window_active();
    window.handle_input(&focus_handle, ElementInputHandler::new(bounds, view.clone()), cx);

    for area in &frame.fills {
        let cells = cell_bounds(bounds, metrics, area.column, area.row, area.cells);
        // Snapped edges keep neighboring fills free of hairline seams.
        let left = window.pixel_snap(cells.left());
        let right = window.pixel_snap(cells.right());
        let snapped = Bounds::from_corners(point(left, cells.top()), point(right, cells.bottom()));
        window.paint_quad(fill(snapped, to_hsla(area.color)));
    }
    if preedit.is_none()
        && let Some(cursor) = frame.cursor
    {
        paint_cursor(cursor, bounds, metrics, focused, window);
    }
    for (origin, line) in text {
        // A glyph that cannot be rasterized leaves a gap, not a dead terminal.
        let _ = line.paint(origin, metrics.line_height, TextAlign::Left, None, window, cx);
    }
    if let Some((area, line)) = preedit {
        window.paint_quad(fill(area, to_hsla(palette(cx).selection)));
        let _ = line.paint(area.origin, metrics.line_height, TextAlign::Left, None, window, cx);
    }
    listen_to_drags(view, window);
}

fn paint_cursor(
    cursor: Cursor,
    bounds: Bounds<Pixels>,
    metrics: Metrics,
    focused: bool,
    window: &mut Window,
) {
    let cell = cell_bounds(bounds, metrics, cursor.column, cursor.row, cursor.cells);
    let color = to_hsla(cursor.color);
    if !focused {
        window.paint_quad(outline(cell, color, gpui_kit::BorderStyle::Solid));
        return;
    }
    let area = match cursor.shape {
        CursorShape::Beam => Bounds::new(cell.origin, size(px(2.), cell.size.height)),
        CursorShape::Underline => Bounds::new(
            point(cell.left(), cell.bottom() - px(2.)),
            size(cell.size.width, px(2.)),
        ),
        CursorShape::HollowBlock => {
            window.paint_quad(outline(cell, color, gpui_kit::BorderStyle::Solid));
            return;
        }
        CursorShape::Hidden => return,
        CursorShape::Block => cell,
    };
    window.paint_quad(fill(area, color));
}

/// Window-level, because a drag keeps going outside the element.
fn listen_to_drags(view: &Entity<TerminalView>, window: &mut Window) {
    let on_move = view.downgrade();
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
        if phase.bubble() {
            // The view can be gone while its last frame is still on screen.
            let _ = on_move.update(cx, |view, cx| view.on_mouse_move(event, window, cx));
        }
    });
    let on_up = view.downgrade();
    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
        if phase.bubble() {
            let _ = on_up.update(cx, |view, cx| view.on_mouse_up(event, window, cx));
        }
    });
}
