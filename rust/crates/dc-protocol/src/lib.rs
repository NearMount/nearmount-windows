use serde::{Serialize, Deserialize};
use uuid::Uuid;
use chrono::{DateTime, Utc};

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct FileMetadata {
    pub name: String,
    pub size: u64,
    pub is_dir: bool,
    pub created: Option<DateTime<Utc>>,
    pub modified: Option<DateTime<Utc>>,
    pub permissions: u32,
}

pub const PAIRING_CODE_LEN: usize = 8;

/// The code is shown grouped (`ABCD-EFGH`) but compared and hashed as one
/// uppercase token without separators.
pub fn normalize_pairing_code(code: &str) -> String {
    code.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

/// Secure-mode access payload. The short code is never sent over the wire:
/// only its SHA-256 hash travels, and the random long data key is wrapped with
/// a key derived from the code and the TLS exporter secret.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SecureAccess {
    pub code_hash: String,
    pub wrapped_key: Vec<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Request {
    Access {
        client_id: String,
        client_name: String,
        auto_connect: bool,
        /// `None` is quick mode (shared verification code); `Some` is the
        /// secure mode where the phone user enters the displayed code.
        secure: Option<SecureAccess>,
    },
    ListDir { path: String },
    ReadFile { path: String, offset: u64, length: u32 },
    WriteFile { path: String, offset: u64, data: Vec<u8> },
    Stat { path: String },
    VolumeInfo,
    SetFileSize { path: String, size: u64 },
    CreateDir { path: String },
    Delete { path: String },
    Rename { old_path: String, new_path: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Response {
    AccessDecision { granted: bool },
    DirEntries(Vec<FileMetadata>),
    FileData(Vec<u8>),
    Metadata(FileMetadata),
    Volume { total: u64, free: u64 },
    Ok,
    Error(String),
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Message {
    pub id: Uuid,
    pub payload: Payload,
}

#[derive(Debug, Serialize, Deserialize)]
pub enum Payload {
    Request(Request),
    Response(Response),
}


