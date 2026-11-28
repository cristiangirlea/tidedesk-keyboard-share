use super::*;
use anyhow::{Context, ensure};
use std::{fs, io::Write, path::PathBuf};

pub(super) const NAV: i32 = 117;
pub(super) const COMPUTER: i32 = 118;
pub(super) const SHORTCUT: i32 = 119;
pub(super) const KEYS: i32 = 120;
pub(super) const POINTER: i32 = 121;
pub(super) const SAVE: i32 = 122;
pub(super) const FORGET: i32 = 123;
pub(super) const LAYOUT: &[(i32, i32, i32, i32, i32)] = &[
    (COMPUTER, 248, 206, 285, 180),
    (SHORTCUT, 545, 206, 152, 220),
    (KEYS, 248, 261, 145, 32),
    (POINTER, 420, 261, 145, 32),
    (SAVE, 248, 326, 136, 36),
    (FORGET, 398, 326, 145, 36),
];

pub(super) unsafe fn controls(w: HWND, font: HFONT, button: &impl Fn(i32, &str, u32) -> HWND) {
    unsafe {
        MoveWindow(button(NAV, "Settings", 0), 12, 166, 171, 39, 0);
        for id in [COMPUTER, SHORTCUT] {
            control(
                w,
                id,
                "COMBOBOX",
                "",
                0,
                0,
                1,
                1,
                WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST as u32,
                font,
            );
        }
        for digit in 1..=9 {
            SendDlgItemMessageW(
                w,
                SHORTCUT,
                CB_ADDSTRING,
                0,
                wide(&format!("Ctrl+Alt+{digit}")).as_ptr() as isize,
            );
        }
        button(KEYS, "Keyboard", BS_AUTOCHECKBOX as u32);
        button(POINTER, "Mouse", BS_AUTOCHECKBOX as u32);
        button(SAVE, "Save settings", 0);
        button(FORGET, "Forget", 0);
    }
}

