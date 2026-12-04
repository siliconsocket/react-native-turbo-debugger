//! Device Studio lists and opens iOS devices through Yozumi. Xcode is used
//! only for the installed catalog and for a revalidated shutdown or create.

use crate::launcher::{Device, DeviceId, LauncherError, Platform};
use crate::studio::{
    CatalogItem, Profile, StudioAction, StudioDevice, StudioDeviceState, StudioInventory,
    StudioProvider,
};
use crate::yozumi::{YozumiBackend, nonblocking, poll, remaining};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, HashSet},
    env,
    ffi::OsString,
    io::{self, Read},
    os::fd::AsFd,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

const RUNTIME_PREFIX: &str = "com.apple.CoreSimulator.SimRuntime.";
const IOS_PREFIX: &str = "com.apple.CoreSimulator.SimRuntime.iOS-";
const TYPE_PREFIX: &str = "com.apple.CoreSimulator.SimDeviceType.";
const DOWNLOAD_GUIDANCE: &str = "Install iOS simulator runtimes in Xcode Settings → Components.";

pub struct IosStudioProvider {
    yozumi: YozumiBackend,
    xcode: Xcode,
    mutation: Mutex<()>,
}

impl IosStudioProvider {
    pub fn from_env() -> Result<Self, LauncherError> {
        Ok(Self {
            yozumi: YozumiBackend::from_env()?.ok_or(LauncherError::Unconfigured)?,
            xcode: Xcode::from_env(),
            mutation: Mutex::new(()),
        })
    }

    fn start(&self, id: &DeviceId) -> Result<String, LauncherError> {
        if !is_uuid(&id.0) {
            return Err(provider("Invalid iOS simulator UUID"));
        }
        self.yozumi
            .start_ios_for_studio(id, self.xcode.context().ok())
            .map(|ack| ack.message)
    }

    fn stop(&self, id: &DeviceId) -> Result<String, LauncherError> {
        if !is_uuid(&id.0) {
            return Err(provider("Invalid iOS simulator UUID"));
        }
        let context = self.xcode.context()?;
        let inventory = self.yozumi.list_ios_for_studio(Some(context))?;
        let device = inventory
            .devices
            .iter()
            .find(|device| device.platform == Platform::Ios && device.id == *id)
            .ok_or_else(|| provider("The selected iOS simulator is no longer listed in Yozumi"))?;
        let snapshot = self.xcode.snapshot(context)?;
        if !snapshot.can_stop(device) {
            return Err(provider(
                "The selected simulator is not confirmed booted in the same iOS runtime by Yozumi and Xcode; refresh devices",
            ));
        }
        self.xcode
            .mutate(context, &["shutdown", &id.0], "iOS Stop")?;
        Ok("Simulator shutdown requested; refresh to confirm its state".into())
    }

    fn create(&self, image: &str, profile: &str, name: &str) -> Result<String, LauncherError> {
        if !identifier(image, IOS_PREFIX) || !identifier(profile, TYPE_PREFIX) {
            return Err(provider("Invalid iOS runtime or simulator model ID"));
        }
        if !valid_label(name, 100)
            || name.trim() != name
            || name.starts_with('-')
            || name.contains(['/', '\\'])
            || matches!(name, "." | "..")
        {
            return Err(provider(
                "Enter a simulator name (1–100 bytes, with no surrounding spaces, leading dash or path separators)",
            ));
        }
        let context = self.xcode.context()?;
        let snapshot = self.xcode.snapshot(context)?;
        if !snapshot
            .ios_runtime(image)
            .is_some_and(|runtime| snapshot.supports(runtime, profile))
        {
            return Err(provider(
                "The exact iOS runtime and simulator model are no longer available together in Xcode; refresh the catalog",
            ));
        }
        if snapshot
            .devices
            .values()
            .flatten()
            .any(|device| device.name.eq_ignore_ascii_case(name))
        {
            return Err(provider(
                "A simulator with this name already exists; choose a new name",
            ));
        }

        // `create` allocates a new device. Never delete, replace or reuse a
        // device, even if the subprocess gives an unexpected acknowledgement.
        let output = self
            .xcode
            .mutate(context, &["create", name, profile, image], "iOS Create")?;
        let id = std::str::from_utf8(&output)
            .unwrap_or("")
            .trim_end_matches(['\r', '\n']);
        if !is_uuid(id)
            || snapshot
                .devices
                .values()
                .flatten()
                .any(|device| device.udid.eq_ignore_ascii_case(id))
        {
            return Err(LauncherError::Protocol(
                "Xcode did not acknowledge a new simulator UUID; refresh devices before retrying"
                    .into(),
            ));
        }
        Ok(format!(
            "Xcode acknowledged simulator {id}; refresh devices to confirm"
        ))
    }
}

