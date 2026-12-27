//! Mouse reports for programs that ask for them (vim, htop, tmux…).

use alacritty_terminal::term::TermMode;
use gpui_kit::{Modifiers, MouseButton};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseAction {
    Press(MouseButton),
    Release(MouseButton),
    Drag(MouseButton),
    Move,
    WheelUp,
    WheelDown,
}

const RELEASE_CODE: u8 = 3;
const MOTION_BIT: u8 = 32;
/// The legacy encoding cannot express cells beyond this one.
const LEGACY_LIMIT: usize = 222;

fn button_code(button: MouseButton) -> Option<u8> {
    match button {
        MouseButton::Left => Some(0),
        MouseButton::Middle => Some(1),
        MouseButton::Right => Some(2),
        MouseButton::Navigate(_) => None,
    }
}

/// `column` and `row` are zero-based viewport cells.
pub fn report(
    action: MouseAction,
    column: usize,
    row: usize,
    modifiers: Modifiers,
    mode: TermMode,
) -> Option<Vec<u8>> {
    let wanted = match action {
        MouseAction::Drag(_) => mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION),
        MouseAction::Move => mode.contains(TermMode::MOUSE_MOTION),
        _ => mode.intersects(TermMode::MOUSE_MODE),
    };
    if !wanted {
        return None;
    }
    let sgr = mode.contains(TermMode::SGR_MOUSE);
    let code = match action {
        MouseAction::Press(button) => button_code(button)?,
        MouseAction::Release(button) if sgr => button_code(button)?,
        MouseAction::Release(_) => RELEASE_CODE,
        MouseAction::Drag(button) => button_code(button)? + MOTION_BIT,
        MouseAction::Move => RELEASE_CODE + MOTION_BIT,
        MouseAction::WheelUp => 64,
        MouseAction::WheelDown => 65,
    } + u8::from(modifiers.alt) * 8
        + u8::from(modifiers.control) * 16;
    if sgr {
        let end = if matches!(action, MouseAction::Release(_)) { 'm' } else { 'M' };
        return Some(format!("\x1b[<{code};{};{}{end}", column + 1, row + 1).into_bytes());
    }
    if column > LEGACY_LIMIT || row > LEGACY_LIMIT {
        return None;
    }
    Some(vec![0x1b, b'[', b'M', 32 + code, 33 + column as u8, 33 + row as u8])
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: Modifiers = Modifiers {
        control: false, alt: false, shift: false, platform: false, function: false,
    };

    #[test]
    fn nothing_is_sent_unless_the_program_asked() {
        let press = MouseAction::Press(MouseButton::Left);
        assert_eq!(report(press, 0, 0, NONE, TermMode::NONE), None);
        assert_eq!(report(MouseAction::Move, 0, 0, NONE, TermMode::MOUSE_REPORT_CLICK), None);
    }

    #[test]
    fn sgr_reports_use_one_based_cells() {
        let mode = TermMode::MOUSE_REPORT_CLICK | TermMode::SGR_MOUSE;
        let press = report(MouseAction::Press(MouseButton::Left), 4, 9, NONE, mode);
        assert_eq!(press, Some(b"\x1b[<0;5;10M".to_vec()));
        let release = report(MouseAction::Release(MouseButton::Left), 4, 9, NONE, mode);
        assert_eq!(release, Some(b"\x1b[<0;5;10m".to_vec()));
        let wheel = report(MouseAction::WheelDown, 0, 0, NONE, mode);
        assert_eq!(wheel, Some(b"\x1b[<65;1;1M".to_vec()));
    }

    #[test]
    fn legacy_reports_drop_cells_they_cannot_express() {
        let mode = TermMode::MOUSE_REPORT_CLICK;
        let press = MouseAction::Press(MouseButton::Left);
        assert_eq!(report(press, 0, 0, NONE, mode), Some(b"\x1b[M !!".to_vec()));
        assert_eq!(report(press, 223, 0, NONE, mode), None);
    }
}
