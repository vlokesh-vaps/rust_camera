pub mod cameras;
pub mod groups;
pub mod streams;
pub mod dashboard;
pub mod system;
pub mod layouts;
pub mod nvrs;

pub use cameras::camera_routes;
pub use groups::group_routes;
pub use streams::stream_routes;
pub use dashboard::dashboard_routes;
pub use system::system_routes;
pub use layouts::layout_routes;
pub use nvrs::{channel_routes, nvr_routes};
