use crate::nvr::models::{NvrProfile, NvrVendor};
use crate::nvr::traits::NvrAdapter;

/// HLS (.m3u8 over HTTP/HTTPS) Camera / Stream Adapter.
/// MediaMTX pulls the HLS playlist directly and redistributes it to WebRTC/WHEP
/// and local RTSP loopback for native GStreamer playback.
pub struct HlsAdapter;

impl NvrAdapter for HlsAdapter {
    fn vendor(&self) -> NvrVendor {
        NvrVendor::Hls
    }

    fn profiles(&self) -> Vec<NvrProfile> {
        vec![
            NvrProfile {
                vendor: NvrVendor::Hls,
                model: "HLS HTTP (.m3u8)".to_string(),
                description: "HTTP HLS camera/stream profile (http://{host}:{port}/stream/{channel}/index.m3u8)".to_string(),
                default_port: 80,
                channel_start_index: 1,
                main_url_template: "http://{host}:{port}/stream/{channel}/index.m3u8".to_string(),
                sub_url_template: Some("http://{host}:{port}/stream/{channel}/sub.m3u8".to_string()),
                supported_models: vec!["HLS-HTTP".to_string(), "HLS-Stream".to_string()],
                notes: "Override the main/sub URL templates or per-channel URLs to match your exact .m3u8 playlist path.".to_string(),
            },
            NvrProfile {
                vendor: NvrVendor::Hls,
                model: "HLS HTTPS (.m3u8)".to_string(),
                description: "HTTPS HLS camera/stream profile (https://{host}:{port}/stream/{channel}/index.m3u8)".to_string(),
                default_port: 443,
                channel_start_index: 1,
                main_url_template: "https://{host}:{port}/stream/{channel}/index.m3u8".to_string(),
                sub_url_template: None,
                supported_models: vec!["HLS-HTTPS".to_string()],
                notes: "Use for TLS-encrypted HLS (.m3u8) camera feeds.".to_string(),
            },
        ]
    }

    fn profile_for_model(&self, model: Option<&str>) -> NvrProfile {
        let profiles = self.profiles();
        if let Some(m) = model {
            let m_lower = m.trim().to_ascii_lowercase();
            if m_lower.contains("https") {
                return profiles.into_iter().nth(1).expect("HTTPS HLS profile exists");
            }
        }
        profiles.into_iter().next().expect("HTTP HLS profile exists")
    }
}
