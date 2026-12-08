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
    display::CGDisplay,
    event::{
        CGEvent, CGEventFlags, CGEventTapLocation, CGEventType, CGMouseButton, EventField,
        ScrollEventUnit,
    },
    event_source::{CGEventSource, CGEventSourceStateID},
};

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGPreflightPostEventAccess() -> bool;
    fn CGRequestPostEventAccess() -> bool;
}

// Mac modifier keys with their flag mask and device-dependent side bit (IOLLEvent.h).
const MODIFIERS: [(u16, u64); 8] = [
    (0x38, 0x0002_0002), // Shift
    (0x3C, 0x0002_0004), // RightShift
    (0x3B, 0x0004_0001), // Control
    (0x3E, 0x0004_2000), // RightControl
    (0x3A, 0x0008_0020), // Option
    (0x3D, 0x0008_0040), // RightOption
    (0x37, 0x0010_0008), // Command
    (0x36, 0x0010_0010), // RightCommand
];
const MODIFIER_BITS: u64 = 0x001E_207F;

/// The modifier keys this receiver holds down, as a bit per MODIFIERS entry.
#[derive(Default)]
struct Held(u8);
impl Held {
    fn key(&mut self, key: u16, down: bool) {
        if let Some(i) = MODIFIERS.iter().position(|&(k, _)| k == key) {
            if down {
                self.0 |= 1 << i;
            } else {
                self.0 &= !(1 << i);
            }
        }
    }
    /// The system state lags a posted key-up, so a stale Control would make a click secondary.
    fn flags(&self, flags: u64) -> u64 {
        MODIFIERS
            .iter()
            .enumerate()
            .filter(|&(i, _)| self.0 & 1 << i != 0)
            .fold(flags & !MODIFIER_BITS, |f, (_, &(_, bits))| f | bits)
    }
}

pub struct MacOutput {
    source: CGEventSource,
    buttons: u8,
    wheel_remainder: i32,
    held: Held,
}
const NO_ACCESS: &str = "Allow TideDesk Keyboard Share in System Settings > Privacy & Security > Device Control and Data Access (Accessibility on older Macs).";
impl MacOutput {
    /// Call after the user chooses to receive input. May show the macOS prompt.
    pub fn request_access() -> Result<()> {
        ensure!(
            unsafe { CGPreflightPostEventAccess() || CGRequestPostEventAccess() },
            "{NO_ACCESS}"
        );
        Ok(())
    }
    /// Checks without a prompt, so a retry loop does not ask again each time.
    pub fn open() -> Result<Self> {
        ensure!(unsafe { CGPreflightPostEventAccess() }, "{NO_ACCESS}");
        Ok(Self {
            source: CGEventSource::new(CGEventSourceStateID::HIDSystemState)
                .map_err(|()| anyhow!("macOS input source unavailable"))?,
            buttons: 0,
            wheel_remainder: 0,
            held: Held::default(),
        })
    }
    fn cursor(&self) -> Result<core_graphics::geometry::CGPoint> {
        CGEvent::new(self.source.clone())
            .map(|e| e.location())
            .map_err(|()| anyhow!("Cursor position unavailable"))
    }
}

/// A display as (left, top, width, height) in global points.
type Rect = (f64, f64, f64, f64);

fn displays() -> Vec<Rect> {
    CGDisplay::active_displays()
        .unwrap_or_default()
        .into_iter()
        .map(|id| {
            let b = CGDisplay::new(id).bounds();
            (b.origin.x, b.origin.y, b.size.width, b.size.height)
        })
        .collect()
}

fn inside(&(left, top, w, h): &Rect, (x, y): (f64, f64)) -> bool {
    (left..left + w).contains(&x) && (top..top + h).contains(&y)
}

/// macOS stops the cursor at an edge but keeps the overshoot in its location,
/// so moving back would first have to unwind it: a move that leaves every display
/// stays on the one it started from.
fn on_screen(from: (f64, f64), to: (f64, f64), displays: &[Rect]) -> (f64, f64) {
    // A display that went away between listing and measuring reads as empty.
    let real: Vec<Rect> = displays
        .iter()
        .copied()
        .filter(|r| r.2 >= 1.0 && r.3 >= 1.0)
        .collect();
    if real.iter().any(|r| inside(r, to)) {
        return to;
    }
    let clamp = |&(left, top, w, h): &Rect| {
        (
            to.0.clamp(left, left + w - 1.0),
            to.1.clamp(top, top + h - 1.0),
        )
    };
    let distance = |p: (f64, f64)| (p.0 - to.0).powi(2) + (p.1 - to.1).powi(2);
    match real.iter().find(|r| inside(r, from)) {
        Some(start) => clamp(start),
        None => real
            .iter()
            .map(clamp)
            .min_by(|a, b| distance(*a).total_cmp(&distance(*b)))
            .unwrap_or(to),
    }
}

