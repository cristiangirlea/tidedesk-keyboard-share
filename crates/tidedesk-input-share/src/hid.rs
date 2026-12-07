//! USB HID keyboard and relative mouse report encoder for a receiver backend.
//! The sink receives a complete report including the report ID. An OS device
//! transport must also release held input when its client handle closes.
use crate::{Input, Mode, Output};
use anyhow::Result;
use std::collections::BTreeSet;

pub const KEYBOARD: u8 = 1;
pub const MOUSE: u8 = 2;

/// Keyboard has modifiers, a reserved byte and six usages. Mouse has three
/// buttons, signed 16-bit X/Y deltas and a signed 16-bit detent count.
pub const REPORT_DESCRIPTOR: &[u8] = &[
    0x05, 1, 0x09, 6, 0xa1, 1, 0x85, KEYBOARD, 0x05, 7, 0x19, 0xe0, 0x29, 0xe7, 0x15, 0, 0x25, 1,
    0x75, 1, 0x95, 8, 0x81, 2, 0x75, 8, 0x95, 1, 0x81, 1, 0x19, 0, 0x29, 0x73, 0x15, 0, 0x25, 0x73,
    0x75, 8, 0x95, 6, 0x81, 0, 0xc0, 0x05, 1, 0x09, 2, 0xa1, 1, 0x85, MOUSE, 0x09, 1, 0xa1, 0,
    0x05, 9, 0x19, 1, 0x29, 3, 0x15, 0, 0x25, 1, 0x75, 1, 0x95, 3, 0x81, 2, 0x75, 5, 0x95, 1, 0x81,
    1, 0x05, 1, 0x09, 0x30, 0x09, 0x31, 0x09, 0x38, 0x16, 0, 0x80, 0x26, 0xff, 0x7f, 0x75, 16,
    0x95, 3, 0x81, 6, 0xc0, 0xc0,
];

// PC/AT set 1 make codes to USB Keyboard/Keypad usages, indexed by scan
// code. Modifier and extended codes are handled separately.
fn usage(scan: u16) -> Option<u8> {
    const BASE: &[u8] = &[
        0, 41, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 45, 46, 42, 43, 20, 26, 8, 21, 23, 28, 24,
        12, 18, 19, 47, 48, 40, 224, 4, 22, 7, 9, 10, 11, 13, 14, 15, 51, 52, 53, 225, 49, 29, 27,
        6, 25, 5, 17, 16, 54, 55, 56, 229, 85, 226, 44, 57, 58, 59, 60, 61, 62, 63, 64, 65, 66, 67,
        83, 71, 95, 96, 97, 86, 92, 93, 94, 87, 89, 90, 91, 98, 99, 0, 0, 100, 68, 69,
    ];
    let code = match scan {
        0x11c => 88,
        0x11d => 228,
        0x135 => 84,
        0x137 => 70,
        0x138 => 230,
        0x147 => 74,
        0x148 => 82,
        0x149 => 75,
        0x14b => 80,
        0x14d => 79,
        0x14f => 77,
        0x150 => 81,
        0x151 => 78,
        0x152 => 73,
        0x153 => 76,
        0x15b => 227,
        0x15c => 231,
        0x15d => 101,
        _ => *BASE.get(usize::from(scan))?,
    };
    (code != 0).then_some(code)
}

pub struct HidOutput<F: FnMut(&[u8]) -> Result<()>> {
    sink: F,
    mode: Mode,
    keys: BTreeSet<u8>,
    modifiers: u8,
    buttons: u8,
    wheel: i32,
}

impl<F: FnMut(&[u8]) -> Result<()>> HidOutput<F> {
    pub fn new(mode: Mode, sink: F) -> Self {
        Self {
            sink,
            mode,
            keys: BTreeSet::new(),
            modifiers: 0,
            buttons: 0,
            wheel: 0,
        }
    }

    fn keyboard(&mut self) -> Result<()> {
        let mut r = [0; 9];
        r[0] = KEYBOARD;
        r[1] = self.modifiers;
        if self.keys.len() > 6 {
            r[3..].fill(1); // HID ErrorRollOver, recover as soon as six keys remain.
        } else {
            for (slot, key) in r[3..].iter_mut().zip(&self.keys) {
                *slot = *key;
            }
        }
        (self.sink)(&r)
    }

    fn mouse(&mut self, x: i16, y: i16, wheel: i16) -> Result<()> {
        let [xl, xh] = x.to_le_bytes();
        let [yl, yh] = y.to_le_bytes();
        let [wl, wh] = wheel.to_le_bytes();
        (self.sink)(&[MOUSE, self.buttons, xl, xh, yl, yh, wl, wh])
    }

