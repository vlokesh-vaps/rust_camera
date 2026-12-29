use crate::nvr::models::{NvrProfile, NvrVendor};
use crate::nvr::traits::NvrAdapter;

/// Generic / Manual RTSP Adapter for custom NVR models or manual URL templates.
pub struct GenericRtspAdapter;

impl NvrAdapter for GenericRtspAdapter {
    fn vendor(&self) -> NvrVendor {
        NvrVendor::GenericRtsp
    }

    fn profiles(&self) -> Vec<NvrProfile> {
        vec![NvrProfile {
            vendor: NvrVendor::GenericRtsp,
            model: "Generic RTSP Template".to_string(),
            description: "Configurable RTSP template supporting {host}, {port}, {channel}, {channel_pad2}, {channel_zero}".to_string(),
            default_port: 554,
            channel_start_index: 1,
            main_url_template: "rtsp://{host}:{port}/ch{channel}/main".to_string(),
            sub_url_template: Some("rtsp://{host}:{port}/ch{channel}/sub".to_string()),
            supported_models: vec!["Generic".to_string(), "Custom".to_string()],
            notes: "Use custom main/sub URL templates or per-channel manual RTSP URL overrides.".to_string(),
        }]
    }

    fn profile_for_model(&self, _model: Option<&str>) -> NvrProfile {
        self.profiles().into_iter().next().expect("Generic RTSP profile exists")
    }
}
