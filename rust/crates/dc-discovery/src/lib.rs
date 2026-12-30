//! NearMount private unicast discovery.
//!
//! No multicast or broadcast DNS-SD advertisements are published. The client
//! probes local IPv4 neighbour addresses directly over unicast UDP; only a
//! NearMount server holding the matching Ed25519 identity can answer with a
//! signed response. Unrelated software on the LAN never receives a NearMount
//! discovery announcement and cannot impersonate a device.

use anyhow::Result;
use dc_identity::Identity;
use if_addrs::{IfAddr, get_if_addrs};
use rand::RngCore;
use rand::rngs::OsRng;
use std::collections::{HashMap, HashSet, VecDeque};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket as StdUdpSocket};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::net::UdpSocket;
use tokio::sync::mpsc;
use tracing::info;

/// Unicast UDP discovery port (QUIC data uses 4242).
pub const DISCOVERY_PORT: u16 = 4243;
const MAGIC: [u8; 4] = *b"NMDS";
const MAGIC_GOODBYE: [u8; 4] = *b"NMGB";
const VERSION: u8 = 1;
const PROBE_LEN: usize = 4 + 1 + 16;
const HEADER_LEN: usize = 4 + 1 + 16 + 32;
const SIGNATURE_LEN: usize = 64;
const GOODBYE_LEN: usize = 4 + 1 + 32 + 64;
const PEER_TTL: Duration = Duration::from_secs(60);
const CYCLE: Duration = Duration::from_secs(5);
const NONCE_TTL: Duration = Duration::from_secs(30);
const MAX_NONCES: usize = 16;
const LOST_AFTER: Duration = Duration::from_secs(20);
const MAX_TARGETS: usize = 1024;

#[derive(Debug, Clone)]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
    pub model: String,
    /// Unix seconds when sharing started; lets clients tell a new session from a refresh.
    pub started: u64,
    pub addr: IpAddr,
    pub port: u16,
}

pub struct DiscoveryHandle {
    task: tokio::task::JoinHandle<()>,
    secret_key: [u8; 32],
    public_key: [u8; 32],
    peers: Arc<Mutex<HashMap<SocketAddr, Instant>>>,
}

impl Drop for DiscoveryHandle {
    fn drop(&mut self) {
        self.task.abort();
        // Tell recently probing clients that sharing stopped, so they remove
        // this device immediately instead of waiting for the liveness timeout.
        // The goodbye is signed with the device identity and only reaches
        // clients that already know this device.
        let mut signed = Vec::with_capacity(4 + 1 + 32);
        signed.extend_from_slice(&MAGIC_GOODBYE);
        signed.push(VERSION);
        signed.extend_from_slice(&self.public_key);
        let Ok(signature) = Identity::sign_with(&self.secret_key, &signed) else {
            return;
        };
        let mut packet = signed;
        packet.extend_from_slice(&signature);
        let Ok(socket) = StdUdpSocket::bind(("0.0.0.0", 0)) else {
            return;
        };
        let now = Instant::now();
        if let Ok(mut peers) = self.peers.lock() {
            peers.retain(|_, seen| now.duration_since(*seen) <= PEER_TTL);
            for peer in peers.keys() {
                let _ = socket.send_to(&packet, peer);
                let _ = socket.send_to(&packet, peer);
            }
            peers.clear();
        }
    }
}

