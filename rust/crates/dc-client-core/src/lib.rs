use async_trait::async_trait;
use dc_protocol::{FileMetadata, Message, Payload, Request, Response, SecureAccess};
use dc_transport::{PinPolicy, SecureChannel, SessionCodes, Transport};
use dc_vfs::Vfs;
use quinn::Connection;
use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Mutex as StdMutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;
use tracing::{info, warn};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
const METADATA_TTL: Duration = Duration::from_secs(4);
const MAX_METADATA_ENTRIES: usize = 20_000;
/// Read-ahead block size for small Explorer preview/thumbnail reads.
const READ_BLOCK: u64 = 256 * 1024;
const READ_CACHE_BYTES: usize = 32 * 1024 * 1024;
const READ_CACHE_TTL: Duration = Duration::from_secs(30);

struct CachedBlock {
    data: Vec<u8>,
    last_used: u64,
    stored: Instant,
}

struct ReadCache {
    blocks: HashMap<(String, u64), CachedBlock>,
    bytes: usize,
    limit: usize,
    tick: u64,
}

impl ReadCache {
    fn new(limit: usize) -> Self {
        Self {
            blocks: HashMap::new(),
            bytes: 0,
            limit,
            tick: 0,
        }
    }

    fn get(&mut self, path: &str, index: u64) -> Option<Vec<u8>> {
        let key = (path.to_string(), index);
        let expired = self
            .blocks
            .get(&key)
            .map(|block| block.stored.elapsed() > READ_CACHE_TTL)
            .unwrap_or(true);
        if expired {
            if let Some(removed) = self.blocks.remove(&key) {
                self.bytes = self.bytes.saturating_sub(removed.data.len());
            }
            return None;
        }
        self.tick = self.tick.wrapping_add(1);
        let tick = self.tick;
        let block = self.blocks.get_mut(&key)?;
        block.last_used = tick;
        Some(block.data.clone())
    }

    fn insert(&mut self, path: &str, index: u64, data: Vec<u8>) {
        self.tick = self.tick.wrapping_add(1);
        let len = data.len();
        let key = (path.to_string(), index);
        if let Some(old) = self.blocks.insert(
            key,
            CachedBlock {
                data,
                last_used: self.tick,
                stored: Instant::now(),
            },
        ) {
            self.bytes = self.bytes.saturating_sub(old.data.len());
        }
        self.bytes = self.bytes.saturating_add(len);
        while self.bytes > self.limit {
            let Some(oldest) = self
                .blocks
                .iter()
                .min_by_key(|(_, block)| block.last_used)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            if let Some(removed) = self.blocks.remove(&oldest) {
                self.bytes = self.bytes.saturating_sub(removed.data.len());
            }
        }
    }

    fn invalidate(&mut self, path: &str, subtree: bool) {
        let prefix = format!("{path}/");
        self.blocks
            .retain(|(p, _), _| !(p == path || (subtree && p.starts_with(&prefix))));
        self.bytes = self.blocks.values().map(|block| block.data.len()).sum();
    }
}

fn normalize_path(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        "/".to_string()
    } else if trimmed.starts_with('/') {
        trimmed.to_string()
    } else {
        format!("/{trimmed}")
    }
}

fn child_path(parent: &str, name: &str) -> String {
    let parent = normalize_path(parent);
    if parent == "/" {
        format!("/{name}")
    } else {
        format!("{parent}/{name}")
    }
}

fn parent_path(path: &str) -> Option<String> {
    let path = normalize_path(path);
    if path == "/" {
        return None;
    }
    match path.rfind('/') {
        Some(0) | None => Some("/".to_string()),
        Some(index) => Some(path[..index].to_string()),
    }
}

/// Trust-on-first-use pin file shared by every NearMount client on this PC.
fn pin_store_path() -> std::path::PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("NearMount").join("pins.txt")
}
fn client_id() -> String {
    let path = std::env::var_os("APPDATA")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("NearMount")
        .join("client-id");
    if let Ok(existing) = dc_secure::read_text_migrating(&path) {
        let existing = existing.trim();
        if !existing.is_empty() {
            return existing.to_string();
        }
    }
    let id = uuid::Uuid::new_v4().to_string();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = dc_secure::write_text(&path, &id);
    id
}

