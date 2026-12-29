pub mod adapters;
pub mod manager;
pub mod models;
pub mod traits;

pub use adapters::{get_adapter, list_all_profiles};
pub use manager::NvrManager;
pub use models::*;
pub use traits::{render_rtsp_template, NvrAdapter};
