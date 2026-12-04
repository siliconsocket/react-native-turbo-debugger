//! Opt-in local Yozumi MCP client. A `start_device` timeout does not imply
//! that the device failed to start: only the MCP child is stopped.

use crate::launcher::{
    Device, DeviceId, Inventory, LaunchAck, LauncherBackend, LauncherError, Platform,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    env,
    ffi::OsString,
    io::{self, BufRead, BufReader, Write},
    os::{
        fd::{AsFd, AsRawFd, BorrowedFd},
        unix::fs::PermissionsExt,
    },
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    time::{Duration, Instant},
};

const PROTOCOL: &str = "2025-11-25";
const MAX_FRAME: usize = 256 * 1024;
const MAX_ID: usize = 256;
const MAX_LABEL: usize = 1024;

struct Timeouts {
    initialize: Duration,
    list: Duration,
    start: Duration,
}

impl Default for Timeouts {
    fn default() -> Self {
        Self {
            initialize: Duration::from_secs(5),
            list: Duration::from_secs(20),
            // The provider itself allows five minutes for Android startup.
            start: Duration::from_secs(330),
        }
    }
}

pub struct YozumiBackend {
    executable: PathBuf,
    timeouts: Timeouts,
}

impl YozumiBackend {
    /// A missing variable disables the launcher. An empty, relative, or
    /// non-executable path is an error, never a request to search `$PATH`.
    pub fn from_env() -> Result<Option<Self>, LauncherError> {
        Self::from_config(env::var_os("RNTD_YOZUMI_BIN"))
    }

    pub(crate) fn from_config(executable: Option<OsString>) -> Result<Option<Self>, LauncherError> {
        let Some(executable) = executable.map(PathBuf::from) else {
            return Ok(None);
        };
        if !executable.is_absolute() {
            return Err(LauncherError::InvalidConfiguration(
                "RNTD_YOZUMI_BIN must be an absolute executable path".into(),
            ));
        }
        if !executable
            .metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        {
            return Err(LauncherError::InvalidConfiguration(
                "RNTD_YOZUMI_BIN must refer to an executable file".into(),
            ));
        }
        Ok(Some(Self {
            executable,
            timeouts: Timeouts::default(),
        }))
    }

    #[cfg(all(test, target_os = "macos"))]
    pub(crate) fn set_fixture_timeouts(&mut self, timeout: Duration) {
        self.timeouts.initialize = timeout;
        self.timeouts.start = timeout;
    }

    fn connect(&self, developer_dir: Option<&Path>) -> Result<Mcp, LauncherError> {
        let mut child = Mcp::spawn(&self.executable, developer_dir)?;
        let deadline = Instant::now() + self.timeouts.initialize;
        let response = child.request(
            1,
            "initialize",
            json!({
                "protocolVersion": PROTOCOL,
                "capabilities": {},
                "clientInfo": {"name":"react-native-turbo-debugger", "version":env!("CARGO_PKG_VERSION")}
            }),
            deadline,
        )?;
        if response["protocolVersion"] != PROTOCOL
            || !response["capabilities"]["tools"].is_object()
            || response["serverInfo"]["name"] != "yozumi"
        {
            return Err(protocol("unexpected MCP initialize result"));
        }
        child.send(
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            deadline,
        )?;
        Ok(child)
    }

    pub(crate) fn start_ios(&self, id: &DeviceId) -> Result<LaunchAck, LauncherError> {
        self.start_checked(id, Some(Platform::Ios), None, false)
    }

