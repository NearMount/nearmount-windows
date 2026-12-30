//! Network worker: one QUIC client + Dokan mount per device id.

use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use dc_client_core::{Client, ClientStatsSnapshot, ConnectionClose};
use dc_discovery::{DeviceEvent, DeviceInfo, DiscoveryHandle};
use dc_dokan::{DokanMount, VolumeCell, mount as dokan_mount};
use tracing::error;

type Host = DokanMount;

/// Resource budget between the UI and network worker.
const STATS_INTERVAL: Duration = Duration::from_millis(500);
const VOLUME_REFRESH_INTERVAL: Duration = Duration::from_secs(1);
const VOLUME_FAILURE_LIMIT: u32 = 3;

fn stats_due(elapsed: Duration) -> bool {
    elapsed >= STATS_INTERVAL
}

fn volume_refresh_due(elapsed: Duration, activity: bool) -> bool {
    activity && elapsed >= VOLUME_REFRESH_INTERVAL
}

fn connection_lost(volume_failures: u32) -> bool {
    volume_failures >= VOLUME_FAILURE_LIMIT
}

pub enum Cmd {
    Connect {
        device_id: String,
        addr: SocketAddr,
        auto_connect: bool,
        /// `Some` selects secure pairing with this one-time code.
        code: Option<String>,
    },
    Disconnect(String),
    Mount {
        device_id: String,
        drive: String,
    },
    Shutdown,
}

#[derive(Debug, Clone)]
pub enum AppEvent {
    Devices(Vec<DeviceInfo>),
    Connected(String),
    VerificationCode(String, String),
    ConnectFailed(String, String),
    Mounted(String, String),
    MountFailed(String, String),
    Unmounted(String),
    Volume(String, u64, u64),
    ConnectionLost(String, String),
    SharingStopped(String),
    Stats(ClientStatsSnapshot),
    Log(String),
}

struct Session {
    client: Arc<Client>,
    host: Option<Host>,
    drive: Option<String>,
    volume: Arc<VolumeCell>,
    last_volume: Instant,
    volume_failures: u32,
    volume_pending: bool,
}

struct ConnectResult {
    device_id: String,
    result: Result<Arc<Client>, String>,
}

struct VolumeResult {
    device_id: String,
    result: Result<(u64, u64), String>,
}

enum DiscoveryEvent {
    Devices(Vec<DeviceInfo>),
    Status(String),
}

struct Worker {
    rt: tokio::runtime::Runtime,
    events: Sender<AppEvent>,
    discovery: Option<Receiver<DiscoveryEvent>>,
    devices: Vec<DeviceInfo>,
    sessions: HashMap<String, Session>,
    pending_connects: HashSet<String>,
    connect_tx: Sender<ConnectResult>,
    connect_rx: Receiver<ConnectResult>,
    volume_tx: Sender<VolumeResult>,
    volume_rx: Receiver<VolumeResult>,
    last_stats: Instant,
}

impl Worker {
    /// Returns `false` when the worker loop should exit.
    fn handle_cmd(&mut self, cmd: Cmd) -> bool {
        match cmd {
            Cmd::Connect {
                device_id,
                addr,
                auto_connect,
                code,
            } => self.connect(device_id, addr, auto_connect, code),
            Cmd::Disconnect(id) => self.disconnect(id),
            Cmd::Mount { device_id, drive } => self.mount(device_id, drive),
            Cmd::Shutdown => {
                self.shutdown();
                return false;
            }
        }
        true
    }

    fn shutdown(&mut self) {
        for (_, mut session) in self.sessions.drain() {
            session.host.take();
            session.client.close("shutdown");
        }
    }

    fn send(&self, event: AppEvent) {
        let _ = self.events.send(event);
    }