const REQUEST_TIMEOUT: Duration = Duration::from_secs(8);
/// The phone keeps its approval sheet open for 60 seconds.
const ACCESS_TIMEOUT: Duration = Duration::from_secs(185);
const RECONNECT_ATTEMPTS: u32 = 3;

/// QUIC/DCSP client. Keeps the endpoint alive and re-establishes the connection
/// (with a short backoff) when the phone went to sleep or the server restarted,
/// so a mounted drive recovers instead of failing every request.
type CodeListener = Arc<dyn Fn(String) + Send + Sync>;

pub struct Client {
    endpoint: Arc<Transport>,
    addr: SocketAddr,
    server_name: String,
    connection: Mutex<Option<Connection>>,
    client_id: String,
    auto_connect: bool,
    secure: StdMutex<Option<(usize, SecureChannel)>>,
    code_listener: Option<CodeListener>,
    sharing_stopped: AtomicBool,
    requests: AtomicU64,
    read_bytes: AtomicU64,
    write_bytes: AtomicU64,
    metadata: StdMutex<HashMap<String, (FileMetadata, Instant)>>,
    read_cache: StdMutex<ReadCache>,
}

/// Why the current QUIC connection ended, for the desktop worker to react.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionClose {
    /// The phone user stopped sharing; do not reconnect, unmount immediately.
    SharingStopped,
    /// Any other closure (sleep, network blip, local close).
    Other(String),
}

/// Snapshot of the client counters shown in the desktop panel.
#[derive(Debug, Clone, Copy, Default)]
pub struct ClientStatsSnapshot {
    pub requests: u64,
    pub read_bytes: u64,
    pub write_bytes: u64,
}

impl std::fmt::Debug for Client {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Client")
            .field("remote", &self.addr)
            .finish()
    }
}

impl Client {
    /// Connects and requests phone approval. The TLS session yields the same
    /// verification code on both ends; the long AES-256-GCM key is derived from
    /// that code and the TLS exporter for every subsequent message.
    pub async fn connect(addr: SocketAddr, device_name: &str) -> anyhow::Result<Self> {
        Self::connect_inner(addr, device_name, false, None, None, None).await
    }

    /// Automatic connection for a device the phone may already trust.
    pub async fn connect_auto(addr: SocketAddr, device_name: &str) -> anyhow::Result<Self> {
        Self::connect_inner(addr, device_name, true, None, None, None).await
    }

    /// Secure connection: the desktop showed a one-time text/QR code; the
    /// phone user enters it manually. A random 256-bit data key is wrapped
    /// with a key derived from that code and the TLS exporter, then transferred
    /// in the access request; all later messages use the long key.
    pub async fn connect_secure(
        addr: SocketAddr,
        device_name: &str,
        code: &str,
    ) -> anyhow::Result<Self> {
        Self::connect_secure_keyed(addr, device_name, None, code).await
    }

    /// Secure connection pinned to the signed discovery device id, so a fresh
    /// phone identity (for example after an app reinstall) is pinned separately
    /// instead of being rejected against the stale certificate of an old device.
    pub async fn connect_secure_for(
        addr: SocketAddr,
        device_name: &str,
        device_id: &str,
        code: &str,
    ) -> anyhow::Result<Self> {
        Self::connect_secure_keyed(addr, device_name, Some(device_id), code).await
    }

    async fn connect_secure_keyed(
        addr: SocketAddr,
        device_name: &str,
        device_id: Option<&str>,
        code: &str,
    ) -> anyhow::Result<Self> {
        let code = dc_protocol::normalize_pairing_code(code);
        if code.len() != dc_protocol::PAIRING_CODE_LEN {
            anyhow::bail!(
                "secure code must have {} characters",
                dc_protocol::PAIRING_CODE_LEN
            );
        }
        Self::connect_inner(addr, device_name, false, Some(code), None, device_id).await
    }

    /// Connects and reports the verification code as soon as the TLS session
    /// exists, before waiting for the phone user's approval decision.
    pub async fn connect_with_listener<F>(
        addr: SocketAddr,
        device_name: &str,
        auto_connect: bool,
        on_code: F,
    ) -> anyhow::Result<Self>
    where
        F: Fn(String) + Send + Sync + 'static,
    {
        Self::connect_listener_keyed(addr, device_name, None, auto_connect, on_code).await
    }

