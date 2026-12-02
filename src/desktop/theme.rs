use super::*;
use windows_sys::Win32::UI::Controls::{DRAWITEMSTRUCT, ODS_DISABLED, ODS_FOCUS, ODS_SELECTED};

pub(super) const BACKGROUND: u32 = 0x0022150d;
pub(super) const SIDEBAR: u32 = 0x00140e0a;
pub(super) const PANEL: u32 = 0x00281e15;
pub(super) const TEXT: u32 = 0x00f3ede6;
pub(super) const MUTED: u32 = 0x00baaa93;
const BORDER: u32 = 0x00483526;
const SELECTED: u32 = 0x002d2318;
const TEAL: u32 = 0x00afa033;
// TideDesk's raised control fill, field border and selection (#1A2940, #2C4060, #1C4A45).
const FIELD: u32 = 0x0040291a;
const FIELD_BORDER: u32 = 0x0060402c;
const HIGHLIGHT: u32 = 0x00454a1c;

pub(super) fn is_checkbox(id: i32) -> bool {
    matches!(
        id,
        KEY | MOUSE | settings::KEYS | settings::POINTER | login::ALLOW
    )
}
// Draws a checkbox in TideDesk's colors; the control itself keeps its checked state.
pub(super) unsafe fn checkbox(
    app: &App,
    cd: &windows_sys::Win32::UI::Controls::NMCUSTOMDRAW,
) -> isize {
    use windows_sys::Win32::UI::Controls::*;
    unsafe {
        if cd.dwDrawStage != CDDS_PREPAINT {
            return CDRF_DODEFAULT as isize;
        }
        let h = cd.hdr.hwndFrom;
        let dc = cd.hdc;
        let r = cd.rc;
        let checked = SendMessageW(h, BM_GETCHECK, 0, 0) == 1;
        let disabled = IsWindowEnabled(h) == 0;
        let lit = !disabled && (GetFocus() == h || cd.uItemState & CDIS_HOT != 0);
        FillRect(dc, &r, app.panel);
        let size = 18;
        let top = r.top + (r.bottom - r.top - size) / 2;
        let fill = if checked && !disabled { TEAL } else { FIELD };
        rounded(
            dc,
            rect(r.left, top, r.left + size, top + size),
            fill,
            if lit || fill == TEAL {
                TEAL
            } else {
                FIELD_BORDER
            },
            6,
        );
        if checked {
            let pen = CreatePen(PS_SOLID, 2, if disabled { MUTED } else { SIDEBAR });
            let op = SelectObject(dc, pen);
            let (x, y) = (r.left, top);
            let mark = [
                POINT { x: x + 4, y: y + 9 },
                POINT {
                    x: x + 8,
                    y: y + 13,
                },
                POINT {
                    x: x + 14,
                    y: y + 5,
                },
            ];
            Polyline(dc, mark.as_ptr(), mark.len() as i32);
            SelectObject(dc, op);
            DeleteObject(pen);
        }
        let old = SelectObject(dc, app.font);
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, if disabled { MUTED } else { TEXT });
        let mut buf = [0u16; 100];
        let n = GetWindowTextW(h, buf.as_mut_ptr(), buf.len() as i32);
        let mut tr = r;
        tr.left += size + 8;
        DrawTextW(
            dc,
            buf.as_ptr(),
            n,
            &mut tr,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );
        SelectObject(dc, old);
        CDRF_SKIPDEFAULT as isize
    }
}
// Paints a closed dropdown as a TideDesk field; the theme's frame and arrow
// sit outside the owner-drawn item, so the whole control is painted here.
pub(super) unsafe extern "system" fn combo_paint(
    h: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    use windows_sys::Win32::UI::Shell::DefSubclassProc;
    unsafe {
        if msg != WM_PAINT {
            return DefSubclassProc(h, msg, w, l);
        }
        let mut ps: PAINTSTRUCT = zeroed();
        let dc = BeginPaint(h, &mut ps);
        let mut r = rect(0, 0, 0, 0);
        GetClientRect(h, &mut r);
        let back = CreateSolidBrush(PANEL);
        FillRect(dc, &r, back);
        DeleteObject(back);
        let enabled = IsWindowEnabled(h) != 0;
        let edge = if enabled && GetFocus() == h {
            TEAL
        } else {
            FIELD_BORDER
        };
        rounded(dc, r, FIELD, edge, 10);
        let old = SelectObject(dc, SendMessageW(h, WM_GETFONT, 0, 0) as HGDIOBJ);
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, if enabled { TEXT } else { MUTED });
        let sel = SendMessageW(h, CB_GETCURSEL, 0, 0);
        let len = SendMessageW(h, CB_GETLBTEXTLEN, sel as usize, 0);
        if sel >= 0 && (0..256).contains(&len) {
            let mut buf = [0u16; 257];
            SendMessageW(h, CB_GETLBTEXT, sel as usize, buf.as_mut_ptr() as isize);
            let mut tr = rect(r.left + 10, r.top, r.right - 30, r.bottom);
            DrawTextW(
                dc,
                buf.as_ptr(),
                len as i32,
                &mut tr,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            );
        }
        SelectObject(dc, old);
        let pen = CreatePen(PS_SOLID, 2, if enabled { TEXT } else { MUTED });
        let op = SelectObject(dc, pen);
        let (x, y) = (r.right - 20, (r.top + r.bottom) / 2);
        let chevron = [
            POINT { x: x - 4, y: y - 2 },
            POINT { x, y: y + 2 },
            POINT { x: x + 4, y: y - 2 },
        ];
        Polyline(dc, chevron.as_ptr(), chevron.len() as i32);
        SelectObject(dc, op);
        DeleteObject(pen);
        EndPaint(h, &ps);
        0
    }
}
// Draws the rows of an owner-drawn dropdown list.
pub(super) unsafe fn combo_item(item: &DRAWITEMSTRUCT, font: HFONT) {
    use windows_sys::Win32::UI::Controls::ODS_COMBOBOXEDIT;
    unsafe {
        let dc = item.hDC;
        let mut r = item.rcItem;
        let field = item.itemState & ODS_COMBOBOXEDIT != 0;
        let selected = item.itemState & ODS_SELECTED != 0 && !field;
        let brush = CreateSolidBrush(if selected { HIGHLIGHT } else { FIELD });
        FillRect(dc, &r, brush);
        DeleteObject(brush);
        if item.itemID != u32::MAX {
            let h = item.hwndItem;
            let len = SendMessageW(h, CB_GETLBTEXTLEN, item.itemID as usize, 0);
            if (0..256).contains(&len) {
                let mut buf = [0u16; 257];
                SendMessageW(
                    h,
                    CB_GETLBTEXT,
                    item.itemID as usize,
                    buf.as_mut_ptr() as isize,
                );
                let old = SelectObject(dc, font);
                SetBkMode(dc, TRANSPARENT as i32);
                SetTextColor(dc, if IsWindowEnabled(h) == 0 { MUTED } else { TEXT });
                r.left += 8;
                DrawTextW(
                    dc,
                    buf.as_ptr(),
                    len as i32,
                    &mut r,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE,
                );
                SelectObject(dc, old);
            }
        }
    }
}

