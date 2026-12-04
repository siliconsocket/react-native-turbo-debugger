//! Combined inventory: Android SDK AVDs and Yozumi iOS simulators.
use crate::launcher::{
    Device, DeviceId, Inventory, LaunchAck, LauncherBackend, LauncherError, Platform,
};
use crate::yozumi::YozumiBackend;
use std::os::unix::fs::PermissionsExt;
use std::{
    env,
    io::{self, Read},
    os::fd::AsFd,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

const ANDROID_INVENTORY_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_INVENTORY_BYTES: usize = 256 * 1024;

// Always reap the direct inventory child, including on timeout or malformed output.
struct InventoryChild(Child);

impl Drop for InventoryChild {
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

fn android_output(mut command: Command, timeout: Duration) -> Result<Vec<u8>, LauncherError> {
    let deadline = Instant::now() + timeout;
    let mut child = InventoryChild(
        command
            .arg("-list-avds")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| LauncherError::Transport(e.to_string()))?,
    );
    let mut stdout = child.0.stdout.take().expect("piped stdout");
    crate::yozumi::nonblocking(stdout.as_fd())?;
    let mut output = Vec::new();
    let mut buf = [0; 4096];
    loop {
        crate::yozumi::remaining(deadline)?;
        match stdout.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if output.len() + n > MAX_INVENTORY_BYTES {
                    return Err(LauncherError::Protocol("AVD inventory too large".into()));
                }
                output.extend_from_slice(&buf[..n]);
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                crate::yozumi::poll(stdout.as_fd(), libc::POLLIN, deadline)?;
            }
            Err(e) => return Err(LauncherError::Transport(e.to_string())),
        }
    }
    loop {
        if let Some(status) = child
            .0
            .try_wait()
            .map_err(|e| LauncherError::Transport(e.to_string()))?
        {
            return if status.success() {
                Ok(output)
            } else {
                Err(LauncherError::Provider(
                    "Android emulator could not list AVDs".into(),
                ))
            };
        }
        let remaining = crate::yozumi::remaining(deadline)?;
        std::thread::sleep(remaining.min(Duration::from_millis(10)));
    }
}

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
    command: Command,
    timeout: Duration,
) -> Result<Vec<String>, LauncherError> {
    let output = android_output(command, timeout)?;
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
    pub(crate) ios: Result<Option<YozumiBackend>, LauncherError>,
}

impl DeviceBackend {
    pub fn from_env() -> Self {
        Self {
            emulator: find_emulator(),
            ios: YozumiBackend::from_env(),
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
        match &self.ios {
            Ok(Some(ios)) => match ios.list_ios() {
                Ok(inventory) => {
                    result.warnings.extend(inventory.warnings);
                    result.devices.extend(
                        inventory
                            .devices
                            .into_iter()
                            .filter(|d| d.platform == Platform::Ios)
                            .map(|mut d| {
                                d.id.0 = format!("ios:{}", d.id.0);
                                d
                            }),
                    );
                }
                Err(e) => result.warnings.push(format!("iOS: {e}")),
            },
            Ok(None) => result
                .warnings
                .push("iOS: set RNTD_YOZUMI_BIN to enable simulators".into()),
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
            let ios = self
                .ios
                .as_ref()
                .map_err(Clone::clone)?
                .as_ref()
                .ok_or(LauncherError::Unconfigured)?;
            // Membership must be iOS, not merely any Yozumi device.
            if !ios
                .list_ios()?
                .devices
                .iter()
                .any(|d| d.platform == Platform::Ios && d.id.0 == raw)
            {
                return Err(LauncherError::Provider(
                    "The selected iOS simulator is no longer listed".into(),
                ));
            }
            let ack = ios.start_ios(&DeviceId(raw.into()))?;
            Ok(LaunchAck {
                id: id.clone(),
                message: ack.message,
            })
        } else {
            Err(LauncherError::Provider("Unknown device provider".into()))
        }
    }
}