fn encode_id(public: &[u8; 32]) -> String {
    let mut out = String::with_capacity(64);
    for byte in public {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

fn bytes32(value: &[u8]) -> Option<[u8; 32]> {
    value.try_into().ok()
}

fn bytes64(value: &[u8]) -> Option<[u8; 64]> {
    value.try_into().ok()
}

/// Build a signed discovery response for a valid probe nonce.
fn build_response(
    secret_key: &[u8; 32],
    public_key: &[u8; 32],
    nonce: &[u8],
    port: u16,
    started: u64,
    name: &str,
) -> Option<Vec<u8>> {
    let name_bytes = name.as_bytes();
    if name_bytes.is_empty() || name_bytes.len() > 255 {
        return None;
    }
    let mut signed = Vec::with_capacity(HEADER_LEN + 2 + 8 + 4 + name_bytes.len());
    signed.extend_from_slice(&MAGIC);
    signed.push(VERSION);
    signed.extend_from_slice(nonce);
    signed.extend_from_slice(public_key);
    signed.extend_from_slice(&port.to_be_bytes());
    signed.extend_from_slice(&started.to_be_bytes());
    signed.push(name_bytes.len() as u8);
    signed.extend_from_slice(name_bytes);
    signed.push(name_bytes.len() as u8);
    signed.extend_from_slice(name_bytes);

    let signature = Identity::sign_with(secret_key, &signed).ok()?;
    let mut out = Vec::with_capacity(signed.len() + SIGNATURE_LEN);
    out.extend_from_slice(&signed[..HEADER_LEN]);
    out.extend_from_slice(&signature);
    out.extend_from_slice(&signed[HEADER_LEN..]);
    Some(out)
}

/// Verify a unicast response signature and extract the device identity.
fn parse_response(buf: &[u8], nonce: &[u8], from: IpAddr) -> Option<DeviceInfo> {
    if buf.len() <= HEADER_LEN + SIGNATURE_LEN
        || buf[..4] != MAGIC
        || buf[4] != VERSION
        || &buf[5..21] != nonce
    {
        return None;
    }
    let public_key = bytes32(&buf[21..53])?;
    let signature = bytes64(&buf[53..117])?;
    let port = u16::from_be_bytes([buf[117], buf[118]]);
    if port == 0 {
        return None;
    }
    let started = u64::from_be_bytes(buf[119..127].try_into().ok()?);
    let name_len = buf[127] as usize;
    let name_end = 128 + name_len;
    let name = std::str::from_utf8(buf.get(128..name_end)?).ok()?.to_string();
    let model_len = *buf.get(name_end)? as usize;
    let model_end = name_end + 1 + model_len;
    let model = std::str::from_utf8(buf.get(name_end + 1..model_end)?)
        .ok()?
        .to_string();

    let mut signed = Vec::with_capacity(HEADER_LEN + buf.len() - 117);
    signed.extend_from_slice(&buf[..HEADER_LEN]);
    signed.extend_from_slice(&buf[117..]);
    if !Identity::verify(&public_key, &signed, &signature) {
        return None;
    }
    Some(DeviceInfo {
        id: encode_id(&public_key),
        name,
        model,
        started,
        addr: from,
        port,
    })
}

/// Direct unicast targets on the local IPv4 subnets, capped for safety.
fn candidates() -> Vec<Ipv4Addr> {
    let mut out = HashSet::new();
    if let Ok(ifaces) = get_if_addrs() {
        for iface in ifaces {
            if iface.is_loopback() {
                continue;
            }
            if let IfAddr::V4(v4) = &iface.addr {
                let prefix = u32::from(v4.netmask).leading_ones();
                if prefix < 16 {
                    continue;
                }
                let network = u32::from(v4.ip) & u32::from(v4.netmask);
                let size = 1u32 << (32 - prefix);
                let limit = size.min(MAX_TARGETS as u32);
                for host in 1..limit {
                    out.insert(Ipv4Addr::from(network + host));
                }
            }
        }
    }
    out.into_iter().collect()
}

impl DiscoveryHandle {
    /// Starts the private unicast responder on `DISCOVERY_PORT`.
    pub fn register_service(name: &str, identity: &Identity, port: u16) -> Result<Self> {
        let std_socket = StdUdpSocket::bind(("0.0.0.0", DISCOVERY_PORT))?;
        std_socket.set_nonblocking(true)?;
        let socket = UdpSocket::from_std(std_socket)?;

        let name = if name.trim().is_empty() {
            "NearMount".to_string()
        } else {
            name.trim().to_string()
        };
        let secret_key = identity.secret_key;
        let public_key = identity.public_key;
        let peers: Arc<Mutex<HashMap<SocketAddr, Instant>>> = Arc::new(Mutex::new(HashMap::new()));
        let task_peers = Arc::clone(&peers);
        let started = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);

        let task = tokio::spawn(async move {
            let mut buf = [0u8; 256];
            loop {
                let Ok((len, peer)) = socket.recv_from(&mut buf).await else {
                    continue;
                };
                if len != PROBE_LEN || buf[..4] != MAGIC || buf[4] != VERSION {
                    continue;
                }
                if let Ok(mut known) = task_peers.lock() {
                    let now = Instant::now();
                    if known.len() > 256 {
                        known.retain(|_, seen| now.duration_since(*seen) <= PEER_TTL);
                    }
                    known.insert(peer, now);
                }
                if let Some(response) = build_response(
                    &secret_key,
                    &public_key,
                    &buf[5..21],
                    port,
                    started,
                    &name,
                ) {
                    let _ = socket.send_to(&response, peer).await;
                }
            }
        });
        info!("Private unicast discovery listening on UDP {DISCOVERY_PORT}");
        Ok(Self {
            task,
            secret_key,
            public_key,
            peers,
        })
    }

    /// Starts periodic unicast probes and continuously collects signed responses.
    ///
    /// Listening never pauses between probes: a signed answer is accepted for
    /// any recent nonce, so a delayed packet is not lost. Devices are tracked
    /// by their Ed25519 id (an address or session change updates the same
    /// entry instead of dropping it) and are reported lost only after
    /// `LOST_AFTER` without a response.
    pub fn browse() -> Result<mpsc::Receiver<DeviceEvent>> {
        let std_socket = StdUdpSocket::bind(("0.0.0.0", 0))?;
        std_socket.set_nonblocking(true)?;
        let socket = UdpSocket::from_std(std_socket)?;
        let (tx, rx) = mpsc::channel(100);

        tokio::spawn(async move {
            let mut devices: HashMap<String, (DeviceInfo, Instant)> = HashMap::new();
            let mut nonces: VecDeque<([u8; 16], Instant)> = VecDeque::new();
            let mut buf = [0u8; 512];
            let mut probes = tokio::time::interval(CYCLE);
            probes.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            let mut housekeeping = tokio::time::interval(Duration::from_secs(1));
            housekeeping.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

            loop {
                tokio::select! {
                    _ = probes.tick() => {
                        if tx.is_closed() {
                            break;
                        }
                        let mut nonce = [0u8; 16];
                        OsRng.fill_bytes(&mut nonce);
                        nonces.push_back((nonce, Instant::now()));
                        while nonces.len() > MAX_NONCES {
                            nonces.pop_front();
                        }
                        let mut probe = Vec::with_capacity(PROBE_LEN);
                        probe.extend_from_slice(&MAGIC);
                        probe.push(VERSION);
                        probe.extend_from_slice(&nonce);
                        for ip in candidates() {
                            if tx.is_closed() {
                                return;
                            }
                            let _ = socket.send_to(&probe, (ip, DISCOVERY_PORT)).await;
                        }
                    }
                    received = socket.recv_from(&mut buf) => {
                        let Ok((len, peer)) = received else {
                            // Windows reports WSAECONNRESET from ICMP port-unreachable
                            // replies to earlier probes; keep listening.
                            continue;
                        };
                        if len == GOODBYE_LEN && buf[..4] == MAGIC_GOODBYE && buf[4] == VERSION {
                            let (Some(public_key), Some(signature)) =
                                (bytes32(&buf[5..37]), bytes64(&buf[37..101]))
                            else {
                                continue;
                            };
                            if Identity::verify(&public_key, &buf[..37], &signature) {
                                let id = encode_id(&public_key);
                                if devices.remove(&id).is_some()
                                    && tx.send(DeviceEvent::Lost(id)).await.is_err()
                                {
                                    break;
                                }
                            }
                            continue;
                        }
                        if len <= 21 || buf[..4] != MAGIC || buf[4] != VERSION {
                            continue;
                        }
                        let Some((nonce, _)) =
                            nonces.iter().find(|(n, _)| &n[..] == &buf[5..21])
                        else {
                            continue;
                        };
                        if let Some(device) = parse_response(&buf[..len], nonce, peer.ip()) {
                            let id = device.id.clone();
                            let changed = devices
                                .get(&id)
                                .map(|(known, _)| {
                                    known.addr != device.addr
                                        || known.port != device.port
                                        || known.name != device.name
                                        || known.model != device.model
                                })
                                .unwrap_or(true);
                            devices.insert(id, (device.clone(), Instant::now()));
                            if changed {
                                info!("NearMount device found: {} ({})", device.name, device.addr);
                                if tx.send(DeviceEvent::Found(device)).await.is_err() {
                                    break;
                                }
                            }
                        }
                    }
                    _ = housekeeping.tick() => {
                        if tx.is_closed() {
                            break;
                        }
                        let now = Instant::now();
                        nonces.retain(|(_, issued)| now.duration_since(*issued) <= NONCE_TTL);
                        let stale: Vec<String> = devices
                            .iter()
                            .filter(|(_, (_, seen))| now.duration_since(*seen) > LOST_AFTER)
                            .map(|(id, _)| id.clone())
                            .collect();
                        for id in stale {
                            devices.remove(&id);
                            if tx.send(DeviceEvent::Lost(id)).await.is_err() {
                                return;
                            }
                        }
                    }
                }
            }
        });
        Ok(rx)
    }
}

#[derive(Debug, Clone)]
pub enum DeviceEvent {
    Found(DeviceInfo),
    /// Carries the device id; the UI removes the matching device from its list.
    Lost(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Discovery binds the fixed UDP port 4243, so tests that register a
    /// server must not run concurrently.
    fn discovery_port_lock() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: std::sync::OnceLock<std::sync::Mutex<()>> = std::sync::OnceLock::new();
        LOCK.get_or_init(|| std::sync::Mutex::new(()))
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    #[test]
    fn signed_response_verifies_only_with_matching_identity() {
        let identity = Identity::generate();
        let nonce = [7u8; 16];
        let response = build_response(
            &identity.secret_key,
            &identity.public_key,
            &nonce,
            4242,
            1700000000,
            "Test Phone",
        )
        .unwrap();
        let device =
            parse_response(&response, &nonce, IpAddr::V4(Ipv4Addr::new(192, 168, 1, 7))).unwrap();
        assert_eq!(device.id, encode_id(&identity.public_key));
        assert_eq!(device.name, "Test Phone");
        assert_eq!(device.model, "Test Phone");
        assert_eq!(device.port, 4242);
        assert_eq!(device.started, 1700000000);

        // Wrong nonce must be rejected.
        assert!(parse_response(&response, &[0u8; 16], IpAddr::V4(Ipv4Addr::LOCALHOST)).is_none());
        // Tampered payload must fail signature verification.
        let mut tampered = response.clone();
        *tampered.last_mut().unwrap() ^= 1;
        assert!(parse_response(&tampered, &nonce, IpAddr::V4(Ipv4Addr::LOCALHOST)).is_none());
    }

    #[tokio::test]
    async fn signed_unicast_discovery_end_to_end() {
        let _port = discovery_port_lock();
        let identity = Identity::generate();
        let id = encode_id(&identity.public_key);
        let _server = DiscoveryHandle::register_service("Test Phone", &identity, 4242).unwrap();
        let mut rx = DiscoveryHandle::browse().unwrap();
        // Other NearMount devices may share the test LAN; wait for our own
        // registered identity and ignore unrelated announcements.
        let device = tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                match rx.recv().await {
                    Some(DeviceEvent::Found(device)) if device.id == id => break device,
                    Some(_) => continue,
                    None => panic!("discovery channel closed"),
                }
            }
        })
        .await
        .expect("unicast discovery timed out");
        assert_eq!(device.name, "Test Phone");
        assert_eq!(device.port, 4242);
    }

    #[tokio::test]
    async fn stopped_sharing_sends_signed_goodbye() {
        let _port = discovery_port_lock();
        let identity = Identity::generate();
        let id = encode_id(&identity.public_key);
        let server = DiscoveryHandle::register_service("Goodbye Phone", &identity, 4242).unwrap();
        let mut rx = DiscoveryHandle::browse().unwrap();
        tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                match rx.recv().await {
                    Some(DeviceEvent::Found(device)) if device.id == id => break,
                    Some(_) => continue,
                    None => panic!("discovery channel closed"),
                }
            }
        })
        .await
        .expect("device not found before goodbye test");
        let stopped = Instant::now();
        drop(server);
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                match rx.recv().await {
                    Some(DeviceEvent::Lost(lost)) if lost == id => break,
                    Some(_) => continue,
                    None => panic!("discovery channel closed"),
                }
            }
        })
        .await
        .expect("goodbye does not wait for the liveness timeout");
        assert!(stopped.elapsed() < Duration::from_secs(3));
    }
}
