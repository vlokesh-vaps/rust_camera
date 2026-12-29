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

/// Mask a password for safe logging/display (UTF-8 safe)
pub fn mask_password(password: &str) -> String {
    let chars: Vec<char> = password.chars().collect();
    if chars.len() <= 2 {
        return "*".repeat(chars.len());
    }
    format!("{}***{}", chars[0], chars[chars.len() - 1])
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

/// Normalize an RTSP URL for duplicate source detection (strips userinfo and lowercases scheme/host).
pub fn normalize_stream_key(raw_url: &str) -> String {
    if let Ok(mut parsed) = url::Url::parse(raw_url.trim()) {
        let _ = parsed.set_username("");
        let _ = parsed.set_password(None);
        parsed.to_string()
    } else {
        raw_url.trim().to_string()
    }
}

/// Validate a user-supplied NVR/camera hostname or IP address against SSRF and invalid targets.
/// Blocks loopback (127.0.0.0/8, ::1), link-local/cloud metadata (169.254.0.0/16, fe80::/10),
/// multicast, and unspecified (0.0.0.0, ::) addresses.
/// If `ALLOWED_RTSP_CIDRS` is set (comma-separated IPv4 CIDRs, e.g. `192.168.0.0/16,10.0.0.0/8`),
/// IP addresses must fall within at least one allowed CIDR.
pub fn validate_nvr_host(host: &str) -> Result<()> {
    let trimmed = host.trim();
    if trimmed.is_empty() {
        return Err(anyhow!("Host/IP address cannot be empty"));
    }
    if trimmed.contains('/') || trimmed.contains('?') || trimmed.contains('#') || trimmed.contains('@') || trimmed.contains(' ') {
        return Err(anyhow!("Invalid host format: contains forbidden characters"));
    }

    let clean_host = trimmed.trim_start_matches('[').trim_end_matches(']');
    if clean_host.eq_ignore_ascii_case("localhost") {
        return Err(anyhow!("Loopback host 'localhost' is not permitted for NVR/RTSP targets"));
    }

    if let Ok(ip) = clean_host.parse::<std::net::IpAddr>() {
        match ip {
            std::net::IpAddr::V4(v4) => {
                if v4.is_loopback() {
                    return Err(anyhow!("Loopback IPv4 address '{}' is not permitted", v4));
                }
                if v4.is_link_local() {
                    return Err(anyhow!("Link-local IPv4 address '{}' is not permitted", v4));
                }
                if v4.is_multicast() || v4.is_unspecified() || v4.is_broadcast() {
                    return Err(anyhow!("Non-unicast IPv4 address '{}' is not permitted", v4));
                }
                if let Ok(cidrs_raw) = std::env::var("ALLOWED_RTSP_CIDRS") {
                    let cidrs: Vec<&str> = cidrs_raw.split(',').map(|s| s.trim()).filter(|s| !s.is_empty()).collect();
                    if !cidrs.is_empty() && !cidrs.iter().any(|c| ipv4_in_cidr(v4, c)) {
                        return Err(anyhow!("IP address '{}' is outside ALLOWED_RTSP_CIDRS", v4));
                    }
                }
            }
            std::net::IpAddr::V6(v6) => {
                // Prevent IPv4-mapped IPv6 SSRF bypasses such as ::ffff:127.0.0.1 or ::ffff:169.254.169.254
                if let Some(mapped_v4) = v6.to_ipv4_mapped() {
                    if mapped_v4.is_loopback()
                        || mapped_v4.is_link_local()
                        || mapped_v4.is_multicast()
                        || mapped_v4.is_unspecified()
                        || mapped_v4.is_broadcast()
                    {
                        return Err(anyhow!("Restricted IPv4-mapped IPv6 address '{}' is not permitted", v6));
                    }
                    if let Ok(cidrs_raw) = std::env::var("ALLOWED_RTSP_CIDRS") {
                        let cidrs: Vec<&str> = cidrs_raw.split(',').map(|s| s.trim()).filter(|s| !s.is_empty()).collect();
                        if !cidrs.is_empty() && !cidrs.iter().any(|c| ipv4_in_cidr(mapped_v4, c)) {
                            return Err(anyhow!("IP address '{}' is outside ALLOWED_RTSP_CIDRS", v6));
                        }
                    }
                } else {
                    if v6.is_loopback() || v6.is_unspecified() || v6.is_multicast() {
                        return Err(anyhow!("Restricted IPv6 address '{}' is not permitted", v6));
                    }
                    // Block IPv6 link-local fe80::/10
                    if (v6.segments()[0] & 0xffc0) == 0xfe80 {
                        return Err(anyhow!("Link-local IPv6 address '{}' is not permitted", v6));
                    }
                }
            }
        }
        return Ok(());
    }

    // Validate RFC 1123 hostname
    if clean_host.len() > 253 {
        return Err(anyhow!("Hostname exceeds 253 characters"));
    }
    let valid_labels = clean_host.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    });
    if !valid_labels {
        return Err(anyhow!("Invalid hostname '{}'", clean_host));
    }

    Ok(())
}