    pub(crate) fn list_ios(&self) -> Result<Inventory, LauncherError> {
        self.inventory(&mut self.connect(None)?, true)
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn list_ios_for_studio(
        &self,
        developer_dir: Option<&Path>,
    ) -> Result<Inventory, LauncherError> {
        self.inventory(&mut self.connect(developer_dir)?, true)
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn start_ios_for_studio(
        &self,
        id: &DeviceId,
        developer_dir: Option<&Path>,
    ) -> Result<LaunchAck, LauncherError> {
        self.start_checked(id, Some(Platform::Ios), developer_dir, true)
    }

    fn inventory(&self, child: &mut Mcp, ios_only: bool) -> Result<Inventory, LauncherError> {
        let text = child.call_tool(2, "list_devices", json!({}), self.timeouts.list)?;
        parse_inventory(&text, ios_only)
    }
}

impl LauncherBackend for YozumiBackend {
    fn list_devices(&self) -> Result<Inventory, LauncherError> {
        self.inventory(&mut self.connect(None)?, false)
    }

    fn start_device(&self, id: &DeviceId) -> Result<LaunchAck, LauncherError> {
        self.start_checked(id, None, None, false)
    }
}

impl YozumiBackend {
    fn start_checked(
        &self,
        id: &DeviceId,
        platform: Option<Platform>,
        developer_dir: Option<&Path>,
        studio: bool,
    ) -> Result<LaunchAck, LauncherError> {
        if !valid_id(&id.0) {
            return Err(LauncherError::Provider("Invalid Yozumi device ID".into()));
        }
        // Refresh inside this session; never launch by display name, list
        // index, a partial match, or an ambiguous provider response.
        let mut child = self.connect(developer_dir)?;
        let inventory = self.inventory(&mut child, platform == Some(Platform::Ios))?;
        let device = inventory
            .devices
            .iter()
            .find(|device| {
                device.id == *id && platform.as_ref().is_none_or(|p| &device.platform == p)
            })
            .ok_or_else(|| {
                LauncherError::Provider("The selected Yozumi device is no longer listed".into())
            })?;
        if studio && !matches!(device.state.as_deref(), Some("Shutdown" | "Booted")) {
            return Err(LauncherError::Provider(
                "The selected iOS simulator is not ready to start or open; refresh devices".into(),
            ));
        }
        let text = child
            .call_tool(3, "start_device", json!({"id": id.0}), self.timeouts.start)
            .map_err(|error| match error {
                LauncherError::Timeout if studio => LauncherError::ActionTimeout("iOS Start/Open"),
                error => error,
            })?;
        let ack: WireAck =
            serde_json::from_str(&text).map_err(|_| protocol("invalid start result"))?;
        if ack.id != id.0 || ack.message.trim().is_empty() {
            return Err(protocol("start result did not acknowledge the selected ID"));
        }
        Ok(LaunchAck {
            id: id.clone(),
            message: display_text(&ack.message),
        })
    }
}

#[derive(Deserialize)]
struct WireInventory {
    devices: Vec<Value>,
    warnings: Vec<String>,
}

#[derive(Deserialize)]
struct WireDevice {
    id: String,
    name: String,
    platform: WirePlatform,
    version: Value,
    state: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum WirePlatform {
    Android,
    Ios,
}

#[derive(Deserialize)]
struct WireAck {
    id: String,
    message: String,
}

fn parse_inventory(text: &str, ios_only: bool) -> Result<Inventory, LauncherError> {
    let wire: WireInventory =
        serde_json::from_str(text).map_err(|_| protocol("invalid device inventory"))?;
    let mut id_counts = HashMap::new();
    if ios_only {
        for id in wire
            .devices
            .iter()
            .filter_map(|row| row.get("id").and_then(Value::as_str))
        {
            *id_counts.entry(id).or_insert(0usize) += 1;
        }
    }
    let mut seen = HashSet::new();
    let mut devices = Vec::with_capacity(wire.devices.len());
    for raw in &wire.devices {
        if ios_only && raw.get("platform").and_then(Value::as_str) == Some("android") {
            continue;
        }
        let row: WireDevice = serde_json::from_value(raw.clone())
            .map_err(|_| protocol("invalid device inventory entry"))?;
        // A start request carries only an ID, so a collision with even an
        // otherwise malformed Android row must not select the wrong device.
        if ios_only && id_counts.get(row.id.as_str()) != Some(&1) {
            return Err(protocol("invalid or duplicate device inventory entry"));
        }
        if !valid_id(&row.id)
            || !seen.insert(row.id.clone())
            || !valid_label(&row.name)
            || row
                .state
                .as_deref()
                .is_some_and(|state| !valid_label(state))
        {
            return Err(protocol("invalid or duplicate device inventory entry"));
        }
        let (platform, version) = match row.platform {
            WirePlatform::Android => {
                let version: u8 = row
                    .version
                    .as_u64()
                    .and_then(|version| version.try_into().ok())
                    .ok_or_else(|| protocol("invalid Android version"))?;
                (Platform::Android, version.to_string())
            }
            WirePlatform::Ios => {
                let version = row
                    .version
                    .as_str()
                    .filter(|version| valid_label(version))
                    .ok_or_else(|| protocol("invalid iOS version"))?;
                (Platform::Ios, version.to_owned())
            }
        };
        devices.push(Device {
            id: DeviceId(row.id.clone()),
            name: row.name.clone(),
            platform,
            version,
            state: row.state.clone(),
        });
    }
    Ok(Inventory {
        devices,
        warnings: wire.warnings.iter().map(|s| display_text(s)).collect(),
    })
}

fn valid_id(id: &str) -> bool {
    id.len() <= MAX_ID && id.trim() == id && valid_label(id)
}

fn valid_label(label: &str) -> bool {
    label.len() <= MAX_LABEL && !label.trim().is_empty() && !label.chars().any(char::is_control)
}

fn display_text(text: &str) -> String {
    text.chars()
        .take(MAX_LABEL)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

fn protocol(message: &str) -> LauncherError {
    LauncherError::Protocol(message.into())
}

fn transport(error: io::Error) -> LauncherError {
    LauncherError::Transport(error.to_string())
}

struct Mcp {
    child: Child,
    input: Option<ChildStdin>,
    output: Option<BufReader<ChildStdout>>,
}

impl Mcp {
    fn spawn(executable: &Path, developer_dir: Option<&Path>) -> Result<Self, LauncherError> {
        let mut command = Command::new(executable);
        if let Some(path) = developer_dir {
            command.env("DEVELOPER_DIR", path);
        }
        let child = command
            .arg("--mcp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            // Do not retain or log arbitrary subprocess output. Redirecting
            // also prevents stderr backpressure from stalling the protocol.
            .stderr(Stdio::null())
            .spawn()
            .map_err(transport)?;
        let mut session = Self {
            child,
            input: None,
            output: None,
        };
        session.input = session.child.stdin.take();
        session.output = session.child.stdout.take().map(BufReader::new);
        nonblocking(session.input.as_ref().expect("piped stdin").as_fd())?;
        nonblocking(
            session
                .output
                .as_ref()
                .expect("piped stdout")
                .get_ref()
                .as_fd(),
        )?;
        Ok(session)
    }

    fn send(&mut self, request: Value, deadline: Instant) -> Result<(), LauncherError> {
        let mut frame = request.to_string().into_bytes();
        frame.push(b'\n');
        if frame.len() > MAX_FRAME {
            return Err(protocol("MCP request exceeds frame limit"));
        }
        let input = self.input.as_mut().expect("MCP stdin is open");
        let mut bytes = frame.as_slice();
        while !bytes.is_empty() {
            remaining(deadline)?;
            match input.write(bytes) {
                Ok(0) => return Err(LauncherError::Transport("MCP stdin closed".into())),
                Ok(written) => bytes = &bytes[written..],
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    poll(input.as_fd(), libc::POLLOUT, deadline)?;
                }
                Err(e) => return Err(transport(e)),
            }
        }
        Ok(())
    }

    fn read_frame(&mut self, deadline: Instant) -> Result<Value, LauncherError> {
        let output = self.output.as_mut().expect("MCP stdout is open");
        let mut frame = Vec::new();
        loop {
            remaining(deadline)?;
            let data = match output.fill_buf() {
                Ok([]) => {
                    return if frame.is_empty() {
                        Err(LauncherError::Transport("MCP stdout closed".into()))
                    } else {
                        Err(protocol("truncated MCP response frame"))
                    };
                }
                Ok(data) => data,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    poll(output.get_ref().as_fd(), libc::POLLIN, deadline)?;
                    continue;
                }
                Err(e) => return Err(transport(e)),
            };
            let newline = data.iter().position(|&b| b == b'\n');
            let len = newline.map_or(data.len(), |i| i + 1);
            if frame.len() + len > MAX_FRAME
                || (frame.len() + len == MAX_FRAME && newline.is_none())
            {
                return Err(protocol("MCP response exceeds frame limit"));
            }
            if newline.is_some() && len != data.len() {
                return Err(protocol("unexpected data after MCP response"));
            }
            frame.extend_from_slice(&data[..len]);
            output.consume(len);
            if newline.is_some() {
                return serde_json::from_slice(&frame)
                    .map_err(|_| protocol("malformed MCP response JSON"));
            }
        }
    }

    fn request(
        &mut self,
        id: u64,
        method: &str,
        params: Value,
        deadline: Instant,
    ) -> Result<Value, LauncherError> {
        self.send(
            json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}),
            deadline,
        )?;
        let mut response = self.read_frame(deadline)?;
        if response["jsonrpc"] != "2.0"
            || response["id"].as_u64() != Some(id)
            || response.get("method").is_some()
        {
            return Err(protocol("uncorrelated MCP response"));
        }
        match (response.get("result").is_some(), response.get("error")) {
            (true, None) => Ok(response["result"].take()),
            (false, Some(error)) if error["code"].as_i64().is_some() => {
                let message = error["message"]
                    .as_str()
                    .ok_or_else(|| protocol("invalid JSON-RPC error"))?;
                Err(LauncherError::Provider(display_text(message)))
            }
            _ => Err(protocol("invalid JSON-RPC response envelope")),
        }
    }

    fn call_tool(
        &mut self,
        id: u64,
        tool: &str,
        arguments: Value,
        timeout: Duration,
    ) -> Result<String, LauncherError> {
        let response = self.request(
            id,
            "tools/call",
            json!({"name": tool, "arguments": arguments}),
            Instant::now() + timeout,
        )?;
        let failed = response["isError"]
            .as_bool()
            .ok_or_else(|| protocol("invalid MCP tool status"))?;
        let content = response["content"]
            .as_array()
            .filter(|content| content.len() == 1)
            .ok_or_else(|| protocol("expected exactly one MCP tool content item"))?;
        let text = content
            .first()
            .filter(|item| item["type"] == "text")
            .and_then(|item| item["text"].as_str())
            .ok_or_else(|| protocol("expected text in MCP tool result"))?;
        if failed {
            Err(LauncherError::Provider(display_text(text)))
        } else {
            Ok(text.to_owned())
        }
    }
}

impl Drop for Mcp {
    fn drop(&mut self) {
        self.input.take();
        self.output.take();
        if !matches!(self.child.try_wait(), Ok(Some(_))) {
            // Only terminate the MCP child. A device started by the provider
            // must not be killed with it, even on timeout.
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

pub(crate) fn nonblocking(fd: BorrowedFd<'_>) -> Result<(), LauncherError> {
    // SAFETY: fd belongs to an open child pipe, and both fcntl commands use
    // the appropriate argument types. Only this client uses this pipe end.
    let flags = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFL) };
    if flags < 0
        || unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0
    {
        return Err(transport(io::Error::last_os_error()));
    }
    Ok(())
}

pub(crate) fn remaining(deadline: Instant) -> Result<Duration, LauncherError> {
    let duration = deadline.saturating_duration_since(Instant::now());
    if duration.is_zero() {
        Err(LauncherError::Timeout)
    } else {
        Ok(duration)
    }
}

pub(crate) fn poll(
    fd: BorrowedFd<'_>,
    events: libc::c_short,
    deadline: Instant,
) -> Result<(), LauncherError> {
    let mut entry = libc::pollfd {
        fd: fd.as_raw_fd(),
        events,
        revents: 0,
    };
    loop {
        let ms = remaining(deadline)?.as_millis().clamp(1, i32::MAX as u128) as i32;
        // SAFETY: `entry` is an initialized pollfd for one open descriptor.
        let result = unsafe { libc::poll(&mut entry, 1, ms) };
        if result > 0 {
            return Ok(()); // I/O handles readiness, hangup, or pipe errors.
        }
        if result < 0 {
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                return Err(transport(error));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        os::unix::fs::PermissionsExt,
        sync::atomic::{AtomicUsize, Ordering},
    };

    static NEXT: AtomicUsize = AtomicUsize::new(0);

    struct Fixture {
        dir: PathBuf,
        path: PathBuf,
    }

    impl Fixture {
        fn new(mode: &str) -> Self {
            let dir = env::temp_dir().join(format!(
                "rntd-yozumi-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&dir).unwrap();
            let path = dir.join(mode);
            fs::write(&path, include_bytes!("../tests/fixtures/yozumi_mcp.py")).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
            Self { dir, path }
        }

        fn backend(&self) -> YozumiBackend {
            let mut backend = YozumiBackend::from_config(Some(self.path.clone().into()))
                .unwrap()
                .unwrap();
            backend.timeouts = Timeouts {
                // Allow fixture startup without changing the production deadline.
                initialize: Duration::from_secs(15),
                list: Duration::from_secs(5),
                start: Duration::from_secs(5),
            };
            backend
        }

        fn calls(&self) -> Vec<Value> {
            fs::read_to_string(self.path.with_extension("calls"))
                .unwrap()
                .lines()
                .map(|line| serde_json::from_str(line).unwrap())
                .collect()
        }

        fn assert_reaped(&self) {
            let pid: libc::pid_t = fs::read_to_string(self.path.with_extension("pid"))
                .unwrap()
                .parse()
                .unwrap();
            // SAFETY: kill with signal zero checks process existence only.
            assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
            assert_eq!(io::Error::last_os_error().raw_os_error(), Some(libc::ESRCH));
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.dir).unwrap();
        }
    }

    #[test]
    fn stalled_android_inventory_warns_and_preserves_ios() {
        use crate::device_backend::DeviceBackend;
        let fixture = Fixture::new("happy");
        let emulator = fixture.dir.join("emulator");
        let pidfile = fixture.dir.join("android.pid");
        fs::write(
            &emulator,
            format!(
                "#!/bin/sh\necho $$ > '{}'\nexec /bin/sleep 30\n",
                pidfile.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&emulator, fs::Permissions::from_mode(0o700)).unwrap();
        let backend = DeviceBackend {
            emulator: Ok(emulator),
            ios: Ok(Some(fixture.backend())),
        };
        let start = Instant::now();
        let inventory = backend.list_devices().unwrap();
        assert!(start.elapsed() < Duration::from_secs(8));
        assert!(
            inventory
                .warnings
                .iter()
                .any(|w| w.starts_with("Android:") && w.to_lowercase().contains("tim"))
        );
        assert!(inventory.devices.iter().any(|d| d.id.0 == "ios:ios-uuid"));
        let pid: libc::pid_t = fs::read_to_string(pidfile).unwrap().trim().parse().unwrap();
        // SAFETY: signal zero checks existence without altering the process.
        assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
        assert_eq!(io::Error::last_os_error().raw_os_error(), Some(libc::ESRCH));
        fixture.assert_reaped();
    }

    #[test]
    fn combined_routes_only_exact_provider_members() {
        use crate::device_backend::DeviceBackend;
        let fixture = Fixture::new("happy");
        let emulator = fixture.dir.join("emulator");
        let calls = fixture.dir.join("android-calls");
        fs::write(&emulator, format!("#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\nif [ \"$1\" = '-list-avds' ]; then printf 'sdk_phone\\n'; fi\n", calls.display())).unwrap();
        fs::set_permissions(&emulator, fs::Permissions::from_mode(0o700)).unwrap();
        let backend = DeviceBackend {
            emulator: Ok(emulator),
            ios: Ok(Some(fixture.backend())),
        };
        let list = backend.list_devices().unwrap();
        assert_eq!(
            list.devices
                .iter()
                .map(|d| d.id.0.as_str())
                .collect::<Vec<_>>(),
            ["android:sdk_phone", "ios:ios-uuid"]
        );
        assert!(
            backend
                .start_device(&DeviceId("android:android-id".into()))
                .is_err()
        );
        assert!(
            backend
                .start_device(&DeviceId("ios:hs_123".into()))
                .is_err()
        );
        assert!(backend.start_device(&DeviceId("sdk_phone".into())).is_err());
        let android = DeviceId("android:sdk_phone".into());
        assert_eq!(backend.start_device(&android).unwrap().id, android);
        let mut recorded = String::new();
        for _ in 0..100 {
            recorded = fs::read_to_string(&calls).unwrap();
            if recorded.lines().any(|line| line == "-avd sdk_phone") {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(recorded.lines().any(|line| line == "-avd sdk_phone"));
        let id = DeviceId("ios:ios-uuid".into());
        assert_eq!(backend.start_device(&id).unwrap().id, id);
        let calls = fixture.calls();
        let starts: Vec<_> = calls
            .iter()
            .filter(|c| c["params"]["name"] == "start_device")
            .collect();
        assert_eq!(starts.len(), 1);
        assert_eq!(starts[0]["params"]["arguments"]["id"], "ios-uuid");
    }

    #[test]
    fn combined_ios_ignores_malformed_android_fields_but_rejects_ambiguous_ids() {
        use crate::device_backend::DeviceBackend;
        let fixture = Fixture::new("bad-inventory");
        let emulator = fixture.dir.join("emulator");
        fs::write(&emulator, "#!/bin/sh\nprintf 'sdk_phone\\n'\n").unwrap();
        fs::set_permissions(&emulator, fs::Permissions::from_mode(0o700)).unwrap();
        let backend = DeviceBackend {
            emulator: Ok(emulator),
            ios: Ok(Some(fixture.backend())),
        };
        let inventory = backend.list_devices().unwrap();
        assert_eq!(
            inventory
                .devices
                .iter()
                .map(|d| d.id.0.as_str())
                .collect::<Vec<_>>(),
            ["android:sdk_phone", "ios:ios-uuid"]
        );
        assert!(!inventory.warnings.iter().any(|w| w.starts_with("iOS:")));
        assert!(
            backend
                .start_device(&DeviceId("ios:ios-uuid".into()))
                .is_ok()
        );
        fixture.assert_reaped();

        let duplicate = Fixture::new("duplicate");
        assert!(matches!(
            duplicate.backend().list_ios(),
            Err(LauncherError::Protocol(_))
        ));
        assert!(
            duplicate
                .backend()
                .start_ios(&DeviceId("hs_123".into()))
                .is_err()
        );
        assert!(
            !duplicate
                .calls()
                .iter()
                .any(|c| c["params"]["name"] == "start_device")
        );
        duplicate.assert_reaped();
    }

    #[test]
    fn configuration_requires_an_explicit_absolute_executable() {
        assert!(YozumiBackend::from_config(None).unwrap().is_none());
        for path in ["", "yozumi", "/does/not/exist", "/"] {
            assert!(matches!(
                YozumiBackend::from_config(Some(path.into())),
                Err(LauncherError::InvalidConfiguration(_))
            ));
        }
        let fixture = Fixture::new("happy");
        fs::set_permissions(&fixture.path, fs::Permissions::from_mode(0o600)).unwrap();
        assert!(matches!(
            YozumiBackend::from_config(Some(fixture.path.clone().into())),
            Err(LauncherError::InvalidConfiguration(_))
        ));
    }

    #[test]
    fn process_inventory_and_exact_start() {
        let fixture = Fixture::new("happy");
        let backend = fixture.backend();
        let inventory = backend.list_devices().unwrap();
        assert_eq!(inventory.devices.len(), 2);
        assert_eq!(inventory.devices[0].version, "16");
        assert_eq!(inventory.devices[1].platform, Platform::Ios);
        assert_eq!(inventory.devices[1].state.as_deref(), Some("Shutdown"));
        assert_eq!(inventory.warnings, ["partial inventory"]);
        fixture.assert_reaped();
        let id = DeviceId("ios-uuid".into());
        let ack = backend.start_device(&id).unwrap();
        assert_eq!(ack.id, id);
        assert_eq!(ack.message, "Opened Phone.");
        fixture.assert_reaped();
        let calls = fixture.calls();
        let tools: Vec<_> = calls
            .iter()
            .filter(|call| call["method"] == "tools/call")
            .map(|call| call["params"]["name"].as_str().unwrap())
            .collect();
        assert_eq!(tools, ["list_devices", "list_devices", "start_device"]);
        assert_eq!(
            calls.last().unwrap()["params"]["arguments"]["id"],
            "ios-uuid"
        );
    }

    #[test]
    fn selection_cannot_start_a_name_or_unknown_id() {
        let fixture = Fixture::new("happy");
        let error = fixture.backend().start_device(&DeviceId("Phone".into()));
        assert!(matches!(error, Err(LauncherError::Provider(_))));
        let calls = fixture.calls();
        assert!(!calls.iter().any(|c| c["params"]["name"] == "start_device"));
        fixture.assert_reaped();
    }

    #[test]
    fn malformed_or_ambiguous_responses_fail_closed() {
        for mode in [
            "wrong-id",
            "malformed",
            "oversize",
            "duplicate",
            "bad-inventory",
        ] {
            let fixture = Fixture::new(mode);
            let result = fixture.backend().list_devices();
            assert!(
                matches!(result, Err(LauncherError::Protocol(_))),
                "mode {mode}: expected a protocol error, got {result:?}"
            );
            fixture.assert_reaped();
        }
        let fixture = Fixture::new("wrong-ack");
        let result = fixture.backend().start_device(&DeviceId("ios-uuid".into()));
        assert!(
            matches!(result, Err(LauncherError::Protocol(_))),
            "mode wrong-ack: expected a protocol error, got {result:?}"
        );
        fixture.assert_reaped();
    }

    #[test]
    fn delayed_malformed_initialize_reports_the_parser_error() {
        let fixture = Fixture::new("delayed-malformed");
        assert_eq!(
            fixture.backend().list_devices(),
            Err(LauncherError::Protocol(
                "malformed MCP response JSON".into()
            ))
        );
        let calls = fixture.calls();
        assert_eq!(calls.len(), 1, "{calls:?}");
        assert_eq!(calls[0]["method"], "initialize");
        fixture.assert_reaped();
    }

    #[test]
    fn provider_error_and_stderr_do_not_hang() {
        let fixture = Fixture::new("tool-error");
        assert!(matches!(
            fixture.backend().list_devices(),
            Err(LauncherError::Provider(message)) if message == "provider failed"
        ));
        fixture.assert_reaped();
        let fixture = Fixture::new("stderr");
        assert_eq!(fixture.backend().list_devices().unwrap().devices.len(), 2);
        fixture.assert_reaped();
    }

    #[test]
    fn timeouts_kill_and_reap_the_mcp_process() {
        for mode in ["timeout", "start-timeout"] {
            let fixture = Fixture::new(mode);
            let mut backend = fixture.backend();
            if mode == "timeout" {
                backend.timeouts.initialize = Duration::from_secs(2);
            } else {
                backend.timeouts.start = Duration::from_secs(2);
            }
            let start = Instant::now();
            let result = if mode == "timeout" {
                backend.list_devices().map(|_| ())
            } else {
                backend
                    .start_device(&DeviceId("ios-uuid".into()))
                    .map(|_| ())
            };
            assert_eq!(result, Err(LauncherError::Timeout));
            assert!(start.elapsed() < Duration::from_secs(8));
            fixture.assert_reaped();
        }
    }
}
