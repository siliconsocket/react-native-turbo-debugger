use super::*;
use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    sync::atomic::{AtomicUsize, Ordering},
};

const BOOTED: &str = "12AB4567-1234-5678-9012-1234567890AB";
const SHUTDOWN: &str = "11111111-2222-3333-4444-555555555555";
const IOS: &str = "com.apple.CoreSimulator.SimRuntime.iOS-18-1";
const OLD_IOS: &str = "com.apple.CoreSimulator.SimRuntime.iOS-17-5";
const NO_MODELS: &str = "com.apple.CoreSimulator.SimRuntime.iOS-18-0";
const TV_OS: &str = "com.apple.CoreSimulator.SimRuntime.tvOS-18-1";
const PHONE: &str = "com.apple.CoreSimulator.SimDeviceType.iPhone-16";
const TABLET: &str = "com.apple.CoreSimulator.SimDeviceType.iPad-mini-A17-Pro";
const SOURCE: &str = include_str!("../../tests/fixtures/studio_ios.json");

struct Fixture {
    root: PathBuf,
    developer: PathBuf,
    provider: IosStudioProvider,
}

impl Fixture {
    fn new() -> Self {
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
        fs::create_dir_all(&developer).unwrap();
        fs::write(
            root.join("selected"),
            xcode_app.as_os_str().as_encoded_bytes(),
        )
        .unwrap();
        let provider = IosStudioProvider {
            yozumi: YozumiBackend::from_config(Some(tool.clone().into()))
                .unwrap()
                .unwrap(),
            xcode: Xcode {
                xcode_select: tool.clone(),
                xcrun: tool,
                override_dir: None,
                pinned_dir: OnceLock::new(),
                read_timeout: Duration::from_secs(4),
                action_timeout: Duration::from_secs(4),
            },
            mutation: Mutex::new(()),
        };
        Self {
            root,
            developer,
            provider,
        }
    }

    fn flag(&self, name: &str) {
        fs::write(self.root.join(name), []).unwrap();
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

    fn assert_launches(&self, expected: &[Value]) {
        let calls = self.calls();
        let actual = calls
            .iter()
            .filter(|call| {
                call[0][0] == "start_device" || (call[0][0] == "simctl" && call[0][1] != "list")
            })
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
fn studio_ios_only_lists_yozumi_ios_and_opens_exact_ids() {
    let fixture = Fixture::new();
    let ios = &fixture.provider;
    let inventory = ios.inventory_with_warnings().unwrap();
    assert!(inventory.warnings.is_empty());
    let [booted, shutdown] = inventory.devices.as_slice() else {
        panic!("expected only two Yozumi iOS rows")
    };
    assert_eq!(booted.id.0, BOOTED);
    assert_eq!(booted.state, StudioDeviceState::Running);
    assert!(booted.can_start && booted.can_stop);
    assert_eq!(shutdown.id.0, SHUTDOWN);
    assert_eq!(shutdown.state, StudioDeviceState::Stopped);
    assert!(shutdown.can_start && !shutdown.can_stop);

    for unknown in [
        "Matched phone",
        "hs_123",
        "11111111-2222-3333-4444-555555555556",
    ] {
        assert!(ios.perform(&start(unknown)).is_err());
    }
    assert_eq!(
        ios.perform(&start(BOOTED)).unwrap(),
        "Opened exact simulator."
    );
    assert_eq!(
        ios.perform(&start(SHUTDOWN)).unwrap(),
        "Opened exact simulator."
    );
    fixture.flag("wrong-ack");
    assert!(matches!(
        ios.perform(&start(BOOTED)),
        Err(LauncherError::Protocol(_))
    ));
    fixture.flag("booting");
    assert!(ios.perform(&start(BOOTED)).is_err());
    assert_eq!(ios.inventory().unwrap()[0].state, StudioDeviceState::Busy);
    fixture.assert_launches(&[
        json!(["start_device", {"id": BOOTED}]),
        json!(["start_device", {"id": SHUTDOWN}]),
        json!(["start_device", {"id": BOOTED}]),
    ]);
}

#[test]
fn studio_ios_preserves_partial_rows_and_warning_context() {
    let fixture = Fixture::new();
    fixture.flag("partial");
    fixture.flag("list-error");
    let ios = &fixture.provider;
    let inventory = ios.inventory_with_warnings().unwrap();
    assert_eq!(inventory.devices.len(), 2);
    assert!(
        inventory
            .devices
            .iter()
            .all(|row| row.can_start && !row.can_stop)
    );
    assert_eq!(inventory.warnings[0], "partial Yozumi inventory");
    assert!(inventory.warnings[1].starts_with("Xcode Stop unavailable:"));
    assert!(
        matches!(ios.inventory(), Err(LauncherError::Provider(w)) if w.contains("partial Yozumi inventory"))
    );
    assert!(ios.catalog().is_err());
    assert!(ios.perform(&stop(BOOTED)).is_err());
    assert!(ios.perform(&start(BOOTED)).is_ok());
    fixture.assert_launches(&[json!(["start_device", {"id": BOOTED}])]);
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
    fixture.change_inventory(|snapshot| {
        snapshot["runtimes"][0]["supportedDeviceTypes"][0]["identifier"] = json!(TABLET);
    });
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
        "11111111-2222-3333-4444-555555555556",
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
        assert!(!ios.inventory().unwrap()[0].can_stop);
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
    fixture.change_inventory(|snapshot| snapshot["runtimes"][0]["version"] = json!("18.1.1"));
    assert!(ios.perform(&stop(BOOTED)).is_err(), "different iOS version");
    fixture.assert_launches(&[]);
    fixture.change_inventory(|_| {});

    assert!(
        ios.perform(&stop(BOOTED))
            .unwrap()
            .contains("shutdown requested")
    );
    fixture.assert_launches(&[json!(["simctl", "shutdown", BOOTED])]);
    let calls = fixture.calls();
    let final_calls = &calls[calls.len() - 3..];
    assert_eq!(final_calls[0][0], json!(["list_devices", {}]));
    assert_eq!(final_calls[1][0], json!(["simctl", "list", "-j"]));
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

    fs::remove_file(fixture.root.join("stalled.pid")).unwrap();
    fixture
        .provider
        .yozumi
        .set_fixture_timeouts(Duration::from_secs(2));
    fixture.flag("initialize-timeout");
    assert_eq!(
        fixture.provider.perform(&start(BOOTED)),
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
            "start-timeout",
            start(BOOTED),
            "iOS Start/Open",
            json!(["start_device", {"id": BOOTED}]),
        ),
    ] {
        let mut fixture = Fixture::new();
        fixture.provider.xcode.action_timeout = Duration::from_secs(2);
        fixture
            .provider
            .yozumi
            .set_fixture_timeouts(Duration::from_secs(2));
        fixture.flag(flag);
        let error = fixture.provider.perform(&action).unwrap_err();
        assert_eq!(error, LauncherError::ActionTimeout(expected));
        assert!(error.to_string().contains("outcome is unknown"));
        fixture.assert_stalled_child_reaped();
        fixture.assert_launches(&[command]);
    }
}