fn ipv4_in_cidr(ip: std::net::Ipv4Addr, cidr: &str) -> bool {
    let Some((net_str, prefix_str)) = cidr.split_once('/') else {
        return cidr.parse::<std::net::Ipv4Addr>().map(|a| a == ip).unwrap_or(false);
    };
    let Ok(net) = net_str.parse::<std::net::Ipv4Addr>() else {
        return false;
    };
    let Ok(prefix) = prefix_str.parse::<u32>() else {
        return false;
    };
    if prefix > 32 {
        return false;
    }
    let mask = if prefix == 0 { 0u32 } else { !0u32 << (32 - prefix) };
    (u32::from(ip) & mask) == (u32::from(net) & mask)
}

/// Validate a stream URL's syntax, allowed scheme (`rtsp`, `rtsps`, `http`, `https`),
/// presence of host, and non-zero port without rejecting loopback targets.
pub fn validate_stream_url_format(raw_url: &str) -> Result<url::Url> {
    let parsed = url::Url::parse(raw_url.trim())
        .map_err(|e| anyhow!("Invalid stream URL: {}", e))?;
    let scheme = parsed.scheme().to_ascii_lowercase();
    if scheme != "rtsp" && scheme != "rtsps" && scheme != "http" && scheme != "https" {
        return Err(anyhow!(
            "Unsupported URL scheme '{}': only rtsp://, rtsps://, http://, and https:// are allowed",
            scheme
        ));
    }
    if parsed.host_str().map(|h| h.is_empty()).unwrap_or(true) {
        return Err(anyhow!("Stream URL is missing host"));
    }
    if let Some(port) = parsed.port() {
        if port == 0 {
            return Err(anyhow!("Stream port cannot be 0"));
        }
    }
    Ok(parsed)
}

/// Validate a stream URL (`rtsp://`, `rtsps://`, `http://`, `https://` for HLS)
/// and ensure its destination host is permitted.
pub fn validate_rtsp_url(raw_url: &str) -> Result<url::Url> {
    let parsed = validate_stream_url_format(raw_url)?;
    let host = parsed.host_str().ok_or_else(|| anyhow!("Stream URL is missing host"))?;
    validate_nvr_host(host)?;
    Ok(parsed)
}

/// Constant-time byte slice equality check to avoid timing side channels on API tokens.
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Verify optional API bearer token or X-API-Key when `VMS_API_TOKEN` is configured.
/// When `VMS_API_TOKEN` is unset/empty, local desktop/LAN access is permitted.
pub fn verify_api_auth(headers: &axum::http::HeaderMap) -> bool {
    let Ok(expected) = std::env::var("VMS_API_TOKEN") else {
        return true;
    };
    let expected = expected.trim();
    if expected.is_empty() {
        return true;
    }
    if let Some(auth) = headers.get(axum::http::header::AUTHORIZATION).and_then(|v| v.to_str().ok()) {
        if let Some(token) = auth.strip_prefix("Bearer ").or_else(|| auth.strip_prefix("bearer ")) {
            if constant_time_eq(token.trim().as_bytes(), expected.as_bytes()) {
                return true;
            }
        }
    }
    if let Some(key) = headers.get("X-API-Key").and_then(|v| v.to_str().ok()) {
        if constant_time_eq(key.trim().as_bytes(), expected.as_bytes()) {
            return true;
        }
    }
    false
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

    #[test]
    fn test_mask_password_utf8_safe() {
        assert_eq!(mask_password("a"), "*");
        assert_eq!(mask_password("ab"), "**");
        assert_eq!(mask_password("secret"), "s***t");
        assert_eq!(mask_password("éxamplé"), "é***é");
        assert_eq!(mask_password("🔐pwd🔑"), "🔐***🔑");
    }

    #[test]
    fn test_validate_nvr_host_blocks_ipv4_mapped_ipv6() {
        assert!(validate_nvr_host("::ffff:127.0.0.1").is_err());
        assert!(validate_nvr_host("::ffff:169.254.169.254").is_err());
        assert!(validate_nvr_host("::ffff:0.0.0.0").is_err());
        assert!(validate_nvr_host("::ffff:192.168.1.50").is_ok());
    }
}
