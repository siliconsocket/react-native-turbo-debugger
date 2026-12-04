//! Device Studio adapter for the same local Android SDK used by the launcher.
//! Runtime ownership is independent of AVD names: stopping requires the SDK's
//! live registration, the indexed AVD directory, and a unique local console.

mod avds;
mod catalog;
mod commands;

use self::avds::{Avd, Registration, Registrations, exists, provider};
use crate::{
    device_backend::{
        ANDROID_LAUNCH_MESSAGE, android_avd_names, executable, find_emulator, spawn_android_avd,
    },
    launcher::{DeviceId, LauncherError, Platform},
    studio::{CatalogItem, StudioAction, StudioDevice, StudioDeviceState, StudioProvider},
};
use std::{
    collections::{HashMap, HashSet},
    env,
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

const AVD_ENV: [&str; 8] = [
    "HOME",
    "ANDROID_AVD_HOME",
    "ANDROID_USER_HOME",
    "ANDROID_EMULATOR_HOME",
    "ANDROID_SDK_HOME",
    "ANDROID_PREFS_ROOT",
    "TEST_TMPDIR",
    "USER_HOME",
];

const SDK_READ: Duration = Duration::from_secs(25);
const CREATE: Duration = Duration::from_secs(45);
const DOWNLOAD: Duration = Duration::from_secs(15 * 60);
const AVD_READ: Duration = Duration::from_secs(8);
const CONSOLE: Duration = Duration::from_secs(8);

pub struct StudioAndroid {
    emulator: PathBuf,
    sdk: Option<PathBuf>,
    env: HashMap<&'static str, Option<OsString>>,
    roots: Vec<PathBuf>,
    registrations: Vec<PathBuf>,
    lsof: Option<PathBuf>,
    action: Mutex<()>,
    starting: Mutex<HashMap<String, Arc<AtomicBool>>>,
}

impl StudioAndroid {
    pub fn from_env() -> Result<Self, LauncherError> {
        let emulator = find_emulator().map_err(LauncherError::InvalidConfiguration)?;
        Self::from_context(emulator, |key| env::var_os(key))
    }

    fn from_context(
        emulator: PathBuf,
        get: impl Fn(&str) -> Option<OsString>,
    ) -> Result<Self, LauncherError> {
        let env: HashMap<_, _> = AVD_ENV.into_iter().map(|key| (key, get(key))).collect();
        for (key, value) in &env {
            if value
                .as_ref()
                .is_some_and(|p| !p.is_empty() && !Path::new(p).is_absolute())
            {
                return Err(LauncherError::InvalidConfiguration(format!(
                    "{key} must be absolute to identify Android Studio AVDs safely"
                )));
            }
        }
        let sdk = emulator
            .canonicalize()
            .ok()
            .and_then(|p| p.parent()?.parent().map(|sdk| (p.clone(), sdk.to_owned())))
            .filter(|(path, sdk)| path == &sdk.join("emulator/emulator"))
            .map(|(_, sdk)| sdk);
        let path = |key| {
            env.get(key)
                .and_then(|v| v.as_ref())
                .cloned()
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
        };
        let home = path("HOME");
        let mut roots: Vec<_> = [
            path("ANDROID_AVD_HOME"),
            path("ANDROID_EMULATOR_HOME").map(|p| p.join("avd")),
            path("ANDROID_USER_HOME").map(|p| p.join("avd")),
            path("ANDROID_PREFS_ROOT").map(|p| p.join("avd")),
            path("ANDROID_PREFS_ROOT").map(|p| p.join(".android/avd")),
            path("ANDROID_SDK_HOME").map(|p| p.join("avd")),
            path("ANDROID_SDK_HOME").map(|p| p.join(".android/avd")),
            path("TEST_TMPDIR").map(|p| p.join(".android/avd")),
            path("USER_HOME").map(|p| p.join(".android/avd")),
            home.as_ref().map(|p| p.join(".android/avd")),
        ]
        .into_iter()
        .flatten()
        .collect();
        roots.dedup();

        // Registration location follows the emulator's host-local discovery
        // directory, not ANDROID_AVD_HOME. Older layouts also use avd/running.
        let mut registrations = Vec::new();
        if cfg!(target_os = "macos") {
            if let Some(home) = &home {
                registrations.push(home.join("Library/Caches/TemporaryItems/avd/running"));
            }
        } else {
            if let Some(runtime) = get("XDG_RUNTIME_DIR")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
            {
                registrations.push(runtime.join("avd/running"));
            }
            registrations.push(PathBuf::from(format!("/run/user/{}/avd/running", unsafe {
                libc::geteuid()
            })));
        }
        registrations.extend(roots.iter().map(|root| root.join("running")));

        Ok(Self {
            emulator,
            sdk,
            env,
            roots,
            registrations,
            lsof: ["/usr/sbin/lsof", "/usr/bin/lsof"]
                .into_iter()
                .map(PathBuf::from)
                .find(|path| executable(path)),
            action: Mutex::new(()),
            starting: Mutex::new(HashMap::new()),
        })
    }

    fn command(&self, path: &Path) -> Command {
        let mut command = Command::new(path);
        for (key, value) in &self.env {
            if let Some(value) = value {
                command.env(key, value);
            } else {
                command.env_remove(key);
            }
        }
        if let Some(sdk) = &self.sdk {
            command
                .env("ANDROID_HOME", sdk)
                .env("ANDROID_SDK_ROOT", sdk);
        }
        command.env("LC_ALL", "C");
        command
    }

    fn sdk(&self) -> Result<&Path, LauncherError> {
        self.sdk.as_deref().ok_or_else(|| {
            LauncherError::InvalidConfiguration(
                "Set ANDROID_HOME or ANDROID_SDK_ROOT to the Android Studio SDK root".into(),
            )
        })
    }

    fn sdk_tool(sdk: &Path, relative: &Path) -> Option<PathBuf> {
        let path = sdk.join(relative);
        (executable(&path) && path.canonicalize().is_ok_and(|real| real.starts_with(sdk)))
            .then_some(path)
    }

    fn cmdline_tool(&self, tool: &str) -> Result<Option<PathBuf>, LauncherError> {
        let sdk = self.sdk()?;
        let under = Path::new("cmdline-tools");
        let find =
            |version: &Path| Self::sdk_tool(sdk, &under.join(version).join("bin").join(tool));
        if let Some(program) = find(Path::new("latest")) {
            return Ok(Some(program));
        }
        let mut versions = Vec::new();
        match fs::read_dir(sdk.join(under)) {
            Ok(entries) => {
                for (index, entry) in entries.enumerate() {
                    if index >= 256 {
                        return Err(avds::protocol(
                            "Too many Android command-line tools directories",
                        ));
                    }
                    let entry = entry.map_err(|e| LauncherError::Transport(e.to_string()))?;
                    let name = entry.file_name();
                    let version = name.to_str().and_then(|s| {
                        s.split('.')
                            .map(str::parse::<u32>)
                            .collect::<Result<Vec<_>, _>>()
                            .ok()
                    });
                    if let Some(version) = version {
                        versions.push((version, name));
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(LauncherError::Transport(e.to_string())),
        }
        versions.sort_unstable();
        Ok(versions
            .into_iter()
            .rev()
            .find_map(|(_, name)| find(Path::new(&name)))
            .or_else(|| Self::sdk_tool(sdk, &Path::new("tools/bin").join(tool))))
    }

    fn require_tool(&self, tool: &str) -> Result<PathBuf, LauncherError> {
        self.cmdline_tool(tool)?.ok_or_else(|| {
            LauncherError::InvalidConfiguration(format!(
                "Install Android SDK Command-line Tools in this SDK to enable {tool}"
            ))
        })
    }

    fn sdkmanager(&self, path: &Path) -> Result<Command, LauncherError> {
        let mut root_arg = OsString::from("--sdk_root=");
        root_arg.push(self.sdk()?);
        let mut command = self.command(path);
        command.arg(root_arg);
        Ok(command)
    }

    fn images(
        &self,
        sdkmanager: &Path,
        installed_only: bool,
    ) -> Result<catalog::Images, LauncherError> {
        let mut command = self.sdkmanager(sdkmanager)?;
        command.arg(if installed_only {
            "--list_installed"
        } else {
            "--list"
        });
        let text = commands::output(
            command,
            Instant::now() + SDK_READ,
            "Android SDK package listing failed",
        )?;
        catalog::images(&text, installed_only)
    }

    fn profiles(&self, avdmanager: &Path) -> Result<Vec<catalog::HardwareProfile>, LauncherError> {
        let mut command = self.command(avdmanager);
        command.args(["list", "device"]);
        let text = commands::output(
            command,
            Instant::now() + SDK_READ,
            "Android hardware profile listing failed",
        )?;
        catalog::profiles(&text)
    }

    fn avds(&self) -> Result<Vec<Avd>, LauncherError> {
        let names = android_avd_names(self.command(&self.emulator), AVD_READ)?;
        if names.len() > 512 {
            return Err(avds::protocol("Too many Android AVD entries"));
        }
        let mut dirs = HashSet::new();
        names
            .into_iter()
            .map(|name| {
                let avd = Avd::read(name, &self.roots, self.sdk.as_deref())?;
                if avd
                    .dir
                    .as_ref()
                    .is_some_and(|data| !dirs.insert(data.clone()))
                {
                    return Err(avds::protocol(
                        "Multiple Android AVDs share one data directory",
                    ));
                }
                Ok(avd)
            })
            .collect()
    }

    fn selected_avd(&self, id: &DeviceId) -> Result<Avd, LauncherError> {
        self.avds()?
            .into_iter()
            .find(|avd| avd.id == *id)
            .ok_or_else(|| {
                provider("The selected Android AVD is no longer listed; refresh Devices")
            })
    }

    fn is_starting(&self, name: &str) -> Result<bool, LauncherError> {
        let mut starting = self
            .starting
            .lock()
            .map_err(|_| provider("Android launch state is unavailable"))?;
        starting.retain(|_, running| running.load(Ordering::Acquire));
        Ok(starting.contains_key(name))
    }

    fn listener(&self, row: &Registration, deadline: Instant) -> Result<(), LauncherError> {
        let lsof = self.lsof.as_ref().ok_or_else(|| {
            provider("Cannot safely verify the Android console owner without lsof")
        })?;
        row.verify_listener(self.command(lsof), deadline)
    }

    fn adb_console(&self, row: &Registration) -> Result<Command, LauncherError> {
        let adb =
            Self::sdk_tool(self.sdk()?, Path::new("platform-tools/adb")).ok_or_else(|| {
                provider("Install Android SDK Platform-Tools to use the emulator console")
            })?;
        let mut command = self.command(&adb);
        // ADB's explicit -s with emu addresses a local console port directly;
        // it doesn't enumerate, auto-start or switch the shared ADB server.
        command.args(["-s", &row.serial(), "emu"]);
        Ok(command)
    }

    fn verify_console(
        &self,
        avd: &Avd,
        row: &Registration,
        deadline: Instant,
    ) -> Result<(), LauncherError> {
        self.listener(row, deadline)?;
        let mut command = self.adb_console(row)?;
        command.args(["avd", "name"]);
        let result =
            commands::output(command, deadline, "Android emulator console is unavailable")?;
        let mut lines = result.lines();
        if lines.next() != Some(&avd.name) || lines.next() != Some("OK") || lines.next().is_some() {
            return Err(provider(
                "The Android console did not confirm the exact AVD ID",
            ));
        }
        Ok(())
    }

    fn start(&self, id: &DeviceId) -> Result<String, LauncherError> {
        let avd = self.selected_avd(id)?;
        if self.is_starting(&avd.name)?
            || avd.locked
            || Registrations::read(&self.registrations)?
                .matching(&avd)?
                .is_some()
        {
            return Err(provider(
                "The selected Android AVD is already active or locked",
            ));
        }
        let mut starting = self
            .starting
            .lock()
            .map_err(|_| provider("Android launch state is unavailable"))?;
        let flag = Arc::new(AtomicBool::new(true));
        let mut child = spawn_android_avd(self.command(&self.emulator), &avd.name)?;
        starting.insert(avd.name, flag.clone());
        std::thread::spawn(move || {
            let _ = child.wait();
            flag.store(false, Ordering::Release);
        });
        Ok(ANDROID_LAUNCH_MESSAGE.into())
    }

    fn stop(&self, id: &DeviceId) -> Result<String, LauncherError> {
        let avd = self.selected_avd(id)?;
        let deadline = Instant::now() + CONSOLE;
        let registrations = Registrations::read(&self.registrations)?;
        let row = registrations
            .matching(&avd)?
            .ok_or_else(|| provider("No verifiable running emulator for this Android AVD root"))?;
        self.verify_console(&avd, row, deadline)?;

        // The name probe and Stop are separate adb invocations. Recheck both
        // registration and listening process immediately before Stop.
        let current = Registrations::read(&self.registrations)?;
        let indexed = Avd::read(avd.name.clone(), &self.roots, self.sdk.as_deref())?;
        if indexed.id != avd.id || current.matching(&indexed)? != Some(row) {
            return Err(provider(
                "The running Android emulator changed; refresh Devices",
            ));
        }
        self.listener(row, deadline)?;
        let mut command = self.adb_console(row)?;
        command.arg("kill");
        let reply = commands::output(command, deadline, "Android stop could not be confirmed")?;
        if reply.trim() != "OK: killing emulator, bye bye" {
            return Err(provider(
                "Android emulator console did not acknowledge Stop",
            ));
        }
        Ok("Android emulator stop requested; refresh Devices to check its state".into())
    }

    fn download(&self, id: &str) -> Result<String, LauncherError> {
        if catalog::image_parts(id).is_none() {
            return Err(provider("Invalid Android system image ID"));
        }
        let sdkmanager = self.require_tool("sdkmanager")?;
        let images = self.images(&sdkmanager, false)?;
        if images.installed.contains_key(id) || !images.available.contains_key(id) {
            return Err(provider(
                "The exact Android system image is no longer downloadable",
            ));
        }
        let mut command = self.sdkmanager(&sdkmanager)?;
        command.args(["--install", id]);
        let failure = "Android image installation was not confirmed; accept any required license separately in Android Studio";
        commands::output(command, Instant::now() + DOWNLOAD, failure)?;
        if !self.images(&sdkmanager, true)?.installed.contains_key(id) {
            return Err(provider(failure));
        }
        Ok("Android system image installed".into())
    }

    fn create(&self, image: &str, profile: &str, name: &str) -> Result<String, LauncherError> {
        if !crate::studio::valid_device_name(&Platform::Android, name) {
            return Err(provider(
                "Use a new AVD name starting with a letter or digit and containing only letters, digits, dots, underscores or hyphens",
            ));
        }
        if catalog::image_parts(image).is_none() || !catalog::valid_profile(profile) {
            return Err(provider(
                "Invalid Android system image or hardware profile ID",
            ));
        }
        let root = self.create_root()?;
        let sdkmanager = self.require_tool("sdkmanager")?;
        let avdmanager = self.require_tool("avdmanager")?;
        if !self
            .images(&sdkmanager, true)?
            .installed
            .contains_key(image)
        {
            return Err(provider("The selected Android image is not installed"));
        }
        if !self
            .profiles(&avdmanager)?
            .iter()
            .any(|p| p.profile.id == profile && p.fits(image))
        {
            return Err(provider(
                "The selected Android hardware profile is no longer available for this system image",
            ));
        }
        let index_file = format!("{name}.ini");
        let directory = format!("{name}.avd");
        if android_avd_names(self.command(&self.emulator), AVD_READ)?
            .iter()
            .any(|n| n.eq_ignore_ascii_case(name))
        {
            return Err(provider("An Android AVD with that name already exists"));
        }
        for avd_root in &self.roots {
            if exists(&avd_root.join(&index_file))? || exists(&avd_root.join(&directory))? {
                return Err(provider(
                    "An Android AVD index or data path already exists; nothing was overwritten",
                ));
            }
        }
        let target = root.join(directory);
        let mut command = self.command(&avdmanager);
        command
            .env("ANDROID_AVD_HOME", &root)
            .args([
                "create",
                "avd",
                "--name",
                name,
                "--package",
                image,
                "--device",
                profile,
                "--path",
            ])
            .arg(&target);
        commands::output(
            command,
            Instant::now() + CREATE,
            "Android AVD creation was not confirmed",
        )?;
        let created = self.avds()?.into_iter().any(|a| {
            a.name == name
                && a.scoped
                && a.dir.as_ref() == Some(&target)
                && a.image.as_deref() == Some(image)
        });
        if !created {
            return Err(provider(
                "Android SDK did not report the requested new AVD; refresh Devices before retrying",
            ));
        }
        Ok("Android AVD created; start it from Devices when ready".into())
    }

    fn create_root(&self) -> Result<PathBuf, LauncherError> {
        let invalid = || {
            LauncherError::InvalidConfiguration(
            "Create requires one existing Android AVD home; set ANDROID_AVD_HOME to the intended directory".into(),
        )
        };
        // An explicit override is authoritative. Don't let avdmanager silently
        // select another root when that override is absent or invalid.
        if let Some(path) = self.env["ANDROID_AVD_HOME"]
            .as_ref()
            .filter(|p| !p.is_empty())
        {
            return Path::new(path)
                .canonicalize()
                .ok()
                .filter(|p| p.is_dir())
                .ok_or_else(invalid);
        }
        let roots: HashSet<_> = self
            .roots
            .iter()
            .filter_map(|p| p.canonicalize().ok())
            .filter(|p| p.is_dir())
            .collect();
        if roots.len() != 1 {
            return Err(invalid());
        }
        Ok(roots.into_iter().next().expect("one AVD root"))
    }
}

impl StudioProvider for StudioAndroid {
    fn inventory(&self) -> Result<Vec<StudioDevice>, LauncherError> {
        let avds = self.avds()?;
        let registrations = Registrations::read(&self.registrations);
        let deadline = Instant::now() + CONSOLE;
        avds.into_iter()
            .map(|avd| {
                use StudioDeviceState::{Busy, Running, Stopped, Unknown};
                let (state, can_start, can_stop) =
                    match registrations.as_ref().map(|r| r.matching(&avd)) {
                        Ok(Ok(Some(row))) if self.verify_console(&avd, row, deadline).is_ok() => {
                            (Running, false, true)
                        }
                        _ if self.is_starting(&avd.name)? => (Busy, false, false),
                        _ if avd.locked => (Unknown, false, false),
                        Ok(Ok(None))
                            if avd.scoped && registrations.as_ref().is_ok_and(|r| r.observed) =>
                        {
                            (Stopped, true, false)
                        }
                        Ok(Ok(None)) => (Unknown, true, false),
                        _ => (Unknown, false, false),
                    };
                Ok(StudioDevice {
                    id: avd.id,
                    name: avd.name,
                    platform: Platform::Android,
                    system: avd.system,
                    detail: avd.detail,
                    state,
                    can_start,
                    can_stop,
                })
            })
            .collect()
    }

    fn catalog(&self) -> Result<Vec<CatalogItem>, LauncherError> {
        let sdkmanager = self.require_tool("sdkmanager")?;
        let images = self.images(&sdkmanager, false)?;
        let profiles = match self.cmdline_tool("avdmanager")? {
            Some(path) if !images.installed.is_empty() => self.profiles(&path)?,
            _ => Vec::new(),
        };
        let mut result = Vec::new();
        for (table, installed) in [(&images.installed, true), (&images.available, false)] {
            for (id, title) in table {
                if !installed && images.installed.contains_key(id) {
                    continue;
                }
                let (api, tag, abi) =
                    catalog::image_parts(id).expect("catalog checked package IDs");
                result.push(CatalogItem {
                    id: id.clone(),
                    title: title.clone(),
                    detail: format!("API {api} · {tag} · {abi}"),
                    installed,
                    can_download: !installed,
                    profiles: if installed {
                        profiles
                            .iter()
                            .filter(|profile| profile.fits(id))
                            .map(|profile| profile.profile.clone())
                            .collect()
                    } else {
                        Vec::new()
                    },
                });
            }
        }
        Ok(result)
    }

    fn perform(&self, action: &StudioAction) -> Result<String, LauncherError> {
        let _mutation = self
            .action
            .try_lock()
            .map_err(|_| provider("Another Android Studio operation is in progress"))?;
        match action {
            StudioAction::Start(id) => self.start(id),
            StudioAction::Stop(id) => self.stop(id),
            StudioAction::Download(id) => self.download(id),
            StudioAction::Create {
                image,
                profile,
                name,
            } => self.create(image, profile, name),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