    /// Quick connection variant pinned to the signed discovery device id.
    pub async fn connect_with_listener_for<F>(
        addr: SocketAddr,
        device_name: &str,
        device_id: &str,
        auto_connect: bool,
        on_code: F,
    ) -> anyhow::Result<Self>
    where
        F: Fn(String) + Send + Sync + 'static,
    {
        Self::connect_listener_keyed(addr, device_name, Some(device_id), auto_connect, on_code)
            .await
    }

    async fn connect_listener_keyed<F>(
        addr: SocketAddr,
        device_name: &str,
        device_id: Option<&str>,
        auto_connect: bool,
        on_code: F,
    ) -> anyhow::Result<Self>
    where
        F: Fn(String) + Send + Sync + 'static,
    {
        Self::connect_inner(
            addr,
            device_name,
            auto_connect,
            None,
            Some(Arc::new(on_code)),
            device_id,
        )
        .await
    }

    async fn connect_inner(
        addr: SocketAddr,
        device_name: &str,
        auto_connect: bool,
        secure_code: Option<String>,
        code_listener: Option<CodeListener>,
        device_id: Option<&str>,
    ) -> anyhow::Result<Self> {
        let bind_addr = SocketAddr::new(std::net::IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0);
        let endpoint = Arc::new(Transport::new_client(
            bind_addr,
            Some(PinPolicy {
                key: device_id
                    .map(str::to_string)
                    .unwrap_or_else(|| addr.to_string()),
                store_path: pin_store_path(),
            }),
        )?);

        info!("Connecting to {device_name} at {addr}");
        let connection = tokio::time::timeout(CONNECT_TIMEOUT, endpoint.connect(addr, device_name))
            .await
            .map_err(|_| anyhow::anyhow!("Connection attempt to {addr} timed out"))??;
        info!(
            "Connected to {} (stable id {})",
            connection.remote_address(),
            connection.stable_id()
        );

        let connection_id = connection.stable_id();
        let (channel, secure_access) = if let Some(code) = secure_code.as_deref() {
            let long_key = dc_transport::generate_long_key();
            let wrapped_key = dc_transport::wrap_secure_key(&connection, code, &long_key)?;
            (
                SecureChannel::from_key(&long_key)?,
                Some(SecureAccess {
                    code_hash: dc_transport::pairing_code_hash(code),
                    wrapped_key,
                }),
            )
        } else {
            let codes = SessionCodes::derive(&connection)?;
            if let Some(listener) = code_listener.as_ref() {
                listener(codes.verification_code().to_string());
            }
            (codes.secure_channel()?, None)
        };
        let client = Self {
            endpoint,
            addr,
            server_name: device_name.to_string(),
            connection: Mutex::new(Some(connection)),
            client_id: client_id(),
            auto_connect,
            secure: StdMutex::new(None),
            code_listener,
            sharing_stopped: AtomicBool::new(false),
            requests: AtomicU64::new(0),
            read_bytes: AtomicU64::new(0),
            write_bytes: AtomicU64::new(0),
            metadata: StdMutex::new(HashMap::new()),
            read_cache: StdMutex::new(ReadCache::new(READ_CACHE_BYTES)),
        };
        if !client.request_access(secure_access).await? {
            client.close("access denied");
            anyhow::bail!("Access was denied on the device");
        }
        if let Ok(mut secure) = client.secure.lock() {
            *secure = Some((connection_id, channel));
        }
        Ok(client)
    }

    async fn request_access(&self, secure_access: Option<SecureAccess>) -> anyhow::Result<bool> {
        let name = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Windows PC".to_string());
        match self
            .send_request(Request::Access {
                client_id: self.client_id.clone(),
                client_name: name,
                auto_connect: self.auto_connect,
                secure: secure_access,
            })
            .await?
        {
            Response::AccessDecision { granted } => Ok(granted),
            Response::Error(error) => Err(anyhow::anyhow!(error)),
            _ => Err(anyhow::anyhow!("Unexpected response to access request")),
        }
    }

