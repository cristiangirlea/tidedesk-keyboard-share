//! A kernel keyboard and mouse for the login-screen service. Unlike the desktop
//! portal it needs no signed-in session, so input reaches the login screen too.
use super::keycode;
use crate::{Input, Mode, Output};
use anyhow::{Context, Result, ensure};
use std::{fs::File, io::Write, os::fd::AsRawFd};

const EV_SYN: u16 = 0;
const EV_KEY: u16 = 1;
const EV_REL: u16 = 2;
const SYN_REPORT: u16 = 0;
const REL_X: u16 = 0;
const REL_Y: u16 = 1;
const REL_WHEEL: u16 = 8;
const REL_WHEEL_HI_RES: u16 = 11;
const BTN_LEFT: u16 = 0x110;
const BUS_VIRTUAL: u16 = 6;

// ioctl numbers from <linux/uinput.h>: _IO('U', n) and _IOW('U', n, size).
const fn iow(nr: u64, size: u64) -> u64 {
    (1 << 30) | (size << 16) | (0x55 << 8) | nr
}
const UI_DEV_CREATE: u64 = 0x5501;
const UI_DEV_DESTROY: u64 = 0x5502;
const UI_DEV_SETUP: u64 = iow(3, size_of::<libc::uinput_setup>() as u64);
const UI_SET_EVBIT: u64 = iow(100, 4);
const UI_SET_KEYBIT: u64 = iow(101, 4);
const UI_SET_RELBIT: u64 = iow(102, 4);

/// The evdev events, each `(type, code, value)`, that one input becomes.
/// `wheel` keeps the part of a wheel turn too small for a whole notch.
pub fn events(input: Input, wheel: &mut i32) -> Vec<(u16, u16, i32)> {
    let mut out = match input {
        Input::Key(scan, down) => match keycode(scan) {
            Some(key) => vec![(EV_KEY, key as u16, i32::from(down))],
            None => Vec::new(),
        },
        Input::Button(b, down) if b < 3 => {
            vec![(EV_KEY, BTN_LEFT + u16::from(b), i32::from(down))]
        }
        Input::Move(x, y) => [(REL_X, x), (REL_Y, y)]
            .into_iter()
            .filter(|&(_, d)| d != 0)
            .map(|(axis, d)| (EV_REL, axis, i32::from(d)))
            .collect(),
        // A wheel delta of 120 is one notch away from the user, which evdev counts as +1.
        Input::Wheel(delta) => {
            *wheel += i32::from(delta);
            let notches = *wheel / 120;
            *wheel %= 120;
            let mut e = vec![(EV_REL, REL_WHEEL_HI_RES, i32::from(delta))];
            if notches != 0 {
                e.push((EV_REL, REL_WHEEL, notches));
            }
            e
        }
        _ => Vec::new(),
    };
    if !out.is_empty() {
        out.push((EV_SYN, SYN_REPORT, 0));
    }
    out
}

pub struct UinputOutput {
    device: File,
    mode: Mode,
    wheel: i32,
}

fn ioctl(fd: &File, request: u64, arg: libc::c_ulong) -> Result<()> {
    // SAFETY: each request takes an integer or a pointer to a live value of its size.
    let r = unsafe { libc::ioctl(fd.as_raw_fd(), request as _, arg) };
    ensure!(r >= 0, "uinput: {}", std::io::Error::last_os_error());
    Ok(())
}

impl UinputOutput {
    /// Creates a virtual keyboard, mouse or both. Needs write access to /dev/uinput.
    pub fn open(mode: Mode) -> Result<Self> {
        ensure!((1..=3).contains(&mode.0), "Select a keyboard or mouse");
        let device = std::fs::OpenOptions::new()
            .write(true)
            .open("/dev/uinput")
            .context("Opening /dev/uinput")?;
        ioctl(&device, UI_SET_EVBIT, EV_KEY.into())?;
        if mode.keys() {
            let mut keys: Vec<i32> = (1u16..=0x17f).filter_map(keycode).collect();
            keys.sort_unstable();
            keys.dedup();
            for key in keys {
                ioctl(&device, UI_SET_KEYBIT, key as _)?;
            }
        }
        if mode.mouse() {
            for b in 0..3 {
                ioctl(&device, UI_SET_KEYBIT, (BTN_LEFT + b).into())?;
            }
            ioctl(&device, UI_SET_EVBIT, EV_REL.into())?;
            for axis in [REL_X, REL_Y, REL_WHEEL, REL_WHEEL_HI_RES] {
                ioctl(&device, UI_SET_RELBIT, axis.into())?;
            }
        }
        // SAFETY: uinput_setup is plain data; all-zero is a valid value.
        let mut setup: libc::uinput_setup = unsafe { std::mem::zeroed() };
        setup.id = libc::input_id {
            bustype: BUS_VIRTUAL,
            vendor: 0x1d6b,
            product: 0x7473,
            version: 1,
        };
        for (slot, b) in setup.name.iter_mut().zip(b"TideDesk Keyboard Share") {
            *slot = *b as libc::c_char;
        }
        ioctl(&device, UI_DEV_SETUP, &setup as *const _ as libc::c_ulong)?;
        ioctl(&device, UI_DEV_CREATE, 0)?;
        Ok(Self {
            device,
            mode,
            wheel: 0,
        })
    }

