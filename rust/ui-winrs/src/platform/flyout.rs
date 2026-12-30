//! Separate bottom-right connect flyout window.

use std::ffi::c_void;

use rand::RngCore;
use rand::rngs::OsRng;
use windows::core::{w, Result, PCWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, GetMonitorInfoW, InvalidateRect, MONITOR_DEFAULTTONEAREST, MONITORINFO,
    MonitorFromWindow, PAINTSTRUCT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, SetFocus, VK_ESCAPE, VK_RETURN, VK_SHIFT, VK_SPACE, VK_TAB,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GWLP_USERDATA, GetWindowLongPtrW, PostMessageW,
    RegisterClassW, SWP_NOACTIVATE, SWP_SHOWWINDOW, SetForegroundWindow, SetWindowLongPtrW,
    SetWindowPos, SetTimer, KillTimer, ShowWindow, IsWindowVisible, WM_CLOSE, WM_DPICHANGED,
    WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCCREATE, WM_NCDESTROY, WM_PAINT,
    WM_TIMER, WNDCLASSW, WS_EX_TOOLWINDOW, WS_POPUP, SW_HIDE, HWND_TOPMOST,
};

use crate::platform::render::{
    ConnectMode, flyout_height, flyout_hit, paint_flyout, FlyoutPage, FlyoutView,
};

pub const WM_APP_FLYOUT: u32 = 0x8000 + 2;
const CLASS: PCWSTR = w!("NearMountFlyout");
const WIDTH: i32 = 320;
const CODE_ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
const TIMER_SPIN: usize = 2;

struct State {
    parent: HWND,
    view: FlyoutView,
    hover: u8,
    pressed: u8,
}

pub fn create(parent: HWND) -> Result<HWND> {
    let hinstance = unsafe { GetModuleHandleW(None)? };
    let wc = WNDCLASSW {
        lpfnWndProc: Some(wndproc),
        hInstance: HINSTANCE(hinstance.0),
        lpszClassName: CLASS,
        ..Default::default()
    };
    unsafe { RegisterClassW(&wc) };
    let state = Box::into_raw(Box::new(State {
        parent,
        view: FlyoutView::default(),
        hover: 0,
        pressed: 0,
    }));
    let title: Vec<u16> = crate::ui::language::translate("Cihaz bağlantısı")
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            CLASS,
            PCWSTR(title.as_ptr()),
            WS_POPUP,
            0,
            0,
            WIDTH,
            flyout_height(),
            None,
            None,
            Some(HINSTANCE(hinstance.0)),
            Some(state as *const c_void),
        )?
    };
    unsafe {
        let preference = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &preference as *const _ as *const c_void,
            std::mem::size_of::<windows::Win32::Graphics::Dwm::DWM_WINDOW_CORNER_PREFERENCE>() as u32,
        );
        SetTimer(Some(hwnd), TIMER_SPIN, 70, None);
    }
    Ok(hwnd)
}

