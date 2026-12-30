use aes_gcm::aead::Aead;
use aes_gcm::{Aes256Gcm, KeyInit};
use quinn::{Connection, ConnectionError, Endpoint, RecvStream, SendStream, ServerConfig};
use rand::RngCore;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub struct Transport {
    endpoint: Endpoint,
}

/// Trust-on-first-use public-key pinning for a single server address.
pub struct PinPolicy {
    /// Pin key, usually the socket address as text.
    pub key: String,
    /// File holding `key<TAB>sha256` lines.
    pub store_path: PathBuf,
}

impl Transport {
    pub fn new_client(bind_addr: SocketAddr, pin: Option<PinPolicy>) -> anyhow::Result<Self> {
        let _ = rustls::crypto::ring::default_provider().install_default();

        let mut rustls_config = rustls::ClientConfig::builder()
            .with_root_certificates(rustls::RootCertStore::empty())
            .with_no_client_auth();

        // Self-signed certificates: instead of PKI, pin the server public key
        // (trust-on-first-use). This survives certificate re-issuing because
        // only the key material is hashed.
        let verifier: Arc<dyn rustls::client::danger::ServerCertVerifier> = match pin {
            Some(policy) => Arc::new(PinVerifier::new(policy)),
            None => Arc::new(SkipServerVerification),
        };
        rustls_config.dangerous().set_certificate_verifier(verifier);

        let mut client_config = quinn::ClientConfig::new(Arc::new(
            quinn::crypto::rustls::QuicClientConfig::try_from(rustls_config)?,
        ));

        // A mounted drive can sit idle for minutes; keep the QUIC connection
        // warm so the phone does not drop it and Explorer never sees a stall.
        let mut transport = quinn::TransportConfig::default();
        transport.keep_alive_interval(Some(Duration::from_secs(10)));
        transport.max_idle_timeout(Some(Duration::from_secs(60).try_into()?));
        transport.max_concurrent_bidi_streams(1024u32.into());
        client_config.transport_config(Arc::new(transport));

        let mut endpoint = Endpoint::client(bind_addr)?;
        endpoint.set_default_client_config(client_config);
        Ok(Self { endpoint })
    }

    pub fn new_server(
        bind_addr: SocketAddr,
        cert: CertificateDer<'static>,
        key: PrivateKeyDer<'static>,
    ) -> anyhow::Result<Self> {
        let _ = rustls::crypto::ring::default_provider().install_default();

        let mut server_config = ServerConfig::with_single_cert(vec![cert], key)?;
        let mut transport = quinn::TransportConfig::default();
        // Explorer may open many requests at once.
        transport.max_concurrent_bidi_streams(1024u32.into());
        transport.keep_alive_interval(Some(Duration::from_secs(15)));
        transport.max_idle_timeout(Some(Duration::from_secs(30).try_into()?));
        server_config.transport_config(Arc::new(transport));

        let endpoint = Endpoint::server(server_config, bind_addr)?;
        Ok(Self { endpoint })
    }

    pub async fn connect(&self, addr: SocketAddr, server_name: &str) -> anyhow::Result<Connection> {
        let connection = self.endpoint.connect(addr, server_name)?.await?;
        Ok(connection)
    }

    pub async fn accept(&self) -> Option<quinn::Incoming> {
        self.endpoint.accept().await
    }

    pub fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }
}

/// SHA-256 over the certificate's public key (the SPKI's BIT STRING contents).
fn public_key_hash(cert_der: &[u8]) -> Result<String, rustls::Error> {
    let (_, certificate) = x509_parser::parse_x509_certificate(cert_der)
        .map_err(|e| rustls::Error::General(format!("invalid server certificate: {e}")))?;
    let key = certificate
        .tbs_certificate
        .subject_pki
        .subject_public_key
        .data;
    let digest = Sha256::digest(key);
    Ok(digest.iter().map(|b| format!("{b:02x}")).collect())
}

#[derive(Debug)]
struct PinVerifier {
    key: String,
    store_path: PathBuf,
    pins: Mutex<HashMap<String, String>>,
}

impl PinVerifier {
    fn new(policy: PinPolicy) -> Self {
        let pins = load_pins(&policy.store_path);
        Self {
            key: policy.key,
            store_path: policy.store_path,
            pins: Mutex::new(pins),
        }
    }