    fn write(&mut self, events: &[(u16, u16, i32)]) -> Result<()> {
        let mut bytes = Vec::with_capacity(events.len() * size_of::<libc::input_event>());
        for &(type_, code, value) in events {
            // SAFETY: input_event is plain data; the kernel fills in the time.
            let mut e: libc::input_event = unsafe { std::mem::zeroed() };
            e.type_ = type_;
            e.code = code;
            e.value = value;
            // SAFETY: reading the bytes of a plain-data value.
            bytes.extend_from_slice(unsafe {
                std::slice::from_raw_parts(
                    (&e as *const libc::input_event).cast::<u8>(),
                    size_of::<libc::input_event>(),
                )
            });
        }
        self.device.write_all(&bytes)?;
        Ok(())
    }
}

impl Drop for UinputOutput {
    fn drop(&mut self) {
        let _ = ioctl(&self.device, UI_DEV_DESTROY, 0);
    }
}

impl Output for UinputOutput {
    fn apply(&mut self, input: Input) -> Result<()> {
        // The stream already refuses input outside the approved devices.
        if !input.allowed(self.mode) {
            return Ok(());
        }
        let events = events(input, &mut self.wheel);
        if events.is_empty() {
            return Ok(());
        }
        self.write(&events)
    }
    fn apply_moves(&mut self, moves: &[(i16, i16)]) -> Result<()> {
        let mut events = Vec::with_capacity(moves.len() * 3);
        for &(x, y) in moves {
            events.extend(self::events(Input::Move(x, y), &mut self.wheel));
        }
        if events.is_empty() {
            return Ok(());
        }
        self.write(&events)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_buttons_and_motion_become_evdev_reports() {
        let mut w = 0;
        assert_eq!(
            events(Input::Key(0x1e, true), &mut w),
            [(EV_KEY, 30, 1), (EV_SYN, SYN_REPORT, 0)]
        );
        // Extended keys: right Ctrl and the arrow keys.
        assert_eq!(events(Input::Key(0x11d, false), &mut w)[0], (EV_KEY, 97, 0));
        assert_eq!(events(Input::Key(0x148, true), &mut w)[0], (EV_KEY, 103, 1));
        assert!(events(Input::Key(0x1ff, true), &mut w).is_empty());
        assert_eq!(
            events(Input::Button(1, true), &mut w)[0],
            (EV_KEY, 0x111, 1)
        );
        assert_eq!(
            events(Input::Button(0, true), &mut w)[0],
            (EV_KEY, 0x110, 1)
        );
        assert_eq!(
            events(Input::Button(2, false), &mut w)[0],
            (EV_KEY, 0x112, 0)
        );
        assert!(events(Input::Button(3, true), &mut w).is_empty());
        assert_eq!(
            events(Input::Move(5, 0), &mut w),
            [(EV_REL, REL_X, 5), (EV_SYN, SYN_REPORT, 0)]
        );
        assert_eq!(
            events(Input::Move(-3, 7), &mut w)[..2],
            [(EV_REL, REL_X, -3), (EV_REL, REL_Y, 7)]
        );
        assert!(events(Input::Move(0, 0), &mut w).is_empty());
        assert!(events(Input::Idle, &mut w).is_empty());
    }

    #[test]
    fn wheel_sends_fine_steps_and_whole_notches() {
        let mut w = 0;
        assert_eq!(
            events(Input::Wheel(60), &mut w),
            [(EV_REL, REL_WHEEL_HI_RES, 60), (EV_SYN, SYN_REPORT, 0)]
        );
        assert_eq!(
            events(Input::Wheel(60), &mut w)[1],
            (EV_REL, REL_WHEEL, 1),
            "two half turns make a notch"
        );
        assert_eq!(
            events(Input::Wheel(-240), &mut w)[1],
            (EV_REL, REL_WHEEL, -2)
        );
        assert_eq!(w, 0);
    }

    #[test]
    fn ioctl_numbers_match_the_kernel_header() {
        assert_eq!(size_of::<libc::uinput_setup>(), 92);
        assert_eq!(UI_DEV_SETUP, 0x405c_5503);
        assert_eq!(UI_SET_EVBIT, 0x4004_5564);
        assert_eq!(UI_SET_KEYBIT, 0x4004_5565);
        assert_eq!(UI_SET_RELBIT, 0x4004_5566);
    }
}
