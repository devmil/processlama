//! Platform adapters.

mod appimage;
mod file_chooser;
#[cfg(target_os = "macos")]
pub mod macos;
mod network;
mod updates;

pub use file_chooser::PortalFileChooser;
pub use network::LinuxNetworkService;
pub use updates::{ReleaseUpdateChecker, parse_release_manifest};
