//! Win32 window, message loop, mouse/keyboard input and DPI handling.

use std::ffi::c_void;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::mem::size_of;
use std::time::{Duration, Instant};

use windows::core::{PCWSTR, w, Error, Result};
use windows::Win32::Foundation::{
    ERROR_ALREADY_EXISTS, GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Dwm::{
    DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, HBRUSH, InvalidateRect, PAINTSTRUCT, ScreenToClient, UpdateWindow,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, SetFocus, TrackMouseEvent, TME_LEAVE,
    TRACKMOUSEEVENT, VK_DOWN, VK_ESCAPE, VK_RETURN, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconFromResourceEx, CreatePopupMenu, DestroyIcon, DestroyMenu, FindWindowW,
    ICON_BIG, ICON_SMALL, IsWindowVisible, LR_DEFAULTCOLOR, MF_SEPARATOR, MF_STRING,
    SendMessageW, SetForegroundWindow, ShowWindow, CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT,
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, ENDSESSION_CLOSEAPP,
    GWLP_USERDATA, GetClientRect, GetCursorPos, GetMessageW, GetWindowLongPtrW, HICON, HTCLIENT,
    IDC_ARROW, IDC_HAND, IDI_APPLICATION, LoadCursorW, LoadIconW, MINMAXINFO, MSG, PostMessageW,
    PostQuitMessage, RegisterClassW, SC_CLOSE, SWP_NOACTIVATE, SWP_NOZORDER, SW_HIDE, SW_SHOW,
    SW_SHOWNORMAL, SetCursor, SetWindowLongPtrW, SetWindowPos, TPM_BOTTOMALIGN, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, TrackPopupMenu, TranslateMessage, WINDOW_EX_STYLE,
    WM_CLOSE, WM_CREATE, WM_DESTROY, WM_DPICHANGED, WM_ENDSESSION, WM_ERASEBKGND, WM_GETMINMAXINFO,
    WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_NCCREATE, WM_NCDESTROY, WM_PAINT, WM_QUERYENDSESSION, WM_SETCURSOR, WM_SETICON, WM_SIZE,
    WM_SYSCOMMAND, WM_TIMER, WNDCLASSW, WS_OVERLAPPEDWINDOW, SetTimer, KillTimer,
};

use crate::platform::autostart;
use crate::platform::flyout::{self, WM_APP_FLYOUT};
use crate::platform::render::{
    ConnectMode, FLYOUT_DEVICE_ROWS, FlyoutDevice, FlyoutPage, FlyoutView, Renderer,
};
use crate::updater::{self, UpdateEvent};
use crate::worker::{self, AppEvent, Cmd};
use crate::ui::about;
use crate::ui::layout;
use crate::ui::state::{Action, Connection, MenuKind, Outgoing, UiState, View, WidgetId};
use crate::ui::update::{UpdatePrompt, UpdateTone};
use crate::ui::widgets;

const CLASS_NAME: windows::core::PCWSTR = w!("NearMountWinRS");
const WINDOW_TITLE: windows::core::PCWSTR = w!("NearMount");
const SINGLE_INSTANCE_MUTEX: windows::core::PCWSTR = w!("Local\\NearMount.SingleInstance");
const WM_MOUSELEAVE: u32 = 0x02A3;
const TIMER_WORKER: usize = 1;
const TIMER_PAIRING: usize = 2;
const WM_APP_TRAY: u32 = 0x8000 + 1;

/// Loads the largest image from the embedded multi-size .ico file.
fn load_app_icon() -> Option<HICON> {
    let bytes: &[u8] = include_bytes!("../../assets/nearmount.ico");
    if bytes.len() < 6 {
        return None;
    }
    let count = u16::from_le_bytes([bytes[4], bytes[5]]) as usize;
    let mut best: Option<(u32, usize, usize, u32, u32)> = None;
    for index in 0..count {
        let entry = 6 + index * 16;
        if entry + 16 > bytes.len() {
            break;
        }
        let width = if bytes[entry] == 0 { 256 } else { bytes[entry] as u32 };
        let height = if bytes[entry + 1] == 0 { 256 } else { bytes[entry + 1] as u32 };
        let size = u32::from_le_bytes([
            bytes[entry + 8],
            bytes[entry + 9],
            bytes[entry + 10],
            bytes[entry + 11],
        ]) as usize;
        let offset = u32::from_le_bytes([
            bytes[entry + 12],
            bytes[entry + 13],
            bytes[entry + 14],
            bytes[entry + 15],
        ]) as usize;
        if offset.checked_add(size).is_none_or(|end| end > bytes.len()) {
            continue;
        }
        let area = width * height;
        if best.is_none_or(|(best_area, ..)| area > best_area) {
            best = Some((area, offset, size, width, height));
        }
    }
    let (_, offset, size, width, height) = best?;
    let icon = unsafe {
        CreateIconFromResourceEx(
            &bytes[offset..offset + size],
            true,
            0x0003_0000,
            width as i32,
            height as i32,
            LR_DEFAULTCOLOR,
        )
    };
    icon.ok()
}

struct App {
    renderer: Renderer,
    state: UiState,
    icon: Option<HICON>,
    quitting: bool,
    arrow: windows::Win32::UI::WindowsAndMessaging::HCURSOR,
    hand: windows::Win32::UI::WindowsAndMessaging::HCURSOR,
    tracking: bool,
    worker_tx: Sender<Cmd>,
    worker_rx: Receiver<AppEvent>,
    worker_done: Receiver<()>,
    tray: bool,
    flyout: HWND,
    flyout_device: Option<String>,
    flyout_auto: bool,
    notified_device: Option<String>,
    pending_pairing: Option<(String, String)>,
    update_tx: Sender<UpdateEvent>,
    update_rx: Receiver<UpdateEvent>,
    update_prefs: updater::UpdatePreferences,
    update_status_until: Option<Instant>,
    stats_mark: (u64, u64, u64),
}

impl App {
    fn new() -> Result<Self> {
        let arrow = unsafe { LoadCursorW(None, IDC_ARROW)? };
        let hand = unsafe { LoadCursorW(None, IDC_HAND)? };
        let (worker_tx, worker_rx, worker_done) = worker::spawn();
        let (update_tx, update_rx) = channel();
        let update_prefs = updater::UpdatePreferences::load();
        let mut state = UiState::new();
        state.load_preferences();
        // Keep the registry Run entry in sync with the persisted preference, so
        // a moved/updated executable or a first run with the default enabled
        // value still starts NearMount with Windows.
        if !autostart::set_enabled(state.startup) && state.startup {
            state.log(
                crate::ui::state::ActivityKind::Error,
                "Açılışta başlatma ayarı kaydedilemedi.",
            );
        }
        state.startup = autostart::is_enabled();
        state.update.skip_startup = update_prefs.skip_startup_prompt();
        if !state.update.skip_startup {
            state.update.checking = true;
            updater::spawn_check(update_tx.clone(), false);
        }
        Ok(Self {
            renderer: Renderer::new()?,
            state,
            icon: load_app_icon(),
            arrow,
            hand,
            tracking: false,
            quitting: false,
            worker_tx,
            worker_rx,
            worker_done,
            tray: false,
            flyout: HWND::default(),
            flyout_device: None,
            flyout_auto: false,
            notified_device: None,
            pending_pairing: None,
            update_tx,
            update_rx,
            update_prefs,
            update_status_until: None,
            stats_mark: (0, 0, 0),
        })
    }

    fn on_size(&mut self) {
        self.renderer.invalidate();
    }

    fn add_tray(&mut self, hwnd: HWND) {
        if self.tray {
            return;
        }
        let icon = self
            .icon
            .or_else(|| unsafe { LoadIconW(None, IDI_APPLICATION).ok() });
        let Some(icon) = icon else {
            return;
        };
        let mut data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: WM_APP_TRAY,
            hIcon: icon,
            ..Default::default()
        };
        copy_wide("NearMount", &mut data.szTip);
        if unsafe { Shell_NotifyIconW(NIM_ADD, &data) }.as_bool() {
            self.tray = true;
        }
    }

    fn remove_tray(&mut self, hwnd: HWND) {
        if !self.tray {
            return;
        }
        let data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            ..Default::default()
        };
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &data);
        }
        self.tray = false;
    }

    fn balloon(&self, hwnd: HWND, title: &str, body: &str) {
        if !self.tray || !self.state.notifications {
            return;
        }
        let mut data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_INFO,
            dwInfoFlags: NIIF_INFO,
            ..Default::default()
        };
        let title = crate::ui::language::translate(title);
        let body = crate::ui::language::translate(body);
        copy_wide(title, &mut data.szInfoTitle);
        copy_wide(body, &mut data.szInfo);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
        }
    }

    fn on_paint(&mut self, hwnd: HWND) {
        let _ = self.renderer.paint(hwnd, &self.state);
    }

    fn invalidate(&self, hwnd: HWND) {
        unsafe {
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
    }

    fn hits(&self, hwnd: HWND) -> Vec<widgets::HitArea> {
        let (width, height, _) = client_dip(hwnd);
        let shell = layout::compute(width, height, self.state.hint.is_some());
        widgets::layout(&shell, &self.state)
    }

    fn hit(&self, hwnd: HWND, x: f32, y: f32) -> Option<WidgetId> {
        let (_, _, scale) = client_dip(hwnd);
        let hits = self.hits(hwnd);
        widgets::hit_test(&hits, x / scale, y / scale)
    }

    fn update_hover(&mut self, hwnd: HWND, x: f32, y: f32) {
        let hit = self.hit(hwnd, x, y);
        if self.state.hover != hit {
            self.state.hover = hit;
            self.invalidate(hwnd);
        }
        unsafe {
            SetCursor(Some(if hit.is_some() { self.hand } else { self.arrow }));
        }
    }

    fn on_mouse_move(&mut self, hwnd: HWND, x: f32, y: f32) {
        self.update_hover(hwnd, x, y);
        if !self.tracking {
            let mut track = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            unsafe {
                let _ = TrackMouseEvent(&mut track);
            }
            self.tracking = true;
        }
    }

    fn on_mouse_leave(&mut self, hwnd: HWND) {
        self.tracking = false;
        if self.state.hover.is_some() {
            self.state.hover = None;
            self.invalidate(hwnd);
        }
        unsafe {
            SetCursor(Some(self.arrow));
        }
    }

    fn on_mouse_down(&mut self, hwnd: HWND, x: f32, y: f32) {
        unsafe {
            let _ = SetFocus(Some(hwnd));
        }
        let hit = self.hit(hwnd, x, y);
        if self.state.menu.is_some() && !matches!(hit, Some(WidgetId::MenuItem(_))) {
            self.state.apply(Action::CloseMenu);
            self.invalidate(hwnd);
            return;
        }
        if self.state.drive_menu_open
            && !matches!(hit, Some(WidgetId::DriveOption(_)) | Some(WidgetId::DriveLetter))
        {
            self.state.apply(Action::ToggleDriveMenu);
            self.state.pressed = None;
            self.invalidate(hwnd);
            return;
        }
        self.state.focus = hit;
        self.state.keyboard = false;
        self.state.pressed = hit;
        if hit.is_some() {
            unsafe {
                SetCapture(hwnd);
            }
        }
        self.invalidate(hwnd);
    }

    fn on_mouse_up(&mut self, hwnd: HWND, x: f32, y: f32) {
        unsafe {
            let _ = ReleaseCapture();
        }
        let hit = self.hit(hwnd, x, y);
        let pressed = self.state.pressed.take();
        if pressed.is_some() && pressed == hit {
            if let Some(id) = hit {
                self.dispatch(hwnd, id);
            }
        }
        self.update_hover(hwnd, x, y);
        self.invalidate(hwnd);
    }

    fn dispatch(&mut self, hwnd: HWND, id: WidgetId) {
        let action = match id {
            WidgetId::Nav(view) => Action::Navigate(view),
            WidgetId::HeaderPrimary => {
                if self.state.view == View::Activity {
                    Action::ClearActivity
                } else {
                    Action::AddDevice
                }
            }
            WidgetId::HeaderSecondary => Action::OpenMenu(MenuKind::Header),
            WidgetId::StatusPrimary => {
                if matches!(self.state.connection, Connection::Mounted(_)) {
                    Action::OpenExplorer
                } else if matches!(self.state.connection, Connection::Error(_)) {
                    let index = self
                        .state
                        .active_id
                        .as_ref()
                        .and_then(|id| self.state.devices.iter().position(|d| &d.id == id))
                        .unwrap_or(0);
                    Action::ConnectDevice(index)
                } else {
                    Action::ConnectDevice(0)
                }
            }
            WidgetId::StatusSecondary => {
                if matches!(
                    self.state.connection,
                    Connection::Connecting | Connection::Mounted(_)
                ) {
                    Action::Disconnect
                } else {
                    Action::AddDevice
                }
            }
            WidgetId::DeviceRow(index) => { self.open_flyout(hwnd, index as usize); return; }
            WidgetId::SavedForget(index) => {
                self.state.apply(Action::ForgetSaved(index as usize));
                return;
            }
            WidgetId::DevicesAdd => Action::AddDevice,
            WidgetId::DevicesMore => Action::OpenMenu(MenuKind::Devices),
            WidgetId::ActivityMore => Action::OpenMenu(MenuKind::Activity),
            WidgetId::ActivityOpen => Action::Navigate(View::Activity),
            WidgetId::InfoClose => Action::CloseHint,
            WidgetId::SheetClose => Action::CloseSheet,
            WidgetId::SheetPrimary => {
                if matches!(self.state.connection, Connection::Mounted(_)) {
                    Action::OpenExplorer
                } else {
                    Action::ConnectSelected
                }
            }
            WidgetId::SheetSecondary => Action::Disconnect,
            WidgetId::SheetAuto => Action::ToggleSheetAuto,
            WidgetId::ToggleBackground => Action::ToggleBackground,
            WidgetId::ToggleAuto => Action::ToggleAuto,
            WidgetId::ToggleStartup => Action::ToggleStartup,
            WidgetId::ToggleNotifications => Action::ToggleNotifications,
            WidgetId::ToggleLanguage => Action::ToggleLanguage,
            WidgetId::DriveLetter => Action::ToggleDriveMenu,
            WidgetId::DriveOption(letter) => Action::SelectDrive(letter),
            WidgetId::Quit => Action::Quit,
            WidgetId::AboutRepository => Action::OpenUrl(about::REPOSITORY_URL),
            WidgetId::AboutDownload => Action::OpenUrl(about::ANDROID_DOWNLOAD_URL),
            WidgetId::AboutLink(index) => Action::OpenUrl(
                about::LIBRARIES
                    .get(index as usize)
                    .map(|library| library.url)
                    .unwrap_or(""),
            ),
            WidgetId::UpdateCheck => Action::CheckUpdates,
            WidgetId::UpdateStartup | WidgetId::UpdateDialogSkip => Action::ToggleUpdateStartup,
            WidgetId::UpdateInstall => Action::InstallUpdate,
            WidgetId::UpdateNotNow => Action::CloseUpdate,
            WidgetId::MenuItem(index) => {
                let Some(kind) = self.state.menu else {
                    return;
                };
                let Some(entry) = widgets::menu_entries(kind).get(index as usize) else {
                    return;
                };
                entry.action
            }
        };
        self.apply_action(hwnd, action);
        if matches!(id, WidgetId::MenuItem(_)) {
            self.state.menu = None;
            if !matches!(action, Action::Navigate(_)) {
                self.state.focus = None;
            }
        }
        self.invalidate(hwnd);
    }

    fn apply_action(&mut self, hwnd: HWND, action: Action) {
        let outgoing = self.state.apply(action);
        if let Some(outgoing) = outgoing {
            self.send_outgoing(hwnd, outgoing);
        }
        match action {
            Action::Quit => {
                self.quitting = true;
                unsafe {
                    let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            }
            Action::ToggleStartup => {
                if !autostart::set_enabled(self.state.startup) {
                    self.state.log(
                        crate::ui::state::ActivityKind::Error,
                        "Açılışta başlatma ayarı kaydedilemedi.",
                    );
                }
            }
            Action::Navigate(view) => {
                self.state.focus = Some(WidgetId::Nav(view));
            }
            Action::About => {
                self.state.focus = Some(WidgetId::Nav(View::About));
                self.state.menu = None;
            }
            Action::OpenUrl(url) if !url.is_empty() => open_url(url),
            Action::CheckUpdates => {
                if !self.state.update.checking && self.state.update.prompt.is_none() {
                    self.state.update.checking = true;
                    self.show_update_status(UpdateTone::Info, "Güncellemeler denetleniyor…");
                    updater::spawn_check(self.update_tx.clone(), true);
                }
            }
            Action::InstallUpdate => {
                if let Some(prompt) = self.state.update.prompt.as_mut() {
                    if !prompt.downloading {
                        prompt.downloading = true;
                        prompt.progress = 0.0;
                        prompt.error = None;
                        let info = prompt.info.clone();
                        updater::spawn_download(info, self.update_tx.clone());
                    }
                }
            }
            Action::CloseUpdate => {
                self.state.update.prompt = None;
                self.state.focus = None;
                self.state.keyboard = false;
            }
            Action::ToggleUpdateStartup => {
                let skip = !self.state.update.skip_startup;
                self.update_prefs.set_skip_startup_prompt(skip);
                self.state.update.skip_startup = skip;
            }
            Action::OpenMenu(kind) => {
                if !widgets::menu_entries(kind).is_empty() {
                    self.state.focus = Some(WidgetId::MenuItem(0));
                }
            }
            _ => {}
        }
    }

    fn send_outgoing(&mut self, hwnd: HWND, outgoing: Outgoing) {
        match outgoing {
            Outgoing::Connect {
                device_id,
                addr,
                auto_connect,
            } => match addr.parse() {
                Ok(addr) => {
                    let _ = self.worker_tx.send(Cmd::Connect {
                        device_id,
                        addr,
                        auto_connect,
                        code: None,
                    });
                }
                Err(_) => self.state.on_error(&device_id, "Cihaz adresi çözümlenemedi."),
            },
            Outgoing::Disconnect(id) => {
                let _ = self.worker_tx.send(Cmd::Disconnect(id));
            }
            Outgoing::Mount { device_id, drive } => {
                let _ = self.worker_tx.send(Cmd::Mount { device_id, drive: drive.to_string() });
            }
            Outgoing::OpenExplorer(drive) => {
                use windows::core::HSTRING;
                use windows::Win32::UI::Shell::ShellExecuteW;
                use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
                let path = HSTRING::from(format!("{drive}:\\"));
                let op = HSTRING::from("open");
                unsafe {
                    ShellExecuteW(None, &op, &path, None, None, SW_SHOWNORMAL);
                }
            }
        }
        self.invalidate(hwnd);
    }

    fn flyout_devices(&self) -> Vec<FlyoutDevice> {
        self.state
            .devices
            .iter()
            .take(FLYOUT_DEVICE_ROWS)
            .map(|device| {
                let active = self.state.active_id.as_deref() == Some(device.id.as_str());
                let status = match &device.drive {
                    Some(drive) => crate::ui::language::format("Bağlı · {drive}", &[drive]),
                    None if active && matches!(self.state.connection, Connection::Connecting) => {
                        "Cihaz onayı bekleniyor…".to_string()
                    }
                    None => "Bağlantıya hazır".to_string(),
                };
                FlyoutDevice {
                    name: device.label().to_string(),
                    status,
                }
            })
            .collect()
    }

    fn devices_flyout_view(&self) -> FlyoutView {
        FlyoutView {
            devices: self.flyout_devices(),
            ..FlyoutView::default()
        }
    }

    fn open_devices_flyout(&mut self) {
        self.pending_pairing = None;
        self.state.sheet = None;
        self.flyout_device = None;
        self.flyout_auto = false;
        flyout::show_devices(self.flyout, self.devices_flyout_view());
    }

    fn show_main_window(&mut self, hwnd: HWND) {
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
            let _ = SetForegroundWindow(hwnd);
        }
        self.invalidate(hwnd);
    }

    fn show_tray_menu(&mut self, hwnd: HWND) {
        unsafe {
            let Ok(menu) = CreatePopupMenu() else {
                return;
            };
            let app_label = crate::ui::language::t("Uygulama ekranı");
            let app_label: Vec<u16> = app_label
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            let devices_label = crate::ui::language::t("Cihazlar");
            let devices_label: Vec<u16> = devices_label
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            let exit_label = crate::ui::language::t("Çıkış");
            let exit_label: Vec<u16> = exit_label
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            let _ = AppendMenuW(menu, MF_STRING, 1, PCWSTR(app_label.as_ptr()));
            let _ = AppendMenuW(menu, MF_STRING, 2, PCWSTR(devices_label.as_ptr()));
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(menu, MF_STRING, 3, PCWSTR(exit_label.as_ptr()));

            let mut point = POINT::default();
            let _ = GetCursorPos(&mut point);
            let _ = SetForegroundWindow(hwnd);
            let command = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN,
                point.x,
                point.y,
                None,
                hwnd,
                None,
            )
            .0;
            let _ = DestroyMenu(menu);
            let _ = PostMessageW(Some(hwnd), 0, WPARAM(0), LPARAM(0));

            match command {
                1 => self.show_main_window(hwnd),
                2 => self.open_devices_flyout(),
                3 => self.apply_action(hwnd, Action::Quit),
                _ => {}
            }
        }
    }

    fn flyout_view(&self, index: usize) -> FlyoutView {
        let Some(device) = self.state.devices.get(index) else {
            return FlyoutView::default();
        };
        let active = self.state.active_id.as_deref() == Some(device.id.as_str());
        let (status, mounted, connecting) = match &device.drive {
            Some(drive) => (crate::ui::language::format("Bağlı · {drive}", &[drive]), true, false),
            None if active && matches!(self.state.connection, Connection::Connecting) => {
                ("Cihaz onayı bekleniyor…".to_string(), false, true)
            }
            None => ("Bağlantıya hazır".to_string(), false, false),
        };
        FlyoutView {
            name: device.label().to_string(),
            devices: Vec::new(),
            status,
            auto: self.state.saved_auto(&device.id),
            auto_open: self.state.saved_auto_open(&device.id),
            mounted,
            connecting,
            mode: ConnectMode::Quick,
            page: FlyoutPage::Connect,
            code: String::new(),
            result_ok: false,
            result_drive: String::new(),
            result_error: String::new(),
            focus: 5,
            focus_visible: false,
            tick: 0,
            hover: 0,
            pressed: 0,
        }
    }

    fn open_flyout(&mut self, _hwnd: HWND, index: usize) {
        let Some(device) = self.state.devices.get(index) else {
            return;
        };
        self.pending_pairing = None;
        self.state.sheet = Some(index);
        self.state.active_id = Some(device.id.clone());
        self.flyout_device = Some(device.id.clone());
        self.flyout_auto = false;
        flyout::reset_mode(self.flyout);
        let view = self.flyout_view(index);
        flyout::set_view(self.flyout, view);
        flyout::show(self.flyout);
    }

    fn connect_secure(&mut self, code: String) {
        let Some(id) = self.flyout_device.clone() else {
            return;
        };
        let Some(device) = self.state.devices.iter().find(|device| device.id == id) else {
            return;
        };
        let addr = format!("{}:{}", device.addr, device.port);
        let Ok(addr) = addr.parse() else {
            return;
        };
        let device_id = device.id.clone();
        let label = device.label().to_string();
        let auto_connect = self.state.is_auto(&device_id);
        self.pending_pairing = None;
        self.flyout_auto = false;
        self.state.active_id = Some(device_id.clone());
        if let Some(index) = self.state.devices.iter().position(|d| d.id == device_id) {
            self.state.sheet = Some(index);
        }
        self.state.connection = Connection::Connecting;
        let message = crate::ui::language::format("{label} cihazına güvenli bağlantı kuruluyor", &[&label]);
        self.state
            .log(crate::ui::state::ActivityKind::Connect, &message);
        let _ = self.worker_tx.send(Cmd::Connect {
            device_id,
            addr,
            auto_connect,
            code: Some(code),
        });
    }

    fn show_auto_pairing(&mut self, hwnd: HWND, device_id: &str, code: &str) {
        if self.flyout_device.is_some()
            || self.state.active_id.as_deref() != Some(device_id)
            || !matches!(self.state.connection, Connection::Connecting)
        {
            return;
        }
        let Some(index) = self
            .state
            .devices
            .iter()
            .position(|device| device.id == device_id)
        else {
            return;
        };
        self.state.sheet = Some(index);
        self.flyout_device = Some(device_id.to_string());
        self.flyout_auto = true;
        flyout::reset_mode(self.flyout);
        let mut view = self.flyout_view(index);
        view.focus = 3;
        flyout::set_view(self.flyout, view);
        flyout::pair_with_code(self.flyout, code);
        flyout::show(self.flyout);
        self.invalidate(hwnd);
    }

    fn update_flyout(&mut self) {
        if let Some(id) = self.flyout_device.clone() {
            if let Some(index) = self.state.devices.iter().position(|device| device.id == id) {
                let view = self.flyout_view(index);
                flyout::set_view(self.flyout, view);
            }
        } else if flyout::page(self.flyout) == FlyoutPage::Devices {
            flyout::set_view(self.flyout, self.devices_flyout_view());
        }
    }

    fn show_update_status(&mut self, tone: UpdateTone, message: impl Into<String>) {
        let message = message.into();
        self.state.update.show_status(tone, crate::ui::language::translate(&message).to_string());
        self.update_status_until = Some(Instant::now() + Duration::from_secs(3));
    }

    fn drain_updater(&mut self, hwnd: HWND) {
        let mut changed = false;
        while let Ok(event) = self.update_rx.try_recv() {
            changed = true;
            match event {
                UpdateEvent::Checked {
                    user_initiated,
                    result,
                } => {
                    self.state.update.checking = false;
                    match result {
                        Ok(Some(info)) => {
                            self.state.update.prompt = Some(UpdatePrompt {
                                info,
                                offer_skip: !user_initiated,
                                downloading: false,
                                progress: 0.0,
                                error: None,
                            });
                            self.state.update.status = None;
                            self.update_status_until = None;
                            self.state.menu = None;
                            self.state.focus = Some(WidgetId::UpdateInstall);
                            self.state.keyboard = true;
                        }
                        Ok(None) => {
                            if user_initiated {
                                self.show_update_status(
                                    UpdateTone::Success,
                                    crate::ui::language::format("NearMount v{} güncel sürümdür.", &[about::VERSION]),
                                );
                            }
                        }
                        Err(error) => {
                            if user_initiated {
                                self.show_update_status(
                                    UpdateTone::Error,
                                    crate::ui::language::format("Güncellemeler denetlenemedi: {error}", &[&error]),
                                );
                            }
                        }
                    }
                }
                UpdateEvent::DownloadProgress(fraction) => {
                    if let Some(prompt) = self.state.update.prompt.as_mut() {
                        prompt.progress = fraction;
                    }
                }
                UpdateEvent::Downloaded(result) => {
                    let has_prompt = self.state.update.prompt.is_some();
                    if let Some(prompt) = self.state.update.prompt.as_mut() {
                        prompt.downloading = false;
                    }
                    if !has_prompt {
                        if let Ok(path) = result {
                            let _ = std::fs::remove_file(path);
                        }
                        continue;
                    }
                    match result {
                        Ok(path) => {
                            let expected_sha256 = self
                                .state
                                .update
                                .prompt
                                .as_ref()
                                .map(|prompt| prompt.info.expected_sha256.clone())
                                .unwrap_or_default();
                            match updater::launch_installer(&path, &expected_sha256) {
                            Ok(()) => {
                                // Always quit for an update, even in
                                // background/tray mode, so the installer can
                                // replace the running executable.
                                self.quitting = true;
                                unsafe {
                                    let _ = PostMessageW(
                                        Some(hwnd),
                                        WM_CLOSE,
                                        WPARAM(0),
                                        LPARAM(0),
                                    );
                                }
                            }
                            Err(error) => {
                                if let Some(prompt) = self.state.update.prompt.as_mut() {
                                    prompt.error = Some(error);
                                }
                            }
                            }
                        }
                        Err(error) => {
                            if let Some(prompt) = self.state.update.prompt.as_mut() {
                                prompt.error = Some(error);
                            }
                        }
                    }
                }
            }
        }
        if let Some(deadline) = self.update_status_until {
            if Instant::now() >= deadline {
                self.state.update.status = None;
                self.update_status_until = None;
                changed = true;
            }
        }
        if changed {
            self.invalidate(hwnd);
        }
    }

    fn drain_worker(&mut self, hwnd: HWND) {
        let mut changed = false;
        while let Ok(event) = self.worker_rx.try_recv() {
            changed = true;
            match event {
                AppEvent::Devices(devices) => {
                    let devices: Vec<crate::ui::state::Device> = devices
                        .into_iter()
                        .map(|d| crate::ui::state::Device {
                            id: d.id,
                            name: d.name,
                            model: d.model,
                            addr: d.addr.to_string(),
                            port: d.port,
                            drive: None,
                            free: None,
                        })
                        .collect();
                    let fresh_id = devices
                        .iter()
                        .rev()
                        .find(|device| {
                            !self
                                .state
                                .devices
                                .iter()
                                .any(|known| known.id == device.id)
                        })
                        .map(|device| device.id.clone());
                    if let Some(fresh) = self.state.on_devices(devices) {
                        if fresh_id.is_some() {
                            self.notified_device = fresh_id;
                        }
                        self.balloon(hwnd, "Yeni cihaz", &crate::ui::language::format("{fresh} cihazı ağda algılandı.", &[&fresh]));
                    }
                    if let Some(index) = self.state.take_auto_connect() {
                        if let Some(out) = self.state.apply(Action::ConnectDevice(index)) {
                            self.send_outgoing(hwnd, out);
                        }
                    }
                    if self.flyout_device.as_ref().is_some_and(|id| {
                        !self.state.devices.iter().any(|device| &device.id == id)
                    }) {
                        self.flyout_device = None;
                        self.flyout_auto = false;
                        self.state.sheet = None;
                        flyout::hide(self.flyout);
                    }
                }
                AppEvent::Connected(device_id) => {
                    let remembered_name = self
                        .state
                        .devices
                        .iter()
                        .find(|device| device.id == device_id)
                        .map(|device| device.label().to_string())
                        .unwrap_or_else(|| device_id.clone());
                    self.state.remember_device(&device_id, &remembered_name);
                    if self
                        .pending_pairing
                        .as_ref()
                        .is_some_and(|(id, _)| *id == device_id)
                    {
                        self.pending_pairing = None;
                        unsafe {
                            let _ = KillTimer(Some(hwnd), TIMER_PAIRING);
                        }
                    }
                    if self.flyout_auto
                        && self.flyout_device.as_deref() == Some(device_id.as_str())
                    {
                        self.flyout_device = None;
                        self.flyout_auto = false;
                        self.state.sheet = None;
                        flyout::hide(self.flyout);
                    }
                    if self.state.active_id.as_deref() == Some(device_id.as_str()) {
                        if let Some(out) = self.state.on_connected(&device_id) {
                            self.send_outgoing(hwnd, out);
                        }
                    } else {
                        // The user cancelled while the approval was pending.
                        let _ = self.worker_tx.send(Cmd::Disconnect(device_id));
                    }
                }
                AppEvent::Mounted(device_id, drive) => {
                    if let Some(letter) = drive.chars().next() {
                        self.state.on_mounted(&device_id, letter);
                    }
                    flyout::on_mounted(self.flyout, &drive);
                    if self.state.is_auto(&device_id) && self.state.saved_auto_open(&device_id) {
                        self.state.sheet = None;
                        flyout::hide(self.flyout);
                        self.apply_action(hwnd, Action::OpenExplorer);
                    }
                }
                AppEvent::Volume(device_id, total, free) => {
                    self.state.on_volume(&device_id, total, free)
                }
                AppEvent::VerificationCode(device_id, code) => {
                    if self.flyout_device.as_deref() == Some(device_id.as_str()) {
                        flyout::set_code(self.flyout, &code);
                    } else if self.flyout_device.is_none() {
                        // Auto-connect: show the same verification code on
                        // Windows only if the phone is actually waiting for
                        // approval (trusted devices connect almost at once).
                        self.pending_pairing = Some((device_id, code));
                        unsafe {
                            let _ = SetTimer(Some(hwnd), TIMER_PAIRING, 300, None);
                        }
                    }
                }
                AppEvent::ConnectFailed(device_id, error)
                | AppEvent::MountFailed(device_id, error)
                | AppEvent::ConnectionLost(device_id, error) => {
                    if self
                        .pending_pairing
                        .as_ref()
                        .is_some_and(|(id, _)| *id == device_id)
                    {
                        self.pending_pairing = None;
                        unsafe {
                            let _ = KillTimer(Some(hwnd), TIMER_PAIRING);
                        }
                    }
                    let lost = error.contains("Bağlantı kesildi")
                        || error.contains("paylaşımı durdurdu")
                        || error.contains("Connection closed")
                        || error.contains("stopped sharing");
                    let device_name = self
                        .state
                        .devices
                        .iter()
                        .find(|d| d.id == device_id)
                        .map(|d| d.label().to_string())
                        .unwrap_or_else(|| "Cihaz".to_string());
                    let was_mounted = self
                        .state
                        .devices
                        .iter()
                        .any(|d| d.id == device_id && d.drive.is_some());
                    self.state.on_unmounted(&device_id);
                    let friendly = if error.contains("mount") || error.contains("Dokan") {
                        "Sürücü bağlanamadı. Dokan sürücüsünü kontrol edin."
                    } else if error.contains("denied") || error.contains("redded") {
                        "Bağlantı cihazdan reddedildi."
                    } else if error.contains("lost") || error.contains("kesildi") {
                        "Bağlantı kesildi. Cihazdaki paylaşım durumunu kontrol edin."
                    } else {
                        "Cihaza ulaşılamadı. Her iki cihazın da aynı ağa bağlı olduğundan emin olun."
                    };
                    self.state.on_error(&device_id, friendly);
                    flyout::on_failed(self.flyout, friendly);
                    if was_mounted || lost {
                        self.balloon(hwnd, "Bağlantı kesildi", &crate::ui::language::format("{device_name} bağlantısı kesildi.", &[&device_name]));
                    }
                }
                AppEvent::SharingStopped(device_id) => {
                    let device_name = self
                        .state
                        .devices
                        .iter()
                        .find(|d| d.id == device_id)
                        .map(|d| d.label().to_string())
                        .unwrap_or_else(|| "Cihaz".to_string());
                    let was_mounted = self
                        .state
                        .devices
                        .iter()
                        .any(|d| d.id == device_id && d.drive.is_some());
                    self.state.on_unmounted(&device_id);
                    self.state.on_error(&device_id, "Cihaz paylaşımı durdurdu.");
                    flyout::on_failed(self.flyout, "Cihaz paylaşımı durdurdu.");
                    if was_mounted {
                        self.balloon(
                            hwnd,
                            "Bağlantı kesildi",
                            &crate::ui::language::format("{device_name} cihazı paylaşımı durdurdu.", &[&device_name]),
                        );
                    }
                }
                AppEvent::Unmounted(device_id) => self.state.on_unmounted(&device_id),
                AppEvent::Log(message) => self.state.on_log(message),
                AppEvent::Stats(stats) => {
                    // Opt-in diagnostics for measuring protocol traffic:
                    // set NEARMOUNT_STATS_LOG to a file path before launching.
                    let mark = (stats.requests, stats.read_bytes, stats.write_bytes);
                    if mark != self.stats_mark {
                        self.stats_mark = mark;
                        if let Some(path) = std::env::var_os("NEARMOUNT_STATS_LOG") {
                            use std::io::Write;
                            let millis = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .map(|d| d.as_millis())
                                .unwrap_or(0);
                            if let Ok(mut file) = std::fs::OpenOptions::new()
                                .create(true)
                                .append(true)
                                .open(path)
                            {
                                let _ = writeln!(
                                    file,
                                    "{millis} requests={} read_bytes={} write_bytes={}",
                                    stats.requests, stats.read_bytes, stats.write_bytes
                                );
                            }
                        }
                    }
                }
            }
        }
        if changed {
            self.update_flyout();
            self.invalidate(hwnd);
        }
    }

    fn focus_step(&mut self, hwnd: HWND, forward: bool) {
        let hits = self.hits(hwnd);
        if hits.is_empty() {
            return;
        }
        let index = self
            .state
            .focus
            .and_then(|focus| hits.iter().position(|hit| hit.id == focus));
        let next = match index {
            Some(index) => {
                if forward {
                    (index + 1) % hits.len()
                } else {
                    (index + hits.len() - 1) % hits.len()
                }
            }
            None => {
                if forward {
                    0
                } else {
                    hits.len() - 1
                }
            }
        };
        self.state.focus = Some(hits[next].id);
        self.state.keyboard = true;
        self.invalidate(hwnd);
    }

    fn on_key(&mut self, hwnd: HWND, vk: u16) {
        if self.state.drive_menu_open && vk == VK_ESCAPE.0 {
            self.state.apply(Action::ToggleDriveMenu);
            self.invalidate(hwnd);
            return;
        }
        if self.state.drive_menu_open && (vk == VK_UP.0 || vk == VK_DOWN.0) {
            self.state.scroll_drive_menu(if vk == VK_UP.0 { -1 } else { 1 });
            self.invalidate(hwnd);
            return;
        }
        if vk == VK_TAB.0 {
            let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
            self.focus_step(hwnd, !shift);
        } else if vk == VK_RETURN.0 || vk == VK_SPACE.0 {
            if let Some(focus) = self.state.focus {
                self.dispatch(hwnd, focus);
            }
        } else if vk == VK_ESCAPE.0 {
            if self.state.update.prompt.is_some() {
                self.apply_action(hwnd, Action::CloseUpdate);
            } else if self.state.menu.is_some() {
                self.state.apply(Action::CloseMenu);
            } else if self.state.hint.is_some() {
                self.state.apply(Action::CloseHint);
            }
            self.invalidate(hwnd);
        }
    }

    fn on_set_cursor(&self, hwnd: HWND) -> LRESULT {
        let mut point = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut point);
            let _ = ScreenToClient(hwnd, &mut point);
        }
        let hit = self.hit(hwnd, point.x as f32, point.y as f32);
        unsafe {
            SetCursor(Some(if hit.is_some() { self.hand } else { self.arrow }));
        }
        LRESULT(1)
    }
}

