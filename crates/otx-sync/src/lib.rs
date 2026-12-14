use anyhow::{anyhow, Context, Result};
use argon2::Argon2;
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use chacha20poly1305::{
    aead::{Aead, KeyInit},
    XChaCha20Poly1305, XNonce,
};
use chrono::{DateTime, Utc};
use otx_core::{Channel, HistoryEntry};
use rand::RngCore;
use reqwest::Client;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncSnapshot {
    pub updated_at: DateTime<Utc>,
    pub subscriptions: Vec<Channel>,
    pub history: Vec<HistoryEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EncryptedEnvelope {
    pub salt_b64: String,
    pub nonce_b64: String,
    pub ciphertext_b64: String,
}

pub struct SyncClient {
    http: Client,
    server_url: String,
    passphrase: String,
}

impl SyncClient {
    pub fn new(server_url: impl Into<String>, passphrase: impl Into<String>) -> Self {
        Self {
            http: Client::new(),
            server_url: server_url.into().trim_end_matches('/').to_string(),
            passphrase: passphrase.into(),
        }
    }

    fn derive_key(passphrase: &str, salt: &[u8; 16]) -> Result<[u8; 32]> {
        let mut key = [0u8; 32];
        Argon2::default()
            .hash_password_into(passphrase.as_bytes(), salt, &mut key)
            .map_err(|e| anyhow!("Argon2 key derivation failed: {e}"))?;
        Ok(key)
    }

    pub fn encrypt_snapshot(&self, snapshot: &SyncSnapshot) -> Result<EncryptedEnvelope> {
        let plaintext = serde_json::to_vec(snapshot)?;
        let mut salt = [0u8; 16];
        let mut nonce_bytes = [0u8; 24];
        rand::thread_rng().fill_bytes(&mut salt);
        rand::thread_rng().fill_bytes(&mut nonce_bytes);

        let key = Self::derive_key(&self.passphrase, &salt)?;
        let cipher = XChaCha20Poly1305::new((&key).into());
        let ciphertext = cipher
            .encrypt(XNonce::from_slice(&nonce_bytes), plaintext.as_ref())
            .map_err(|e| anyhow!("encryption failed: {e}"))?;

        Ok(EncryptedEnvelope {
            salt_b64: B64.encode(salt),
            nonce_b64: B64.encode(nonce_bytes),
            ciphertext_b64: B64.encode(ciphertext),
        })
    }

    pub fn decrypt_snapshot(&self, env: &EncryptedEnvelope) -> Result<SyncSnapshot> {
        let salt_vec = B64.decode(&env.salt_b64).context("invalid base64 salt")?;
        let nonce_vec = B64.decode(&env.nonce_b64).context("invalid base64 nonce")?;
        let ciphertext = B64
            .decode(&env.ciphertext_b64)
            .context("invalid base64 ciphertext")?;

        let salt: [u8; 16] = salt_vec
            .try_into()
            .map_err(|_| anyhow!("salt must be 16 bytes"))?;
        if nonce_vec.len() != 24 {
            return Err(anyhow!("nonce must be 24 bytes"));
        }

        let key = Self::derive_key(&self.passphrase, &salt)?;
        let cipher = XChaCha20Poly1305::new((&key).into());
        let plaintext = cipher
            .decrypt(XNonce::from_slice(&nonce_vec), ciphertext.as_ref())
            .map_err(|_| anyhow!("decryption failed (wrong passphrase or corrupted payload)"))?;

        serde_json::from_slice(&plaintext).context("invalid SyncSnapshot JSON")
    }

    pub async fn push(&self, vault_id: &str, snapshot: &SyncSnapshot) -> Result<()> {
        let envelope = self.encrypt_snapshot(snapshot)?;
        let url = format!("{}/v1/vault/{vault_id}", self.server_url);
        self.http
            .put(&url)
            .json(&envelope)
            .send()
            .await?
            .error_for_status()?;
        Ok(())
    }

    pub async fn pull(&self, vault_id: &str) -> Result<SyncSnapshot> {
        let url = format!("{}/v1/vault/{vault_id}", self.server_url);
        let envelope: EncryptedEnvelope = self
            .http
            .get(&url)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        self.decrypt_snapshot(&envelope)
    }
}
