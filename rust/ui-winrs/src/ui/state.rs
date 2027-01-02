//! UI state, discovered devices and the connection state.

use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Connection,
    Activity,
    Saved,
    About,
    Settings,
}

impl View {
    pub fn title(self) -> &'static str {
        crate::ui::language::translate(match self {
            View::Connection => "Bağlantı",
            View::Activity => "Son işlemler",
            View::Saved => "Kayıtlı cihazlar",
            View::About => "Hakkında",
            View::Settings => "Ayarlar",
        })
    }

    pub fn subtitle(self) -> &'static str {
        crate::ui::language::translate(match self {
            View::Connection => "Cihazlar arası sürücü erişimi.",
            View::Activity => "Gerçekleştirilen işlemler burada listelenir.",
            View::Saved => "Güvenilen cihazlar ve otomatik bağlantı ayarları.",
            View::About => "Uygulama, sürüm ve üçüncü taraf bileşenler.",
            View::Settings => "Uygulama tercihleri.",
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuKind {
    Header,
    Devices,
    Activity,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WidgetId {
    Nav(View),
    HeaderPrimary,
    HeaderSecondary,
    StatusPrimary,
    StatusSecondary,
    DevicesAdd,
    DeviceRow(u8),
    SavedForget(u8),
    DevicesMore,
    ActivityMore,
    ActivityOpen,
    InfoClose,
    SheetClose,
    SheetPrimary,
    SheetSecondary,
    SheetAuto,
    ToggleBackground,
    ToggleAuto,
    ToggleStartup,
    ToggleNotifications,
    ToggleLanguage,
    DriveLetter,
    DriveOption(char),
    Quit,
    AboutRepository,
    AboutDownload,
    AboutLink(u8),
    UpdateCheck,
    UpdateStartup,
    UpdateInstall,
    UpdateNotNow,
    UpdateDialogSkip,
    MenuItem(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Navigate(View),
    OpenMenu(MenuKind),
    CloseMenu,
    ConnectDevice(usize),
    ForgetSaved(usize),
    CloseSheet,
    ConnectSelected,
    ToggleSheetAuto,
    ToggleSheetAutoOpen,
    Disconnect,
    OpenExplorer,
    ToggleBackground,
    ToggleAuto,
    ToggleStartup,
    ToggleNotifications,
    ToggleLanguage,
    ToggleDriveMenu,
    SelectDrive(char),
    ClearActivity,
    About,
    OpenUrl(&'static str),
    CheckUpdates,
    InstallUpdate,
    CloseUpdate,
    ToggleUpdateStartup,
    AddDevice,
    CloseHint,
    Quit,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outgoing {
    Connect {
        device_id: String,
        addr: String,
        auto_connect: bool,
    },
    Disconnect(String),
    Mount { device_id: String, drive: char },
    OpenExplorer(char),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub model: String,
    pub addr: String,
    pub port: u16,
    pub drive: Option<String>,
    pub free: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedDevice {
    pub id: String,
    pub name: String,
    pub auto: bool,
    pub auto_open: bool,
    /// True after at least one successful connection; remembered devices
    /// reconnect through the trusted path and do not ask for a code again.
    pub paired: bool,
}

fn saved_store_path() -> std::path::PathBuf {
    crate::paths::data_file("saved-devices.txt")
}

fn parse_saved_text(text: &str) -> Vec<SavedDevice> {
    text.lines()
        .filter_map(|line| {
            let mut parts = line.split('\t');
            let id = parts.next()?.trim();
            let name = parts.next()?.trim();
            let auto = parts.next().map(str::trim) == Some("1");
            // Older three-column files had no auto-open choice; keep the old
            // behaviour of opening Explorer after an automatic mount.
            let auto_open = parts
                .next()
                .map(str::trim)
                .map(|value| value != "0")
                .unwrap_or(true);
            // Older rows predate the paired column and were saved by an
            // earlier successful pairing, so keep them remembered.
            let paired = parts
                .next()
                .map(str::trim)
                .map(|value| value != "0")
                .unwrap_or(true);
            if id.is_empty() {
                None
            } else {
                Some(SavedDevice {
                    id: id.to_string(),
                    name: name.to_string(),
                    auto,
                    auto_open,
                    paired,
                })
            }
        })
        .collect()
}

fn format_saved_text(saved: &[SavedDevice]) -> String {
    saved
        .iter()
        .map(|device| {
            format!(
                "{}\t{}\t{}\t{}\t{}\n",
                device.id,
                device.name,
                if device.auto { "1" } else { "0" },
                if device.auto_open { "1" } else { "0" },
                if device.paired { "1" } else { "0" }
            )
        })
        .collect()
}

fn load_saved() -> Vec<SavedDevice> {
    let Ok(text) = dc_secure::read_text_migrating(&saved_store_path()) else {
        return Vec::new();
    };
    parse_saved_text(&text)
}

fn save_saved(saved: &[SavedDevice]) {
    let path = saved_store_path();
    crate::paths::ensure_parent(&path);
    let _ = dc_secure::write_text(&path, &format_saved_text(saved));
}

/// Adds a successfully connected device to history without touching its
/// auto-connect choices. Returns true when the stored list changed.
fn remember_saved(saved: &mut Vec<SavedDevice>, id: &str, name: &str) -> bool {
    if let Some(device) = saved.iter_mut().find(|device| device.id == id) {
        let mut changed = false;
        if device.name != name {
            device.name = name.to_string();
            changed = true;
        }
        if !device.paired {
            device.paired = true;
            changed = true;
        }
        return changed;
    }
    saved.push(SavedDevice {
        id: id.to_string(),
        name: name.to_string(),
        auto: false,
        auto_open: false,
        paired: true,
    });
    true
}

impl Device {
    pub fn label(&self) -> &str {
        if self.model.is_empty() { &self.name } else { &self.model }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Connection {
    Idle,
    Connecting,
    Mounted(char),
    Error(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActivityKind {
    Device,
    Connect,
    Settings,
    Error,
}

#[derive(Clone, Debug)]
pub struct ActivityEntry {
    pub kind: ActivityKind,
    pub text: String,
}

pub struct UiState {
    pub view: View,
    pub hover: Option<WidgetId>,
    pub pressed: Option<WidgetId>,
    pub focus: Option<WidgetId>,
    pub keyboard: bool,
    pub menu: Option<MenuKind>,
    pub hint: Option<String>,
    pub devices: Vec<Device>,
    pub sheet: Option<usize>,
    pub active_id: Option<String>,
    pub saved: Vec<SavedDevice>,
    pub auto_started: HashSet<String>,
    pub connection: Connection,
    pub volume: Option<(u64, u64)>,
    pub notifications: bool,
    pub drive: char,
    pub drive_menu_open: bool,
    pub drive_scroll: usize,
    pub activities: Vec<ActivityEntry>,
    pub background: bool,
    pub auto_connect: bool,
    pub startup: bool,
    pub update: crate::ui::update::UpdateState,
    pub language: crate::ui::language::Language,
}

impl UiState {
    pub fn new() -> Self {
        Self {
            view: View::Connection,
            hover: None,
            pressed: None,
            focus: None,
            keyboard: false,
            menu: None,
            hint: None,
            devices: Vec::new(),
            sheet: None,
            active_id: None,
            saved: load_saved(),
            auto_started: HashSet::new(),
            connection: Connection::Idle,
            volume: None,
            notifications: true,
            drive: 'Z',
            drive_menu_open: false,
            drive_scroll: 0,
            activities: Vec::new(),
            background: true,
            auto_connect: true,
            startup: false,
            update: crate::ui::update::UpdateState::default(),
            language: crate::ui::language::Language::English,
        }
    }

    pub fn load_preferences(&mut self) {
        let loaded = crate::ui::settings::load();
        self.background = loaded.background;
        self.notifications = loaded.notifications;
        self.auto_connect = loaded.auto_connect;
        self.startup = loaded.startup;
        self.drive = loaded.drive_letter.to_ascii_uppercase();
        self.language = loaded.language;
        self.language.activate();
        let choices = available_drive_letters(&[]);
        if !choices.contains(&self.drive) {
            self.drive = choose_drive_from(&choices, self.drive);
            self.save_preferences();
        }
    }

    pub fn save_preferences(&self) {
        crate::ui::settings::save(crate::ui::settings::Preferences {
            background: self.background,
            notifications: self.notifications,
            auto_connect: self.auto_connect,
            drive_letter: self.drive,
            language: self.language,
            startup: self.startup,
        });
    }

    pub fn apply(&mut self, action: Action) -> Option<Outgoing> {
        match action {
            Action::Navigate(view) => {
                self.view = view;
                self.menu = None;
                self.hint = None;
                self.sheet = None;
                self.drive_menu_open = false;
            }
            Action::OpenMenu(kind) => {
                self.drive_menu_open = false;
                self.menu = Some(kind);
            }
            Action::CloseMenu => {
                self.menu = None;
                if matches!(self.focus, Some(WidgetId::MenuItem(_))) {
                    self.focus = None;
                }
            }
            Action::CloseSheet => self.sheet = None,
            Action::ConnectSelected => {
                let Some(index) = self.sheet else { return None };
                return self.apply(Action::ConnectDevice(index));
            }
            Action::ToggleSheetAuto => {
                let Some(index) = self.sheet else { return None };
                let Some(device) = self.devices.get(index) else { return None };
                let id = device.id.clone();
                let name = device.label().to_string();
                self.toggle_saved_auto(&id, &name);
            }
            Action::ToggleSheetAutoOpen => {
                let Some(index) = self.sheet else { return None };
                let Some(device) = self.devices.get(index) else { return None };
                let id = device.id.clone();
                let name = device.label().to_string();
                self.toggle_saved_auto_open(&id, &name);
            }
            Action::ForgetSaved(index) => {
                if index < self.saved.len() {
                    self.saved.remove(index);
                    save_saved(&self.saved);
                }
            }
            Action::ConnectDevice(index) => return self.connect_device(index),
            Action::Disconnect => {
                let id = self.active_id.clone()?;
                self.active_id = None;
                self.connection = Connection::Idle;
                self.volume = None;
                self.log(ActivityKind::Connect, "Bağlantı kesildi.");
                return Some(Outgoing::Disconnect(id));
            }
            Action::OpenExplorer => {
                if let Connection::Mounted(drive) = self.connection {
                    return Some(Outgoing::OpenExplorer(drive));
                }
            }
            Action::ToggleBackground => {
                self.background = !self.background;
                self.save_preferences();
                self.log(ActivityKind::Settings, if self.background { "Arka planda çalışma etkinleştirildi." } else { "Arka planda çalışma devre dışı bırakıldı." });
            }
            Action::ToggleAuto => {
                self.auto_connect = !self.auto_connect;
                self.save_preferences();
                self.log(ActivityKind::Settings, if self.auto_connect { "Otomatik bağlanma etkinleştirildi." } else { "Otomatik bağlanma devre dışı bırakıldı." });
            }
            Action::ToggleStartup => {
                self.startup = !self.startup;
                self.save_preferences();
                self.log(ActivityKind::Settings, if self.startup { "Açılışta başlatma etkinleştirildi." } else { "Açılışta başlatma devre dışı bırakıldı." });
            }
            Action::ToggleNotifications => {
                self.notifications = !self.notifications;
                self.save_preferences();
                self.log(ActivityKind::Settings, if self.notifications { "Yeni cihaz bildirimleri etkinleştirildi." } else { "Yeni cihaz bildirimleri devre dışı bırakıldı." });
            }
            Action::ToggleLanguage => {
                self.language = match self.language {
                    crate::ui::language::Language::English => crate::ui::language::Language::Turkish,
                    crate::ui::language::Language::Turkish => crate::ui::language::Language::English,
                };
                self.language.activate();
                self.save_preferences();
                let message = match self.language {
                    crate::ui::language::Language::English => "Interface language set to English.",
                    crate::ui::language::Language::Turkish => "Arayüz dili Türkçe olarak ayarlandı.",
                };
                self.log(ActivityKind::Settings, message);
            }
            Action::ToggleDriveMenu => {
                self.drive_menu_open = !self.drive_menu_open;
                if self.drive_menu_open {
                    let choices = self.drive_choices();
                    let index = choices
                        .iter()
                        .position(|letter| *letter == self.drive)
                        .unwrap_or(0);
                    let max = choices
                        .len()
                        .saturating_sub(DRIVE_MENU_VISIBLE_ROWS);
                    self.drive_scroll = index.saturating_sub(2).min(max);
                }
            }
            Action::SelectDrive(letter) => {
                let letter = letter.to_ascii_uppercase();
                if self.drive_choices().contains(&letter) {
                    self.drive = letter;
                    self.save_preferences();
                    self.log(
                        ActivityKind::Settings,
                        &crate::ui::language::format("Sürücü harfi {} olarak ayarlandı.", &[&self.drive.to_string()]),
                    );
                }
                self.drive_menu_open = false;
            }
            Action::ClearActivity => self.activities.clear(),
            Action::About => {
                self.view = View::About;
                self.menu = None;
                self.hint = None;
                self.sheet = None;
                self.drive_menu_open = false;
            }
            Action::OpenUrl(_) => {}
            Action::CheckUpdates
            | Action::InstallUpdate
            | Action::CloseUpdate
            | Action::ToggleUpdateStartup => {}
            Action::AddDevice => self.hint = Some("Cihaz ekleme özelliği henüz kullanıma açık değildir.".to_string()),
            Action::CloseHint => self.hint = None,
            Action::Quit => {}
        }
        None
    }

    fn connect_device(&mut self, index: usize) -> Option<Outgoing> {
        let Some(device) = self.devices.get(index) else { return None };
        if matches!(self.connection, Connection::Connecting) {
            return None;
        }
        let label = device.label().to_string();
        let addr = format!("{}:{}", device.addr, device.port);
        let device_id = device.id.clone();
        let auto_connect = self.is_auto(&device_id);
        self.active_id = Some(device_id.clone());
        self.connection = Connection::Connecting;
        self.log(ActivityKind::Connect, &crate::ui::language::format("{label} cihazına bağlantı kuruluyor", &[&label]));
        Some(Outgoing::Connect {
            device_id,
            addr,
            auto_connect,
        })
    }

    /// Keeps a connected device in saved history even when auto-connect is
    /// disabled, so later quick connections do not pair it again.
    pub fn remember_device(&mut self, id: &str, name: &str) {
        if remember_saved(&mut self.saved, id, name) {
            save_saved(&self.saved);
        }
    }

    pub fn saved_auto(&self, id: &str) -> bool {
        self.saved
            .iter()
            .any(|device| device.id == id && device.auto)
    }

    pub fn is_auto(&self, id: &str) -> bool {
        self.auto_connect && self.saved_auto(id)
    }

    pub fn saved_auto_open(&self, id: &str) -> bool {
        self.saved
            .iter()
            .find(|device| device.id == id)
            .map(|device| device.auto_open)
            .unwrap_or(false)
    }

    pub fn toggle_saved_auto(&mut self, id: &str, name: &str) {
        if let Some(device) = self.saved.iter_mut().find(|device| device.id == id) {
            let enable = !device.auto;
            device.auto = enable;
            if !enable {
                device.auto_open = false;
            }
            device.name = name.to_string();
        } else {
            self.saved.push(SavedDevice {
                id: id.to_string(),
                name: name.to_string(),
                auto: true,
                auto_open: false,
                paired: false,
            });
        }
        save_saved(&self.saved);
    }

    pub fn toggle_saved_auto_open(&mut self, id: &str, name: &str) {
        if let Some(device) = self.saved.iter_mut().find(|device| device.id == id) {
            let enable = !device.auto_open;
            device.auto_open = enable;
            if enable {
                // Auto-open requires automatic connection to take effect.
                device.auto = true;
            }
            device.name = name.to_string();
        } else {
            self.saved.push(SavedDevice {
                id: id.to_string(),
                name: name.to_string(),
                auto: true,
                auto_open: true,
                paired: true,
            });
        }
        save_saved(&self.saved);
    }

    pub fn take_auto_connect(&mut self) -> Option<usize> {
        if !self.auto_connect {
            return None;
        }
        for (index, device) in self.devices.iter().enumerate() {
            if self.saved_auto(&device.id) && !self.auto_started.contains(&device.id) {
                self.auto_started.insert(device.id.clone());
                return Some(index);
            }
        }
        None
    }

    pub fn on_devices(&mut self, mut devices: Vec<Device>) -> Option<String> {
        let mut fresh = None;
        for device in &devices {
            if !self.devices.iter().any(|known| known.id == device.id) {
                fresh = Some(device.label().to_string());
                self.log(ActivityKind::Device, &crate::ui::language::format("{} cihazı ağda algılandı.", &[device.label()]));
            }
        }
        for device in &mut devices {
            if let Some(old) = self.devices.iter().find(|d| d.id == device.id) {
                device.drive = old.drive.clone();
                device.free = old.free;
            }
        }
        self.devices = devices;
        self.auto_started
            .retain(|id| self.devices.iter().any(|device| &device.id == id));
        let mut saved_changed = false;
        for saved in &mut self.saved {
            if let Some(device) = self.devices.iter().find(|device| device.id == saved.id) {
                if saved.name != device.label() {
                    saved.name = device.label().to_string();
                    saved_changed = true;
                }
            }
        }
        if saved_changed {
            save_saved(&self.saved);
        }
        if let Some(sheet) = self.sheet {
            if sheet >= self.devices.len() {
                self.sheet = None;
            }
        }
        fresh
    }

    pub fn drive_choices(&self) -> Vec<char> {
        let used: Vec<char> = self
            .devices
            .iter()
            .filter_map(|device| {
                device
                    .drive
                    .as_ref()
                    .and_then(|drive| drive.chars().next())
            })
            .collect();
        available_drive_letters(&used)
    }

    pub fn scroll_drive_menu(&mut self, delta: i32) {
        if !self.drive_menu_open {
            return;
        }
        let max = self
            .drive_choices()
            .len()
            .saturating_sub(DRIVE_MENU_VISIBLE_ROWS);
        self.drive_scroll = (self.drive_scroll as i32 + delta).clamp(0, max as i32) as usize;
    }

    pub fn on_connected(&mut self, device_id: &str) -> Option<Outgoing> {
        let used: Vec<char> = self.devices.iter().filter_map(|d| d.drive.as_ref().and_then(|s| s.chars().next())).collect();
        let drive = choose_drive(&used, self.drive);
        self.drive = drive;
        if let Some(device) = self.devices.iter_mut().find(|d| d.id == device_id) {
            device.drive = Some(format!("{drive}:"));
        }
        if self.active_id.as_deref() == Some(device_id) {
            self.connection = Connection::Connecting;
        }
        Some(Outgoing::Mount { device_id: device_id.to_string(), drive })
    }

    pub fn on_mounted(&mut self, device_id: &str, drive: char) {
        if let Some(device) = self.devices.iter_mut().find(|d| d.id == device_id) {
            device.drive = Some(format!("{drive}:"));
        }
        if self.active_id.as_deref() == Some(device_id) {
            self.drive = drive;
            self.connection = Connection::Mounted(drive);
        }
        self.log(ActivityKind::Connect, &crate::ui::language::format("{}: Bu cihazda kullanılabilir.", &[&drive.to_string()]));
    }

    pub fn on_volume(&mut self, device_id: &str, total: u64, free: u64) {
        if let Some(device) = self.devices.iter_mut().find(|d| d.id == device_id) {
            device.free = Some(free);
        }
        if self.active_id.as_deref() == Some(device_id) {
            self.volume = Some((total, free));
        }
    }

    pub fn on_error(&mut self, device_id: &str, message: &str) {
        if self.active_id.as_deref() == Some(device_id) {
            self.connection = Connection::Error(message.to_string());
        }
        self.log(ActivityKind::Error, message);
    }

    pub fn on_unmounted(&mut self, device_id: &str) {
        if let Some(device) = self.devices.iter_mut().find(|d| d.id == device_id) {
            device.drive = None;
            device.free = None;
        }
        if self.active_id.as_deref() == Some(device_id) {
            self.connection = Connection::Idle;
            self.volume = None;
        }
    }

    pub fn on_log(&mut self, message: String) {
        self.log(ActivityKind::Connect, &message);
    }

    pub fn log(&mut self, kind: ActivityKind, text: &str) {
        let text = crate::ui::language::translate(text).to_string();
        self.activities.insert(0, ActivityEntry { kind, text });
        self.activities.truncate(12);
    }

    #[allow(dead_code)]
    pub fn total_label(&self) -> String {
        self.volume.map(|(total, _)| format_size(total)).unwrap_or_else(|| "—".to_string())
    }
    #[allow(dead_code)]
    pub fn free_label(&self) -> String {
        self.volume.map(|(_, free)| format_size(free)).unwrap_or_else(|| "—".to_string())
    }
    #[allow(dead_code)]
    pub fn used_label(&self) -> String {
        self.volume.map(|(total, free)| format_size(total.saturating_sub(free))).unwrap_or_else(|| "—".to_string())
    }
    #[allow(dead_code)]
    pub fn used_ratio(&self) -> f32 {
        match self.volume {
            Some((total, free)) if total > 0 => ((total - free) as f32 / total as f32).clamp(0.0, 1.0),
            _ => 0.0,
        }
    }
}

impl Default for UiState {
    fn default() -> Self { Self::new() }
}

pub const DRIVE_MENU_VISIBLE_ROWS: usize = 5;

#[cfg(windows)]
fn system_drive_mask() -> u32 {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetLogicalDrives() -> u32;
    }
    unsafe { GetLogicalDrives() }
}

#[cfg(not(windows))]
fn system_drive_mask() -> u32 {
    0
}

/// Drive letters available for mounting: D..Z excluding letters that Windows
/// already assigns to a logical drive and letters used by mounted devices.
pub fn available_letters(mask: u32, used: &[char]) -> Vec<char> {
    ('D'..='Z')
        .filter(|letter| {
            let bit = 1u32 << ((*letter as u8) - b'A');
            mask & bit == 0 && !used.contains(letter)
        })
        .collect()
}

pub fn available_drive_letters(used: &[char]) -> Vec<char> {
    available_letters(system_drive_mask(), used)
}

pub fn choose_drive_from(available: &[char], preferred: char) -> char {
    if available.contains(&preferred) {
        preferred
    } else {
        available.last().copied().unwrap_or(preferred)
    }
}

pub fn choose_drive(used: &[char], preferred: char) -> char {
    let available = available_drive_letters(used);
    choose_drive_from(&available, preferred)
}

#[allow(dead_code)]
pub fn format_size(bytes: u64) -> String {
    const GB: f64 = 1_000_000_000.0;
    const MB: f64 = 1_000_000.0;
    let value = bytes as f64;
    if value >= GB { format!("{:.1} GB", value / GB) }
    else if value >= MB { format!("{:.0} MB", value / MB) }
    else { format!("{bytes} B") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drive_choices_exclude_system_and_mounted_letters() {
        // C:, D: and E: already exist as system drives.
        let mask = (1 << 2) | (1 << 3) | (1 << 4);
        let choices = available_letters(mask, &['Y']);
        assert!(!choices.contains(&'D'));
        assert!(!choices.contains(&'E'));
        assert!(!choices.contains(&'Y'));
        assert!(choices.contains(&'Z'));
        assert_eq!(choose_drive_from(&choices, 'Y'), 'Z');
        assert_eq!(choose_drive_from(&['Y', 'Z'], 'Y'), 'Y');
    }

    #[test]
    fn connected_device_stays_in_history_without_auto_connect() {
        let mut saved = Vec::new();
        assert!(remember_saved(&mut saved, "abc", "Test Phone"));
        assert_eq!(saved.len(), 1);
        assert!(!saved[0].auto);
        assert!(!saved[0].auto_open);
        assert!(saved[0].paired);

        // A later connect refreshes the name but never drops the history row.
        assert!(remember_saved(&mut saved, "abc", "Renamed Phone"));
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].name, "Renamed Phone");
        assert!(!remember_saved(&mut saved, "abc", "Renamed Phone"));
    }

    #[test]
    fn auto_toggle_before_first_connect_is_not_paired_yet() {
        let mut saved = parse_saved_text("abc\tTest Phone\t1\t0\t0\n");
        assert!(!saved[0].paired);
        assert!(remember_saved(&mut saved, "abc", "Test Phone"));
        assert!(saved[0].paired);
        assert!(saved[0].auto);
    }

    #[test]
    fn legacy_saved_devices_default_to_auto_open() {
        let legacy = parse_saved_text("abc\tTest Phone\t1\n");
        assert_eq!(legacy.len(), 1);
        assert!(legacy[0].auto);
        assert!(legacy[0].auto_open);

        let roundtrip = parse_saved_text(&format_saved_text(&[SavedDevice {
            id: "abc".into(),
            name: "Test Phone".into(),
            auto: true,
            auto_open: false,
            paired: true,
        }]));
        assert_eq!(roundtrip.len(), 1);
        assert!(roundtrip[0].auto);
        assert!(!roundtrip[0].auto_open);
        assert!(roundtrip[0].paired);
        let unpaired = parse_saved_text("abc\tTest Phone\t1\t0\t0\n");
        assert!(!unpaired[0].paired);
    }
}