    /// Non-blocking view of why the connection closed, if it did.
    pub fn close_state(&self) -> Option<ConnectionClose> {
        if self.sharing_stopped.load(Ordering::SeqCst) {
            return Some(ConnectionClose::SharingStopped);
        }
        let guard = self.connection.try_lock().ok()?;
        let connection = guard.as_ref()?;
        let error = connection.close_reason()?;
        if dc_transport::is_sharing_stopped(&error) {
            self.sharing_stopped.store(true, Ordering::SeqCst);
            Some(ConnectionClose::SharingStopped)
        } else {
            Some(ConnectionClose::Other(error.to_string()))
        }
    }

    /// Returns a live connection, reconnecting with backoff when needed.
    async fn live_connection(&self) -> anyhow::Result<Connection> {
        if self.sharing_stopped.load(Ordering::SeqCst) {
            anyhow::bail!("Device stopped sharing");
        }
        let mut guard = self.connection.lock().await;

        if let Some(connection) = guard.as_ref() {
            match connection.close_reason() {
                None => return Ok(connection.clone()),
                Some(error) if dc_transport::is_sharing_stopped(&error) => {
                    self.sharing_stopped.store(true, Ordering::SeqCst);
                    anyhow::bail!("Device stopped sharing");
                }
                Some(error) => {
                    warn!("Connection lost ({error:?}), reconnecting to {}", self.addr);
                }
            }
        }

        let mut delay = Duration::from_millis(200);
        let mut last_error = None;
        for attempt in 1..=RECONNECT_ATTEMPTS {
            match tokio::time::timeout(
                CONNECT_TIMEOUT,
                self.endpoint.connect(self.addr, &self.server_name),
            )
            .await
            {
                Ok(Ok(connection)) => {
                    info!("Reconnected to {} (attempt {attempt})", self.addr);
                    let name =
                        std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Windows PC".to_string());
                    // Reconnects always use the remembered trust path: the
                    // client id is already trusted after the first pairing, so
                    // neither quick nor secure devices are asked for a code again.
                    let codes = SessionCodes::derive(&connection)?;
                    if let Some(listener) = self.code_listener.as_ref() {
                        listener(codes.verification_code().to_string());
                    }
                    let access = Request::Access {
                        client_id: self.client_id.clone(),
                        client_name: name,
                        auto_connect: self.auto_connect,
                        secure: None,
                    };
                    match self.send_once(&connection, &access).await? {
                        Response::AccessDecision { granted: true } => {}
                        Response::AccessDecision { granted: false } => {
                            anyhow::bail!("Access was denied on the device after reconnect");
                        }
                        Response::Error(error) => anyhow::bail!(error),
                        _ => anyhow::bail!("Unexpected response during reconnect"),
                    }
                    let channel = codes.secure_channel()?;
                    if let Ok(mut secure) = self.secure.lock() {
                        *secure = Some((connection.stable_id(), channel));
                    }
                    self.sharing_stopped.store(false, Ordering::SeqCst);
                    *guard = Some(connection.clone());
                    return Ok(connection);
                }
                Ok(Err(e)) => last_error = Some(e.to_string()),
                Err(_) => last_error = Some("timed out".to_string()),
            }
            tokio::time::sleep(delay).await;
            delay *= 2;
        }

        *guard = None;
        Err(anyhow::anyhow!(
            "Could not reach {}: {}",
            self.addr,
            last_error.unwrap_or_else(|| "unknown error".to_string())
        ))
    }

    async fn send_once(&self, connection: &Connection, request: &Request) -> anyhow::Result<Response> {
        let (mut send, mut recv) = connection.open_bi().await?;

        let msg = Message {
            id: uuid::Uuid::new_v4(),
            payload: Payload::Request(request.clone()),
        };

        // The access request and its decision happen before the long-code
        // channel is activated. The response is already protected by TLS; once
        // approval arrives every later message uses the session channel.
        let secure = if matches!(request, Request::Access { .. }) {
            None
        } else {
            self.secure
                .lock()
                .ok()
                .and_then(|guard| {
                    guard
                        .as_ref()
                        .filter(|(id, _)| *id == connection.stable_id())
                        .map(|(_, channel)| channel.clone())
                })
        };
        dc_transport::send_message(&mut send, &msg, secure.as_ref()).await?;
        let response_msg = dc_transport::recv_message(&mut recv, secure.as_ref()).await?;
        let _ = send.finish();

        match response_msg.payload {
            Payload::Response(response) => Ok(response),
            _ => Err(anyhow::anyhow!("Expected response, got request")),
        }
    }