    fn verify(&self, cert_der: &[u8]) -> Result<(), rustls::Error> {
        let hash = public_key_hash(cert_der)?;
        let mut pins = self
            .pins
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        match pins.get(&self.key) {
            Some(expected) if expected == &hash => Ok(()),
            Some(expected) => Err(rustls::Error::General(format!(
                "certificate pin mismatch for {} (expected {}, got {})",
                self.key, expected, hash
            ))),
            None => {
                pins.insert(self.key.clone(), hash);
                save_pins(&self.store_path, &pins);
                Ok(())
            }
        }
    }
}

fn load_pins(path: &PathBuf) -> HashMap<String, String> {
    let mut pins = HashMap::new();
    if let Ok(text) = dc_secure::read_text_migrating(path) {
        for line in text.lines() {
            if let Some((key, hash)) = line.split_once('\t') {
                pins.insert(key.trim().to_string(), hash.trim().to_string());
            }
        }
    }
    pins
}

fn save_pins(path: &PathBuf, pins: &HashMap<String, String>) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let text: String = pins
        .iter()
        .map(|(key, hash)| format!("{key}\t{hash}\n"))
        .collect();
    if let Err(e) = dc_secure::write_text(path, &text) {
        tracing::warn!("could not save certificate pins to {}: {e}", path.display());
    }
}

impl rustls::client::danger::ServerCertVerifier for PinVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &rustls::pki_types::ServerName<'_>,
        _ocsp_response: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        self.verify(end_entity.as_ref())?;
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }

    fn verify_tls13_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        vec![
            rustls::SignatureScheme::ECDSA_NISTP256_SHA256,
            rustls::SignatureScheme::ECDSA_NISTP384_SHA384,
            rustls::SignatureScheme::RSA_PSS_SHA256,
            rustls::SignatureScheme::RSA_PSS_SHA384,
            rustls::SignatureScheme::RSA_PSS_SHA512,
            rustls::SignatureScheme::ED25519,
        ]
    }
}

#[derive(Debug)]
struct SkipServerVerification;

impl rustls::client::danger::ServerCertVerifier for SkipServerVerification {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &rustls::pki_types::ServerName<'_>,
        _ocsp_response: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }

    fn verify_tls13_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        vec![
            rustls::SignatureScheme::ECDSA_NISTP256_SHA256,
            rustls::SignatureScheme::ECDSA_NISTP384_SHA384,
            rustls::SignatureScheme::RSA_PSS_SHA256,
            rustls::SignatureScheme::RSA_PSS_SHA384,
            rustls::SignatureScheme::RSA_PSS_SHA512,
            rustls::SignatureScheme::ED25519,
        ]
    }
}

/// QUIC application close code/reason the phone sends when the user stops
/// sharing. Clients treat this as terminal and unmount immediately instead of
/// trying to reconnect.
pub const SHARING_STOPPED_CLOSE_CODE: u32 = 0xDC01;
pub const SHARING_STOPPED_CLOSE_REASON: &str = "sharing-stopped";

pub fn close_sharing_stopped(connection: &Connection) {
    connection.close(
        SHARING_STOPPED_CLOSE_CODE.into(),
        SHARING_STOPPED_CLOSE_REASON.as_bytes(),
    );
}

pub fn is_sharing_stopped(error: &ConnectionError) -> bool {
    matches!(
        error,
        ConnectionError::ApplicationClosed(close)
            if u64::from(close.error_code) == SHARING_STOPPED_CLOSE_CODE as u64
                && close.reason.as_ref() == SHARING_STOPPED_CLOSE_REASON.as_bytes()
    )
}

/// Human-readable verification alphabet (no I/O/0/1 lookalikes).
const VERIFICATION_ALPHABET: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
pub const VERIFICATION_CODE_LEN: usize = 8;

