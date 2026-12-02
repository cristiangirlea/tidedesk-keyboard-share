use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Stage {
    Start,
    HostStart,
    Looking,
    Hosts,
    Confirm,
    Listening,
    Connected,
    Receiving,
    Settings,
}

pub(super) fn update(app: &mut App) {
    use Stage::*;
    let stage = if app.choice.is_some() {
        Confirm
    } else if app.settings_page {
        Settings
    } else if app.joining.is_some() {
        Listening
    } else if app.live {
        Receiving
    } else if app.slots.iter().any(Option::is_some) {
        Connected
    } else if app.updates.is_some() {
        Looking
    } else if app.host_page {
        HostStart
    } else if !app.peers.is_empty() {
        Hosts
    } else {
        Start
    };
    if app.stage == Some(stage) {
        return;
    }
    app.stage = Some(stage);
    let title = match stage {
        Start | Hosts | Looking => "Connect to a host",
        HostStart | Listening => "This computer",
        Confirm => "Confirm pairing",
        Connected => "Paired computers",
        Receiving => "Connected to host",
        Settings => "Settings",
    };
    app.text(2, title);
    let section = match stage {
        Start => "Input devices",
        Hosts => "Nearby hosts",
        Confirm => "Pairing code",
        Connected => "Devices and shortcuts",
        Settings => "Computer and routing shortcut",
        _ => "",
    };
    app.text(SECTION, section);
    let controls: &[(i32, i32, i32, i32, i32)] = match stage {
        Start => &[
            (KEY, 248, 211, 157, 29),
            (MOUSE, 420, 211, 146, 29),
            (FIND, 248, 269, 151, 36),
        ],
        Settings => settings::LAYOUT,
        HostStart => &[(VISIBLE, 248, 214, 159, 36), (LAN, 419, 214, 171, 36)],
        Hosts => &[
            (LIST, 248, 207, 455, 74),
            (KEY, 248, 295, 155, 28),
            (MOUSE, 420, 295, 146, 28),
            (PAIR, 248, 343, 164, 36),
            (FIND, 425, 343, 152, 36),
        ],
        Looking | Listening => &[(STOP, 248, 217, 121, 36), (LAN, 382, 217, 170, 36)],
        Confirm => &[
            (CODE, 248, 208, 430, 45),
            (CONFIRM, 248, 280, 155, 36),
            (STOP, 416, 280, 121, 36),
        ],
        Connected => &[
            (PAD, 248, 208, 457, 142),
            (ROUTE, 248, 364, 143, 36),
            (VISIBLE, 401, 364, 157, 36),
            (STOP, 568, 364, 129, 36),
        ],
        Receiving => &[(STOP, 248, 217, 121, 36)],
    };
    unsafe {
        ShowWindow(
            GetDlgItem(app.hwnd, SECTION),
            if section.is_empty() {
                SW_HIDE
            } else {
                SW_SHOWNA
            },
        );
        for id in [
            FIND,
            VISIBLE,
            LIST,
            KEY,
            MOUSE,
            PAIR,
            CODE,
            CONFIRM,
            STOP,
            ROUTE,
            LAN,
            PAD,
            settings::COMPUTER,
            settings::SHORTCUT,
            settings::KEYS,
            settings::POINTER,
            settings::SAVE,
            settings::FORGET,
            login::ALLOW,
            login::APPLY,
        ] {
            let child = GetDlgItem(app.hwnd, id);
            if let Some(&(_, x, y, w, h)) = controls.iter().find(|c| c.0 == id) {
                SetWindowPos(
                    child,
                    std::ptr::null_mut(),
                    x,
                    y,
                    w,
                    h,
                    SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
            } else {
                ShowWindow(child, SW_HIDE);
            }
        }
        InvalidateRect(app.hwnd, std::ptr::null(), 1);
    }
}