impl Drop for App {
    fn drop(&mut self) {
        // Closing the window must release every Dokan mount and QUIC session
        // before the process exits; the installer replaces this executable.
        let _ = self.worker_tx.send(Cmd::Shutdown);
        if self
            .worker_done
            .recv_timeout(Duration::from_secs(5))
            .is_err()
        {
            eprintln!("NearMount network worker did not stop within 5s");
        }
    }
}

fn client_dip(hwnd: HWND) -> (f32, f32, f32) {
    let mut rect = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut rect);
    }
    let width = (rect.right - rect.left).max(1) as f32;
    let height = (rect.bottom - rect.top).max(1) as f32;
    let dpi = unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd) } as f32;
    let scale = (dpi / 96.0).max(0.5);
    (width / scale, height / scale, scale)
}

pub fn run() -> Result<()> {
    // A background/tray launch must never steal focus or pop the main window
    // when another NearMount instance is already running. Normal launches
    // (for example the desktop shortcut) still activate the existing window.
    let background_start = std::env::args().any(|arg| arg == "--background");

    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }

    let hinstance = unsafe { GetModuleHandleW(None)? };
    let hinstance = HINSTANCE(hinstance.0);
    let cursor = unsafe { LoadCursorW(None, IDC_ARROW)? };
    let window_icon = load_app_icon();

    // Only one NearMount instance may own the tray icon and the worker.
    let mutex = unsafe { CreateMutexW(None, false, SINGLE_INSTANCE_MUTEX) };
    let _mutex_guard = match mutex {
        Ok(handle) => {
            if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
                if !background_start {
                    if let Ok(existing) = unsafe { FindWindowW(CLASS_NAME, WINDOW_TITLE) } {
                        if !existing.0.is_null() {
                            unsafe {
                                let _ = ShowWindow(existing, SW_SHOWNORMAL);
                                let _ = SetForegroundWindow(existing);
                            }
                        }
                    }
                }
                return Ok(());
            }
            Some(handle)
        }
        Err(_) => None,
    };

    let wc = WNDCLASSW {
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(wndproc),
        hInstance: hinstance,
        hIcon: window_icon.unwrap_or_default(),
        hCursor: cursor,
        hbrBackground: HBRUSH::default(),
        lpszClassName: CLASS_NAME,
        ..Default::default()
    };
    if unsafe { RegisterClassW(&wc) } == 0 {
        return Err(Error::from_win32());
    }

    let app = Box::into_raw(Box::new(App::new()?));
    let hwnd = match unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            CLASS_NAME,
            WINDOW_TITLE,
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            1024,
            768,
            None,
            None,
            Some(hinstance),
            Some(app as *const c_void),
        )
    } {
        Ok(hwnd) => hwnd,
        Err(error) => {
            drop(unsafe { Box::from_raw(app) });
            return Err(error);
        }
    };

    let app = app_ptr(hwnd);
    if !app.is_null() {
        unsafe { (*app).flyout = flyout::create(hwnd).unwrap_or_default() };
    }
    unsafe {
        if background_start {
            let _ = ShowWindow(hwnd, SW_HIDE);
        } else {
            let _ = ShowWindow(hwnd, SW_SHOW);
        }
        let _ = UpdateWindow(hwnd);
    }

    let mut msg = MSG::default();
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.as_bool() {
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}