/// Hex SHA-256 of the normalized secure code; this is what travels in the
/// access request so the code itself stays on the two devices.
pub fn pairing_code_hash(code: &str) -> String {
    let normalized = dc_protocol::normalize_pairing_code(code);
    let digest = Sha256::digest(normalized.as_bytes());
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn export_session_secret(connection: &Connection) -> anyhow::Result<[u8; 32]> {
    let mut exporter = [0u8; 32];
    connection
        .export_keying_material(&mut exporter, b"nearmount-session-v1", b"")
        .map_err(|_| anyhow::anyhow!("could not export the TLS channel secret"))?;
    Ok(exporter)
}

/// Per-connection pairing material derived from the TLS exporter:
/// - `verification_code`: 8 chars shown on both devices for the user to compare
///   (the two sides only match when there is no man-in-the-middle).
/// - `long_code`: 64 hex chars generated from the exporter with the verification
///   code as salt; its 256-bit value keys the AES-256-GCM application channel.
#[derive(Clone, Debug)]
pub struct SessionCodes {
    verification_code: String,
    long_code: String,
    key: [u8; 32],
}

impl SessionCodes {
    pub fn derive(connection: &Connection) -> anyhow::Result<Self> {
        let exporter = export_session_secret(connection)?;

        let verify_hkdf = hkdf::Hkdf::<Sha256>::new(
            Some(b"nearmount-verification-v1"),
            &exporter,
        );
        let mut verification_bytes = [0u8; VERIFICATION_CODE_LEN];
        verify_hkdf
            .expand(b"verification-code-v1", &mut verification_bytes)
            .map_err(|_| anyhow::anyhow!("could not derive the verification code"))?;
        let verification_code: String = verification_bytes
            .iter()
            .map(|byte| VERIFICATION_ALPHABET[(byte & 31) as usize] as char)
            .collect();

        let long_hkdf = hkdf::Hkdf::<Sha256>::new(
            Some(verification_code.as_bytes()),
            &exporter,
        );
        let mut key = [0u8; 32];
        long_hkdf
            .expand(b"nearmount-long-code-v1", &mut key)
            .map_err(|_| anyhow::anyhow!("could not derive the long connection code"))?;
        let long_code = key.iter().map(|byte| format!("{byte:02x}")).collect();

        Ok(Self {
            verification_code,
            long_code,
            key,
        })
    }

    pub fn verification_code(&self) -> &str {
        &self.verification_code
    }

    pub fn long_code(&self) -> &str {
        &self.long_code
    }

    pub fn secure_channel(&self) -> anyhow::Result<SecureChannel> {
        Ok(SecureChannel {
            cipher: Aes256Gcm::new_from_slice(&self.key)?,
        })
    }
}

/// Application-level AES-256-GCM layer keyed by a 256-bit session key.
#[derive(Clone)]
pub struct SecureChannel {
    cipher: Aes256Gcm,
}

impl SecureChannel {
    pub fn from_key(key: &[u8; 32]) -> anyhow::Result<Self> {
        Ok(Self {
            cipher: Aes256Gcm::new_from_slice(key)?,
        })
    }

    pub fn seal(&self, plaintext: &[u8]) -> anyhow::Result<Vec<u8>> {
        let mut nonce = [0u8; 12];
        rand::thread_rng().fill_bytes(&mut nonce);
        let ciphertext = self
            .cipher
            .encrypt(aes_gcm::Nonce::from_slice(&nonce), plaintext)
            .map_err(|_| anyhow::anyhow!("could not encrypt the message"))?;
        let mut envelope = Vec::with_capacity(12 + ciphertext.len());
        envelope.extend_from_slice(&nonce);
        envelope.extend_from_slice(&ciphertext);
        Ok(envelope)
    }

    pub fn open(&self, envelope: &[u8]) -> anyhow::Result<Vec<u8>> {
        if envelope.len() < 12 {
            anyhow::bail!("encrypted message is too short");
        }
        let (nonce, ciphertext) = envelope.split_at(12);
        self.cipher
            .decrypt(aes_gcm::Nonce::from_slice(nonce), ciphertext)
            .map_err(|_| anyhow::anyhow!("could not decrypt the message"))
    }
}

/// Key-wrapping channel derived from the user-entered secure code and the
/// per-connection TLS exporter. The code never travels; only the wrapped
/// random long session key is sent inside the TLS-protected access request.
fn secure_wrap_channel(connection: &Connection, code: &str) -> anyhow::Result<SecureChannel> {
    let normalized = dc_protocol::normalize_pairing_code(code);
    if normalized.len() != dc_protocol::PAIRING_CODE_LEN {
        anyhow::bail!(
            "secure code must have {} characters",
            dc_protocol::PAIRING_CODE_LEN
        );
    }
    let exporter = export_session_secret(connection)?;
    let hkdf = hkdf::Hkdf::<Sha256>::new(Some(&exporter), normalized.as_bytes());
    let mut key = [0u8; 32];
    hkdf.expand(b"nearmount-secure-wrap-v1", &mut key)
        .map_err(|_| anyhow::anyhow!("could not derive the secure wrapping key"))?;
    SecureChannel::from_key(&key)
}

/// Generates a fresh 256-bit long session key for secure mode and wraps it
/// with the user-entered code; both sides then encrypt all messages with it.
pub fn generate_long_key() -> [u8; 32] {
    let mut key = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut key);
    key
}