    async fn send_request(&self, request: Request) -> anyhow::Result<Response> {
        let mut last_error = None;
        let timeout = if matches!(&request, Request::Access { .. }) {
            ACCESS_TIMEOUT
        } else {
            REQUEST_TIMEOUT
        };
        for attempt in 0..2 {
            let connection = self.live_connection().await?;
            match tokio::time::timeout(timeout, self.send_once(&connection, &request)).await
            {
                Ok(Ok(response)) => {
                    self.requests.fetch_add(1, Ordering::Relaxed);
                    return Ok(response);
                }
                Ok(Err(e)) => {
                    warn!("Request failed (attempt {}): {e}", attempt + 1);
                    last_error = Some(e);
                }
                Err(_) => {
                    warn!("Request timed out (attempt {})", attempt + 1);
                    last_error = Some(anyhow::anyhow!("request timed out"));
                }
            }
            if let Some(error) = connection.close_reason() {
                if dc_transport::is_sharing_stopped(&error) {
                    self.sharing_stopped.store(true, Ordering::SeqCst);
                }
            }
            // Mark the connection dead so the next attempt reconnects.
            let mut guard = self.connection.lock().await;
            *guard = None;
            drop(guard);
            if self.sharing_stopped.load(Ordering::SeqCst) {
                break;
            }
        }
        if self.sharing_stopped.load(Ordering::SeqCst) {
            return Err(anyhow::anyhow!("Device stopped sharing"));
        }
        Err(last_error.unwrap_or_else(|| anyhow::anyhow!("request failed")))
    }

    /// Total and free bytes on the phone volume.
    pub async fn volume(&self) -> anyhow::Result<(u64, u64)> {
        match self.send_request(Request::VolumeInfo).await? {
            Response::Volume { total, free } => Ok((total, free)),
            Response::Error(e) => Err(anyhow::anyhow!(e)),
            _ => Err(anyhow::anyhow!("Unexpected response")),
        }
    }

    /// Requests and transferred bytes since the connection was created.
    pub fn stats(&self) -> ClientStatsSnapshot {
        ClientStatsSnapshot {
            requests: self.requests.load(Ordering::Relaxed),
            read_bytes: self.read_bytes.load(Ordering::Relaxed),
            write_bytes: self.write_bytes.load(Ordering::Relaxed),
        }
    }

    fn cached_metadata(&self, path: &str) -> Option<FileMetadata> {
        let path = normalize_path(path);
        let guard = self.metadata.lock().ok()?;
        let (meta, at) = guard.get(&path)?;
        (at.elapsed() <= METADATA_TTL).then(|| meta.clone())
    }

    fn cache_metadata(&self, path: &str, meta: &FileMetadata) {
        let path = normalize_path(path);
        let Ok(mut guard) = self.metadata.lock() else {
            return;
        };
        guard.insert(path, (meta.clone(), Instant::now()));
        if guard.len() > MAX_METADATA_ENTRIES {
            let now = Instant::now();
            guard.retain(|_, (_, at)| now.duration_since(*at) <= METADATA_TTL);
            while guard.len() > MAX_METADATA_ENTRIES {
                let Some(oldest) = guard
                    .iter()
                    .min_by_key(|(_, (_, at))| *at)
                    .map(|(key, _)| key.clone())
                else {
                    break;
                };
                guard.remove(&oldest);
            }
        }
    }

    fn invalidate_cache(&self, path: &str, subtree: bool) {
        let path = normalize_path(path);
        let parent = parent_path(&path);
        if let Ok(mut guard) = self.metadata.lock() {
            let prefix = format!("{path}/");
            guard.retain(|entry, _| {
                !(entry == &path
                    || (subtree && entry.starts_with(&prefix))
                    || parent.as_deref() == Some(entry.as_str()))
            });
        }
        if let Ok(mut cache) = self.read_cache.lock() {
            cache.invalidate(&path, subtree);
        }
    }