    /// Browses for NearMount devices inside the background runtime. Closing the main
    /// window keeps this worker (and its tray notifications) alive when
    /// background mode is enabled.
    fn start_discovery(&mut self) {
        self.discovery = None;
        let (tx, rx) = channel();
        let tx_events = tx.clone();
        self.rt.spawn(async move {
            let mut devices: Vec<DeviceInfo> = Vec::new();
            let mut unavailable = false;
            loop {
                let mut events = match DiscoveryHandle::browse() {
                    Ok(events) => {
                        if unavailable {
                            let _ = tx.send(DiscoveryEvent::Status(
                                crate::ui::language::t("Cihaz keşfi yeniden başlatıldı."),
                            ));
                        } else {
                            let _ = tx.send(DiscoveryEvent::Status(
                                crate::ui::language::t("Cihaz keşfi başlatıldı."),
                            ));
                        }
                        unavailable = false;
                        events
                    }
                    Err(error) => {
                        if !unavailable {
                            let _ = tx.send(DiscoveryEvent::Status(
                                crate::ui::language::format(
                                    "Cihaz keşfi başlatılamadı: {error}",
                                    &[&error.to_string()],
                                ),
                            ));
                            unavailable = true;
                        }
                        tokio::time::sleep(Duration::from_secs(2)).await;
                        continue;
                    }
                };
                while let Some(event) = events.recv().await {
                    match event {
                        DeviceEvent::Found(device) => {
                            devices.retain(|known| known.id != device.id);
                            devices.push(device);
                            let _ = tx_events.send(DiscoveryEvent::Devices(devices.clone()));
                        }
                        DeviceEvent::Lost(id) => {
                            devices.retain(|known| known.id != id);
                            let _ = tx_events.send(DiscoveryEvent::Devices(devices.clone()));
                        }
                    }
                }
                devices.clear();
                let _ = tx_events.send(DiscoveryEvent::Devices(Vec::new()));
                let _ = tx_events.send(DiscoveryEvent::Status(crate::ui::language::t(
                    "Cihaz keşfi durdu; yeniden başlatılıyor.",
                )));
                unavailable = true;
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        });
        self.discovery = Some(rx);
    }

    fn poll_discovery(&mut self) {
        let mut changed = false;
        loop {
            let event = match self.discovery.as_ref() {
                Some(rx) => rx.try_recv(),
                None => break,
            };
            match event {
                Ok(DiscoveryEvent::Devices(devices)) => {
                    self.devices = devices;
                    changed = true;
                }
                Ok(DiscoveryEvent::Status(message)) => self.send(AppEvent::Log(message)),
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.discovery = None;
                    break;
                }
            }
        }
        if changed {
            let devices = self.devices.clone();
            self.send(AppEvent::Devices(devices));
        }
    }

    fn connect(
        &mut self,
        device_id: String,
        addr: SocketAddr,
        auto_connect: bool,
        code: Option<String>,
    ) {
        if self.sessions.contains_key(&device_id) {
            self.send(AppEvent::Connected(device_id));
            return;
        }
        if !self.pending_connects.insert(device_id.clone()) {
            return;
        }
        let results = self.connect_tx.clone();
        let pin_key = device_id.clone();
        let result_device = device_id;
        // Keep the worker loop responsive while a connection waits for the
        // Android approval sheet (up to ACCESS_TIMEOUT).
        if let Some(code) = code {
            self.rt.spawn(async move {
                let result = Client::connect_secure_for(addr, "nearmount", &pin_key, &code)
                    .await
                    .map(Arc::new)
                    .map_err(|e| format!("{e:#}"));
                let _ = results.send(ConnectResult {
                    device_id: result_device,
                    result,
                });
            });
        } else {
            let events = self.events.clone();
            let code_device = result_device.clone();
            let listener = move |code: String| {
                let _ = events.send(AppEvent::VerificationCode(code_device.clone(), code));
            };
            self.rt.spawn(async move {
                let result =
                    Client::connect_with_listener_for(addr, "nearmount", &pin_key, auto_connect, listener)
                        .await
                        .map(Arc::new)
                        .map_err(|e| format!("{e:#}"));
                let _ = results.send(ConnectResult {
                    device_id: result_device,
                    result,
                });
            });
        }
    }

