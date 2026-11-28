//! Native Windows receiver for an approved input stream.
use crate::{Input, Output};
use anyhow::{Result, bail};
use std::mem::{size_of, zeroed};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

pub const INPUT_TAG: usize = 0x544b5334;
pub struct WindowsOutput;
impl Output for WindowsOutput {
    fn apply(&mut self, event: Input) -> Result<()> {
        unsafe {
            let mut input: INPUT = zeroed();
            match event {
                Input::Key(scan, down) => {
                    input.r#type = INPUT_KEYBOARD;
                    input.Anonymous.ki = KEYBDINPUT {
                        wScan: scan & 255,
                        dwFlags: KEYEVENTF_SCANCODE
                            | if scan > 255 { KEYEVENTF_EXTENDEDKEY } else { 0 }
                            | if down { 0 } else { KEYEVENTF_KEYUP },
                        ..zeroed()
                    };
                }
                Input::Move(x, y) => return self.apply_moves(&[(x, y)]),
                Input::Button(b, down) => {
                    input.r#type = INPUT_MOUSE;
                    input.Anonymous.mi.dwFlags = match (b, down) {
                        (0, true) => MOUSEEVENTF_LEFTDOWN,
                        (0, false) => MOUSEEVENTF_LEFTUP,
                        (1, true) => MOUSEEVENTF_RIGHTDOWN,
                        (1, false) => MOUSEEVENTF_RIGHTUP,
                        (2, true) => MOUSEEVENTF_MIDDLEDOWN,
                        (2, false) => MOUSEEVENTF_MIDDLEUP,
                        _ => bail!("Unknown mouse button"),
                    };
                }
                Input::Wheel(v) => {
                    input.r#type = INPUT_MOUSE;
                    input.Anonymous.mi = MOUSEINPUT {
                        dwFlags: MOUSEEVENTF_WHEEL,
                        mouseData: v as i32 as u32,
                        ..zeroed()
                    };
                }
                _ => return Ok(()),
            }
            match input.r#type {
                INPUT_KEYBOARD => input.Anonymous.ki.dwExtraInfo = INPUT_TAG,
                INPUT_MOUSE => input.Anonymous.mi.dwExtraInfo = INPUT_TAG,
                _ => {}
            }
            if SendInput(1, &input, size_of::<INPUT>() as i32) != 1 {
                bail!(
                    "Windows could not deliver input. Choose a regular desktop app on the receiver."
                )
            }
            Ok(())
        }
    }
    fn apply_moves(&mut self, movements: &[(i16, i16)]) -> Result<()> {
        // Keep every individual delta for Windows pointer acceleration.
        let mut reports: [INPUT; super::BATCH] = unsafe { zeroed() };
        for chunk in movements.chunks(reports.len()) {
            for (report, &(x, y)) in reports.iter_mut().zip(chunk) {
                report.r#type = INPUT_MOUSE;
                report.Anonymous.mi = MOUSEINPUT {
                    dx: i32::from(x),
                    dy: i32::from(y),
                    dwFlags: MOUSEEVENTF_MOVE,
                    dwExtraInfo: INPUT_TAG,
                    ..unsafe { zeroed() }
                };
            }
            let count = chunk.len() as u32;
            let delivered =
                unsafe { SendInput(count, reports.as_ptr(), size_of::<INPUT>() as i32) };
            if delivered != count {
                bail!("Windows delivered {delivered} of {count} mouse movements");
            }
        }
        Ok(())
    }
}
