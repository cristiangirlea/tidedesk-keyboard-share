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
pub(super) const VK_M: u32 = 0x4D;
pub(super) const VK_0: u32 = 0x30;
/// Held modifiers as bits: left Ctrl 1, right Ctrl 2, left Alt 4, right Alt 8.
/// AltGr arrives as right Alt with left Ctrl and types characters on many
/// layouts, so a shortcut needs left Alt or right Ctrl.
pub(super) fn ctrl_alt(modifiers: u8) -> bool {
    modifiers & 3 != 0 && modifiers & 12 != 0 && modifiers & 6 != 0
}
/// Shortcut keys held down: M is bit 1, 0 is bit 2. Key repeat must not toggle again.
pub(super) fn shortcut_bit(vk: u32) -> u8 {
    match vk {
        VK_M => 1,
        VK_0 => 2,
        _ => 0,
    }
}
/// Records a key change and says whether it is the first press, not a repeat.
pub(super) fn first_press(held: &mut u8, bit: u8, down: bool) -> bool {
    let first = down && *held & bit == 0;
    if down {
        *held |= bit;
    } else {
        *held &= !bit;
    }
    first
}
/// The keyboard always follows the active guest; only the mouse is chosen per guest.
pub(super) fn with_keyboard(mode: Mode, approved: Mode) -> Mode {
    Mode((mode.0 | 1) & approved.0)
}
pub(super) const LAYOUT: &[(i32, i32, i32, i32, i32)] = &[
    (COMPUTER, 248, 206, 285, 180),
    (SHORTCUT, 545, 206, 152, 220),
    (KEYS, 248, 261, 145, 32),
    (POINTER, 420, 261, 145, 32),
    (SAVE, 248, 326, 136, 36),
    (FORGET, 398, 326, 145, 36),
    (login::ALLOW, 248, 373, 457, 30),
    (login::APPLY, 248, 408, 185, 34),
];