    fn poll_connect_results(&mut self) {
        while let Ok(connected) = self.connect_rx.try_recv() {
            self.pending_connects.remove(&connected.device_id);
            match connected.result {
                Ok(client) => {
                    let volume = Arc::new(VolumeCell::default());
                    self.sessions.insert(
                        connected.device_id.clone(),
                        Session {
                            client,
                            host: None,
                            drive: None,
                            volume,
                            last_volume: Instant::now(),
                            volume_failures: 0,
                            volume_pending: false,
                        },
                    );
                    self.send(AppEvent::Connected(connected.device_id.clone()));
                    self.request_volume(&connected.device_id);
                }
                Err(e) => {
                    error!("connect failed: {e}");
                    self.send(AppEvent::ConnectFailed(connected.device_id, e));
                }
            }
        }
    }

    fn mount(&mut self, device_id: String, drive: String) {
        let drive = {
            let d = drive.trim().to_uppercase();
            if d.len() == 1 { format!("{d}:") } else { d }
        };
        let Some((client, volume, existing, existing_drive)) =
            self.sessions.get(&device_id).map(|s| {
                (
                    s.client.clone(),
                    s.volume.clone(),
                    s.host.is_some(),
                    s.drive.clone(),
                )
            })
        else {
            self.send(AppEvent::MountFailed(
                device_id,
                "Önce cihaza bağlanın.".into(),
            ));
            return;
        };
        if existing {
            self.send(AppEvent::Mounted(
                device_id,
                existing_drive.unwrap_or(drive),
            ));
            return;
        }
        let volume_label = self
            .devices
            .iter()
            .find(|device| device.id == device_id)
            .map(|device| {
                if device.model.trim().is_empty() {
                    device
                        .name
                        .split("._nearmount")
                        .next()
                        .unwrap_or("NearMount")
                        .to_string()
                } else {
                    device.model.clone()
                }
            })
            .unwrap_or_else(|| "NearMount".to_string());
        match dokan_mount(
            client,
            self.rt.handle().clone(),
            volume,
            &drive,
            &volume_label,
        ) {
            Ok(host) => {
                if let Some(session) = self.sessions.get_mut(&device_id) {
                    session.host = Some(host);
                    session.drive = Some(drive.clone());
                }
                self.send(AppEvent::Mounted(device_id.clone(), drive));
                self.request_volume(&device_id);
            }
            Err(e) => {
                error!("mount failed: {e}");
                self.send(AppEvent::MountFailed(device_id, format!("{e}")));
            }
        }
    }

    fn disconnect(&mut self, device_id: String) {
        if let Some(mut session) = self.sessions.remove(&device_id) {
            session.host.take();
            session.client.close("user disconnected");
            self.send(AppEvent::Unmounted(device_id));
        }
    }

    fn request_volume(&mut self, device_id: &str) {
        let Some(session) = self.sessions.get_mut(device_id) else {
            return;
        };
        if session.volume_pending {
            return;
        }
        session.volume_pending = true;
        let client = session.client.clone();
        let results = self.volume_tx.clone();
        let result_device = device_id.to_string();
        self.rt.spawn(async move {
            let result = client.volume().await.map_err(|e| format!("{e:#}"));
            let _ = results.send(VolumeResult {
                device_id: result_device,
                result,
            });
        });
    }

    fn poll_volume_results(&mut self) {
        while let Ok(volume) = self.volume_rx.try_recv() {
            let Some(session) = self.sessions.get_mut(&volume.device_id) else {
                continue;
            };
            session.volume_pending = false;
            match volume.result {
                Ok((total, free)) => {
                    session.last_volume = Instant::now();
                    session.volume_failures = 0;
                    session.volume.set(total, free);
                    self.send(AppEvent::Volume(volume.device_id, total, free));
                }
                Err(e) => {
                    // Apply the same debounce to failures: otherwise active
                    // Explorer queries keep re-arming the activity flag and
                    // three fast failures would unmount a healthy drive.
                    session.last_volume = Instant::now();
                    session.volume_failures += 1;
                    if session.volume_failures == 1 {
                        self.send(AppEvent::Log(crate::ui::language::format("Depolama bilgisi alınamadı: {e}.", &[&e.to_string()])));
                    }
                }
            }
        }
    }