fn directory() -> Result<PathBuf> {
    Ok(PathBuf::from(
        std::env::var_os("LOCALAPPDATA").context("Local settings directory unavailable")?,
    )
    .join("TideDesk Keyboard Share")
    .join("Computers"))
}
fn file(name: &str) -> Result<PathBuf> {
    let key: String = name.bytes().map(|c| format!("{c:02x}")).collect();
    ensure!(!key.is_empty() && key.len() < 240, "Invalid computer name");
    Ok(directory()?.join(format!("{key}.profile")))
}
fn read(name: &str) -> Option<(usize, Mode)> {
    let data = fs::read_to_string(file(name).ok()?).ok()?;
    let mut lines = data.lines();
    if lines.next()? != name {
        return None;
    }
    let digit = lines.next()?.parse().ok()?;
    let mode = lines.next()?.parse().ok()?;
    ((1..=9).contains(&digit) && mode <= 3).then_some((digit, Mode(mode)))
}
impl App {
    pub(super) fn switch_digit(&mut self, digit: usize) -> bool {
        if let Some(i) = self
            .slots
            .iter()
            .position(|d| d.as_ref().is_some_and(|d| d.digit == digit))
        {
            self.switch(i);
            true
        } else {
            false
        }
    }
    fn bind_digit(&mut self, i: usize, digit: usize) -> Result<()> {
        let old = self.slots[i].as_ref().unwrap().digit;
        if old == digit {
            return Ok(());
        }
        ensure!(
            !self.slots.iter().flatten().any(|d| d.digit == digit)
                && self.joining != Some(digit - 1),
            "Shortcut already in use"
        );
        unsafe {
            ensure!(
                RegisterHotKey(
                    self.hwnd,
                    digit as i32,
                    MOD_CONTROL | MOD_ALT | MOD_NOREPEAT,
                    0x30 + digit as u32
                ) != 0,
                "Shortcut already in use"
            );
            UnregisterHotKey(self.hwnd, old as i32);
        }
        self.slots[i].as_mut().unwrap().digit = digit;
        Ok(())
    }
    pub(super) fn restore_profile(&mut self, i: usize) {
        let d = self.slots[i].as_mut().unwrap();
        if let Some((digit, mode)) = read(&d.name) {
            d.mode = Mode(mode.0 & d.approved.0);
            // A shortcut claimed by another app leaves the reserved session shortcut in place.
            let _ = self.bind_digit(i, digit);
        }
    }
    pub(super) fn load_settings(&mut self) {
        let mut names: Vec<_> = self
            .slots
            .iter()
            .flatten()
            .map(|d| d.name.clone())
            .collect();
        if let Ok(dir) = directory().and_then(|p| Ok(fs::read_dir(p)?)) {
            for entry in dir.flatten() {
                if entry.path().extension().is_some_and(|e| e == "profile")
                    && let Ok(s) = fs::read_to_string(entry.path())
                    && let Some(name) = s.lines().next()
                    && read(name).is_some()
                {
                    names.push(name.to_owned())
                }
            }
        }
        names.sort();
        names.dedup();
        unsafe {
            SendDlgItemMessageW(self.hwnd, COMPUTER, CB_RESETCONTENT, 0, 0);
            for name in &names {
                SendDlgItemMessageW(
                    self.hwnd,
                    COMPUTER,
                    CB_ADDSTRING,
                    0,
                    wide(name).as_ptr() as isize,
                );
            }
            SendDlgItemMessageW(self.hwnd, COMPUTER, CB_SETCURSEL, 0, 0);
        }
        self.profile_names = names;
        self.show_profile();
    }
    fn profile(&self) -> Option<&String> {
        self.profile_names
            .get(unsafe { SendDlgItemMessageW(self.hwnd, COMPUTER, CB_GETCURSEL, 0, 0) } as usize)
    }
    pub(super) fn show_profile(&self) {
        let name = self.profile();
        let live = name.and_then(|n| self.slots.iter().flatten().find(|d| &d.name == n));
        let saved = name.and_then(|n| read(n));
        let (digit, mode) = live
            .map(|d| (d.digit, d.mode))
            .or(saved)
            .unwrap_or((1, Mode(0)));
        self.enabled(SAVE, name.is_some());
        self.enabled(FORGET, saved.is_some());
        for (id, flag) in [(KEYS, 1), (POINTER, 2)] {
            self.enabled(
                id,
                name.is_some() && live.is_none_or(|d| d.approved.0 & flag != 0),
            );
            unsafe {
                SendDlgItemMessageW(self.hwnd, id, BM_SETCHECK, (mode.0 & flag != 0) as usize, 0);
            }
        }
        unsafe {
            SendDlgItemMessageW(self.hwnd, SHORTCUT, CB_SETCURSEL, digit - 1, 0);
        }
        self.text(STATUS,if name.is_none(){"Pair a computer to configure its shortcut and input devices."}else{"The shortcut switches the checked devices. Unchecked devices stay on this PC. F12 returns control here."});
    }
    pub(super) fn change_profile(&mut self, id: i32) -> Result<()> {
        let name = self.profile().cloned().context("Select a computer")?;
        let path = file(&name)?;
        let slot = self
            .slots
            .iter()
            .position(|d| d.as_ref().is_some_and(|d| d.name == name));
        if id == FORGET {
            fs::remove_file(path)?;
            if let Some(i) = slot {
                if self.selected == i {
                    self.pending = None;
                    self.local();
                }
                self.slots[i]
                    .as_ref()
                    .unwrap()
                    .cancel
                    .store(true, Ordering::Release);
            }
            self.load_settings();
            self.text(STATUS, "Computer forgotten.");
            return Ok(());
        }
        let digit =
            unsafe { SendDlgItemMessageW(self.hwnd, SHORTCUT, CB_GETCURSEL, 0, 0) + 1 } as usize;
        ensure!((1..=9).contains(&digit), "Select a shortcut");
        let checked = |id| unsafe { SendDlgItemMessageW(self.hwnd, id, BM_GETCHECK, 0, 0) == 1 };
        let mode = Mode(checked(KEYS) as u8 + 2 * checked(POINTER) as u8);
        let dir = directory()?;
        fs::create_dir_all(&dir)?;
        let mut temp = tempfile::NamedTempFile::new_in(dir)?;
        writeln!(temp, "{name}\n{digit}\n{}", mode.0)?;
        let previous_digit = slot.map(|i| self.slots[i].as_ref().unwrap().digit);
        if let Some(i) = slot {
            ensure!(
                mode.0 & !self.slots[i].as_ref().unwrap().approved.0 == 0,
                "Pair again to approve additional devices"
            );
            self.bind_digit(i, digit)?;
        }
        if let Err(e) = temp.persist(path) {
            if let (Some(i), Some(old)) = (slot, previous_digit) {
                self.bind_digit(i, old)?;
            }
            return Err(e.into());
        }
        if let Some(i) = slot {
            if self.selected == i {
                self.pending = None;
                self.local();
            }
            self.slots[i].as_mut().unwrap().mode = mode;
        }
        self.show_slots();
        self.show_profile();
        self.text(STATUS, "Settings saved.");
        Ok(())
    }
}
