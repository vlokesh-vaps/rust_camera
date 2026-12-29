use crate::nvr::models::{NvrProfile, NvrVendor};
use crate::nvr::traits::NvrAdapter;

/// Panasonic NVR RTSP Adapter (WJ-NX / WJ-ND / DG-ND series).
/// Supports configurable model profiles and custom URL templates.
pub struct PanasonicAdapter;

impl NvrAdapter for PanasonicAdapter {
    fn vendor(&self) -> NvrVendor {
        NvrVendor::Panasonic
    }

    fn profiles(&self) -> Vec<NvrProfile> {
        vec![
            NvrProfile {
                vendor: NvrVendor::Panasonic,
                model: "WJ-NX Series".to_string(),
                description: "Panasonic WJ-NX100 / WJ-NX200 / WJ-NX300 / WJ-NX400 NVR profile (configurable template)".to_string(),
                default_port: 554,
                channel_start_index: 1,
                main_url_template: "rtsp://{host}:{port}/MediaInput/h264/stream_1?ch={channel}".to_string(),
                sub_url_template: Some("rtsp://{host}:{port}/MediaInput/h264/stream_2?ch={channel}".to_string()),
                supported_models: vec![
                    "WJ-NX100".to_string(),
                    "WJ-NX200".to_string(),
                    "WJ-NX300".to_string(),
                    "WJ-NX400".to_string(),
                ],
                notes: "Configurable Panasonic MediaInput RTSP profile. Verify exact firmware path or override via custom template/manual channel URL.".to_string(),
            },
            NvrProfile {
                vendor: NvrVendor::Panasonic,
                model: "WJ-ND / DG-ND Series".to_string(),
                description: "Panasonic legacy WJ-ND / DG-ND NVR profile".to_string(),
                default_port: 554,
                channel_start_index: 1,
                main_url_template: "rtsp://{host}:{port}/nphMpeg4/g726-640x480?ch={channel}".to_string(),
                sub_url_template: Some("rtsp://{host}:{port}/nphMpeg4/g726-320x240?ch={channel}".to_string()),
                supported_models: vec![
                    "WJ-ND400".to_string(),
                    "WJ-ND300".to_string(),
                    "DG-ND400".to_string(),
                ],
                notes: "Legacy Panasonic NVR profile; override template if using H.264/H.265 firmware paths.".to_string(),
            },
        ]
    }

    fn profile_for_model(&self, model: Option<&str>) -> NvrProfile {
        let profiles = self.profiles();
        if let Some(m) = model {
            let m_lower = m.trim().to_ascii_lowercase();
            if !m_lower.is_empty() {
                if let Some(found) = profiles.into_iter().find(|p| {
                    p.model.to_ascii_lowercase().contains(&m_lower)
                        || p.supported_models
                            .iter()
                            .any(|sm| sm.to_ascii_lowercase() == m_lower)
                }) {
                    return found;
                }
            }
        }
        self.profiles().into_iter().next().expect("Panasonic default profile exists")
    }
}
