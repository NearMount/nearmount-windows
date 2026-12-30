use async_trait::async_trait;
use dc_protocol::{FileMetadata, Message, Payload, Request, Response, SecureAccess};
use dc_transport::{PinPolicy, SecureChannel, SessionCodes, Transport};
use dc_vfs::Vfs;
use quinn::Connection;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Mutex as StdMutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex;
use tracing::{info, warn};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);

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
    if let Ok(existing) = std::fs::read_to_string(&path) {
        let existing = existing.trim();
        if !existing.is_empty() {
            return existing.to_string();
        }
    }
    let id = uuid::Uuid::new_v4().to_string();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(&path, &id);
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
        Self::connect_inner(addr, device_name, false, None, None).await
    }

    /// Automatic connection for a device the phone may already trust.
    pub async fn connect_auto(addr: SocketAddr, device_name: &str) -> anyhow::Result<Self> {
        Self::connect_inner(addr, device_name, true, None, None).await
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
        let code = dc_protocol::normalize_pairing_code(code);
        if code.len() != dc_protocol::PAIRING_CODE_LEN {
            anyhow::bail!(
                "secure code must have {} characters",
                dc_protocol::PAIRING_CODE_LEN
            );
        }
        Self::connect_inner(addr, device_name, false, Some(code), None).await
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
        Self::connect_inner(
            addr,
            device_name,
            auto_connect,
            None,
            Some(Arc::new(on_code)),
        )
        .await
    }

    async fn connect_inner(
        addr: SocketAddr,
        device_name: &str,
        auto_connect: bool,
        secure_code: Option<String>,
        code_listener: Option<CodeListener>,
    ) -> anyhow::Result<Self> {
        let bind_addr = SocketAddr::new(std::net::IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0);
        let endpoint = Arc::new(Transport::new_client(
            bind_addr,
            Some(PinPolicy {
                key: addr.to_string(),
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
        match self
            .send_request(Request::ListDir {
                path: path.to_string(),
            })
            .await?
        {
            Response::DirEntries(entries) => Ok(entries),
            Response::Error(e) => Err(anyhow::anyhow!(e)),
            _ => Err(anyhow::anyhow!("Unexpected response")),
        }
    }

    async fn read_file(&self, path: &str, offset: u64, length: u32) -> anyhow::Result<Vec<u8>> {
        match self
            .send_request(Request::ReadFile {
                path: path.to_string(),
                offset,
                length,
            })
            .await?
        {
            Response::FileData(data) => {
                self.read_bytes
                    .fetch_add(data.len() as u64, Ordering::Relaxed);
                Ok(data)
            }
            Response::Error(e) => Err(anyhow::anyhow!(e)),
            _ => Err(anyhow::anyhow!("Unexpected response")),
        }
    }

    async fn write_file(&self, path: &str, offset: u64, data: Vec<u8>) -> anyhow::Result<()> {
        let written = data.len() as u64;
        match self
            .send_request(Request::WriteFile {
                path: path.to_string(),
                offset,
                data,
            })
            .await?
        {
            Response::Ok => {
                self.write_bytes.fetch_add(written, Ordering::Relaxed);
                Ok(())
            }
            Response::Error(e) => Err(anyhow::anyhow!(e)),
            _ => Err(anyhow::anyhow!("Unexpected response")),
        }
    }

    async fn set_file_size(&self, path: &str, size: u64) -> anyhow::Result<()> {
        match self
            .send_request(Request::SetFileSize {
                path: path.to_string(),
                size,
            })
            .await?
        {
            Response::Ok => Ok(()),
            Response::Error(e) => Err(anyhow::anyhow!(e)),
            _ => Err(anyhow::anyhow!("Unexpected response")),
        }
    }

    async fn stat(&self, path: &str) -> anyhow::Result<FileMetadata> {
        match self
            .send_request(Request::Stat {
                path: path.to_string(),
            })
            .await?
        {
            Response::Metadata(meta) => Ok(meta),
            Response::Error(e) => Err(anyhow::anyhow!(e)),
            _ => Err(anyhow::anyhow!("Unexpected response")),
        }
    }

    async fn create_dir(&self, path: &str) -> anyhow::Result<()> {
        match self
            .send_request(Request::CreateDir {
                path: path.to_string(),
            })
            .await?
        {
            Response::Ok => Ok(()),
            Response::Error(e) => Err(anyhow::anyhow!(e)),
            _ => Err(anyhow::anyhow!("Unexpected response")),
        }
    }

    async fn delete(&self, path: &str) -> anyhow::Result<()> {
        match self
            .send_request(Request::Delete {
                path: path.to_string(),
            })
            .await?
        {
            Response::Ok => Ok(()),
            Response::Error(e) => Err(anyhow::anyhow!(e)),
            _ => Err(anyhow::anyhow!("Unexpected response")),
        }
    }

    async fn rename(&self, old_path: &str, new_path: &str) -> anyhow::Result<()> {
        match self
            .send_request(Request::Rename {
                old_path: old_path.to_string(),
                new_path: new_path.to_string(),
            })
            .await?
        {
            Response::Ok => Ok(()),
            Response::Error(e) => Err(anyhow::anyhow!(e)),
            _ => Err(anyhow::anyhow!("Unexpected response")),
        }
    }
}






