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