impl Output for MacOutput {
    fn apply(&mut self, input: Input) -> Result<()> {
        if let Some(event) = self.event(input)? {
            event.post(CGEventTapLocation::HID);
        }
        Ok(())
    }
}
impl MacOutput {
    /// The event to post for `input`, with the modifiers this receiver holds.
    fn event(&mut self, input: Input) -> Result<Option<CGEvent>> {
        use CGEventType::*;
        let event = match input {
            Input::Key(scan, down) => {
                let Some(key) = keys::keycode(scan) else {
                    return Ok(None);
                };
                CGEvent::new_keyboard_event(self.source.clone(), key, down)
                    .inspect(|_| self.held.key(key, down))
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
                (pos.x, pos.y) = on_screen(
                    (pos.x, pos.y),
                    (pos.x + f64::from(x), pos.y + f64::from(y)),
                    &displays(),
                );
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
                    return Ok(None);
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
            Input::Idle | Input::Release | Input::Activate => return Ok(None),
        }
        .map_err(|()| anyhow!("macOS could not create the requested input event"))?;
        let flags = self.held.flags(event.get_flags().bits());
        event.set_flags(CGEventFlags::from_bits_retain(flags));
        Ok(Some(event))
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

    // A 1920x1080 main display with a shorter 1280x800 one to its right.
    const SCREENS: [Rect; 2] = [(0.0, 0.0, 1920.0, 1080.0), (1920.0, 0.0, 1280.0, 800.0)];
    // The main display with one to its left and one above it.
    const AROUND: [Rect; 3] = [
        (0.0, 0.0, 1920.0, 1080.0),
        (-1280.0, 0.0, 1280.0, 1024.0),
        (0.0, -1080.0, 1920.0, 1080.0),
    ];

    #[test]
    fn moves_past_an_edge_stop_at_it() {
        let main = &SCREENS[..1];
        assert_eq!(
            on_screen((1900.0, 720.0), (7325.5, 720.0), main),
            (1919.0, 720.0)
        );
        assert_eq!(on_screen((10.0, 10.0), (-40.0, -3.0), &SCREENS), (0.0, 0.0));
        assert_eq!(
            on_screen((500.0, 1000.0), (500.0, 1500.0), &SCREENS),
            (500.0, 1079.0)
        );
        assert_eq!(
            on_screen((1900.0, 720.0), (1919.5, 720.0), main),
            (1919.5, 720.0)
        );
    }

    #[test]
    fn moves_onto_another_display_are_kept() {
        assert_eq!(
            on_screen((1900.0, 400.0), (2000.5, 400.0), &SCREENS),
            (2000.5, 400.0)
        );
        assert_eq!(
            on_screen((2000.0, 400.0), (1000.0, 500.0), &SCREENS),
            (1000.0, 500.0)
        );
        assert_eq!(
            on_screen((10.0, 500.0), (-50.0, 500.0), &AROUND),
            (-50.0, 500.0)
        );
        assert_eq!(
            on_screen((100.0, 10.0), (100.0, -20.0), &AROUND),
            (100.0, -20.0)
        );
    }

    #[test]
    fn a_move_into_empty_space_stays_on_its_display() {
        // Beside the right display but below its bottom edge.
        assert_eq!(
            on_screen((1900.0, 810.0), (2000.0, 810.0), &SCREENS),
            (1919.0, 810.0)
        );
        assert_eq!(
            on_screen((3100.0, 100.0), (3500.0, 100.0), &SCREENS),
            (3199.0, 100.0)
        );
    }

    #[test]
    fn displays_left_of_and_above_main_have_negative_edges() {
        assert_eq!(
            on_screen((-1270.0, 500.0), (-1400.0, 500.0), &AROUND),
            (-1280.0, 500.0)
        );
        assert_eq!(
            on_screen((100.0, -1070.0), (100.0, -1200.0), &AROUND),
            (100.0, -1080.0)
        );
        assert_eq!(
            on_screen((-10.0, 1020.0), (-10.0, 1100.0), &AROUND),
            (-10.0, 1023.0)
        );
    }

    #[test]
    fn a_start_off_every_display_goes_to_the_nearest() {
        let main = &SCREENS[..1];
        assert_eq!(
            on_screen((7325.0, 720.0), (7225.0, 720.0), main),
            (1919.0, 720.0)
        );
    }

    #[test]
    fn empty_displays_are_skipped() {
        let gone = [(0.0, 0.0, 0.0, 0.0), SCREENS[0]];
        assert_eq!(
            on_screen((1900.0, 720.0), (2500.0, 720.0), &gone),
            (1919.0, 720.0)
        );
        assert_eq!(on_screen((5.0, 5.0), (-5.0, 9.0), &gone[..1]), (-5.0, 9.0));
        assert_eq!(on_screen((5.0, 5.0), (-5.0, 9.0), &[]), (-5.0, 9.0));
    }

    const STALE_CONTROL: u64 = 0x0004_0101;

    #[test]
    fn click_after_control_up_is_a_plain_click() {
        let mut held = Held::default();
        held.key(0x3B, true);
        held.key(0x3B, false);
        assert_eq!(held.flags(STALE_CONTROL), 0x0100);
    }

    #[test]
    fn held_modifiers_reach_the_click() {
        let mut held = Held::default();
        held.key(0x3B, true);
        held.key(0x3E, true);
        held.key(0x3B, false);
        held.key(0x37, true);
        assert_eq!(held.flags(STALE_CONTROL), 0x0014_2108);
        held.key(0x3E, false);
        held.key(0x37, false);
        assert_eq!(held.flags(u64::MAX) & MODIFIER_BITS, 0);
    }

    #[test]
    fn other_flags_are_kept() {
        let mut held = Held::default();
        held.key(0x3B, true);
        // Caps lock, stateless caps, non-coalesced, numeric pad and fn.
        assert_eq!(held.flags(0x00A1_0180), 0x00A5_0181);
    }

    fn output() -> MacOutput {
        MacOutput {
            source: CGEventSource::new(CGEventSourceStateID::Private).unwrap(),
            buttons: 0,
            wheel_remainder: 0,
            held: Held::default(),
        }
    }
    fn flags(out: &mut MacOutput, input: Input) -> u64 {
        out.event(input).unwrap().unwrap().get_flags().bits() & MODIFIER_BITS
    }

    #[test]
    fn posted_events_carry_the_held_modifiers() {
        let mut out = output();
        assert_eq!(flags(&mut out, Input::Key(0x1D, true)), 0x0004_0001);
        assert_eq!(flags(&mut out, Input::Button(0, true)), 0x0004_0001);
        assert_eq!(flags(&mut out, Input::Button(0, false)), 0x0004_0001);
        assert_eq!(flags(&mut out, Input::Key(0x1D, false)), 0);
        assert_eq!(flags(&mut out, Input::Button(0, true)), 0);
        assert_eq!(flags(&mut out, Input::Move(3, 4)), 0);
        assert_eq!(flags(&mut out, Input::Button(0, false)), 0);
    }

    // Posts a Control tap (needs Accessibility); a failure means no lag was seen, not a broken fix.
    #[test]
    #[ignore]
    fn system_state_lags_a_posted_control_up() {
        let source = CGEventSource::new(CGEventSourceStateID::HIDSystemState).unwrap();
        let post = |down| {
            CGEvent::new_keyboard_event(source.clone(), 0x3B, down)
                .unwrap()
                .post(CGEventTapLocation::HID)
        };
        post(true);
        std::thread::sleep(std::time::Duration::from_millis(30));
        post(false);
        let click = CGEvent::new_mouse_event(
            source.clone(),
            CGEventType::LeftMouseDown,
            core_graphics::geometry::CGPoint::new(0., 0.),
            CGMouseButton::Left,
        )
        .unwrap();
        assert!(click.get_flags().contains(CGEventFlags::CGEventFlagControl));
        let mut held = Held::default();
        held.key(0x3B, true);
        held.key(0x3B, false);
        let flags = CGEventFlags::from_bits_retain(held.flags(click.get_flags().bits()));
        assert!(!flags.contains(CGEventFlags::CGEventFlagControl));
    }

    #[test]
    fn modifier_table_matches_the_key_map_and_masks() {
        let all = MODIFIERS.iter().fold(0, |f, &(_, bits)| f | bits);
        assert_eq!(all, MODIFIER_BITS);
        for (scan, (key, _)) in [0x2a, 0x36, 0x1d, 0x11d, 0x38, 0x138, 0x15b, 0x15c]
            .into_iter()
            .zip(MODIFIERS)
        {
            assert_eq!(keys::keycode(scan), Some(key));
        }
    }
}