pub(super) unsafe fn controls(w: HWND, font: HFONT, button: &impl Fn(i32, &str, u32) -> HWND) {
    unsafe {
        MoveWindow(button(NAV, "Settings", 0), 12, 166, 171, 39, 0);
        for id in [COMPUTER, SHORTCUT] {
            let combo = control(
                w,
                id,
                "COMBOBOX",
                "",
                0,
                0,
                1,
                1,
                WS_TABSTOP
                    | WS_VSCROLL
                    | (CBS_DROPDOWNLIST | CBS_OWNERDRAWFIXED | CBS_HASSTRINGS) as u32,
                font,
            );
            // The dark theme gives the open list dark scrollbars; the closed field is ours.
            windows_sys::Win32::UI::Controls::SetWindowTheme(
                combo,
                wide("DarkMode_CFD").as_ptr(),
                null(),
            );
            windows_sys::Win32::UI::Shell::SetWindowSubclass(combo, Some(theme::combo_paint), 1, 0);
            SendMessageW(combo, CB_SETITEMHEIGHT, usize::MAX, 24);
            SendMessageW(combo, CB_SETITEMHEIGHT, 0, 26);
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
        button(
            login::ALLOW,
            "Allow paired host at Windows sign-in",
            BS_AUTOCHECKBOX as u32,
        );
        button(login::APPLY, "Apply sign-in setting", 0);
    }
}

pub(super) fn directory() -> Result<PathBuf> {
    Ok(PathBuf::from(
        std::env::var_os("LOCALAPPDATA").context("Local settings directory unavailable")?,
    )
    .join("TideDesk Keyboard Share")
    .join("Computers"))
}
fn save_mode(number: usize, name: &str, digit: usize, mode: Mode) -> Result<()> {
    let dir = directory()?;
    fs::create_dir_all(&dir)?;
    let lock = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("routing.lock"))?;
    lock.lock()?;
    let mut profiles = Profiles::load()?;
    profiles.assign(Profile {
        number,
        name: name.into(),
        digit,
        mode,
    });
    profiles.save()
}
impl App {
    /// Ctrl+Alt+M while input is on this PC; the keyboard hook takes it while the keyboard
    /// is on a guest. If another app holds the shortcut, the tray menu still has it.
    /// Watches for Ctrl+Alt+M and Ctrl+Alt+0 only while a guest is connected, so
    /// other apps keep those keys otherwise.
    pub(super) fn sync_toggles(&mut self) {
        let wanted = self.slots.iter().any(Option::is_some);
        if wanted != self.toggles.is_some() {
            self.toggles = None;
            self.toggles = wanted
                .then(|| capture::Shortcuts::install(self.hwnd))
                .flatten();
        }
    }
    /// The devices the tray menu shows: the guest being controlled, or the last one chosen.
    pub(super) fn toggle_state(&self) -> Option<Mode> {
        self.slots[self.selected].as_ref().map(|d| d.mode)
    }
    /// Turns the mouse on or off for the active guest only. While off, the mouse stays
    /// on this PC; turned on, it follows the keyboard to that guest.
    pub(super) fn toggle_mouse(&mut self) {
        let flag = 2;
        let i = self.selected;
        let Some(d) = self.slots[i].as_ref() else {
            self.text(STATUS, "Pair a computer first.");
            return;
        };
        let device = Mode(flag).label();
        if d.approved.0 & flag == 0 {
            let note = format!(
                "{} did not allow the {device}. Pair again with it ticked.",
                d.name
            );
            self.text(STATUS, &note);
            return;
        }
        let mode = with_keyboard(Mode(d.mode.0 ^ flag), d.approved);
        let (number, name, digit) = (d.number, d.name.clone(), d.digit);
        let was_active = self.active;
        // Leave and re-enter once Ctrl+Alt are up: held keys are released on the guest
        // and the hooks then match the devices.
        self.local();
        self.slots[i].as_mut().unwrap().mode = mode;
        if was_active && mode.0 != 0 {
            self.pending = Some(i);
        }
        let state = if mode.0 & flag != 0 { "on" } else { "off" };
        let mut note = format!("The {device} is {state} for {name}.");
        if let Err(e) = save_mode(number, &name, digit, mode) {
            note = format!("{note} It was not saved: {e}");
        }
        self.show_slots();
        if self.settings_page {
            self.show_profile();
        }
        self.refresh();
        self.text(STATUS, &note);
    }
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
            d.mode = with_keyboard(p.mode, d.approved);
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
        names.extend(self.listeners.iter().map(|l| l.saved.name.clone()));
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
        login::refresh(self);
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
        self.enabled(
            FORGET,
            saved.is_some() || self.listeners.iter().any(|l| Some(&l.saved.name) == name),
        );
        let approved = live.map_or(Mode(3), |d| d.approved);
        let mode = with_keyboard(mode, approved);
        for (id, flag) in [(KEYS, 1), (POINTER, 2)] {
            self.enabled(
                id,
                id == POINTER && name.is_some() && live.is_none_or(|d| d.approved.0 & flag != 0),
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
        if let Some(note) = login::outdated(self) {
            self.text(STATUS, &note);
        } else {
            self.text(STATUS,if name.is_none(){"Pair a computer to configure its shortcut and input devices."}else{"The shortcut moves the keyboard, and the mouse if checked, to this computer. Ctrl+Alt+M turns the mouse on or off for the computer you are on. Ctrl+Alt+0 returns control here."});
        }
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
            self.forget_listener(&name)?;
            if self.joining.is_some() && self.remote == name {
                self.cancel.store(true, Ordering::Release);
            }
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
        let approved = slot.map_or(Mode(3), |i| self.slots[i].as_ref().unwrap().approved);
        let mode = with_keyboard(Mode(2 * checked(POINTER) as u8), approved);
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn holding_a_shortcut_acts_once() {
        let mut held = 0;
        let m = shortcut_bit(VK_M);
        assert!(first_press(&mut held, m, true));
        assert!(!first_press(&mut held, m, true), "key repeat");
        assert!(
            first_press(&mut held, shortcut_bit(VK_0), true),
            "another key"
        );
        assert!(!first_press(&mut held, m, false));
        assert!(first_press(&mut held, m, true), "pressed again");
    }
    #[test]
    fn shortcuts_need_ctrl_and_alt_but_not_altgr() {
        assert!(ctrl_alt(1 | 4), "left Ctrl + left Alt");
        assert!(ctrl_alt(2 | 8), "right Ctrl + right Alt");
        assert!(ctrl_alt(2 | 4));
        assert!(!ctrl_alt(1 | 8), "AltGr");
        assert!(!ctrl_alt(1) && !ctrl_alt(4) && !ctrl_alt(0));
    }
    #[test]
    fn keyboard_always_follows_the_guest_within_its_approval() {
        assert_eq!(with_keyboard(Mode(0), Mode(3)), Mode(1));
        assert_eq!(with_keyboard(Mode(2), Mode(3)), Mode(3));
        assert_eq!(with_keyboard(Mode(3), Mode(1)), Mode(1));
        assert_eq!(with_keyboard(Mode(1), Mode(3)), Mode(1));
    }
}
