use anyhow::{anyhow, Result};
use aes_gcm::{
    aead::{Aead, KeyInit, OsRng},
    Aes256Gcm, Nonce,
};
use aes_gcm::aead::rand_core::RngCore;
use base64::{engine::general_purpose::STANDARD, Engine};
use sha2::{Sha256, Digest};

const NONCE_SIZE: usize = 12;

/// Encryption service for securing camera credentials at rest.
/// Uses AES-256-GCM authenticated encryption.
pub struct EncryptionService {
    cipher: Aes256Gcm,
}

impl EncryptionService {
    pub fn new(key_material: &str) -> Result<Self> {
        // Derive a 32-byte key from the provided key material using SHA-256
        let mut hasher = Sha256::new();
        hasher.update(key_material.as_bytes());
        let key_bytes = hasher.finalize();
        
        let cipher = Aes256Gcm::new_from_slice(&key_bytes)
            .map_err(|e| anyhow!("Failed to create cipher: {}", e))?;
        
        Ok(Self { cipher })
    }

    pub fn from_env() -> Result<Self> {
        let key = std::env::var("CAMERA_ENCRYPTION_KEY")
            .unwrap_or_else(|_| {
                // Generate a default key for development (should be set in production)
                tracing::warn!("CAMERA_ENCRYPTION_KEY not set, using default dev key");
                "dev-encryption-key-change-in-production-32chars".to_string()
            });
        Self::new(&key)
    }

    /// Encrypt plaintext, returning base64-encoded ciphertext with embedded nonce
    pub fn encrypt(&self, plaintext: &str) -> Result<String> {
        let mut nonce_bytes = [0u8; NONCE_SIZE];
        OsRng.fill_bytes(&mut nonce_bytes);
        let nonce = Nonce::from_slice(&nonce_bytes);

        let ciphertext = self.cipher
            .encrypt(nonce, plaintext.as_bytes())
            .map_err(|e| anyhow!("Encryption failed: {}", e))?;

        // Prepend nonce to ciphertext then base64-encode
        let mut combined = nonce_bytes.to_vec();
        combined.extend_from_slice(&ciphertext);
        
        Ok(STANDARD.encode(&combined))
    }

    /// Decrypt base64-encoded ciphertext with embedded nonce
    pub fn decrypt(&self, encoded: &str) -> Result<String> {
        let combined = STANDARD.decode(encoded)
            .map_err(|e| anyhow!("Base64 decode failed: {}", e))?;

        if combined.len() < NONCE_SIZE {
            return Err(anyhow!("Invalid ciphertext: too short"));
        }

        let (nonce_bytes, ciphertext) = combined.split_at(NONCE_SIZE);
        let nonce = Nonce::from_slice(nonce_bytes);

        let plaintext = self.cipher
            .decrypt(nonce, ciphertext)
            .map_err(|e| anyhow!("Decryption failed: {}", e))?;

        String::from_utf8(plaintext)
            .map_err(|e| anyhow!("UTF-8 decode failed: {}", e))
    }

    /// Check if a value looks like it's already encrypted (base64 with appropriate length)
    pub fn is_encrypted(&self, value: &str) -> bool {
        // Try to decode and check structure
        if let Ok(decoded) = STANDARD.decode(value) {
            decoded.len() > NONCE_SIZE
        } else {
            false
        }
    }
}

/// Mask a password for safe logging/display
pub fn mask_password(password: &str) -> String {
    if password.len() <= 2 {
        return "*".repeat(password.len());
    }
    format!("{}***{}", &password[..1], &password[password.len()-1..])
}

/// Sanitize RTSP URL to remove credentials for safe logging
pub fn sanitize_rtsp_url(url: &str) -> String {
    if let Ok(mut parsed) = url::Url::parse(url) {
        if !parsed.username().is_empty() {
            let _ = parsed.set_username("***");
            let _ = parsed.set_password(Some("***"));
        }
        parsed.to_string()
    } else {
        // Basic sanitization for unparseable URLs
        let re_pattern = "://";
        if let Some(idx) = url.find(re_pattern) {
            let after_scheme = &url[idx + 3..];
            if let Some(at_idx) = after_scheme.rfind('@') {
                let host_part = &after_scheme[at_idx + 1..];
                let scheme = &url[..idx + 3];
                return format!("{}***:***@{}", scheme, host_part);
            }
        }
        url.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_encrypt_decrypt() {
        let service = EncryptionService::new("test-key-32-chars-for-aes256gcm!").unwrap();
        let plaintext = "my-secure-password";
        let encrypted = service.encrypt(plaintext).unwrap();
        let decrypted = service.decrypt(&encrypted).unwrap();
        assert_eq!(plaintext, decrypted);
    }

    #[test]
    fn test_sanitize_rtsp_url() {
        let url = "rtsp://admin:password123@192.168.1.100:554/stream1";
        let sanitized = sanitize_rtsp_url(url);
        assert!(!sanitized.contains("password123"));
    }
}
