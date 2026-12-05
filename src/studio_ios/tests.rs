use super::*;
use serde_json::{Value, json};
use std::{
    fs, io,
    os::unix::fs::PermissionsExt,
    sync::atomic::{AtomicUsize, Ordering},
};

pub(crate) const BOOTED: &str = "12AB4567-1234-5678-9012-1234567890AB";
pub(crate) const SHUTDOWN: &str = "11111111-2222-3333-4444-555555555555";
pub(crate) const IOS: &str = "com.apple.CoreSimulator.SimRuntime.iOS-18-1";
const OLD_IOS: &str = "com.apple.CoreSimulator.SimRuntime.iOS-17-5";
const NO_MODELS: &str = "com.apple.CoreSimulator.SimRuntime.iOS-18-0";
const TV_OS: &str = "com.apple.CoreSimulator.SimRuntime.tvOS-18-1";
pub(crate) const PHONE: &str = "com.apple.CoreSimulator.SimDeviceType.iPhone-16";
pub(crate) const TABLET: &str = "com.apple.CoreSimulator.SimDeviceType.iPad-mini-A17-Pro";
const SOURCE: &str = include_str!("../../tests/fixtures/studio_ios.json");

pub(crate) struct Fixture {
    root: PathBuf,
    developer: PathBuf,
    provider: IosStudioProvider,
}

