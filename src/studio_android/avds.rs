use super::{catalog, commands};
use crate::device_backend::valid_avd_name;
use crate::launcher::{DeviceId, LauncherError};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, Metadata, OpenOptions},
    io::{self, Read},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Component, Path, PathBuf},
    process::Command,
    time::Instant,
};

pub(super) fn protocol(message: &str) -> LauncherError {
    LauncherError::Protocol(message.into())
}

pub(super) fn provider(message: &str) -> LauncherError {
    LauncherError::Provider(message.into())
}

fn transport(e: io::Error) -> LauncherError {
    LauncherError::Transport(e.to_string())
}

fn optional<T>(result: io::Result<T>) -> Result<Option<T>, LauncherError> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(transport(e)),
    }
}

pub(super) fn exists(path: &Path) -> Result<bool, LauncherError> {
    // Also detect dangling symlinks, which must never be overwritten.
    Ok(optional(fs::symlink_metadata(path))?.is_some())
}

fn owned(metadata: &Metadata) -> bool {
    metadata.uid() == unsafe { libc::geteuid() } && metadata.mode() & 0o022 == 0
}

type Properties = HashMap<String, String>;

fn properties(
    path: &Path,
    keys: &[&str],
    private: bool,
) -> Result<Option<(Properties, Metadata)>, LauncherError> {
    // Metadata files can contain secrets (notably grpc.token). Read only
    // bounded regular files, keep only the requested keys, never log contents.
    let Some(file) = optional(
        OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path),
    )?
    else {
        return Ok(None);
    };
    let metadata = file.metadata().map_err(transport)?;
    if !metadata.is_file() || (private && !owned(&metadata)) {
        return Err(protocol("Unsafe Android AVD metadata file"));
    }
    const MAX_INI: u64 = 64 * 1024;
    let mut bytes = Vec::new();
    file.take(MAX_INI + 1)
        .read_to_end(&mut bytes)
        .map_err(transport)?;
    if bytes.len() as u64 > MAX_INI {
        return Err(protocol("Android AVD metadata file is too large"));
    }
    let text =
        String::from_utf8(bytes).map_err(|_| protocol("Invalid Android AVD metadata encoding"))?;
    let mut parsed = HashMap::new();
    for (key, value) in text.lines().filter_map(|line| line.split_once('=')) {
        if keys.contains(&key.trim())
            && parsed
                .insert(key.trim().into(), value.trim().into())
                .is_some()
        {
            return Err(protocol("Ambiguous Android AVD metadata"));
        }
    }
    Ok(Some((parsed, metadata)))
}

fn canonical_dir(path: &Path) -> Result<Option<PathBuf>, LauncherError> {
    let Some(canonical) = optional(fs::canonicalize(path))? else {
        return Ok(None);
    };
    if !canonical.is_dir() {
        return Err(protocol("An Android AVD directory is not a directory"));
    }
    Ok(Some(canonical))
}

fn safe_relative(path: &Path) -> bool {
    !path.as_os_str().is_empty() && path.components().all(|c| matches!(c, Component::Normal(_)))
}

pub(super) struct Avd {
    pub name: String,
    pub dir: Option<PathBuf>,
    pub scoped: bool,
    pub locked: bool,
    pub image: Option<String>,
    pub system: String,
    pub detail: String,
    pub id: DeviceId,
}

