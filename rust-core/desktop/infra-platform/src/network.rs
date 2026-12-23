//! The local Linux network telemetry service.

use processlama_application::{NetworkServiceSetup, NetworkSetupFailure};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// Shared with the Rust engine and the network helper.
pub const SNAPSHOT_PATH: &str = "/run/processlama/network.json";
const MAXIMUM_SNAPSHOT_AGE: Duration = Duration::from_secs(5);

pub struct LinuxNetworkService;

impl LinuxNetworkService {
    fn installer() -> Option<PathBuf> {
        let executable = std::env::current_exe().ok()?.canonicalize().ok()?;
        let directory = executable.parent()?;
        // The portable bundle keeps the installer next to the executable;
        // packaged layouts under lib/processlama.
        [
            directory.join("network/install-network-service.sh"),
            directory.join("../lib/processlama/network/install-network-service.sh"),
        ]
        .into_iter()
        .find(|candidate| candidate.is_file())
    }
}

/// A private copy of the installer directory, removed when dropped.
struct StagedInstaller(PathBuf);

impl StagedInstaller {
    fn copy(source: &Path) -> io::Result<Self> {
        let unique = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos());
        let directory = std::env::temp_dir().join(format!(
            "processlama-network-{}-{unique}",
            std::process::id()
        ));
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        // Fails when the path exists, so nobody else can own the copy.
        builder.create(&directory)?;
        let staged = Self(directory);
        copy_contents(source, &staged.0)?;
        Ok(staged)
    }

    fn script(&self) -> PathBuf {
        self.0.join("install-network-service.sh")
    }
}

impl Drop for StagedInstaller {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn copy_contents(source: &Path, target: &Path) -> io::Result<()> {
    for entry in std::fs::read_dir(source)? {
        let entry = entry?;
        let destination = target.join(entry.file_name());
        if entry.path().is_dir() {
            std::fs::create_dir(&destination)?;
            copy_contents(&entry.path(), &destination)?;
        } else {
            std::fs::copy(entry.path(), destination)?;
        }
    }
    Ok(())
}

impl NetworkServiceSetup for LinuxNetworkService {
    fn is_supported(&self) -> bool {
        cfg!(target_os = "linux")
    }

    fn is_available(&self) -> bool {
        let Ok(metadata) = std::fs::metadata(SNAPSHOT_PATH) else {
            return false;
        };
        let Ok(modified) = metadata.modified() else {
            return false;
        };
        SystemTime::now()
            .duration_since(modified)
            .is_ok_and(|age| age <= MAXIMUM_SNAPSHOT_AGE)
    }

    fn install_or_repair(&self) -> Result<(), NetworkSetupFailure> {
        let installer = Self::installer().ok_or(NetworkSetupFailure::InstallerMissing)?;
        // Root cannot read the FUSE mount an AppImage runs from.
        let staged = if crate::appimage::running_appimage().is_some() {
            let source = installer
                .parent()
                .ok_or(NetworkSetupFailure::InstallerMissing)?;
            Some(StagedInstaller::copy(source).map_err(|_| NetworkSetupFailure::InstallFailed)?)
        } else {
            None
        };
        let installer = staged.as_ref().map_or(installer, StagedInstaller::script);
        let status = std::process::Command::new("pkexec")
            .arg(&installer)
            .status()
            .map_err(|_| NetworkSetupFailure::AuthorizationUnavailable)?;
        match status.code() {
            Some(0) => Ok(()),
            Some(126) => Err(NetworkSetupFailure::AuthorizationCancelled),
            _ => Err(NetworkSetupFailure::InstallFailed),
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn the_staged_installer_is_private_complete_and_temporary() {
        let source = tempfile::tempdir().unwrap();
        let script = source.path().join("install-network-service.sh");
        std::fs::write(&script, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::create_dir(source.path().join("LICENSES")).unwrap();
        std::fs::write(source.path().join("LICENSES/MIT.txt"), "MIT").unwrap();

        let staged = StagedInstaller::copy(source.path()).unwrap();
        let directory = staged.0.clone();
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&directory), 0o700);
        assert_eq!(mode(&staged.script()), 0o755);
        assert!(directory.join("LICENSES/MIT.txt").is_file());
        drop(staged);
        assert!(!directory.exists());
    }
}
