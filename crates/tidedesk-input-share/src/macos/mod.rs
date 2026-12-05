//! Native macOS receiver for an approved input stream.
mod keys;
/// Translate a Mac hardware key code into the wire protocol's PC set-1 scan code.
pub fn scan_code(key: u16) -> Option<u16> {
    use std::sync::LazyLock;
    static CODES: LazyLock<[Option<u16>; 128]> = LazyLock::new(|| {
        let mut codes = [None; 128];
        for scan in 1..=0x17f {
            if let Some(key) = keys::keycode(scan) {
                codes[key as usize] = Some(scan);
            }
        }
        codes
    });
    CODES.get(key as usize).copied().flatten()
}

use super::{Input, Output};
use anyhow::{Result, anyhow, ensure};
use core_graphics::{
    event::{CGEvent, CGEventTapLocation, CGEventType, CGMouseButton, EventField, ScrollEventUnit},
    event_source::{CGEventSource, CGEventSourceStateID},
};

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGPreflightPostEventAccess() -> bool;
    fn CGRequestPostEventAccess() -> bool;
}

pub struct MacOutput {
    source: CGEventSource,
    buttons: u8,
    wheel_remainder: i32,
}
impl MacOutput {
    /// Call after the user chooses to receive input.
    pub fn request_access() -> Result<()> {
        ensure!(
            unsafe { CGPreflightPostEventAccess() || CGRequestPostEventAccess() },
            "Allow TideDesk Keyboard Share in System Settings > Privacy & Security > Accessibility, then reconnect."
        );
        Ok(())
    }
    pub fn open() -> Result<Self> {
        Self::request_access()?;
        Ok(Self {
            source: CGEventSource::new(CGEventSourceStateID::HIDSystemState)
                .map_err(|()| anyhow!("macOS input source unavailable"))?,
            buttons: 0,
            wheel_remainder: 0,
        })
    }
    fn cursor(&self) -> Result<core_graphics::geometry::CGPoint> {
        CGEvent::new(self.source.clone())
            .map(|e| e.location())
            .map_err(|()| anyhow!("Cursor position unavailable"))
    }
}
impl Output for MacOutput {
    fn apply(&mut self, input: Input) -> Result<()> {
        use CGEventType::*;
        let event = match input {
            Input::Key(scan, down) => {
                let Some(key) = keys::keycode(scan) else {
                    return Ok(());
                };
                CGEvent::new_keyboard_event(self.source.clone(), key, down)
            }
            Input::Button(id, down) => {
                let (button, press, release) = match id {
                    0 => (CGMouseButton::Left, LeftMouseDown, LeftMouseUp),
                    1 => (CGMouseButton::Right, RightMouseDown, RightMouseUp),
                    2 => (CGMouseButton::Center, OtherMouseDown, OtherMouseUp),
                    _ => anyhow::bail!("Unknown mouse button"),
                };
                let event = CGEvent::new_mouse_event(
                    self.source.clone(),
                    if down { press } else { release },
                    self.cursor()?,
                    button,
                );
                if event.is_ok() {
                    if down {
                        self.buttons |= 1 << id;
                    } else {
                        self.buttons &= !(1 << id);
                    }
                }
                event
            }
            Input::Move(x, y) => {
                let (kind, button) = if self.buttons & 1 != 0 {
                    (LeftMouseDragged, CGMouseButton::Left)
                } else if self.buttons & 2 != 0 {
                    (RightMouseDragged, CGMouseButton::Right)
                } else if self.buttons & 4 != 0 {
                    (OtherMouseDragged, CGMouseButton::Center)
                } else {
                    (MouseMoved, CGMouseButton::Left)
                };
                let mut pos = self.cursor()?;
                pos.x += f64::from(x);
                pos.y += f64::from(y);
                CGEvent::new_mouse_event(self.source.clone(), kind, pos, button).inspect(|event| {
                    event.set_integer_value_field(EventField::MOUSE_EVENT_DELTA_X, i64::from(x));
                    event.set_integer_value_field(EventField::MOUSE_EVENT_DELTA_Y, i64::from(y));
                })
            }
            Input::Wheel(delta) => {
                self.wheel_remainder += i32::from(delta);
                let steps = self.wheel_remainder / 120;
                self.wheel_remainder %= 120;
                if steps == 0 {
                    return Ok(());
                }
                CGEvent::new_scroll_event(
                    self.source.clone(),
                    ScrollEventUnit::LINE,
                    1,
                    steps,
                    0,
                    0,
                )
            }
            Input::Idle | Input::Release | Input::Activate => return Ok(()),
        }
        .map_err(|()| anyhow!("macOS could not create the requested input event"))?;
        event.post(CGEventTapLocation::HID);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn right_shift_maps_both_ways() {
        let wire = Input::Key(0x136, true).encode();
        let Input::Key(scan, _) = Input::decode(wire, crate::Mode(1)).unwrap() else {
            panic!("not a key")
        };
        assert_eq!(keys::keycode(scan), Some(0x3C));
        assert_eq!(scan_code(0x3C), Some(0x36));
    }
}