impl Fixture {
    pub(crate) fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = env::temp_dir().join(format!(
            "rntd-studio-ios-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let tool = root.join("fixture");
        // macOS's Python shim consults DEVELOPER_DIR. Expose the fake path
        // for fixture assertions but clear it before starting the shim.
        fs::write(
            &tool,
            "#!/bin/sh\nexport RNTD_FIXTURE_DEVELOPER_DIR=\"${DEVELOPER_DIR-}\"\nunset DEVELOPER_DIR\nexec /usr/bin/python3 \"$0.py\" \"$@\"\n",
        )
        .unwrap();
        fs::write(
            tool.with_extension("py"),
            include_bytes!("../../tests/fixtures/studio_ios.py"),
        )
        .unwrap();
        fs::set_permissions(&tool, fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(root.join("inventory"), SOURCE).unwrap();
        let xcode_app = root.join("Xcode fixture.app");
        let developer = xcode_app.join("Contents/Developer");
        fs::create_dir_all(developer.join("Applications/Simulator.app")).unwrap();
        fs::write(
            root.join("selected"),
            xcode_app.as_os_str().as_encoded_bytes(),
        )
        .unwrap();
        let provider = Self::fixture_provider(&tool);
        Self {
            root,
            developer,
            provider,
        }
    }

    fn fixture_provider(tool: &Path) -> IosStudioProvider {
        IosStudioProvider {
            xcode: Xcode {
                xcode_select: tool.into(),
                xcrun: tool.into(),
                override_dir: None,
                pinned_dir: OnceLock::new(),
                read_timeout: Duration::from_secs(10),
                action_timeout: Duration::from_secs(10),
            },
            mutation: Mutex::new(()),
        }
    }

    pub(crate) fn connected_provider(&self) -> IosStudioProvider {
        Self::fixture_provider(&self.root.join("fixture"))
    }

    pub(crate) fn flag(&self, name: &str) {
        fs::write(self.root.join(name), []).unwrap();
    }

    pub(crate) fn mark_stopped_simulator_booted(&self) {
        self.change_inventory(|snapshot| {
            let device = &mut snapshot["devices"][IOS][1];
            assert_eq!(device["udid"], SHUTDOWN);
            assert_eq!(device["state"], "Shutdown");
            device["state"] = json!("Booted");
        });
    }

    pub(crate) fn replace_phone_with_tablet(&self) {
        self.change_inventory(|snapshot| {
            assert_eq!(snapshot["runtimes"][0]["identifier"], IOS);
            snapshot["runtimes"][0]["supportedDeviceTypes"][0]["identifier"] = json!(TABLET);
        });
    }

    pub(crate) fn remove_ios_models(&self) {
        self.change_inventory(|snapshot| {
            assert_eq!(snapshot["runtimes"][0]["identifier"], IOS);
            snapshot["runtimes"][0]["supportedDeviceTypes"] = json!([]);
        });
    }

    pub(crate) fn clear_runtimes(&self) {
        self.change_inventory(|snapshot| snapshot["runtimes"] = json!([]));
    }

    fn change_inventory(&self, change: impl FnOnce(&mut Value)) {
        let mut snapshot = serde_json::from_str(SOURCE).unwrap();
        change(&mut snapshot);
        fs::write(self.root.join("inventory"), snapshot.to_string()).unwrap();
    }

    fn calls(&self) -> Vec<Value> {
        fs::read_to_string(self.root.join("calls"))
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    pub(crate) fn list_call_count(&self) -> usize {
        self.calls()
            .iter()
            .filter(|call| call[0] == json!(["simctl", "list", "-j"]))
            .count()
    }

    pub(crate) fn assert_launches(&self, expected: &[Value]) {
        let calls = self.calls();
        let actual = calls
            .iter()
            .filter(|call| call[0][0] != "-p" && call[0] != json!(["simctl", "list", "-j"]))
            .map(|call| call[0].clone())
            .collect::<Vec<_>>();
        assert_eq!(actual, expected, "all recorded calls: {calls:?}");
        for call in calls {
            if call[0][0] == "-p" {
                assert!(call[1].is_null());
            } else {
                assert_eq!(call[1], self.developer.to_str().unwrap());
            }
        }
    }

    fn assert_stalled_child_reaped(&self) {
        let pid: libc::pid_t = fs::read_to_string(self.root.join("stalled.pid"))
            .unwrap()
            .parse()
            .unwrap();
        // SAFETY: signal zero checks existence without altering the process.
        assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
        assert_eq!(io::Error::last_os_error().raw_os_error(), Some(libc::ESRCH));
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.root).unwrap();
    }
}

fn create(image: &str, profile: &str, name: &str) -> StudioAction {
    StudioAction::Create {
        image: image.into(),
        profile: profile.into(),
        name: name.into(),
    }
}

fn start(id: &str) -> StudioAction {
    StudioAction::Start(DeviceId(id.into()))
}

fn stop(id: &str) -> StudioAction {
    StudioAction::Stop(DeviceId(id.into()))
}

#[test]
fn studio_ios_rejects_exact_open_even_for_a_booted_simulator() {
    let fixture = Fixture::new();
    let action = StudioAction::Open(DeviceId(BOOTED.into()));
    let result = fixture.provider.perform(&action);
    let calls = fixture.calls();
    assert!(
        matches!(&result, Err(LauncherError::Provider(message)) if message.contains("cannot select a simulator window")),
        "{result:?}; recorded subprocess calls: {calls:?}"
    );
    assert!(calls.is_empty(), "unsupported Open must not spawn a tool");
}

#[test]
fn studio_ios_only_lists_xcode_ios_and_boots_exact_stopped_ids_without_opening() {
    let fixture = Fixture::new();
    let ios = &fixture.provider;
    let inventory = ios.inventory_with_warnings().unwrap();
    assert!(inventory.warnings.is_empty());
    let [booted, shutdown, extra] = inventory.devices.as_slice() else {
        panic!("expected only the three Xcode iOS rows")
    };
    assert_eq!(booted.id.0, BOOTED);
    assert_eq!(booted.state, StudioDeviceState::Running);
    assert!(!booted.can_start && booted.can_stop);
    assert_eq!(shutdown.id.0, SHUTDOWN);
    assert_eq!(shutdown.state, StudioDeviceState::Stopped);
    assert!(shutdown.can_start && !shutdown.can_stop);
    assert!(!extra.can_start && extra.can_stop);

    for unknown in [
        "Matched phone",
        "booted",
        "11111111-2222-3333-4444-555555555557", // tvOS
        "11111111-2222-3333-4444-555555555558", // not listed
    ] {
        assert!(ios.perform(&start(unknown)).is_err());
    }
    assert!(ios.perform(&start(BOOTED)).is_err());
    fixture.assert_launches(&[]);
    assert_eq!(
        ios.perform(&start(SHUTDOWN)).unwrap(),
        "Simulator boot requested; refresh to confirm its state"
    );
    fixture.flag("boot-error");
    assert!(ios.perform(&start(SHUTDOWN)).is_err());
    fixture.change_inventory(|snapshot| snapshot["devices"][IOS][0]["state"] = json!("Booting"));
    assert!(ios.perform(&start(BOOTED)).is_err());
    assert_eq!(ios.inventory().unwrap()[0].state, StudioDeviceState::Busy);
    fixture.assert_launches(&[
        json!(["simctl", "boot", SHUTDOWN]),
        json!(["simctl", "boot", SHUTDOWN]),
    ]);
}

#[test]
fn studio_ios_preserves_partial_inventory_and_simctl_actions_without_simulator_app() {
    let fixture = Fixture::new();
    fs::remove_dir(fixture.developer.join("Applications/Simulator.app")).unwrap();
    let ios = &fixture.provider;
    let inventory = ios.inventory_with_warnings().unwrap();
    assert_eq!(inventory.devices.len(), 3);
    assert!(inventory.devices[1].can_start);
    assert!(inventory.devices[0].can_stop);
    assert!(inventory.warnings[0].contains("Simulator.app"));
    assert!(
        matches!(ios.inventory(), Err(LauncherError::Provider(w)) if w.contains("Simulator.app"))
    );
    assert!(ios.catalog().is_ok());
    assert!(ios.perform(&start(SHUTDOWN)).is_ok());
    assert!(ios.perform(&stop(BOOTED)).is_ok());
    fixture.flag("list-error");
    assert!(ios.inventory_with_warnings().is_err());
    assert!(ios.catalog().is_err());
    assert!(ios.perform(&stop(BOOTED)).is_err());
    fixture.assert_launches(&[
        json!(["simctl", "boot", SHUTDOWN]),
        json!(["simctl", "shutdown", BOOTED]),
    ]);
}

#[test]
fn studio_ios_catalog_and_create_pin_the_same_xcode_and_exact_ids() {
    let fixture = Fixture::new();
    let ios = &fixture.provider;
    assert!(
        matches!(ios.perform(&StudioAction::Download(OLD_IOS.into())), Err(LauncherError::Provider(w)) if w.contains("Xcode Settings"))
    );
    assert!(
        fixture.calls().is_empty(),
        "downloads never invoke a subprocess"
    );

    let catalog = ios.catalog().unwrap();
    assert_eq!(
        catalog
            .iter()
            .map(|row| row.id.as_str())
            .collect::<Vec<_>>(),
        [IOS, OLD_IOS, NO_MODELS]
    );
    assert_eq!(
        catalog[0].profiles,
        [Profile {
            id: PHONE.into(),
            name: "iPhone 16".into()
        }]
    );
    assert!(catalog[0].installed);
    assert!(!catalog[1].installed && catalog[1].detail.contains("Xcode Settings"));
    assert!(catalog[2].installed && catalog[2].profiles.is_empty());
    assert!(catalog.iter().all(|row| !row.can_download));

    for (image, profile, name) in [
        (OLD_IOS, PHONE, "New"),
        (NO_MODELS, PHONE, "New"),
        (TV_OS, PHONE, "New"),
        (IOS, TABLET, "New"),
        (IOS, "iPhone 16", "New"),
        (IOS, PHONE, "MATCHED PHONE"),
        (IOS, PHONE, "--device"),
        (IOS, PHONE, "new/phone"),
    ] {
        assert!(ios.perform(&create(image, profile, name)).is_err());
    }
    fixture.assert_launches(&[]);

    // Remove the profile after the initial catalog was displayed.
    fixture.replace_phone_with_tablet();
    assert!(ios.perform(&create(IOS, PHONE, "New")).is_err());
    fixture.change_inventory(|snapshot| {
        snapshot["devicetypes"].as_array_mut().unwrap().remove(0);
    });
    assert!(ios.perform(&create(IOS, PHONE, "New")).is_err());
    fixture.assert_launches(&[]);
    fixture.change_inventory(|_| {});

    // The system changes its selection; this provider still uses the context
    // it read the catalog from.
    let alternative = fixture.root.join("Other Xcode");
    fs::create_dir(&alternative).unwrap();
    fs::write(
        fixture.root.join("selected"),
        alternative.as_os_str().as_encoded_bytes(),
    )
    .unwrap();
    let name = "My iPhone (QA)";
    let message = ios.perform(&create(IOS, PHONE, name)).unwrap();
    assert!(message.contains("FFFFFFFF-1111-2222-3333-444444444444"));
    fixture.flag("reused-uuid");
    assert!(
        matches!(ios.perform(&create(IOS, PHONE, name)), Err(LauncherError::Protocol(w)) if w.contains("before retrying"))
    );
    fixture.assert_launches(&[
        json!(["simctl", "create", name, PHONE, IOS]),
        json!(["simctl", "create", name, PHONE, IOS]),
    ]);
    assert_eq!(
        fixture
            .calls()
            .iter()
            .filter(|row| row[0][0] == "-p")
            .count(),
        1
    );
}

#[test]
fn studio_ios_stop_fails_closed_on_uuid_runtime_availability_and_state_mismatches() {
    let fixture = Fixture::new();
    let ios = &fixture.provider;
    assert!(ios.inventory().unwrap()[0].can_stop);
    for id in [
        "booted",
        "Matched phone",
        "11111111-2222-3333-4444-555555555557", // tvOS
        "11111111-2222-3333-4444-555555555558", // absent
        SHUTDOWN,
    ] {
        assert!(ios.perform(&stop(id)).is_err(), "{id} must not stop");
    }
    for (key, value) in [
        ("isAvailable", json!(false)),
        ("state", json!("Shutdown")),
        ("udid", json!(BOOTED.to_ascii_lowercase())),
    ] {
        fixture.change_inventory(|snapshot| snapshot["devices"][IOS][0][key] = value);
        assert!(
            !ios.inventory()
                .unwrap()
                .iter()
                .any(|row| row.id.0 == BOOTED && row.can_stop)
        );
        assert!(ios.perform(&stop(BOOTED)).is_err(), "{key} mismatch");
    }
    fixture.change_inventory(|snapshot| {
        let row = snapshot["devices"][IOS].as_array_mut().unwrap().remove(0);
        snapshot["devices"][TV_OS].as_array_mut().unwrap().push(row);
    });
    assert!(
        ios.perform(&stop(BOOTED)).is_err(),
        "wrong platform despite same version"
    );
    fixture.change_inventory(|snapshot| snapshot["runtimes"][0]["isAvailable"] = json!(false));
    assert!(ios.perform(&stop(BOOTED)).is_err(), "unavailable runtime");
    fixture.assert_launches(&[]);
    fixture.change_inventory(|_| {});

    assert!(
        ios.perform(&stop(BOOTED))
            .unwrap()
            .contains("shutdown requested")
    );
    fixture.assert_launches(&[json!(["simctl", "shutdown", BOOTED])]);
    let calls = fixture.calls();
    assert_eq!(calls[calls.len() - 2][0], json!(["simctl", "list", "-j"]));
}

#[test]
fn studio_ios_rejects_ambiguous_or_oversized_xcode_snapshots() {
    let fixture = Fixture::new();
    let ios = &fixture.provider;
    fixture.change_inventory(|snapshot| {
        let mut duplicate = snapshot["devices"][IOS][0].clone();
        duplicate["udid"] = json!(BOOTED.to_ascii_lowercase());
        snapshot["devices"][TV_OS]
            .as_array_mut()
            .unwrap()
            .push(duplicate);
    });
    assert!(matches!(
        ios.perform(&stop(BOOTED)),
        Err(LauncherError::Protocol(_))
    ));
    fixture.change_inventory(|snapshot| {
        let duplicate = snapshot["runtimes"][0].clone();
        snapshot["runtimes"].as_array_mut().unwrap().push(duplicate);
    });
    assert!(matches!(
        ios.perform(&create(IOS, PHONE, "New")),
        Err(LauncherError::Protocol(_))
    ));
    let duplicate_keys =
        format!("{{\"runtimes\":[],\"devicetypes\":[],\"devices\":{{\"{IOS}\":[],\"{IOS}\":[]}}}}");
    assert!(Snapshot::parse(duplicate_keys.as_bytes()).is_err());
    fixture.flag("too-large");
    assert!(
        matches!(ios.catalog(), Err(LauncherError::Protocol(w)) if w.contains("exceeded limit"))
    );
    fixture.assert_launches(&[]);
}

#[test]
fn studio_ios_read_timeout_does_not_claim_an_action_started() {
    let mut fixture = Fixture::new();
    assert_eq!(fixture.provider.xcode.context().unwrap(), fixture.developer);
    fixture.provider.xcode.read_timeout = Duration::from_secs(2);
    fixture.flag("list-timeout");
    assert_eq!(
        fixture.provider.perform(&stop(BOOTED)),
        Err(LauncherError::Timeout)
    );
    fixture.assert_stalled_child_reaped();

    fixture.assert_launches(&[]);
}

#[test]
fn studio_ios_mutation_timeouts_leave_outcome_unknown_and_reap_child() {
    for (flag, action, expected, command) in [
        (
            "shutdown-timeout",
            stop(BOOTED),
            "iOS Stop",
            json!(["simctl", "shutdown", BOOTED]),
        ),
        (
            "create-timeout",
            create(IOS, PHONE, "New phone"),
            "iOS Create",
            json!(["simctl", "create", "New phone", PHONE, IOS]),
        ),
        (
            "boot-timeout",
            start(SHUTDOWN),
            "iOS Start",
            json!(["simctl", "boot", SHUTDOWN]),
        ),
    ] {
        let mut fixture = Fixture::new();
        fixture.provider.xcode.action_timeout = Duration::from_secs(2);
        fixture.flag(flag);
        let error = fixture.provider.perform(&action).unwrap_err();
        assert_eq!(error, LauncherError::ActionTimeout(expected));
        assert!(error.to_string().contains("outcome is unknown"));
        fixture.assert_stalled_child_reaped();
        fixture.assert_launches(&[command]);
    }
}