pub fn wrap_secure_key(
    connection: &Connection,
    code: &str,
    long_key: &[u8; 32],
) -> anyhow::Result<Vec<u8>> {
    secure_wrap_channel(connection, code)?.seal(long_key)
}

pub fn unwrap_secure_key(
    connection: &Connection,
    code: &str,
    wrapped: &[u8],
) -> anyhow::Result<[u8; 32]> {
    let plain = secure_wrap_channel(connection, code)?.open(wrapped)?;
    if plain.len() != 32 {
        anyhow::bail!("wrapped session key has an invalid length");
    }
    let mut key = [0u8; 32];
    key.copy_from_slice(&plain);
    Ok(key)
}

pub async fn send_message(
    send: &mut SendStream,
    msg: &dc_protocol::Message,
    secure: Option<&SecureChannel>,
) -> anyhow::Result<()> {
    let buf = postcard::to_allocvec(msg)?;
    let buf = match secure {
        Some(channel) => channel.seal(&buf)?,
        None => buf,
    };
    let len = (buf.len() as u32).to_le_bytes();
    send.write_all(&len).await?;
    send.write_all(&buf).await?;
    Ok(())
}

pub async fn recv_message(
    recv: &mut RecvStream,
    secure: Option<&SecureChannel>,
) -> anyhow::Result<dc_protocol::Message> {
    let mut len_buf = [0u8; 4];
    recv.read_exact(&mut len_buf).await?;
    let len = u32::from_le_bytes(len_buf) as usize;

    let mut buf = vec![0u8; len];
    recv.read_exact(&mut buf).await?;
    let buf = match secure {
        Some(channel) => channel.open(&buf)?,
        None => buf,
    };
    let msg = postcard::from_bytes(&buf)?;
    Ok(msg)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustls::pki_types::PrivatePkcs8KeyDer;

    #[tokio::test]
    async fn session_codes_match_and_encrypt_between_both_ends() {
        let key_pair = rcgen::KeyPair::generate().expect("key pair");
        let cert = rcgen::CertificateParams::new(vec!["localhost".to_string()])
            .expect("cert params")
            .self_signed(&key_pair)
            .expect("self signed");
        let cert_der = CertificateDer::from(cert.der().to_vec());
        let key_der = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key_pair.serialize_der()));

        let server = Transport::new_server(
            "127.0.0.1:0".parse().expect("server bind"),
            cert_der,
            key_der,
        )
        .expect("server transport");
        let addr = server.endpoint().local_addr().expect("server addr");
        let accepting = tokio::spawn(async move {
            let incoming = server.accept().await.expect("incoming");
            incoming.await.expect("accepted connection")
        });

        let client_transport =
            Transport::new_client("127.0.0.1:0".parse().expect("client bind"), None)
                .expect("client transport");
        let client_connection = client_transport
            .connect(addr, "localhost")
            .await
            .expect("client connection");
        let server_connection = accepting.await.expect("accept task");

        let client_codes = SessionCodes::derive(&client_connection).expect("client codes");
        let server_codes = SessionCodes::derive(&server_connection).expect("server codes");
        assert_eq!(client_codes.verification_code().len(), VERIFICATION_CODE_LEN);
        assert_eq!(client_codes.verification_code(), server_codes.verification_code());
        assert_eq!(client_codes.long_code().len(), 64);
        assert_eq!(client_codes.long_code(), server_codes.long_code());

        let client_channel = client_codes.secure_channel().expect("client channel");
        let server_channel = server_codes.secure_channel().expect("server channel");
        let sealed = client_channel.seal(b"paired payload").expect("seal");
        assert_eq!(
            server_channel.open(&sealed).expect("open"),
            b"paired payload"
        );

        let long_key = generate_long_key();
        assert_ne!(long_key, [0u8; 32]);
        let wrapped = wrap_secure_key(&client_connection, "ABCD-EFGH", &long_key)
            .expect("wrap long key");
        let opened = unwrap_secure_key(&server_connection, "ABCDEFGH", &wrapped)
            .expect("unwrap long key");
        assert_eq!(opened, long_key);
        assert!(unwrap_secure_key(&server_connection, "ZZZZZZZZ", &wrapped).is_err());
        let secure = SecureChannel::from_key(&opened).expect("long channel");
        let sealed = secure.seal(b"secure payload").expect("seal secure");
        assert_eq!(secure.open(&sealed).expect("open secure"), b"secure payload");
    }
}