impl StudioProvider for IosStudioProvider {
    fn inventory(&self) -> Result<Vec<StudioDevice>, LauncherError> {
        let inventory = self.inventory_with_warnings()?;
        if inventory.warnings.is_empty() {
            Ok(inventory.devices)
        } else {
            Err(provider(inventory.warnings.join("; ")))
        }
    }

    fn inventory_with_warnings(&self) -> Result<StudioInventory, LauncherError> {
        let context = self.xcode.context();
        let inventory = self
            .yozumi
            .list_ios_for_studio(context.as_ref().ok().copied())?;
        let mut warnings = inventory.warnings;
        // Yozumi remains the source of inventory. An Xcode failure must not
        // remove otherwise usable rows or prevent exact Yozumi Start/Open.
        let snapshot = if inventory
            .devices
            .iter()
            .any(|device| device.state.as_deref() == Some("Booted"))
        {
            match context.and_then(|context| self.xcode.snapshot(context)) {
                Ok(snapshot) => Some(snapshot),
                Err(error) => {
                    warnings.push(format!("Xcode Stop unavailable: {error}"));
                    None
                }
            }
        } else {
            None
        };
        let mut devices = Vec::with_capacity(inventory.devices.len());
        for device in inventory.devices {
            let state = match device.state.as_deref() {
                Some("Shutdown") => StudioDeviceState::Stopped,
                Some("Booted") => StudioDeviceState::Running,
                Some("Booting" | "Shutting Down" | "Creating") => StudioDeviceState::Busy,
                _ => StudioDeviceState::Unknown,
            };
            let can_stop = snapshot.as_ref().is_some_and(|s| s.can_stop(&device));
            let can_start = is_uuid(&device.id.0)
                && matches!(
                    state,
                    StudioDeviceState::Stopped | StudioDeviceState::Running
                );
            let mut detail = format!(
                "Yozumi · {}",
                device.state.unwrap_or_else(|| "Unknown".into())
            );
            if state == StudioDeviceState::Running && !can_stop {
                detail.push_str(" · Stop not confirmed by Xcode");
            }
            devices.push(StudioDevice {
                id: device.id,
                name: device.name,
                platform: Platform::Ios,
                system: device.version,
                detail,
                state,
                can_start,
                can_stop,
            });
        }
        Ok(StudioInventory { devices, warnings })
    }

    fn catalog(&self) -> Result<Vec<CatalogItem>, LauncherError> {
        let snapshot = self.xcode.snapshot(self.xcode.context()?)?;
        Ok(snapshot.catalog())
    }

    fn perform(&self, action: &StudioAction) -> Result<String, LauncherError> {
        if matches!(action, StudioAction::Download(_)) {
            return Err(provider(DOWNLOAD_GUIDANCE));
        }
        let _mutation = self
            .mutation
            .try_lock()
            .map_err(|_| provider("Another iOS action is in progress; refresh devices"))?;
        match action {
            StudioAction::Start(id) => self.start(id),
            StudioAction::Stop(id) => self.stop(id),
            StudioAction::Create {
                image,
                profile,
                name,
            } => self.create(image, profile, name),
            StudioAction::Download(_) => unreachable!("downloads were rejected before locking"),
        }
    }
}

struct Xcode {
    xcrun: PathBuf,
    xcode_select: PathBuf,
    override_dir: Option<OsString>,
    pinned_dir: OnceLock<PathBuf>,
    read_timeout: Duration,
    action_timeout: Duration,
}

impl Xcode {
    fn from_env() -> Self {
        Self {
            xcrun: "/usr/bin/xcrun".into(),
            xcode_select: "/usr/bin/xcode-select".into(),
            override_dir: env::var_os("DEVELOPER_DIR"),
            pinned_dir: OnceLock::new(),
            read_timeout: Duration::from_secs(10),
            action_timeout: Duration::from_secs(20),
        }
    }

