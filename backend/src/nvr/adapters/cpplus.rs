use crate::nvr::models::{NvrProfile, NvrVendor};
use crate::nvr::traits::NvrAdapter;

/// CP PLUS NVR RTSP Adapter (CP-UNR / Orange / Guard+ series).
/// Supports standard `cam/realmonitor?channel={channel}&subtype=0` (main) and `subtype=1` (sub),
/// plus configurable templates and channel numbering.
pub struct CpPlusAdapter;

impl NvrAdapter for CpPlusAdapter {
    fn vendor(&self) -> NvrVendor {
        NvrVendor::CpPlus
    }

    fn profiles(&self) -> Vec<NvrProfile> {
        vec![
            NvrProfile {
                vendor: NvrVendor::CpPlus,
                model: "CP-UNR / Guard+ Series".to_string(),
                description: "Standard CP PLUS NVR RTSP profile using /cam/realmonitor?channel={channel}&subtype=0|1".to_string(),
                default_port: 554,
                channel_start_index: 1,
                main_url_template: "rtsp://{host}:{port}/cam/realmonitor?channel={channel}&subtype=0".to_string(),
                sub_url_template: Some("rtsp://{host}:{port}/cam/realmonitor?channel={channel}&subtype=1".to_string()),
                supported_models: vec![
                    "CP-UNR-4K2041".to_string(),
                    "CP-UNR-4K2082".to_string(),
                    "CP-UNR-4K4162".to_string(),
                    "CP-UNR-4K5324".to_string(),
                    "CP-UVR-0401".to_string(),
                    "CP-UVR-0801".to_string(),
                    "CP-UVR-1601".to_string(),
                ],
                notes: "subtype=0 selects main stream, subtype=1 selects substream. Override template if using an OEM variant.".to_string(),
            },
            NvrProfile {
                vendor: NvrVendor::CpPlus,
                model: "CP PLUS Unicam / Alternate Path".to_string(),
                description: "Alternate CP PLUS NVR RTSP profile (/unicast/c{channel}/s0|s1/live)".to_string(),
                default_port: 554,
                channel_start_index: 1,
                main_url_template: "rtsp://{host}:{port}/unicast/c{channel}/s0/live".to_string(),
                sub_url_template: Some("rtsp://{host}:{port}/unicast/c{channel}/s1/live".to_string()),
                supported_models: vec!["CP-UNR-U".to_string()],
                notes: "Used on select CP PLUS firmware revisions; override if needed.".to_string(),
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
        self.profiles().into_iter().next().expect("CP PLUS default profile exists")
    }
}