    pub fn release(&mut self) -> Result<()> {
        self.keys.clear();
        self.modifiers = 0;
        self.buttons = 0;
        self.wheel = 0;
        let keyboard = if self.mode.keys() {
            self.keyboard()
        } else {
            Ok(())
        };
        let mouse = if self.mode.mouse() {
            self.mouse(0, 0, 0)
        } else {
            Ok(())
        };
        keyboard.and(mouse)
    }
}

impl<F: FnMut(&[u8]) -> Result<()>> Output for HidOutput<F> {
    fn route_changed(&mut self, active: bool) {
        if !active {
            let _ = self.release();
        }
    }

    fn apply(&mut self, event: Input) -> Result<()> {
        match event {
            Input::Key(scan, down) if self.mode.keys() => {
                let Some(key) = usage(scan) else {
                    return Ok(());
                };
                if (224..=231).contains(&key) {
                    let mask = 1 << (key - 224);
                    if down {
                        self.modifiers |= mask;
                    } else {
                        self.modifiers &= !mask;
                    }
                } else if down {
                    self.keys.insert(key);
                } else {
                    self.keys.remove(&key);
                }
                self.keyboard()
            }
            Input::Move(x, y) if self.mode.mouse() => self.mouse(x, y, 0),
            Input::Button(b, down) if self.mode.mouse() && b < 3 => {
                if down {
                    self.buttons |= 1 << b;
                } else {
                    self.buttons &= !(1 << b);
                }
                self.mouse(0, 0, 0)
            }
            Input::Wheel(delta) if self.mode.mouse() => {
                self.wheel += i32::from(delta);
                let detents = (self.wheel / 120) as i16;
                self.wheel %= 120;
                if detents != 0 {
                    self.mouse(0, 0, detents)
                } else {
                    Ok(())
                }
            }
            Input::Release => self.release(),
            _ => Ok(()),
        }
    }
}

impl<F: FnMut(&[u8]) -> Result<()>> Drop for HidOutput<F> {
    fn drop(&mut self) {
        let _ = self.release();
    }
}

/// Gate receiver output on the host switching the route to this device.
pub struct Switched<T: Output> {
    device: T,
    active: bool,
}
impl<T: Output> Switched<T> {
    pub fn new(device: T) -> Self {
        Self {
            device,
            active: false,
        }
    }
}
impl<T: Output> Output for Switched<T> {
    fn route_changed(&mut self, active: bool) {
        self.active = active;
        self.device.route_changed(active)
    }
    fn apply(&mut self, e: Input) -> Result<()> {
        if self.active {
            self.device.apply(e)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn right_shift_from_the_wire_is_right_shift() {
        let wire = Input::Key(0x136, true).encode();
        let Input::Key(scan, _) = Input::decode(wire, Mode(1)).unwrap() else {
            panic!("not a key")
        };
        assert_eq!(usage(scan), Some(229));
        assert_eq!(usage(0x2a), Some(225));
    }
    #[test]
    fn typing_space_modifiers_and_returning_local() {
        let mut reports = Vec::new();
        let mut hid = HidOutput::new(Mode(3), |r| {
            reports.push(r.to_vec());
            Ok(())
        });
        for input in [
            Input::Key(0x2a, true),
            Input::Key(0x1e, true),
            Input::Key(0x1e, false),
            Input::Key(0x2a, false),
            Input::Key(0x39, true),
            Input::Button(0, true),
            Input::Move(-125, 600),
            Input::Release,
        ] {
            hid.apply(input).unwrap();
        }
        drop(hid);
        assert_eq!(reports[1], [1, 2, 0, 4, 0, 0, 0, 0, 0]);
        assert_eq!(reports[4], [1, 0, 0, 44, 0, 0, 0, 0, 0]);
        assert_eq!(reports[6], [2, 1, 131, 255, 88, 2, 0, 0]);
        assert_eq!(reports[7], [1, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(reports[8], [2, 0, 0, 0, 0, 0, 0, 0]);
    }
    #[test]
    fn mouse_only_and_disconnect_with_button_held() {
        let mut reports = Vec::new();
        {
            let mut hid = HidOutput::new(Mode(2), |r| {
                reports.push(r.to_vec());
                Ok(())
            });
            hid.apply(Input::Key(0x1e, true)).unwrap();
            hid.apply(Input::Button(1, true)).unwrap();
            for _ in 0..2 {
                hid.apply(Input::Wheel(-60)).unwrap();
            }
        }
        assert_eq!(
            reports,
            [
                [2, 2, 0, 0, 0, 0, 0, 0],
                [2, 2, 0, 0, 0, 0, 255, 255],
                [2, 0, 0, 0, 0, 0, 0, 0]
            ]
        );
    }
}