    fn context(&self) -> Result<&Path, LauncherError> {
        if let Some(dir) = self.pinned_dir.get() {
            return Ok(dir);
        }
        let mut selected = if let Some(dir) = &self.override_dir {
            PathBuf::from(dir)
        } else {
            let output = run(
                Command::new(&self.xcode_select)
                    .arg("-p")
                    .env_remove("DEVELOPER_DIR"),
                self.read_timeout,
                "Xcode selection",
            )?;
            PathBuf::from(
                std::str::from_utf8(&output)
                    .unwrap_or("")
                    .trim_end_matches(['\r', '\n']),
            )
        };
        if selected
            .extension()
            .is_some_and(|extension| extension == "app")
        {
            selected = selected.join("Contents/Developer");
        }
        let selected = selected
            .is_absolute()
            .then(|| selected.canonicalize().ok())
            .flatten()
            .filter(|path| path.is_dir())
            .ok_or_else(|| {
                LauncherError::InvalidConfiguration(
                    "Select Xcode in Xcode Settings → Locations or set an absolute DEVELOPER_DIR"
                        .into(),
                )
            })?;
        // All subsequent Studio subprocesses share the first resolved Xcode,
        // even if the system's active developer directory changes.
        Ok(self.pinned_dir.get_or_init(|| selected))
    }

    fn simctl(&self, context: &Path) -> Command {
        let mut command = Command::new(&self.xcrun);
        command.env("DEVELOPER_DIR", context).arg("simctl");
        command
    }

    fn snapshot(&self, context: &Path) -> Result<Snapshot, LauncherError> {
        let output = run(
            self.simctl(context).args(["list", "-j"]),
            self.read_timeout,
            "Xcode simulator inventory",
        )?;
        Snapshot::parse(&output)
    }

    fn mutate(
        &self,
        context: &Path,
        args: &[&str],
        action: &'static str,
    ) -> Result<Vec<u8>, LauncherError> {
        run(self.simctl(context).args(args), self.action_timeout, action).map_err(|e| match e {
            LauncherError::Timeout => LauncherError::ActionTimeout(action),
            error => error,
        })
    }
}

fn provider(message: impl Into<String>) -> LauncherError {
    LauncherError::Provider(message.into())
}

fn is_uuid(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        })
}

fn identifier(id: &str, prefix: &str) -> bool {
    id.len() <= 255
        && id.strip_prefix(prefix).is_some_and(|suffix| {
            !suffix.is_empty()
                && suffix
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-')
        })
}

fn valid_label(value: &str, max: usize) -> bool {
    value.len() <= max && !value.trim().is_empty() && !value.chars().any(char::is_control)
}

#[derive(Deserialize)]
struct Snapshot {
    #[serde(rename = "devicetypes")]
    types: Vec<DeviceType>,
    runtimes: Vec<Runtime>,
    #[serde(deserialize_with = "unique_devices")]
    devices: BTreeMap<String, Vec<SimDevice>>,
}

#[derive(Deserialize)]
struct DeviceType {
    identifier: String,
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Runtime {
    identifier: String,
    name: String,
    version: String,
    is_available: bool,
    #[serde(default)]
    supported_device_types: Option<Vec<SupportedType>>,
}

#[derive(Deserialize)]
struct SupportedType {
    identifier: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SimDevice {
    udid: String,
    name: String,
    state: String,
    is_available: bool,
}

fn unique_devices<'de, D>(de: D) -> Result<BTreeMap<String, Vec<SimDevice>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct UniqueDevices;
    impl<'de> serde::de::Visitor<'de> for UniqueDevices {
        type Value = BTreeMap<String, Vec<SimDevice>>;

        fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter.write_str("unique simulator device groups")
        }

        fn visit_map<M: serde::de::MapAccess<'de>>(
            self,
            mut map: M,
        ) -> Result<Self::Value, M::Error> {
            let mut groups = BTreeMap::new();
            while let Some((id, rows)) = map.next_entry()? {
                if groups.insert(id, rows).is_some() {
                    return Err(serde::de::Error::custom("duplicate simulator device group"));
                }
            }
            Ok(groups)
        }
    }
    de.deserialize_map(UniqueDevices)
}

impl Snapshot {
    fn parse(output: &[u8]) -> Result<Self, LauncherError> {
        let snapshot: Self = serde_json::from_slice(output)
            .map_err(|_| LauncherError::Protocol("Invalid Xcode simulator inventory".into()))?;
        let mut types = HashSet::new();
        let mut runtimes = HashSet::new();
        let mut devices = HashSet::new();
        let shapes_valid = snapshot.types.iter().all(|ty| {
            identifier(&ty.identifier, TYPE_PREFIX)
                && valid_label(&ty.name, 1024)
                && types.insert(&ty.identifier)
        }) && snapshot.runtimes.iter().all(|runtime| {
            identifier(&runtime.identifier, RUNTIME_PREFIX)
                && runtimes.insert(&runtime.identifier)
                && valid_label(&runtime.name, 1024)
                && valid_label(&runtime.version, 80)
                && runtime
                    .supported_device_types
                    .as_ref()
                    .is_none_or(|supported| {
                        let mut seen = HashSet::new();
                        supported.iter().all(|ty| {
                            identifier(&ty.identifier, TYPE_PREFIX) && seen.insert(&ty.identifier)
                        })
                    })
        }) && snapshot.devices.values().flatten().all(|device| {
            is_uuid(&device.udid)
                && devices.insert(device.udid.to_ascii_lowercase())
                && valid_label(&device.name, 1024)
                && valid_label(&device.state, 80)
        });
        if !shapes_valid {
            return Err(LauncherError::Protocol(
                "Invalid or ambiguous Xcode simulator inventory".into(),
            ));
        }
        Ok(snapshot)
    }

