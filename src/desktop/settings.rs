use super::profiles::{Profile, Profiles};
use super::*;
use anyhow::{Context, ensure};
use std::{fs, path::PathBuf};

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
        SendDlgItemMessageW(w, SHORTCUT, CB_ADDSTRING, 0, wide("None").as_ptr() as isize);
        button(KEYS, "Keyboard", BS_AUTOCHECKBOX as u32);
        button(POINTER, "Mouse", BS_AUTOCHECKBOX as u32);
        button(SAVE, "Save settings", 0);
        button(FORGET, "Forget", 0);
    }
}

pub(super) fn directory() -> Result<PathBuf> {
    Ok(PathBuf::from(
        std::env::var_os("LOCALAPPDATA").context("Local settings directory unavailable")?,
    )
    .join("TideDesk Keyboard Share")
    .join("Computers"))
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
            digit == 0 || (!self.slots.iter().flatten().any(|d| d.digit == digit)),
            "Shortcut already in use"
        );
        unsafe {
            ensure!(
                digit == 0
                    || RegisterHotKey(
                        self.hwnd,
                        digit as i32,
                        MOD_CONTROL | MOD_ALT | MOD_NOREPEAT,
                        0x30 + digit as u32
                    ) != 0,
                "Shortcut already in use"
            );
            if old != 0 {
                UnregisterHotKey(self.hwnd, old as i32);
            }
        }
        self.slots[i].as_mut().unwrap().digit = digit;
        Ok(())
    }
    pub(super) fn restore_profile(&mut self, i: usize) {
        let Ok(profiles) = Profiles::load() else {
            return;
        };
        let d = self.slots[i].as_mut().unwrap();
        if let Some(p) = profiles.find(d.number, &d.name) {
            d.mode = Mode(p.mode.0 & d.approved.0);
        }
        let digit = profiles.shortcut(d.number, &d.name);
        let _ = self.bind_digit(i, digit);
    }
    fn update_shortcuts(&mut self, profiles: &Profiles) {
        let changes: Vec<_> = self
            .slots
            .iter()
            .enumerate()
            .filter_map(|(i, d)| {
                let d = d.as_ref()?;
                let target = profiles.shortcut(d.number, &d.name);
                (d.digit != target).then_some((i, target))
            })
            .collect();
        for &(i, _) in &changes {
            let _ = self.bind_digit(i, 0);
        }
        for (i, digit) in changes {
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
        if let Ok(profiles) = Profiles::load() {
            for p in profiles.0 {
                if !self.slots.iter().flatten().any(|d| d.number == p.number) {
                    names.push(p.name);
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
        let profiles = Profiles::load().unwrap_or_default();
        let saved = name
            .and_then(|n| profiles.find(live.map_or(0, |d| d.number), n))
            .map(|p| (p.digit, p.mode));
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
            SendDlgItemMessageW(
                self.hwnd,
                SHORTCUT,
                CB_SETCURSEL,
                if digit == 0 { 9 } else { digit - 1 },
                0,
            );
        }
        self.text(STATUS,if name.is_none(){"Pair a computer to configure its shortcut and input devices."}else{"The shortcut switches the checked devices. Unchecked devices stay on this PC. F12 returns control here."});
    }
    pub(super) fn change_profile(&mut self, id: i32) -> Result<()> {
        let name = self.profile().cloned().context("Select a computer")?;
        let dir = directory()?;
        fs::create_dir_all(&dir)?;
        let lock = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join("routing.lock"))?;
        lock.lock()?;
        let mut profiles = Profiles::load()?;
        let slot = self
            .slots
            .iter()
            .position(|d| d.as_ref().is_some_and(|d| d.name == name));
        let number = slot
            .map(|i| self.slots[i].as_ref().unwrap().number)
            .or_else(|| profiles.find(0, &name).map(|p| p.number))
            .unwrap_or(0);
        if id == FORGET {
            profiles.remove(number, &name);
            profiles.save()?;
            self.update_shortcuts(&profiles);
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
        ensure!((1..=10).contains(&digit), "Select a shortcut");
        let digit = if digit == 10 { 0 } else { digit };
        let checked = |id| unsafe { SendDlgItemMessageW(self.hwnd, id, BM_GETCHECK, 0, 0) == 1 };
        let mode = Mode(checked(KEYS) as u8 + 2 * checked(POINTER) as u8);
        if let Some(i) = slot {
            ensure!(
                mode.0 & !self.slots[i].as_ref().unwrap().approved.0 == 0,
                "Pair again to approve additional devices"
            );
        }
        let previous = profiles.clone();
        profiles.assign(Profile {
            number,
            name,
            digit,
            mode,
        });
        self.update_shortcuts(&profiles);
        if let Some(i) = slot
            && self.slots[i].as_ref().unwrap().digit != digit
        {
            self.update_shortcuts(&previous);
            anyhow::bail!("Shortcut unavailable in Windows");
        }
        if let Err(e) = profiles.save() {
            self.update_shortcuts(&previous);
            return Err(e);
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