unsafe fn rounded(dc: HDC, rect: RECT, fill: u32, edge: u32, r: i32) {
    unsafe {
        let brush = CreateSolidBrush(fill);
        let pen = CreatePen(PS_SOLID, 1, edge);
        let ob = SelectObject(dc, brush);
        let op = SelectObject(dc, pen);
        RoundRect(dc, rect.left, rect.top, rect.right, rect.bottom, r, r);
        SelectObject(dc, op);
        SelectObject(dc, ob);
        DeleteObject(pen);
        DeleteObject(brush);
    }
}
fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
    RECT {
        left,
        top,
        right,
        bottom,
    }
}
pub(super) unsafe fn paint(app: &App, dc: HDC) {
    unsafe {
        let mut area = rect(0, 0, 0, 0);
        GetClientRect(app.hwnd, &mut area);
        SetDCBrushColor(dc, BORDER);
        FillRect(dc, &area, app.background);
        FillRect(dc, &rect(0, 0, 195, area.bottom), app.sidebar);
        FillRect(
            dc,
            &rect(195, 0, 196, area.bottom),
            GetStockObject(DC_BRUSH) as HBRUSH,
        );
        rounded(
            dc,
            rect(
                226,
                86,
                area.right - 30,
                match app.stage {
                    Some(layout::Stage::Settings) => 458,
                    Some(layout::Stage::Hosts | layout::Stage::Connected) => 426,
                    Some(layout::Stage::Start | layout::Stage::Confirm) => 346,
                    _ => 277,
                },
            ),
            PANEL,
            BORDER,
            18,
        );
        rounded(dc, rect(12, 397, 183, area.bottom - 12), PANEL, PANEL, 14);
        let icon = LoadIconW(GetModuleHandleW(null()), std::ptr::without_provenance(1));
        DrawIconEx(dc, 16, 22, icon, 26, 26, 0, null_mut(), DI_NORMAL);
    }
}
pub(super) unsafe fn button(app: &App, item: &DRAWITEMSTRUCT) {
    unsafe {
        let dc = item.hDC;
        let id = item.CtlID as i32;
        let mut r = item.rcItem;
        let nav = matches!(id, NAV_HOST | NAV_CONNECT | settings::NAV);
        let host = app.joining.is_some() || app.slots.iter().any(Option::is_some) || app.host_page;
        let active = if app.settings_page {
            id == settings::NAV
        } else {
            nav && id != settings::NAV && ((id == NAV_HOST) == host)
        };
        let primary = matches!(id, FIND | VISIBLE | PAIR | CONFIRM | ROUTE)
            && !(matches!(app.stage, Some(layout::Stage::Hosts)) && id == FIND);
        let pressed = item.itemState & ODS_SELECTED != 0;
        let disabled = item.itemState & ODS_DISABLED != 0;
        FillRect(dc, &r, if nav { app.sidebar } else { app.panel });
        let fill = if pressed {
            BORDER
        } else if nav {
            if active { SELECTED } else { SIDEBAR }
        } else if primary && !disabled {
            TEAL
        } else {
            SELECTED
        };
        rounded(dc, r, fill, if nav || primary { fill } else { BORDER }, 12);
        let old = SelectObject(dc, app.font);
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(
            dc,
            if disabled && !active {
                MUTED
            } else if primary && !disabled && !pressed {
                SIDEBAR
            } else {
                TEXT
            },
        );
        let mut buf = [0u16; 100];
        let n = GetWindowTextW(item.hwndItem, buf.as_mut_ptr(), buf.len() as i32);
        if nav {
            let symbol = if id == settings::NAV {
                "⚙"
            } else if id == NAV_HOST {
                "▣"
            } else {
                "→"
            };
            let mut ir = r;
            ir.left += 12;
            DrawTextW(
                dc,
                wide(symbol).as_ptr(),
                -1,
                &mut ir,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE,
            );
            r.left += 42;
        }
        DrawTextW(
            dc,
            buf.as_ptr(),
            n,
            &mut r,
            if nav { DT_LEFT } else { DT_CENTER } | DT_VCENTER | DT_SINGLELINE,
        );
        if item.itemState & ODS_FOCUS != 0 {
            let mut focus = item.rcItem;
            InflateRect(&mut focus, -4, -4);
            DrawFocusRect(dc, &focus);
        }
        SelectObject(dc, old);
    }
}
