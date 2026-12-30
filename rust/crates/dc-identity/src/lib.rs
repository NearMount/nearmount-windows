use ed25519_dalek::{SigningKey, VerifyingKey, Signature, Signer, Verifier};
use rand::rngs::OsRng;
use serde::{Serialize, Deserialize};
use std::fs;
use std::path::Path;
use thiserror::Error;
use zeroize::Zeroize;

#[derive(Error, Debug)]
pub enum IdentityError {
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Serialization error: {0}")]
    Serialization(#[from] serde_json::Error),
    #[error("Crypto error: {0}")]
    Crypto(String),
}

#[derive(Serialize, Deserialize, Zeroize)]
pub struct Identity {
    pub secret_key: [u8; 32],
    pub public_key: [u8; 32],
}

impl Identity {
    pub fn generate() -> Self {
        let mut csprng = OsRng;
        let signing_key = SigningKey::generate(&mut csprng);
        Self {
            secret_key: signing_key.to_bytes(),
            public_key: signing_key.verifying_key().to_bytes(),
        }
    }

    pub fn load_or_generate(path: &Path) -> Result<Self, IdentityError> {
        if path.exists() {
            let data = fs::read_to_string(path)?;
            let identity: Identity = serde_json::from_str(&data)?;
            Ok(identity)
        } else {
            let identity = Self::generate();
            let data = serde_json::to_string(&identity)?;
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(path, data)?;
            Ok(identity)
        }
    }

    pub fn sign(&self, message: &[u8]) -> Result<[u8; 64], IdentityError> {
        Self::sign_with(&self.secret_key, message)
    }

    pub fn sign_with(secret_key: &[u8; 32], message: &[u8]) -> Result<[u8; 64], IdentityError> {
        let signing_key = SigningKey::from_bytes(secret_key);
        let signature = signing_key.sign(message);
        Ok(signature.to_bytes())
    }

    pub fn verify(public_key: &[u8; 32], message: &[u8], signature_bytes: &[u8; 64]) -> bool {
        let verifying_key = match VerifyingKey::from_bytes(public_key) {
            Ok(k) => k,
            Err(_) => return false,
        };
        let signature = Signature::from_bytes(signature_bytes);
        verifying_key.verify(message, &signature).is_ok()
    }
}
