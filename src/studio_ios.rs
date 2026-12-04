//! Inventory and simulator operations scoped to one selected Xcode.

use crate::launcher::{DeviceId, LauncherError, Platform};
use crate::studio::{
    CatalogItem, Profile, StudioAction, StudioDevice, StudioDeviceState, StudioInventory,
    StudioProvider,
};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, HashSet},
    env,
    ffi::OsString,
    path::{Path, PathBuf},
    process::Command,
    sync::{Mutex, OnceLock},
    time::Duration,
};

const RUNTIME_PREFIX: &str = "com.apple.CoreSimulator.SimRuntime.";
const IOS_PREFIX: &str = "com.apple.CoreSimulator.SimRuntime.iOS-";
const TYPE_PREFIX: &str = "com.apple.CoreSimulator.SimDeviceType.";
const DOWNLOAD_GUIDANCE: &str = "Install iOS simulator runtimes in Xcode Settings → Components.";

pub struct IosStudioProvider {
    xcode: Xcode,
    mutation: Mutex<()>,
}

impl IosStudioProvider {
    pub fn from_env() -> Self {
        Self {
            xcode: Xcode::from_env(),
            mutation: Mutex::new(()),
        }
    }

    fn current_device<'a>(
        &self,
        snapshot: &'a Snapshot,
        id: &DeviceId,
    ) -> Result<&'a SimDevice, LauncherError> {
        snapshot
            .ios_devices()
            .find(|(runtime, device)| {
                device.udid == id.0 && device.is_available && runtime.is_available
            })
            .map(|(_, device)| device)
            .ok_or_else(|| {
                provider(
                    "The exact simulator is no longer available in this Xcode; refresh Devices",
                )
            })
    }

    fn start(&self, id: &DeviceId) -> Result<String, LauncherError> {
        if !is_uuid(&id.0) {
            return Err(provider("Invalid iOS simulator UUID"));
        }
        let context = self.xcode.context()?;
        let snapshot = self.xcode.snapshot(context)?;
        let device = self.current_device(&snapshot, id)?;
        if !matches!(device.state.as_str(), "Shutdown" | "Booted") {
            return Err(provider(
                "The selected simulator is not ready to start or open; refresh Devices",
            ));
        }
        let simulator = self.xcode.simulator_app(context)?;
        let booting = device.state == "Shutdown";
        if booting {
            self.xcode.mutate(context, &["boot", &id.0], "iOS Start")?;
        }
        if let Err(error) = self.xcode.open(context, &simulator, id) {
            if booting && !matches!(error, LauncherError::ActionTimeout(_)) {
                return Err(provider(format!(
                    "Xcode accepted the boot request, but Simulator could not be opened: {error}. Refresh Devices before retrying."
                )));
            }
            return Err(error);
        }
        if booting {
            Ok("Simulator boot and open requested; refresh to check its state".into())
        } else {
            Ok("Simulator window requested for the selected device".into())
        }
    }

    fn open(&self, id: &DeviceId) -> Result<String, LauncherError> {
        if !is_uuid(&id.0) {
            return Err(provider("Invalid iOS simulator UUID"));
        }
        let context = self.xcode.context()?;
        let snapshot = self.xcode.snapshot(context)?;
        if self.current_device(&snapshot, id)?.state != "Booted" {
            return Err(provider(
                "The selected simulator is not booted in this Xcode; refresh Devices",
            ));
        }
        let simulator = self.xcode.simulator_app(context)?;
        self.xcode.open(context, &simulator, id)?;
        Ok("Simulator window requested for the selected device".into())
    }

    fn stop(&self, id: &DeviceId) -> Result<String, LauncherError> {
        if !is_uuid(&id.0) {
            return Err(provider("Invalid iOS simulator UUID"));
        }
        let context = self.xcode.context()?;
        let snapshot = self.xcode.snapshot(context)?;
        if self.current_device(&snapshot, id)?.state != "Booted" {
            return Err(provider(
                "The selected simulator is not booted in this Xcode; refresh Devices",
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
        if !crate::studio::valid_device_name(&Platform::Ios, name) {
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
        let context = self.xcode.context()?;
        let snapshot = self.xcode.snapshot(context)?;
        let can_open = self.xcode.simulator_app(context).is_ok();
        let warnings = if can_open {
            vec![]
        } else {
            vec![
                "Simulator.app is missing from the selected Xcode; Start and Open are unavailable."
                    .into(),
            ]
        };
        let devices = snapshot
            .ios_devices()
            .map(|(runtime, device)| {
                let available = runtime.is_available && device.is_available;
                let state = match (available, device.state.as_str()) {
                    (true, "Shutdown") => StudioDeviceState::Stopped,
                    (true, "Booted") => StudioDeviceState::Running,
                    (true, "Booting" | "Shutting Down" | "Creating") => StudioDeviceState::Busy,
                    _ => StudioDeviceState::Unknown,
                };
                StudioDevice {
                    id: DeviceId(device.udid.clone()),
                    name: device.name.clone(),
                    platform: Platform::Ios,
                    system: runtime.name.clone(),
                    detail: if available {
                        device.state.clone()
                    } else {
                        "Unavailable in Xcode".into()
                    },
                    state,
                    can_start: can_open
                        && matches!(
                            state,
                            StudioDeviceState::Stopped | StudioDeviceState::Running
                        ),
                    can_stop: state == StudioDeviceState::Running,
                }
            })
            .collect();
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
            StudioAction::Open(id) => self.open(id),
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
    open: PathBuf,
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
            open: "/usr/bin/open".into(),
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

    fn simulator_app(&self, context: &Path) -> Result<PathBuf, LauncherError> {
        let app = context.join("Applications/Simulator.app");
        if app
            .canonicalize()
            .is_ok_and(|resolved| resolved.starts_with(context) && resolved.is_dir())
        {
            Ok(app)
        } else {
            Err(LauncherError::InvalidConfiguration(
                "Simulator.app not found in the selected Xcode".into(),
            ))
        }
    }

    fn open(&self, context: &Path, app: &Path, id: &DeviceId) -> Result<(), LauncherError> {
        run(
            Command::new(&self.open)
                .env("DEVELOPER_DIR", context)
                .arg("-a")
                .arg(app)
                .args(["--args", "-CurrentDeviceUDID", &id.0]),
            self.action_timeout,
            "iOS Open",
        )
        .map(|_| ())
        .map_err(|error| match error {
            LauncherError::Timeout => LauncherError::ActionTimeout("iOS Open"),
            other => other,
        })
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

    fn ios_devices(&self) -> impl Iterator<Item = (&Runtime, &SimDevice)> {
        self.devices
            .iter()
            .filter_map(|(id, rows)| self.ios_runtime(id).map(|runtime| (runtime, rows)))
            .flat_map(|(runtime, rows)| rows.iter().map(move |device| (runtime, device)))
    }
}

fn run(command: &mut Command, timeout: Duration, purpose: &str) -> Result<Vec<u8>, LauncherError> {
    crate::process_io::output(command, timeout, 2 * 1024 * 1024, purpose)
}

#[cfg(test)]
pub(crate) mod tests;