fn copy_wide(value: &str, target: &mut [u16]) {
    let wide: Vec<u16> = value.encode_utf16().take(target.len().saturating_sub(1)).collect();
    target[..wide.len()].copy_from_slice(&wide);
    target[wide.len()] = 0;
}

fn open_url(url: &str) {
    use windows::core::HSTRING;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let target = HSTRING::from(url);
    let operation = HSTRING::from("open");
    unsafe {
        ShellExecuteW(None, &operation, &target, None, None, SW_SHOWNORMAL);
    }
}

fn app_ptr(hwnd: HWND) -> *mut App {
    unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut App }
}

fn mouse_xy(lparam: LPARAM) -> (f32, f32) {
    let x = (lparam.0 & 0xFFFF) as u16 as i16 as f32;
    let y = ((lparam.0 >> 16) & 0xFFFF) as u16 as i16 as f32;
    (x, y)
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_NCCREATE => {
            let create = unsafe {
                &*(lparam.0 as *const windows::Win32::UI::WindowsAndMessaging::CREATESTRUCTW)
            };
            let app = unsafe { Box::from_raw(create.lpCreateParams as *mut App) };
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(app) as isize);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_CREATE => {
            let dark: i32 = 1;
            unsafe {
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_USE_IMMERSIVE_DARK_MODE,
                    &dark as *const _ as *const c_void,
                    size_of::<i32>() as u32,
                );
                let preference = DWMWCP_ROUND;
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_WINDOW_CORNER_PREFERENCE,
                    &preference as *const _ as *const c_void,
                    size_of::<windows::Win32::Graphics::Dwm::DWM_WINDOW_CORNER_PREFERENCE>() as u32,
                );
            }
            let app = app_ptr(hwnd);
            if !app.is_null() {
                unsafe {
                    (*app).add_tray(hwnd);
                    if let Some(icon) = (*app).icon {
                        SendMessageW(
                            hwnd,
                            WM_SETICON,
                            Some(WPARAM(ICON_BIG as usize)),
                            Some(LPARAM(icon.0 as isize)),
                        );
                        SendMessageW(
                            hwnd,
                            WM_SETICON,
                            Some(WPARAM(ICON_SMALL as usize)),
                            Some(LPARAM(icon.0 as isize)),
                        );
                    }
                    SetTimer(Some(hwnd), TIMER_WORKER, 100, None);
                }
            }
            LRESULT(0)
        }
        WM_PAINT => {
            let app = app_ptr(hwnd);
            let mut ps = PAINTSTRUCT::default();
            unsafe {
                let _ = BeginPaint(hwnd, &mut ps);
                if !app.is_null() {
                    (*app).on_paint(hwnd);
                }
                let _ = EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        WM_SIZE => {
            let app = app_ptr(hwnd);
            if !app.is_null() {
                unsafe {
                    (*app).on_size();
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let app = app_ptr(hwnd);
            if !app.is_null() {
                let (x, y) = mouse_xy(lparam);
                unsafe { (*app).on_mouse_move(hwnd, x, y) };
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let app = app_ptr(hwnd);
            if !app.is_null() {
                let delta = ((wparam.0 >> 16) as i16) as i32;
                let steps = -delta / 120;
                if steps != 0 {
                    unsafe {
                        (*app).state.scroll_drive_menu(steps);
                    }
                    unsafe {
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                }
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            let app = app_ptr(hwnd);
            if !app.is_null() {
                unsafe { (*app).on_mouse_leave(hwnd) };
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let app = app_ptr(hwnd);
            if !app.is_null() {
                let (x, y) = mouse_xy(lparam);
                unsafe { (*app).on_mouse_down(hwnd, x, y) };
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let app = app_ptr(hwnd);
            if !app.is_null() {
                let (x, y) = mouse_xy(lparam);
                unsafe { (*app).on_mouse_up(hwnd, x, y) };
            }
            LRESULT(0)
        }
        WM_SETCURSOR => {
            let hit_test = (lparam.0 & 0xFFFF) as u32;
            if hit_test == HTCLIENT {
                let app = app_ptr(hwnd);
                if !app.is_null() {
                    return unsafe { (*app).on_set_cursor(hwnd) };
                }
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_KEYDOWN => {
            let app = app_ptr(hwnd);
            if !app.is_null() {
                unsafe { (*app).on_key(hwnd, wparam.0 as u16) };
            }
            LRESULT(0)
        }
        WM_KILLFOCUS => {
            let app = app_ptr(hwnd);
            if !app.is_null() {
                unsafe {
                    (*app).state.keyboard = false;
                    (*app).state.pressed = None;
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
            LRESULT(0)
        }
        WM_APP_FLYOUT => {
            let app = app_ptr(hwnd);
            if !app.is_null() {
                unsafe {
                let page = flyout::page((*app).flyout);
                match wparam.0 {
                    n if n >= 10 => {
                        (*app).open_flyout(hwnd, n - 10);
                    }
                    1 => {
                        if matches!((*app).state.connection, Connection::Connecting) {
                            (*app).apply_action(hwnd, Action::Disconnect);
                        }
                        (*app).state.sheet = None;
                        (*app).flyout_auto = false;
                        flyout::hide((*app).flyout);
                    }
                    2 => {
                        (*app).flyout_auto = false;
                        if matches!((*app).state.connection, Connection::Mounted(_)) {
                            (*app).apply_action(hwnd, Action::OpenExplorer);
                            (*app).state.sheet = None;
                            flyout::hide((*app).flyout);
                        } else if page == FlyoutPage::Result && flyout::result_ok((*app).flyout) {
                            (*app).apply_action(hwnd, Action::OpenExplorer);
                            (*app).state.sheet = None;
                            flyout::hide((*app).flyout);
                        } else if flyout::mode((*app).flyout) == ConnectMode::Secure {
                            let code = flyout::code((*app).flyout);
                            (*app).connect_secure(code);
                            (*app).update_flyout();
                        } else {
                            (*app).apply_action(hwnd, Action::ConnectSelected);
                            (*app).update_flyout();
                        }
                    }
                    3 => {
                        if page == FlyoutPage::Result {
                            (*app).state.sheet = None;
                            flyout::hide((*app).flyout);
                        } else {
                            (*app).apply_action(hwnd, Action::Disconnect);
                            (*app).update_flyout();
                        }
                    }
                    4 => {
                        if page == FlyoutPage::Result && flyout::result_ok((*app).flyout) {
                            (*app).apply_action(hwnd, Action::ToggleSheetAutoOpen);
                        } else {
                            (*app).apply_action(hwnd, Action::ToggleSheetAuto);
                        }
                        (*app).update_flyout();
                    }
                    5 => {
                        (*app).apply_action(hwnd, Action::ToggleSheetAutoOpen);
                        (*app).update_flyout();
                    }
                    _ => {}
                }
                let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
            LRESULT(0)
        }
        WM_APP_TRAY => {
            let app = app_ptr(hwnd);
            let action = lparam.0 as u32;
            if !app.is_null() {
                unsafe {
                    match action {
                        // Balloon click: show the connection screen; only bring
                        // the main window along when it is already open.
                        1029 => {
                            if IsWindowVisible(hwnd).as_bool() {
                                let _ = ShowWindow(hwnd, SW_SHOW);
                                let _ = SetForegroundWindow(hwnd);
                            }
                            if !(*app).state.devices.is_empty() {
                                let index = (*app)
                                    .notified_device
                                    .as_ref()
                                    .and_then(|id| {
                                        (*app).state.devices.iter().position(|d| &d.id == id)
                                    })
                                    .unwrap_or(0);
                                (*app).open_flyout(hwnd, index);
                            } else {
                                (*app).open_devices_flyout();
                            }
                            let _ = InvalidateRect(Some(hwnd), None, false);
                        }
                        0x0205 => (*app).show_tray_menu(hwnd),
                        0x0202 | 0x0203 => (*app).show_main_window(hwnd),
                        _ => {}
                    }
                }
            }
            LRESULT(0)
        }
        WM_TIMER => {
            let app = app_ptr(hwnd);
            if !app.is_null() {
                unsafe {
                    if wparam.0 == TIMER_PAIRING {
                        let _ = KillTimer(Some(hwnd), TIMER_PAIRING);
                        if let Some((device_id, code)) = (*app).pending_pairing.take() {
                            (*app).show_auto_pairing(hwnd, &device_id, &code);
                        }
                    } else {
                        (*app).drain_worker(hwnd);
                        (*app).drain_updater(hwnd);
                    }
                }
            }
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_GETMINMAXINFO => {
            let info = unsafe { &mut *(lparam.0 as *mut MINMAXINFO) };
            let dpi = unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd) } as f32;
            let scale = if dpi > 0.0 { dpi / 96.0 } else { 1.0 };
            info.ptMinTrackSize = POINT {
                x: (768.0 * scale).round() as i32,
                y: (560.0 * scale).round() as i32,
            };
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let suggested = unsafe { &*(lparam.0 as *const RECT) };
            let width = suggested.right - suggested.left;
            let height = suggested.bottom - suggested.top;
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    suggested.left,
                    suggested.top,
                    width,
                    height,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                let app = app_ptr(hwnd);
                if !app.is_null() {
                    (*app).on_size();
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
            LRESULT(0)
        }
        WM_SYSCOMMAND => {
            // The title-bar X / Alt+F4 (SC_CLOSE) keeps the app in the tray
            // when background mode is on. A direct WM_CLOSE (installer
            // Restart Manager, `taskkill`) must terminate the process.
            let command = (wparam.0 & 0xFFF0) as u32;
            let app = app_ptr(hwnd);
            let hide_to_tray = command == SC_CLOSE
                && !app.is_null()
                && unsafe { (*app).state.background && !(*app).quitting };
            if hide_to_tray {
                unsafe {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                }
                LRESULT(0)
            } else {
                unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
            }
        }
        WM_QUERYENDSESSION => {
            // Restart Manager (Inno Setup CloseApplications) asks via
            // ENDSESSION_CLOSEAPP; shut down instead of hiding to the tray.
            let app = app_ptr(hwnd);
            if !app.is_null() && (lparam.0 as u32 & ENDSESSION_CLOSEAPP) != 0 {
                unsafe {
                    (*app).quitting = true;
                    let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            }
            LRESULT(1)
        }
        WM_ENDSESSION => {
            if wparam.0 != 0 {
                let app = app_ptr(hwnd);
                if !app.is_null() {
                    unsafe {
                        (*app).quitting = true;
                    }
                }
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            let app = app_ptr(hwnd);
            if !app.is_null() {
                unsafe {
                    (*app).quitting = true;
                }
            }
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            let app = app_ptr(hwnd);
            if !app.is_null() {
                unsafe {
                    (*app).remove_tray(hwnd);
                }
            }
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_WORKER);
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        WM_NCDESTROY => {
            let app = app_ptr(hwnd);
            if !app.is_null() {
                unsafe {
                    if let Some(icon) = (*app).icon {
                        let _ = DestroyIcon(icon);
                    }
                    drop(Box::from_raw(app));
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                }
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