impl Avd {
    pub fn read(
        name: String,
        roots: &[PathBuf],
        sdk: Option<&Path>,
    ) -> Result<Self, LauncherError> {
        let mut avd = Self {
            id: DeviceId(format!("android:{name}")),
            name,
            dir: None,
            scoped: false,
            locked: false,
            image: None,
            system: "SDK AVD".into(),
            detail: "Android Studio SDK".into(),
        };
        let mut seen_roots = HashSet::new();
        for root in roots {
            let Some(canonical_root) = canonical_dir(root)? else {
                continue;
            };
            if !seen_roots.insert(canonical_root.clone()) {
                continue;
            }
            let Some((index, index_metadata)) = properties(
                &root.join(format!("{}.ini", avd.name)),
                &["path", "path.rel", "target"],
                false,
            )?
            else {
                continue;
            };
            if avd.dir.is_some() {
                return Err(protocol("An AVD name occurs in multiple Android AVD roots"));
            }
            let absolute = if let Some(path) = index.get("path") {
                let path = Path::new(path);
                if !path.is_absolute() {
                    return Err(protocol("Invalid absolute AVD path"));
                }
                canonical_dir(path)?
            } else {
                None
            };
            let relative = if let Some(relative) = index.get("path.rel") {
                let relative = Path::new(relative);
                if !safe_relative(relative) {
                    return Err(protocol("Invalid relative AVD path"));
                }
                // The emulator resolves path.rel relative to the primary AVD
                // home's parent; also reject conflicting index locations.
                let mut resolved = None;
                for base in [roots.first().and_then(|r| r.parent()), root.parent()]
                    .into_iter()
                    .flatten()
                {
                    if let Some(path) = canonical_dir(&base.join(relative))? {
                        if resolved.as_ref().is_some_and(|previous| previous != &path) {
                            return Err(protocol("Conflicting relative AVD paths"));
                        }
                        resolved = Some(path);
                    }
                }
                resolved
            } else {
                None
            };
            if absolute
                .as_ref()
                .zip(relative.as_ref())
                .is_some_and(|(a, b)| a != b)
            {
                return Err(protocol("Conflicting absolute and relative AVD paths"));
            }
            let dir = relative
                .or(absolute)
                .ok_or_else(|| protocol("The listed AVD has no usable data directory"))?;
            let dir_metadata = dir.metadata().map_err(transport)?;
            avd.scoped = dir != canonical_root
                && dir.starts_with(&canonical_root)
                && owned(&index_metadata)
                && owned(&dir_metadata)
                && owned(&canonical_root.metadata().map_err(transport)?);
            avd.locked = exists(&dir.join("hardware-qemu.ini.lock"))?;
            if let Some(api) = index.get("target").and_then(|s| s.strip_prefix("android-"))
                && catalog::display_label(api)
            {
                avd.system = format!("Android API {api}");
            }
            if let Some((config, _)) = properties(
                &dir.join("config.ini"),
                &[
                    "AvdId",
                    "hw.device.name",
                    "abi.type",
                    "tag.display",
                    "image.sysdir.1",
                ],
                false,
            )? {
                if config.get("AvdId").is_some_and(|id| id != &avd.name) {
                    return Err(protocol("An AVD config does not match its indexed ID"));
                }
                let details: Vec<_> = ["hw.device.name", "tag.display", "abi.type"]
                    .into_iter()
                    .filter_map(|key| config.get(key))
                    .filter(|value| catalog::display_label(value))
                    .map(String::as_str)
                    .collect();
                if !details.is_empty() {
                    avd.detail = details.join(" · ");
                }
                avd.image = config.get("image.sysdir.1").and_then(|value| {
                    let path = Path::new(value);
                    let relative = if path.is_absolute() {
                        path.strip_prefix(sdk?).ok()?
                    } else {
                        path
                    };
                    if !safe_relative(relative) {
                        return None;
                    }
                    let package = relative.to_str()?.trim_end_matches('/').replace('/', ";");
                    let (api, _, _) = catalog::image_parts(&package)?;
                    avd.system = format!("Android API {api}");
                    Some(package)
                });
            }
            // Bind actions to the listed index and content identities, not a
            // remembered display name or a newly created same-name AVD.
            avd.id = DeviceId(format!(
                "android:{}:{:x}:{:x}:{:x}:{:x}",
                avd.name,
                index_metadata.dev(),
                index_metadata.ino(),
                dir_metadata.dev(),
                dir_metadata.ino()
            ));
            avd.dir = Some(dir);
        }
        Ok(avd)
    }
}

#[derive(PartialEq, Eq)]
pub(super) struct Registration {
    pub port: u16,
    pid: libc::pid_t,
    id: String,
    dir: Option<PathBuf>,
    file_identity: (u64, u64, i64, i64),
}

#[derive(Default)]
pub(super) struct Registrations {
    pub observed: bool,
    entries: Vec<Registration>,
}

