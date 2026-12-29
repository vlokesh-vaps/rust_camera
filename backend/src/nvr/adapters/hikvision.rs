use crate::nvr::models::{NvrProfile, NvrVendor};
use crate::nvr::traits::NvrAdapter;

/// Hikvision NVR RTSP Adapter (DS-76xx / DS-77xx / DS-86xx / DS-96xx series).
/// Supports standard Hikvision Streaming/Channels/{channel}01 (main) & {channel}02 (sub) profiles
/// as well as custom URL templates.
pub struct HikvisionAdapter;

impl NvrAdapter for HikvisionAdapter {
    fn vendor(&self) -> NvrVendor {
        NvrVendor::Hikvision
    }

    fn profiles(&self) -> Vec<NvrProfile> {
        vec![
            NvrProfile {
                vendor: NvrVendor::Hikvision,
                model: "DS-76xx / DS-77xx / DS-86xx (ISAPI Streaming)".to_string(),
                description: "Standard Hikvision NVR RTSP profile using /Streaming/Channels/{channel}01 and {channel}02".to_string(),
                default_port: 554,
                channel_start_index: 1,
                main_url_template: "rtsp://{host}:{port}/Streaming/Channels/{channel}01".to_string(),
                sub_url_template: Some("rtsp://{host}:{port}/Streaming/Channels/{channel}02".to_string()),
                supported_models: vec![
                    "DS-7604NI".to_string(),
                    "DS-7608NI".to_string(),
                    "DS-7616NI".to_string(),
                    "DS-7716NI".to_string(),
                    "DS-7732NI".to_string(),
                    "DS-8632NI".to_string(),
                    "DS-9664NI".to_string(),
                ],
                notes: "Channel 1 main stream = 101, substream = 102; Channel N main = {N}01, sub = {N}02. Configurable per NVR.".to_string(),
            },
            NvrProfile {
                vendor: NvrVendor::Hikvision,
                model: "Hikvision Legacy (h264/chXX)".to_string(),
                description: "Legacy Hikvision NVR path format (/h264/ch{channel_pad2}/main/av_stream)".to_string(),
                default_port: 554,
                channel_start_index: 1,
                main_url_template: "rtsp://{host}:{port}/h264/ch{channel_pad2}/main/av_stream".to_string(),
                sub_url_template: Some("rtsp://{host}:{port}/h264/ch{channel_pad2}/sub/av_stream".to_string()),
                supported_models: vec!["DS-72xx".to_string(), "DS-73xx".to_string()],
                notes: "For older Hikvision firmware that uses /h264/chXX/main/av_stream.".to_string(),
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
                            .any(|sm| sm.to_ascii_lowercase().contains(&m_lower))
                }) {
                    return found;
                }
            }
        }
        self.profiles().into_iter().next().expect("Hikvision default profile exists")
    }
}