    fn ios_runtime(&self, id: &str) -> Option<&Runtime> {
        self.runtimes
            .iter()
            .find(|runtime| runtime.identifier == id && id.starts_with(IOS_PREFIX))
    }

    fn supports(&self, runtime: &Runtime, profile: &str) -> bool {
        runtime.is_available
            && runtime
                .supported_device_types
                .as_ref()
                .is_some_and(|types| types.iter().any(|ty| ty.identifier == profile))
            && self.types.iter().any(|ty| ty.identifier == profile)
    }

    fn catalog(&self) -> Vec<CatalogItem> {
        self.runtimes
            .iter()
            .filter(|runtime| runtime.identifier.starts_with(IOS_PREFIX))
            .map(|runtime| {
                let profiles: Vec<_> = self
                    .types
                    .iter()
                    .filter(|ty| self.supports(runtime, &ty.identifier))
                    .map(|ty| Profile {
                        id: ty.identifier.clone(),
                        name: ty.name.clone(),
                    })
                    .collect();
                let detail = if !runtime.is_available {
                    format!("Unavailable to the selected Xcode. {DOWNLOAD_GUIDANCE}")
                } else if profiles.is_empty() {
                    "Installed in Xcode · No compatible models confirmed".into()
                } else {
                    "Installed in Xcode".into()
                };
                CatalogItem {
                    id: runtime.identifier.clone(),
                    title: runtime.name.clone(),
                    detail,
                    installed: runtime.is_available,
                    can_download: false,
                    profiles,
                }
            })
            .collect()
    }

    fn can_stop(&self, device: &Device) -> bool {
        let version = device
            .version
            .strip_prefix("iOS ")
            .unwrap_or(&device.version);
        device.platform == Platform::Ios
            && device.state.as_deref() == Some("Booted")
            && is_uuid(&device.id.0)
            && self.devices.iter().any(|(id, devices)| {
                self.ios_runtime(id)
                    .is_some_and(|runtime| runtime.is_available && runtime.version == version)
                    && devices.iter().any(|row| {
                        row.udid == device.id.0 && row.is_available && row.state == "Booted"
                    })
            })
    }
}

struct DirectChild(Child);

impl Drop for DirectChild {
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

fn run(command: &mut Command, timeout: Duration, purpose: &str) -> Result<Vec<u8>, LauncherError> {
    const MAX_OUTPUT: usize = 2 * 1024 * 1024;
    let deadline = Instant::now() + timeout;
    let transport = |error: io::Error| LauncherError::Transport(format!("{purpose}: {error}"));
    let mut child = DirectChild(
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(transport)?,
    );
    let mut stdout = child.0.stdout.take().expect("piped stdout");
    nonblocking(stdout.as_fd())?;
    let mut output = Vec::new();
    let mut chunk = [0; 8192];
    loop {
        remaining(deadline)?;
        match stdout.read(&mut chunk) {
            Ok(0) => break,
            Ok(size) if output.len() + size <= MAX_OUTPUT => {
                output.extend_from_slice(&chunk[..size])
            }
            Ok(_) => {
                return Err(LauncherError::Protocol(format!(
                    "{purpose}: output exceeded limit"
                )));
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                poll(stdout.as_fd(), libc::POLLIN, deadline)?;
            }
            Err(error) => return Err(transport(error)),
        }
    }
    loop {
        let wait = remaining(deadline)?;
        if let Some(status) = child.0.try_wait().map_err(transport)? {
            return if status.success() {
                Ok(output)
            } else {
                Err(provider(format!(
                    "{purpose} exited with {status}; check the selected Xcode and simulator runtimes"
                )))
            };
        }
        std::thread::sleep(wait.min(Duration::from_millis(10)));
    }
}

#[cfg(test)]
mod tests;