    async fn read_cached(&self, path: &str, offset: u64, length: u32) -> anyhow::Result<Vec<u8>> {
        if length == 0 {
            return Ok(Vec::new());
        }
        let path = normalize_path(path);
        let start = offset;
        let end = offset.saturating_add(length as u64);
        let file_size = self.cached_metadata(&path).map(|meta| meta.size);
        let mut out = Vec::with_capacity(length as usize);
        let first_block = start / READ_BLOCK;
        let last_block = end.saturating_sub(1) / READ_BLOCK;

        for index in first_block..=last_block {
            let block_start = index.saturating_mul(READ_BLOCK);
            if let Some(size) = file_size {
                if block_start >= size {
                    break;
                }
            }
            let cached = self
                .read_cache
                .lock()
                .ok()
                .and_then(|mut cache| cache.get(&path, index));
            let block = match cached {
                Some(block) => block,
                None => {
                    let mut target = READ_BLOCK;
                    if let Some(size) = file_size {
                        target = target.min(size.saturating_sub(block_start));
                    }
                    let mut block = Vec::with_capacity(target as usize);
                    while (block.len() as u64) < target {
                        let remaining = (target - block.len() as u64) as u32;
                        let response = self
                            .send_request(Request::ReadFile {
                                path: path.clone(),
                                offset: block_start + block.len() as u64,
                                length: remaining,
                            })
                            .await?;
                        match response {
                            Response::FileData(chunk) if chunk.is_empty() => break,
                            Response::FileData(chunk) => {
                                self.read_bytes
                                    .fetch_add(chunk.len() as u64, Ordering::Relaxed);
                                let take = chunk.len().min(remaining as usize);
                                block.extend_from_slice(&chunk[..take]);
                            }
                            Response::Error(e) => return Err(anyhow::anyhow!(e)),
                            _ => return Err(anyhow::anyhow!("Unexpected response")),
                        }
                    }
                    if block.is_empty() {
                        break;
                    }
                    if let Ok(mut cache) = self.read_cache.lock() {
                        cache.insert(&path, index, block.clone());
                    }
                    block
                }
            };
            let slice_start = start.saturating_sub(block_start) as usize;
            let slice_end = end
                .min(block_start + block.len() as u64)
                .saturating_sub(block_start) as usize;
            if slice_start < block.len() && slice_end > slice_start {
                let slice_end = slice_end.min(block.len());
                out.extend_from_slice(&block[slice_start..slice_end]);
            }
            if (block.len() as u64) < READ_BLOCK {
                break;
            }
        }
        Ok(out)
    }

    pub fn close(&self, reason: &str) {
        warn!("Closing connection: {reason}");
        if let Ok(guard) = self.connection.try_lock() {
            if let Some(connection) = guard.as_ref() {
                connection.close(0u32.into(), reason.as_bytes());
            }
        }
    }
}

#[async_trait]
impl Vfs for Client {
    async fn list_dir(&self, path: &str) -> anyhow::Result<Vec<FileMetadata>> {
        let path = normalize_path(path);
        let entries = match self
            .send_request(Request::ListDir {
                path: path.clone(),
            })
            .await?
        {
            Response::DirEntries(entries) => entries,
            Response::Error(e) => return Err(anyhow::anyhow!(e)),
            _ => return Err(anyhow::anyhow!("Unexpected response")),
        };
        for entry in &entries {
            self.cache_metadata(&child_path(&path, &entry.name), entry);
        }
        Ok(entries)
    }

    async fn read_file(&self, path: &str, offset: u64, length: u32) -> anyhow::Result<Vec<u8>> {
        self.read_cached(path, offset, length).await
    }

    async fn write_file(&self, path: &str, offset: u64, data: Vec<u8>) -> anyhow::Result<()> {
        let written = data.len() as u64;
        let cache_path = normalize_path(path);
        match self
            .send_request(Request::WriteFile {
                path: cache_path.clone(),
                offset,
                data,
            })
            .await?
        {
            Response::Ok => {
                self.write_bytes.fetch_add(written, Ordering::Relaxed);
                self.invalidate_cache(&cache_path, false);
                Ok(())
            }
            Response::Error(e) => Err(anyhow::anyhow!(e)),
            _ => Err(anyhow::anyhow!("Unexpected response")),
        }
    }

    async fn set_file_size(&self, path: &str, size: u64) -> anyhow::Result<()> {
        let cache_path = normalize_path(path);
        match self
            .send_request(Request::SetFileSize {
                path: cache_path.clone(),
                size,
            })
            .await?
        {
            Response::Ok => {
                self.invalidate_cache(&cache_path, false);
                Ok(())
            }
            Response::Error(e) => Err(anyhow::anyhow!(e)),
            _ => Err(anyhow::anyhow!("Unexpected response")),
        }
    }