impl Registrations {
    pub fn read(paths: &[PathBuf]) -> Result<Self, LauncherError> {
        let mut registrations = Self::default();
        let mut seen = HashSet::new();
        for path in paths {
            let Some(dir) = canonical_dir(path)? else {
                continue;
            };
            if !seen.insert(dir.clone()) {
                continue;
            }
            if !owned(&dir.metadata().map_err(transport)?) {
                return Err(protocol(
                    "Untrusted Android emulator registration directory",
                ));
            }
            registrations.observed = true;
            for (index, entry) in fs::read_dir(dir).map_err(transport)?.enumerate() {
                if index >= 512 {
                    return Err(protocol("Too many Android emulator registration entries"));
                }
                let entry = entry.map_err(transport)?;
                let name = entry.file_name();
                let Some(pid) = name
                    .to_str()
                    .and_then(|n| n.strip_prefix("pid_"))
                    .and_then(|n| n.strip_suffix(".ini"))
                    .and_then(|n| n.parse::<libc::pid_t>().ok())
                    .filter(|p| *p > 1)
                else {
                    continue;
                };
                // Probe liveness only. A PID by itself isn't proof; verify
                // ownership of the current listening console before sending a command.
                if unsafe { libc::kill(pid, 0) } != 0 {
                    if io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) {
                        continue;
                    }
                    return Err(provider(
                        "Android emulator process identity could not be verified",
                    ));
                }
                let Some((props, metadata)) =
                    properties(&entry.path(), &["avd.id", "avd.dir", "port.serial"], true)?
                else {
                    continue;
                };
                let id = props
                    .get("avd.id")
                    .filter(|id| valid_avd_name(id))
                    .ok_or_else(|| protocol("Invalid Android emulator registration ID"))?;
                let port = props
                    .get("port.serial")
                    .and_then(|s| s.parse::<u16>().ok())
                    .filter(|p| (5554..=5682).contains(p))
                    .ok_or_else(|| protocol("Invalid Android emulator console port"))?;
                let path = props
                    .get("avd.dir")
                    .map(Path::new)
                    .filter(|p| p.is_absolute())
                    .ok_or_else(|| protocol("Invalid Android emulator registered AVD directory"))?;
                let dir = canonical_dir(path)?;
                registrations.entries.push(Registration {
                    port,
                    pid,
                    id: id.clone(),
                    dir,
                    file_identity: (
                        metadata.dev(),
                        metadata.ino(),
                        metadata.mtime(),
                        metadata.mtime_nsec(),
                    ),
                });
            }
        }
        Ok(registrations)
    }

    pub fn matching(&self, avd: &Avd) -> Result<Option<&Registration>, LauncherError> {
        let mut found = self.entries.iter().filter(|row| {
            row.id == avd.name
                || row
                    .dir
                    .as_ref()
                    .zip(avd.dir.as_ref())
                    .is_some_and(|(a, b)| a == b)
        });
        let Some(row) = found.next() else {
            return Ok(None);
        };
        if found.next().is_some()
            || self.entries.iter().filter(|r| r.port == row.port).count() != 1
            || !avd.scoped
            || row.id != avd.name
            || row.dir != avd.dir
        {
            return Err(provider(
                "The running AVD's root or console serial is ambiguous",
            ));
        }
        Ok(Some(row))
    }
}

impl Registration {
    pub fn serial(&self) -> String {
        format!("emulator-{}", self.port)
    }

    pub fn verify_listener(
        &self,
        mut lsof: Command,
        deadline: Instant,
    ) -> Result<(), LauncherError> {
        // Don't use -p: require that the port has only one listening PID,
        // even if another process binds it on a different interface.
        lsof.args([
            "-nP",
            "-a",
            &format!("-iTCP:{}", self.port),
            "-sTCP:LISTEN",
            "-Fp",
        ]);
        let output = commands::output(lsof, deadline, "No unique live Android emulator console")?;
        if !listener_is_unique(&output, self.pid) {
            return Err(provider(
                "The Android emulator console does not match the registered process",
            ));
        }
        Ok(())
    }
}

pub(super) fn listener_is_unique(output: &str, pid: libc::pid_t) -> bool {
    let mut fields = output.lines();
    if fields.next() != Some(&format!("p{pid}")) {
        return false;
    }
    // lsof emits the file-set marker as well as the requested process ID,
    // e.g. `p923\nf14\n`. Multiple sockets are allowed for this one process.
    let mut descriptors = fields.peekable();
    descriptors.peek().is_some()
        && descriptors.all(|line| {
            line.strip_prefix('f')
                .is_some_and(|fd| !fd.is_empty() && fd.bytes().all(|b| b.is_ascii_digit()))
        })
}