    fn tick(&mut self) {
        if stats_due(self.last_stats.elapsed()) {
            self.last_stats = Instant::now();
            if let Some((_, session)) = self.sessions.iter().next() {
                self.send(AppEvent::Stats(session.client.stats()));
            }
        }
        let ids: Vec<String> = self.sessions.keys().cloned().collect();
        for id in ids {
            let (sharing_stopped, refresh, lost) = {
                let Some(session) = self.sessions.get(&id) else {
                    continue;
                };
                (
                    matches!(
                        session.client.close_state(),
                        Some(ConnectionClose::SharingStopped)
                    ),
                    // Refresh free space only after drive access (Explorer
                    // open/refresh, writes, deletes), debounced to one request
                    // per second; idle connections send nothing.
                    volume_refresh_due(
                        session.last_volume.elapsed(),
                        session.volume.take_activity(),
                    ),
                    connection_lost(session.volume_failures),
                )
            };
            if sharing_stopped {
                if let Some(mut session) = self.sessions.remove(&id) {
                    session.host.take();
                    session.client.close("sharing stopped");
                }
                self.send(AppEvent::SharingStopped(id));
                continue;
            }
            if refresh {
                self.request_volume(&id);
            }
            if lost {
                if let Some(mut session) = self.sessions.remove(&id) {
                    session.host.take();
                    session.client.close("connection lost");
                }
                self.send(AppEvent::ConnectionLost(
                    id,
                    "Bağlantı kesildi. Cihazdaki paylaşım sonlandırılmış olabilir.".into(),
                ));
            }
        }
    }
}

pub fn spawn() -> (Sender<Cmd>, Receiver<AppEvent>, Receiver<()>) {
    let (cmd_tx, cmd_rx) = channel();
    let (event_tx, event_rx) = channel();
    let (connect_tx, connect_rx) = channel();
    let (volume_tx, volume_rx) = channel();
    let (done_tx, done_rx) = channel();

    std::thread::Builder::new()
        .name("nearmount-net".into())
        .spawn(move || {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .thread_name("nearmount-io")
                .build()
                .expect("failed to start network runtime");

            let mut worker = Worker {
                rt,
                events: event_tx,
                discovery: None,
                        devices: Vec::new(),
                sessions: HashMap::new(),
                pending_connects: HashSet::new(),
                connect_tx,
                connect_rx,
                volume_tx,
                volume_rx,
                last_stats: Instant::now(),
            };
            worker.start_discovery();
            worker.send(AppEvent::Log("Uygulama başlatıldı".into()));

            'worker: loop {
                match cmd_rx.recv_timeout(Duration::from_millis(100)) {
                    Ok(cmd) => {
                        if !worker.handle_cmd(cmd) {
                            let _ = done_tx.send(());
                            break 'worker;
                        }
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                        worker.shutdown();
                        let _ = done_tx.send(());
                        break 'worker;
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                }
                while let Ok(cmd) = cmd_rx.try_recv() {
                    if !worker.handle_cmd(cmd) {
                        let _ = done_tx.send(());
                        break 'worker;
                    }
                }
                worker.poll_connect_results();
                worker.poll_volume_results();
                worker.poll_discovery();
                worker.tick();
            }
        })
        .expect("failed to start network worker");

    (cmd_tx, event_rx, done_rx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stats_interval_is_500_ms() {
        assert!(!stats_due(Duration::from_millis(499)));
        assert!(stats_due(Duration::from_millis(500)));
    }

    #[test]
    fn volume_refresh_is_one_second_and_activity_driven() {
        assert!(!volume_refresh_due(Duration::from_millis(900), true));
        assert!(!volume_refresh_due(Duration::from_secs(5), false));
        assert!(volume_refresh_due(Duration::from_secs(1), true));
    }

    #[test]
    fn third_volume_failure_marks_connection_lost() {
        assert!(!connection_lost(0));
        assert!(!connection_lost(1));
        assert!(!connection_lost(2));
        assert!(connection_lost(3));
    }

    #[test]
    fn worker_acknowledges_shutdown() {
        let (tx, _events, done) = spawn();
        tx.send(Cmd::Shutdown).expect("send shutdown");
        done.recv_timeout(Duration::from_secs(3))
            .expect("worker must acknowledge shutdown");
    }
}
