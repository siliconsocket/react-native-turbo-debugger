//! Local launcher compatibility and shared Android SDK discovery.
use crate::launcher::{
    Device, DeviceId, Inventory, LaunchAck, LauncherBackend, LauncherError, Platform,
};
#[cfg(target_os = "macos")]
use crate::{
    studio::{StudioAction, StudioDeviceState, StudioProvider},
    studio_ios::IosStudioProvider,
};
use std::os::unix::fs::PermissionsExt;
use std::{
    env,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::Duration,
};

const ANDROID_INVENTORY_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_INVENTORY_BYTES: usize = 256 * 1024;

pub(crate) fn valid_avd_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && !name.starts_with('-')
        && !matches!(name, "." | "..")
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}

pub(crate) fn android_avd_names(
    mut command: Command,
    timeout: Duration,
) -> Result<Vec<String>, LauncherError> {
    let output = crate::process_io::output(
        command.arg("-list-avds"),
        timeout,
        MAX_INVENTORY_BYTES,
        "Android AVD inventory",
    )?;
    let text = std::str::from_utf8(&output)
        .map_err(|_| LauncherError::Protocol("invalid AVD inventory".into()))?;
    let mut seen = std::collections::HashSet::new();
    text.lines()
        .map(|name| {
            if !valid_avd_name(name) || !seen.insert(name) {
                return Err(LauncherError::Protocol(
                    "invalid or duplicate AVD name".into(),
                ));
            }
            Ok(name.to_owned())
        })
        .collect()
}

pub(crate) fn spawn_android_avd(mut command: Command, name: &str) -> Result<Child, LauncherError> {
    command
        .args(["-avd", name])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| LauncherError::Transport(e.to_string()))
}

pub(crate) const ANDROID_LAUNCH_MESSAGE: &str =
    "Android emulator launch requested; check its boot status";

pub struct DeviceBackend {
    pub(crate) emulator: Result<PathBuf, String>,
    #[cfg(target_os = "macos")]
    ios: IosStudioProvider,
}

impl DeviceBackend {
    pub fn from_env() -> Self {
        Self {
            emulator: find_emulator(),
            #[cfg(target_os = "macos")]
            ios: IosStudioProvider::from_env(),
        }
    }

    fn android_inventory(&self) -> Result<Vec<Device>, LauncherError> {
        let path = self
            .emulator
            .as_ref()
            .map_err(|e| LauncherError::InvalidConfiguration(e.clone()))?;
        Ok(
            android_avd_names(Command::new(path), ANDROID_INVENTORY_TIMEOUT)?
                .into_iter()
                .map(|name| Device {
                    id: DeviceId(format!("android:{name}")),
                    platform: Platform::Android,
                    name,
                    version: "SDK AVD".into(),
                    state: None,
                })
                .collect(),
        )
    }
}

pub(crate) fn executable(path: &Path) -> bool {
    path.is_absolute()
        && path
            .metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}
pub(crate) fn find_emulator() -> Result<PathBuf, String> {
    // SDK roots take precedence. PATH entries must be absolute; never execute a shell.
    let mut candidates = Vec::new();
    for key in ["ANDROID_HOME", "ANDROID_SDK_ROOT"] {
        if let Some(root) = env::var_os(key) {
            candidates.push(PathBuf::from(root).join("emulator/emulator"));
        }
    }
    if let Some(paths) = env::var_os("PATH") {
        candidates.extend(
            env::split_paths(&paths)
                .filter(|p| p.is_absolute())
                .map(|p| p.join("emulator")),
        );
    }
    candidates
        .into_iter()
        .find(|p| executable(p))
        .ok_or_else(|| {
            "Android SDK emulator not found; set ANDROID_HOME or ANDROID_SDK_ROOT".into()
        })
}

impl LauncherBackend for DeviceBackend {
    fn list_devices(&self) -> Result<Inventory, LauncherError> {
        let mut result = Inventory {
            devices: vec![],
            warnings: vec![],
        };
        match self.android_inventory() {
            Ok(devices) => result.devices.extend(devices),
            Err(e) => result.warnings.push(format!("Android: {e}")),
        }
        #[cfg(target_os = "macos")]
        match self.ios.inventory_with_warnings() {
            Ok(inventory) => {
                result.warnings.extend(inventory.warnings);
                result
                    .devices
                    .extend(inventory.devices.into_iter().map(|d| Device {
                        id: DeviceId(format!("ios:{}", d.id.0)),
                        platform: d.platform,
                        name: d.name,
                        version: d.system,
                        state: match d.state {
                            StudioDeviceState::Stopped => Some("Shutdown".into()),
                            StudioDeviceState::Running => Some("Booted".into()),
                            StudioDeviceState::Busy | StudioDeviceState::Unknown => None,
                        },
                    }));
            }
            Err(e) => result.warnings.push(format!("iOS: {e}")),
        }
        Ok(result)
    }
    fn start_device(&self, id: &DeviceId) -> Result<LaunchAck, LauncherError> {
        if let Some(name) = id.0.strip_prefix("android:") {
            if !self.android_inventory()?.iter().any(|d| d.id == *id) {
                return Err(LauncherError::Provider(
                    "The selected AVD is no longer listed".into(),
                ));
            }
            let path = self
                .emulator
                .as_ref()
                .map_err(|e| LauncherError::InvalidConfiguration(e.clone()))?;
            let mut child = spawn_android_avd(Command::new(path), name)?;
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            Ok(LaunchAck {
                id: id.clone(),
                message: ANDROID_LAUNCH_MESSAGE.into(),
            })
        } else if let Some(raw) = id.0.strip_prefix("ios:") {
            #[cfg(target_os = "macos")]
            {
                Ok(LaunchAck {
                    id: id.clone(),
                    message: self
                        .ios
                        .perform(&StudioAction::Start(DeviceId(raw.into())))?,
                })
            }
            #[cfg(not(target_os = "macos"))]
            {
                let _ = raw;
                Err(LauncherError::Unconfigured)
            }
        } else {
            Err(LauncherError::Provider("Unknown device provider".into()))
        }
    }
}