pub fn set_view(hwnd: HWND, view: FlyoutView) {
    let state = state_ptr(hwnd);
    if !state.is_null() {
        unsafe {
            let mode = (*state).view.mode;
            let page = (*state).view.page;
            let code = (*state).view.code.clone();
            let result_ok = (*state).view.result_ok;
            let result_drive = (*state).view.result_drive.clone();
            let result_error = (*state).view.result_error.clone();
            let focus = (*state).view.focus;
            let focus_visible = (*state).view.focus_visible;
            let tick = (*state).view.tick;
            (*state).view = view;
            (*state).view.mode = mode;
            (*state).view.page = page;
            (*state).view.code = code;
            (*state).view.result_ok = result_ok;
            (*state).view.result_drive = result_drive;
            (*state).view.result_error = result_error;
            (*state).view.focus = focus;
            (*state).view.focus_visible = focus_visible;
            (*state).view.tick = tick;
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
    }
}

pub fn reset_mode(hwnd: HWND) {
    let state = state_ptr(hwnd);
    if !state.is_null() {
        unsafe {
            (*state).view.mode = ConnectMode::Quick;
            (*state).view.page = FlyoutPage::Connect;
            (*state).view.code.clear();
            (*state).view.result_ok = false;
            (*state).view.result_drive.clear();
            (*state).view.result_error.clear();
            (*state).view.focus = 5;
            (*state).view.focus_visible = false;
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
    }
}

pub fn mode(hwnd: HWND) -> ConnectMode {
    let state = state_ptr(hwnd);
    if state.is_null() {
        ConnectMode::Quick
    } else {
        unsafe { (*state).view.mode }
    }
}

pub fn code(hwnd: HWND) -> String {
    let state = state_ptr(hwnd);
    if state.is_null() {
        String::new()
    } else {
        unsafe { (*state).view.code.clone() }
    }
}

pub fn page(hwnd: HWND) -> FlyoutPage {
    let state = state_ptr(hwnd);
    if state.is_null() {
        FlyoutPage::Connect
    } else {
        unsafe { (*state).view.page }
    }
}

pub fn set_code(hwnd: HWND, raw: &str) {
    let state = state_ptr(hwnd);
    if state.is_null() {
        return;
    }
    unsafe {
        if (*state).view.mode == ConnectMode::Quick {
            (*state).view.code = display_code(raw);
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
    }
}

pub fn result_ok(hwnd: HWND) -> bool {
    let state = state_ptr(hwnd);
    if state.is_null() {
        false
    } else {
        unsafe { (*state).view.result_ok }
    }
}

pub fn show(hwnd: HWND) {
    let state = state_ptr(hwnd);
    if !state.is_null() {
        unsafe {
            (*state).view.focus_visible = false;
        }
    }
    place(hwnd, false);
    unsafe {
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(Some(hwnd));
    }
}

pub fn show_devices(hwnd: HWND, mut view: FlyoutView) {
    view.page = FlyoutPage::Devices;
    view.mode = ConnectMode::Quick;
    view.code.clear();
    view.result_ok = false;
    view.result_drive.clear();
    view.result_error.clear();
    view.focus = if view.devices.is_empty() { 1 } else { 10 };
    view.focus_visible = false;
    view.hover = 0;
    view.pressed = 0;
    let state = state_ptr(hwnd);
    if !state.is_null() {
        unsafe {
            (*state).view = view;
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
    }
    place(hwnd, false);
    unsafe {
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(Some(hwnd));
    }
}

pub fn hide(hwnd: HWND) {
    unsafe {
        let _ = ShowWindow(hwnd, SW_HIDE);
    }
}

fn place(hwnd: HWND, activate: bool) {
    let state = state_ptr(hwnd);
    let parent = if state.is_null() {
        HWND::default()
    } else {
        unsafe { (*state).parent }
    };
    unsafe {
        use windows::Win32::UI::HiDpi::GetDpiForWindow;
        let dpi = if parent.0.is_null() {
            96
        } else {
            GetDpiForWindow(parent)
        };
        let scale = (dpi as f32 / 96.0).max(0.5);
        let width = (WIDTH as f32 * scale).round() as i32;
        let height = (flyout_height() as f32 * scale).round() as i32;
        let margin = (16.0 * scale).round() as i32;

        let monitor = MonitorFromWindow(parent, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let work = if GetMonitorInfoW(monitor, &mut info).as_bool() {
            info.rcWork
        } else {
            RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            }
        };
        let x = work.right - width - margin;
        let y = work.bottom - height - margin;
        let flags = if activate {
            SWP_SHOWWINDOW
        } else {
            SWP_SHOWWINDOW | SWP_NOACTIVATE
        };
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            x,
            y,
            width,
            height,
            flags,
        );
    }
}

fn state_ptr(hwnd: HWND) -> *mut State {
    unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State }
}

fn display_code(raw: &str) -> String {
    let normalized: String = raw
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .map(|ch| ch.to_ascii_uppercase())
        .collect();
    if normalized.len() == 8 {
        format!("{}-{}", &normalized[..4], &normalized[4..])
    } else {
        normalized
    }
}

fn new_code() -> String {
    let mut bytes = [0u8; 8];
    OsRng.fill_bytes(&mut bytes);
    let code: String = bytes
        .iter()
        .map(|byte| CODE_ALPHABET[*byte as usize % CODE_ALPHABET.len()] as char)
        .collect();
    code
}

fn set_pairing_state(hwnd: HWND, raw: &str) {
    let state = state_ptr(hwnd);
    if state.is_null() {
        return;
    }
    unsafe {
        (*state).view.page = FlyoutPage::Pairing;
        (*state).view.code = display_code(raw);
        (*state).view.result_ok = false;
        (*state).view.result_drive.clear();
        (*state).view.result_error.clear();
        (*state).view.status = if raw.is_empty() {
            crate::ui::language::t("Doğrulama kodu hazırlanıyor…")
        } else {
            crate::ui::language::t("Cihaz onayı bekleniyor…")
        };
        (*state).view.focus = 3;
        (*state).view.focus_visible = false;
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}

pub fn pair_with_code(hwnd: HWND, raw: &str) {
    set_pairing_state(hwnd, raw);
}

fn begin_pairing(hwnd: HWND) {
    let state = state_ptr(hwnd);
    if state.is_null() {
        return;
    }
    unsafe {
        match (*state).view.mode {
            ConnectMode::Secure => {
                let raw = new_code();
                set_pairing_state(hwnd, &raw);
            }
            ConnectMode::Quick => set_pairing_state(hwnd, ""),
        }
    }
}

fn submit(hwnd: HWND) {
    let state = state_ptr(hwnd);
    if state.is_null() {
        return;
    }
    unsafe {
        match (*state).view.page {
            FlyoutPage::Connect => {
                begin_pairing(hwnd);
                let _ = PostMessageW(
                    Some((*state).parent),
                    WM_APP_FLYOUT,
                    WPARAM(2),
                    LPARAM(0),
                );
            }
            FlyoutPage::Result if (*state).view.result_ok => {
                let _ = PostMessageW(
                    Some((*state).parent),
                    WM_APP_FLYOUT,
                    WPARAM(2),
                    LPARAM(0),
                );
            }
            FlyoutPage::Result => {
                begin_pairing(hwnd);
                let _ = PostMessageW(
                    Some((*state).parent),
                    WM_APP_FLYOUT,
                    WPARAM(2),
                    LPARAM(0),
                );
            }
            FlyoutPage::Pairing => {}
            FlyoutPage::Devices => {}
        }
    }
}

fn cancel(hwnd: HWND) {
    let state = state_ptr(hwnd);
    if state.is_null() {
        return;
    }
    unsafe {
        (*state).view.page = FlyoutPage::Connect;
        let secure = (*state).view.mode == ConnectMode::Secure;
        (*state).view.code.clear();
        (*state).view.result_ok = false;
        (*state).view.result_drive.clear();
        (*state).view.result_error.clear();
        (*state).view.status = crate::ui::language::t("Bağlantıya hazır");
        (*state).view.focus = if secure { 6 } else { 5 };
        (*state).view.focus_visible = false;
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}

pub fn on_mounted(hwnd: HWND, drive: &str) {
    let state = state_ptr(hwnd);
    if state.is_null() {
        return;
    }
    unsafe {
        if (*state).view.page == FlyoutPage::Pairing {
            (*state).view.page = FlyoutPage::Result;
            (*state).view.result_ok = true;
            (*state).view.result_drive = crate::ui::language::format("{drive} sürücüsü bu cihazda kullanılabilir durumda.", &[drive]);
            (*state).view.result_error.clear();
            (*state).view.focus = 2;
            (*state).view.focus_visible = false;
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
    }
}

pub fn on_failed(hwnd: HWND, error: &str) {
    let state = state_ptr(hwnd);
    if state.is_null() {
        return;
    }
    unsafe {
        if (*state).view.page == FlyoutPage::Pairing {
            (*state).view.page = FlyoutPage::Result;
            (*state).view.result_ok = false;
            (*state).view.result_error = crate::ui::language::translate(error).to_string();
            (*state).view.result_drive.clear();
            (*state).view.focus = 2;
            (*state).view.focus_visible = false;
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
    }
}

fn focus_order(view: &FlyoutView) -> Vec<u8> {
    match view.page {
        FlyoutPage::Connect if view.mounted && view.auto => vec![5, 6, 4, 3, 2, 1],
        FlyoutPage::Connect if view.mounted => vec![5, 6, 4, 3, 2, 1],
        FlyoutPage::Connect if view.connecting && view.auto => vec![5, 6, 4, 3, 1],
        FlyoutPage::Connect if view.connecting => vec![5, 6, 4, 3, 1],
        FlyoutPage::Connect if view.auto => vec![5, 6, 4, 2, 1],
        FlyoutPage::Connect => vec![5, 6, 4, 2, 1],
        FlyoutPage::Pairing => vec![3],
        FlyoutPage::Result => vec![4, 2, 3],
        FlyoutPage::Devices => {
            let mut order: Vec<u8> = (0..view.devices.len().min(6))
                .map(|index| 10 + index as u8)
                .collect();
            order.push(1);
            order
        }
    }
}

fn move_focus(hwnd: HWND, forward: bool) {
    let state = state_ptr(hwnd);
    if state.is_null() {
        return;
    }
    unsafe {
        let order = focus_order(&(*state).view);
        let current = (*state).view.focus;
        let index = order.iter().position(|id| *id == current).unwrap_or(0);
        let next = if forward {
            (index + 1) % order.len()
        } else {
            (index + order.len() - 1) % order.len()
        };
        (*state).view.focus = order[next];
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}

fn activate(hwnd: HWND, hit: u8) {
    let state = state_ptr(hwnd);
    if state.is_null() {
        return;
    }
    unsafe {
        let page = (*state).view.page;
        // On the success page 4 is the "open in Explorer" checkbox.
        if page == FlyoutPage::Result && hit == 4 {
            (*state).view.focus = hit;
            let _ = PostMessageW(
                Some((*state).parent),
                WM_APP_FLYOUT,
                WPARAM(hit as usize),
                LPARAM(0),
            );
            let _ = InvalidateRect(Some(hwnd), None, false);
            return;
        }
        if page == FlyoutPage::Devices && hit >= 10 {
            let index = (hit - 10) as usize;
            if index < (*state).view.devices.len() {
                (*state).view.focus = hit;
                let _ = PostMessageW(
                    Some((*state).parent),
                    WM_APP_FLYOUT,
                    WPARAM(hit as usize),
                    LPARAM(0),
                );
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            return;
        }
        match hit {
            1 => {
                let _ = PostMessageW(
                    Some((*state).parent),
                    WM_APP_FLYOUT,
                    WPARAM(1),
                    LPARAM(0),
                );
            }
            2 => submit(hwnd),
            3 => match page {
                FlyoutPage::Pairing => {
                    cancel(hwnd);
                    let _ = PostMessageW(
                        Some((*state).parent),
                        WM_APP_FLYOUT,
                        WPARAM(3),
                        LPARAM(0),
                    );
                }
                FlyoutPage::Result => {
                    let _ = PostMessageW(
                        Some((*state).parent),
                        WM_APP_FLYOUT,
                        WPARAM(1),
                        LPARAM(0),
                    );
                }
                FlyoutPage::Connect => {
                    let _ = PostMessageW(
                        Some((*state).parent),
                        WM_APP_FLYOUT,
                        WPARAM(3),
                        LPARAM(0),
                    );
                }
                FlyoutPage::Devices => {}
            },
            4 => {
                let _ = PostMessageW(
                    Some((*state).parent),
                    WM_APP_FLYOUT,
                    WPARAM(4),
                    LPARAM(0),
                );
            }
            5 => {
                (*state).view.mode = ConnectMode::Quick;
                (*state).view.code.clear();
                (*state).view.focus = 5;
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            6 => {
                (*state).view.mode = ConnectMode::Secure;
                (*state).view.focus = 6;
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            7 => {
                if (*state).view.auto {
                    let _ = PostMessageW(
                        Some((*state).parent),
                        WM_APP_FLYOUT,
                        WPARAM(5),
                        LPARAM(0),
                    );
                }
            }
            _ => {}
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_NCCREATE => {
            let create = unsafe {
                &*(lparam.0 as *const windows::Win32::UI::WindowsAndMessaging::CREATESTRUCTW)
            };
            unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize) };
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_PAINT => {
            let state = state_ptr(hwnd);
            let mut ps = PAINTSTRUCT::default();
            unsafe {
                let _ = BeginPaint(hwnd, &mut ps);
                if !state.is_null() {
                    let _ = paint_flyout(hwnd, &(*state).view);
                }
                let _ = EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let state = state_ptr(hwnd);
            if !state.is_null() {
                let scale = (windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd) as f32 / 96.0)
                    .max(0.5);
                let x = (lparam.0 & 0xFFFF) as i16 as f32 / scale;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / scale;
                let hit = flyout_hit(x, y, &(*state).view);
                if (*state).hover != hit {
                    (*state).hover = hit;
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let state = state_ptr(hwnd);
            if !state.is_null() {
                let scale = (windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd) as f32 / 96.0)
                    .max(0.5);
                let x = (lparam.0 & 0xFFFF) as i16 as f32 / scale;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / scale;
                let hit = flyout_hit(x, y, &(*state).view);
                (*state).pressed = hit;
                if hit > 0 {
                    (*state).view.focus = hit;
                }
                (*state).view.focus_visible = false;
                let _ = SetFocus(Some(hwnd));
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let state = state_ptr(hwnd);
            if !state.is_null() {
                let scale = (windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd) as f32 / 96.0)
                    .max(0.5);
                let x = (lparam.0 & 0xFFFF) as i16 as f32 / scale;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / scale;
                let hit = flyout_hit(x, y, &(*state).view);
                let pressed = (*state).pressed;
                (*state).pressed = 0;
                if hit == pressed && hit > 0 {
                    activate(hwnd, hit);
                }
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let state = state_ptr(hwnd);
            if !state.is_null() {
                match wparam.0 as u16 {
                    key if key == VK_TAB.0 => {
                        let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
                        (*state).view.focus_visible = true;
                        move_focus(hwnd, !shift);
                    }
                    key if key == VK_RETURN.0 || key == VK_SPACE.0 => {
                        let focus = (*state).view.focus;
                        if focus > 0 {
                            activate(hwnd, focus);
                        }
                    }
                    key if key == VK_ESCAPE.0 => {
                        let _ = PostMessageW(
                            Some((*state).parent),
                            WM_APP_FLYOUT,
                            WPARAM(1),
                            LPARAM(0),
                        );
                    }
                    _ => {}
                }
            }
            LRESULT(0)
        }
        WM_TIMER => {
            let state = state_ptr(hwnd);
            if !state.is_null()
                && IsWindowVisible(hwnd).as_bool()
                && (*state).view.page == FlyoutPage::Pairing
                && (*state).view.mode == ConnectMode::Quick
            {
                (*state).view.tick = (*state).view.tick.wrapping_add(1);
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }
        WM_DPICHANGED => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        WM_CLOSE => {
            unsafe {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            LRESULT(0)
        }
        WM_NCDESTROY => {
            let state = state_ptr(hwnd);
            if !state.is_null() {
                unsafe {
                    let _ = KillTimer(Some(hwnd), TIMER_SPIN);
                    drop(Box::from_raw(state));
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                }
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