    async fn stat(&self, path: &str) -> anyhow::Result<FileMetadata> {
        let path = normalize_path(path);
        if let Some(meta) = self.cached_metadata(&path) {
            return Ok(meta);
        }
        let previous = self
            .metadata
            .lock()
            .ok()
            .and_then(|guard| guard.get(&path).map(|(meta, _)| meta.clone()));
        let meta = match self
            .send_request(Request::Stat {
                path: path.clone(),
            })
            .await?
        {
            Response::Metadata(meta) => meta,
            Response::Error(e) => return Err(anyhow::anyhow!(e)),
            _ => return Err(anyhow::anyhow!("Unexpected response")),
        };
        if previous.as_ref().is_some_and(|old| {
            old.size != meta.size || old.modified != meta.modified || old.is_dir != meta.is_dir
        }) {
            if let Ok(mut cache) = self.read_cache.lock() {
                cache.invalidate(&path, false);
            }
        }
        self.cache_metadata(&path, &meta);
        Ok(meta)
    }

    async fn create_dir(&self, path: &str) -> anyhow::Result<()> {
        let cache_path = normalize_path(path);
        match self
            .send_request(Request::CreateDir {
                path: cache_path.clone(),
            })
            .await?
        {
            Response::Ok => {
                self.invalidate_cache(&cache_path, true);
                Ok(())
            }
            Response::Error(e) => Err(anyhow::anyhow!(e)),
            _ => Err(anyhow::anyhow!("Unexpected response")),
        }
    }

    async fn delete(&self, path: &str) -> anyhow::Result<()> {
        let cache_path = normalize_path(path);
        match self
            .send_request(Request::Delete {
                path: cache_path.clone(),
            })
            .await?
        {
            Response::Ok => {
                self.invalidate_cache(&cache_path, true);
                Ok(())
            }
            Response::Error(e) => Err(anyhow::anyhow!(e)),
            _ => Err(anyhow::anyhow!("Unexpected response")),
        }
    }

    async fn rename(&self, old_path: &str, new_path: &str) -> anyhow::Result<()> {
        let old_cache = normalize_path(old_path);
        let new_cache = normalize_path(new_path);
        match self
            .send_request(Request::Rename {
                old_path: old_cache.clone(),
                new_path: new_cache.clone(),
            })
            .await?
        {
            Response::Ok => {
                self.invalidate_cache(&old_cache, true);
                self.invalidate_cache(&new_cache, true);
                Ok(())
            }
            Response::Error(e) => Err(anyhow::anyhow!(e)),
            _ => Err(anyhow::anyhow!("Unexpected response")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_normalized_and_nested() {
        assert_eq!(normalize_path(""), "/");
        assert_eq!(normalize_path("DCIM/"), "/DCIM");
        assert_eq!(normalize_path("/DCIM/"), "/DCIM");
        assert_eq!(child_path("/", "a.jpg"), "/a.jpg");
        assert_eq!(child_path("/DCIM/", "a.jpg"), "/DCIM/a.jpg");
        assert_eq!(parent_path("/DCIM/a.jpg").as_deref(), Some("/DCIM"));
        assert_eq!(parent_path("/a.jpg").as_deref(), Some("/"));
        assert_eq!(parent_path("/"), None);
    }

    #[test]
    fn read_cache_evicts_and_invalidates_subtrees() {
        let mut cache = ReadCache::new(10);
        cache.insert("/dir/a.jpg", 0, vec![1, 2, 3, 4]);
        cache.insert("/dir/b.jpg", 0, vec![5, 6, 7, 8]);
        // Inserting a third block evicts the oldest cached block.
        cache.insert("/other/c.jpg", 0, vec![9, 10, 11, 12]);
        assert!(cache.get("/dir/a.jpg", 0).is_none());
        assert!(cache.get("/dir/b.jpg", 0).is_some());
        assert!(cache.get("/other/c.jpg", 0).is_some());

        cache.invalidate("/dir", true);
        assert!(cache.get("/dir/b.jpg", 0).is_none());
        assert!(cache.get("/other/c.jpg", 0).is_some());
    }
}






