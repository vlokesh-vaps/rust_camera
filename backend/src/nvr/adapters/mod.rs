pub mod cpplus;
pub mod generic_rtsp;
pub mod hikvision;
pub mod hls;
pub mod panasonic;

use crate::nvr::models::{NvrProfile, NvrVendor};
use crate::nvr::traits::NvrAdapter;

pub use cpplus::CpPlusAdapter;
pub use generic_rtsp::GenericRtspAdapter;
pub use hikvision::HikvisionAdapter;
pub use hls::HlsAdapter;
pub use panasonic::PanasonicAdapter;

/// Factory returning the appropriate vendor adapter for a given `NvrVendor`.
pub fn get_adapter(vendor: &NvrVendor) -> Box<dyn NvrAdapter> {
    match vendor {
        NvrVendor::Panasonic => Box::new(PanasonicAdapter),
        NvrVendor::Hikvision => Box::new(HikvisionAdapter),
        NvrVendor::CpPlus => Box::new(CpPlusAdapter),
        NvrVendor::GenericRtsp => Box::new(GenericRtspAdapter),
        NvrVendor::Hls => Box::new(HlsAdapter),
    }
}

/// Return all built-in vendor profiles across all supported manufacturers.
pub fn list_all_profiles() -> Vec<NvrProfile> {
    let mut profiles = Vec::new();
    for vendor in [
        NvrVendor::Panasonic,
        NvrVendor::Hikvision,
        NvrVendor::CpPlus,
        NvrVendor::GenericRtsp,
        NvrVendor::Hls,
    ] {
        profiles.extend(get_adapter(&vendor).profiles());
    }
    profiles
}
