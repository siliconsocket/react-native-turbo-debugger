use super::*;
use crate::studio::Profile;
use serde_json::Value;
use std::io::{ErrorKind, Read};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt, symlink};
use std::sync::atomic::AtomicUsize;

pub(crate) const IMAGE: &str = "system-images;android-35;google_apis;arm64-v8a";
pub(crate) const DOWNLOADABLE: &str = "system-images;android-36;google_apis_playstore;arm64-v8a";
static NEXT: AtomicUsize = AtomicUsize::new(0);

pub(crate) struct Fixture {
    home: PathBuf,
    avds: PathBuf,
    sdk: PathBuf,
    studio: StudioAndroid,
}

impl Fixture {
    pub(crate) fn new() -> Self {
        let home = env::temp_dir().canonicalize().unwrap().join(format!(
            "rntd-studio-android-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir(&home).unwrap();
        let avds = home.join("separate studio avds");
        let sdk = home.join("local studio SDK");
        fs::create_dir_all(avds.join("running")).unwrap();
        for path in [
            "emulator/emulator",
            "platform-tools/adb",
            "cmdline-tools/12.0/bin/avdmanager",
            "cmdline-tools/12.0/bin/sdkmanager",
            "cmdline-tools/9.0/bin/sdkmanager",
            "lsof",
        ] {
            let file = sdk.join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(
                &file,
                include_bytes!("../../tests/fixtures/studio_android.sh"),
            )
            .unwrap();
            fs::set_permissions(&file, fs::Permissions::from_mode(0o700)).unwrap();
        }
        fs::write(
            sdk.join("cmdline-tools/9.0/bin/sdkmanager"),
            "#!/bin/sh\nexit 2\n",
        )
        .unwrap();
        let studio = Self::fixture_provider(&home, &avds, &sdk);
        Self {
            home,
            avds,
            sdk,
            studio,
        }
    }

    fn fixture_provider(home: &Path, avds: &Path, sdk: &Path) -> StudioAndroid {
        let mut studio =
            StudioAndroid::from_context(sdk.join("emulator/emulator"), |key| match key {
                "HOME" => Some(home.into()),
                "ANDROID_AVD_HOME" => Some(avds.into()),
                _ => None,
            })
            .unwrap();
        studio.lsof = Some(sdk.join("lsof"));
        // Only this fixture's registration directory is read.
        studio.registrations = vec![avds.join("running")];
        studio
    }

    pub(crate) fn connected_provider(&self) -> StudioAndroid {
        Self::fixture_provider(&self.home, &self.avds, &self.sdk)
    }

    pub(crate) fn seed_running(&self) {
        let data = self.add_avd(&self.avds, "Pixel_Test");
        self.register(&self.avds.join("running"), "Pixel_Test", &data, 5554);
    }

    pub(crate) fn expected_create_path(&self) -> PathBuf {
        self.avds.join("New_Pixel.avd")
    }

    pub(crate) fn expected_sdk_arg(&self) -> String {
        format!("--sdk_root={}", self.sdk.display())
    }

    fn add_avd(&self, root: &Path, name: &str) -> PathBuf {
        let data = root.join(format!("{name}.avd"));
        fs::create_dir_all(&data).unwrap();
        fs::write(
            root.join(format!("{name}.ini")),
            format!("path={}\ntarget=android-35\n", data.display()),
        )
        .unwrap();
        fs::write(
            data.join("config.ini"),
            format!(
                "AvdId={name}\nhw.device.name=pixel_8\nabi.type=arm64-v8a\ntag.display=Google APIs\nimage.sysdir.1=system-images/android-35/google_apis/arm64-v8a/\n",
            ),
        ).unwrap();
        data
    }

    fn register(&self, registry: &Path, id: &str, data: &Path, port: u16) {
        let pid = std::process::id();
        fs::create_dir_all(registry).unwrap();
        fs::write(registry.join(format!("pid_{pid}.ini")), format!(
            "avd.id={id}\navd.name=Not The ID\navd.dir={}\nport.serial={port}\ngrpc.token=fixture-only\n",
            data.display(),
        )).unwrap();
        fs::write(self.home.join("console_pid"), pid.to_string()).unwrap();
    }

    pub(crate) fn mode(&self, value: &str) {
        fs::write(self.home.join("mode"), value).unwrap();
    }

    pub(crate) fn calls(&self) -> Vec<Value> {
        fs::read_to_string(self.home.join("calls.tsv"))
            .unwrap_or_default()
            .lines()
            .map(|line| {
                let mut fields = line.split('\t');
                let tool = fields.next().unwrap();
                let avds = fields.next().unwrap();
                let sdk = fields.next().unwrap();
                let mutating = fields.next().unwrap() == "yes";
                let input = fields.next().unwrap();
                serde_json::json!({
                    "tool": tool, "avds": avds, "sdk": sdk,
                    "stdin": mutating.then_some(input), "args": fields.collect::<Vec<_>>(),
                })
            })
            .collect()
    }

    fn calls_for(&self, tool: &str) -> Vec<Value> {
        self.calls()
            .into_iter()
            .filter(|call| call["tool"] == tool)
            .collect()
    }

    fn profile_output(&self, timeout: Duration) -> Result<String, LauncherError> {
        let tool = self.studio.require_tool("avdmanager").unwrap();
        commands::list_device_output(self.studio.command(&tool), Instant::now() + timeout)
    }

    fn mutations(&self) -> Vec<Value> {
        self.calls()
            .into_iter()
            .filter(|call| !call["stdin"].is_null())
            .collect()
    }

    fn create_action(image: &str, profile: &str, name: &str) -> StudioAction {
        StudioAction::Create {
            image: image.into(),
            profile: profile.into(),
            name: name.into(),
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if std::thread::panicking() {
            if let Ok(calls) = fs::read_to_string(self.home.join("calls.tsv")) {
                eprintln!("Recorded fake Android SDK calls:\n{calls}");
            } else {
                eprintln!("No fake Android SDK entry point reached its recorder");
            }
        }
        let _ = fs::remove_dir_all(&self.home);
    }
}

#[test]
fn inventory_details_and_start_use_the_configured_avd_home() {
    let f = Fixture::new();
    f.add_avd(&f.avds, "Pixel_Test");
    f.mode("hold");
    let device = f.studio.inventory().unwrap().pop().unwrap();
    assert_eq!(device.platform, Platform::Android);
    assert_eq!(device.name, "Pixel_Test");
    assert_eq!(device.system, "Android API 35");
    assert_eq!(device.detail, "pixel_8 · Google APIs · arm64-v8a");
    assert_eq!(device.state, StudioDeviceState::Stopped);
    assert!(device.can_start);
    assert!(!device.can_stop);
    assert_eq!(
        f.studio
            .perform(&StudioAction::Start(device.id.clone()))
            .unwrap(),
        ANDROID_LAUNCH_MESSAGE,
    );
    assert!(f.studio.perform(&StudioAction::Start(device.id)).is_err());
    assert_eq!(
        f.studio.inventory().unwrap()[0].state,
        StudioDeviceState::Busy
    );
    let starts = f.mutations();
    assert_eq!(starts.len(), 1);
    assert_eq!(starts[0]["tool"], "emulator");
    assert_eq!(starts[0]["args"], serde_json::json!(["-avd", "Pixel_Test"]));
    assert_eq!(starts[0]["avds"], f.avds.to_str().unwrap());
}

#[test]
fn rejects_stale_device_identity_and_duplicate_or_invalid_inventory() {
    let f = Fixture::new();
    let avd = f.add_avd(&f.avds, "Pixel_Test");
    let old_id = f.studio.inventory().unwrap()[0].id.clone();
    fs::rename(avd, f.avds.join("retired")).unwrap();
    fs::rename(f.avds.join("Pixel_Test.ini"), f.avds.join("retired-index")).unwrap();
    f.add_avd(&f.avds, "Pixel_Test");
    assert!(
        f.studio
            .perform(&StudioAction::Start(old_id.clone()))
            .is_err()
    );
    assert!(f.studio.perform(&StudioAction::Stop(old_id)).is_err());
    let fallback = f.home.join(".android/avd");
    f.add_avd(&fallback, "Pixel_Test");
    assert!(matches!(
        f.studio.inventory(),
        Err(LauncherError::Protocol(_))
    ));
    for mode in ["duplicate", "bad-name"] {
        f.mode(mode);
        assert!(matches!(
            f.studio.inventory(),
            Err(LauncherError::Protocol(_))
        ));
    }
    assert!(f.mutations().is_empty());
}

#[test]
fn only_a_unique_scoped_registration_and_listener_enable_stop() {
    let f = Fixture::new();
    let data = f.add_avd(&f.avds, "Pixel_Test");
    f.register(&f.avds.join("running"), "Pixel_Test", &data, 5554);
    let device = f.studio.inventory().unwrap().pop().unwrap();
    assert_eq!(device.state, StudioDeviceState::Running);
    assert!(device.can_stop);
    assert!(!device.can_start);
    assert!(
        f.studio
            .perform(&StudioAction::Start(device.id.clone()))
            .is_err()
    );
    assert!(f.studio.perform(&StudioAction::Stop(device.id)).is_ok());
    let calls = f.calls_for("adb");
    assert_eq!(calls.len(), 3); // inventory probe, fresh probe, Stop
    for call in &calls[..2] {
        assert_eq!(
            call["args"],
            serde_json::json!(["-s", "emulator-5554", "emu", "avd", "name"])
        );
    }
    assert_eq!(
        calls[2]["args"],
        serde_json::json!(["-s", "emulator-5554", "emu", "kill"])
    );
    assert_eq!(calls[2]["stdin"], "");
    let proof = f.calls_for("lsof");
    assert_eq!(proof.len(), 3);
    assert_eq!(
        proof[2]["args"],
        serde_json::json!(["-nP", "-a", "-iTCP:5554", "-sTCP:LISTEN", "-Fp"])
    );
}

#[test]
fn adb_stderr_contamination_invalidates_console_identity() {
    let f = Fixture::new();
    f.seed_running();
    f.mode("adb-stderr");
    let device = f.studio.inventory().unwrap().pop().unwrap();
    assert_eq!(device.state, StudioDeviceState::Unknown);
    assert!(!device.can_stop);
    assert_eq!(
        f.studio.perform(&StudioAction::Stop(device.id)),
        Err(LauncherError::Provider(
            "The Android console did not confirm the exact AVD ID".into()
        ))
    );
    let calls = f.calls_for("adb");
    assert_eq!(calls.len(), 2);
    for call in calls {
        assert_eq!(
            call["args"],
            serde_json::json!(["-s", "emulator-5554", "emu", "avd", "name"])
        );
    }
    assert!(f.mutations().is_empty());
}

#[test]
fn stop_refuses_same_name_in_another_root_even_if_the_index_points_outside() {
    let f = Fixture::new();
    let data = f.add_avd(&f.avds, "Pixel_Test");
    let foreign = f.add_avd(&f.home.join("unrelated avds"), "Pixel_Test");
    f.register(&f.avds.join("running"), "Pixel_Test", &foreign, 5554);
    let device = f.studio.inventory().unwrap().pop().unwrap();
    assert_eq!(device.state, StudioDeviceState::Unknown);
    assert!(!device.can_stop);
    assert!(f.studio.perform(&StudioAction::Stop(device.id)).is_err());
    fs::write(
        f.avds.join("Pixel_Test.ini"),
        format!("path={}\n", foreign.display()),
    )
    .unwrap();
    fs::remove_dir_all(data).unwrap();
    let device = f.studio.inventory().unwrap().pop().unwrap();
    assert!(!device.can_stop);
    assert!(f.studio.perform(&StudioAction::Stop(device.id)).is_err());
    assert!(f.calls_for("adb").is_empty());
    assert!(f.mutations().is_empty());
}

#[test]
fn stop_refuses_ambiguity_or_a_target_that_changes_during_revalidation() {
    let mut f = Fixture::new();
    let data = f.add_avd(&f.avds, "Pixel_Test");
    let dir = f.avds.join("running");
    f.register(&dir, "Pixel_Test", &data, 5554);
    let id = f.studio.inventory().unwrap()[0].id.clone();
    let second = f.home.join("other registrations");
    f.studio.registrations.push(second.clone());
    f.register(&second, "Pixel_Test", &data, 5556);
    assert!(f.studio.perform(&StudioAction::Stop(id.clone())).is_err());
    f.register(&second, "Unrelated", &f.home, 5554);
    assert!(f.studio.perform(&StudioAction::Stop(id.clone())).is_err());
    fs::remove_dir_all(second).unwrap();
    for mode in ["duplicate-listener", "foreign-console", "rebind"] {
        f.mode(mode);
        assert!(
            f.studio.perform(&StudioAction::Stop(id.clone())).is_err(),
            "{mode}"
        );
    }
    assert!(f.mutations().is_empty());
    f.register(&dir, "Pixel_Test", &data, 5554);
    f.mode("kill-ko");
    assert!(f.studio.perform(&StudioAction::Stop(id)).is_err());
    assert_eq!(f.mutations().len(), 1); // actual console refusal, not a success
}

#[test]
fn catalog_preserves_exact_sdk_ids_and_distinguishes_installed_from_available() {
    let f = Fixture::new();
    let catalog = f.studio.catalog().unwrap();
    assert_eq!(catalog.len(), 2);
    let installed = &catalog[0];
    assert!(installed.installed);
    assert!(!installed.can_download);
    assert_eq!(installed.id, IMAGE);
    assert_eq!(installed.detail, "API 35 · google_apis · arm64-v8a");
    assert_eq!(
        installed.profiles,
        [
            Profile {
                id: "pixel_8".into(),
                name: "Pixel 8".into()
            },
            Profile {
                id: "Nexus 10".into(),
                name: "Nexus 10".into()
            },
        ]
    );
    assert_eq!(catalog[1].id, DOWNLOADABLE);
    assert!(catalog[1].can_download && !catalog[1].installed);
    assert_eq!(
        f.calls_for("sdkmanager")[0]["args"],
        serde_json::json!([format!("--sdk_root={}", f.sdk.display()), "--list",])
    );
    f.mode("bad-catalog");
    assert_eq!(
        f.studio.catalog().unwrap_err(),
        LauncherError::Provider("Android SDK could not read its package catalog".into())
    );
    f.mode("ambiguous-image");
    assert!(f.studio.catalog().is_err());
    assert!(f.mutations().is_empty());
}

#[test]
fn catalog_and_create_require_valid_profile_stdout_and_successful_exit() {
    for (mode, expected_error) in [
        (
            "profile-stdout-diagnostic",
            Some(LauncherError::Protocol(
                "Malformed or ambiguous Android hardware profiles".into(),
            )),
        ),
        (
            "profile-list-failed",
            Some(LauncherError::Provider(
                "Android hardware profile listing failed".into(),
            )),
        ),
        ("profile-stderr-diagnostic", None),
    ] {
        let f = Fixture::new();
        f.mode(mode);
        let expected_calls = if expected_error.is_none() { 3 } else { 2 };
        let target = f.expected_create_path();
        let index = f.avds.join("New_Pixel.ini");
        let catalog = f.studio.catalog();
        let create = f
            .studio
            .perform(&Fixture::create_action(IMAGE, "Nexus 10", "New_Pixel"));
        if let Some(expected) = expected_error {
            assert_eq!(catalog.unwrap_err(), expected, "{mode}");
            assert_eq!(create.unwrap_err(), expected, "{mode}");
            assert!(!target.exists() && !index.exists(), "{mode}");
            assert!(f.mutations().is_empty(), "{mode}");
        } else {
            let catalog = catalog.expect(mode);
            let installed = catalog.iter().find(|row| row.id == IMAGE).unwrap();
            assert!(installed.installed);
            assert_eq!(
                installed
                    .profiles
                    .iter()
                    .map(|p| p.id.as_str())
                    .collect::<Vec<_>>(),
                ["pixel_8", "Nexus 10"]
            );
            assert!(create.is_ok(), "{mode}: {create:?}");
            assert_eq!(
                fs::read_to_string(&index).unwrap(),
                format!("path={}\n", target.display())
            );
            assert_eq!(
                fs::read_to_string(target.join("config.ini")).unwrap(),
                "image.sysdir.1=system-images/android-35/google_apis/arm64-v8a/\n"
            );
            let calls = f.mutations();
            assert_eq!(calls.len(), 1);
            assert_eq!(calls[0]["tool"], "avdmanager");
            assert_eq!(calls[0]["avds"], f.avds.to_str().unwrap());
            assert_eq!(calls[0]["stdin"], "");
            assert_eq!(
                calls[0]["args"],
                serde_json::json!([
                    "create",
                    "avd",
                    "--name",
                    "New_Pixel",
                    "--package",
                    IMAGE,
                    "--device",
                    "Nexus 10",
                    "--path",
                    target.to_str().unwrap(),
                ])
            );
        }
        let calls = f.calls_for("avdmanager");
        assert_eq!(calls.len(), expected_calls);
        for call in &calls[..2] {
            assert_eq!(call["args"], serde_json::json!(["list", "device"]));
            assert!(call["stdin"].is_null());
        }
    }
}

#[test]
fn create_uses_an_installed_package_and_exact_profile_without_overwrite() {
    let f = Fixture::new();
    let create = Fixture::create_action(IMAGE, "Nexus 10", "New_Pixel");
    f.mode("profile-removed");
    assert!(f.studio.perform(&create).is_err());
    f.mode("");
    for bad in [
        Fixture::create_action(IMAGE, "1", "New_Pixel"),
        Fixture::create_action(IMAGE, "Nexus 10", "../New_Pixel"),
        Fixture::create_action(DOWNLOADABLE, "Nexus 10", "New_Pixel"),
    ] {
        assert!(f.studio.perform(&bad).is_err());
    }
    // A broken symlink and an orphaned directory are absent from normal
    // emulator inventories but still must never be overwritten.
    let target = f.avds.join("New_Pixel.avd");
    symlink(f.home.join("absent"), &target).unwrap();
    assert!(f.studio.perform(&create).is_err());
    fs::remove_file(&target).unwrap();
    fs::create_dir(&target).unwrap();
    assert!(f.studio.perform(&create).is_err());
    fs::remove_dir(&target).unwrap();
    assert!(f.mutations().is_empty());

    f.mode("false-create");
    assert!(f.studio.perform(&create).is_err());
    f.mode("");
    assert!(f.studio.perform(&create).is_ok());
    assert_eq!(f.studio.inventory().unwrap()[0].name, "New_Pixel");
    assert!(f.studio.perform(&create).is_err());
    let creates = f.mutations();
    assert_eq!(creates.len(), 2);
    assert_eq!(
        creates[1]["args"],
        serde_json::json!([
            "create",
            "avd",
            "--name",
            "New_Pixel",
            "--package",
            IMAGE,
            "--device",
            "Nexus 10",
            "--path",
            target.to_str().unwrap(),
        ])
    );
    assert_eq!(creates[1]["avds"], f.avds.to_str().unwrap());
    assert_eq!(creates[1]["stdin"], "");
}

#[test]
fn installed_images_only_offer_and_accept_profiles_of_the_same_family() {
    let f = Fixture::new();
    f.mode("family-images");
    let tv_image = "system-images;android-35;google-tv;arm64-v8a";
    let catalog = f.studio.catalog().unwrap();
    let tv = catalog.iter().find(|row| row.id == tv_image).unwrap();
    assert_eq!(
        tv.profiles
            .iter()
            .map(|p| p.id.as_str())
            .collect::<Vec<_>>(),
        ["tv_1080p"]
    );
    for (image, mismatched) in [(tv_image, "pixel_8"), (IMAGE, "tv_1080p")] {
        assert!(
            f.studio
                .perform(&Fixture::create_action(image, mismatched, "New_Pixel"))
                .is_err()
        );
    }
    assert!(f.mutations().is_empty());
}

#[test]
fn create_requires_a_unique_absolute_avd_home() {
    let f = Fixture::new();
    let emulator = f.sdk.join("emulator/emulator");
    assert!(matches!(
        StudioAndroid::from_context(emulator.clone(), |_| Some("relative".into())),
        Err(LauncherError::InvalidConfiguration(_)),
    ));
    fs::create_dir_all(f.home.join(".android/avd")).unwrap();
    let ambiguous = StudioAndroid::from_context(emulator, |key| match key {
        "HOME" => Some(f.home.clone().into()),
        "ANDROID_EMULATOR_HOME" => Some(f.home.join("alternate").into()),
        _ => None,
    })
    .unwrap();
    fs::create_dir_all(f.home.join("alternate/avd")).unwrap();
    assert!(ambiguous.create_root().is_err());
    assert_eq!(f.studio.create_root().unwrap(), f.avds);
}

#[test]
fn download_revalidates_availability_and_does_not_accept_a_license() {
    let f = Fixture::new();
    for invalid in [
        IMAGE,
        "--licenses",
        "tools",
        "system-images;android-17;google_apis;arm64-v8a",
    ] {
        assert!(
            f.studio
                .perform(&StudioAction::Download(invalid.into()))
                .is_err()
        );
    }
    assert!(f.mutations().is_empty());
    let download = StudioAction::Download(DOWNLOADABLE.into());
    f.mode("license");
    let error = f.studio.perform(&download).unwrap_err().to_string();
    assert!(error.contains("license separately"));
    assert!(!f.home.join("downloaded").exists());
    f.mode("");
    assert!(f.studio.perform(&download).is_ok());
    assert!(f.studio.perform(&download).is_err());
    let installs = f.mutations();
    assert_eq!(installs.len(), 2);
    for install in installs {
        assert_eq!(
            install["args"],
            serde_json::json!([
                format!("--sdk_root={}", f.sdk.display()),
                "--install",
                DOWNLOADABLE,
            ])
        );
        assert_eq!(install["stdin"], "");
    }
}

#[test]
fn bounded_tools_reap_timeouts_and_reject_excess_output() {
    let f = Fixture::new();
    let fake = f.studio.lsof.as_deref().unwrap();
    let mut stalled = f.studio.command(fake);
    stalled.arg("record-and-stall");
    assert_eq!(
        commands::output(
            stalled,
            Instant::now() + Duration::from_secs(8),
            "fixture failed"
        ),
        Err(LauncherError::Timeout),
    );
    let pid = fs::read_to_string(f.home.join("stall_pid"))
        .unwrap()
        .trim()
        .parse::<libc::pid_t>()
        .unwrap();
    assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
    assert_eq!(
        std::io::Error::last_os_error().raw_os_error(),
        Some(libc::ESRCH)
    );
    let mut overflow = f.studio.command(fake);
    overflow.arg("overflow");
    assert!(matches!(
        commands::output(
            overflow,
            Instant::now() + Duration::from_secs(2),
            "fixture failed"
        ),
        Err(LauncherError::Protocol(_)),
    ));
}

#[test]
fn split_profile_output_enforces_one_cap_across_both_pipes() {
    let f = Fixture::new();
    f.mode("profile-cap");
    let stdout = f.profile_output(Duration::from_secs(5)).unwrap();
    assert_eq!(stdout.len(), 1024 * 1024);
    assert!(stdout.bytes().all(|b| b == 0));

    f.mode("profile-over-cap");
    assert_eq!(
        f.profile_output(Duration::from_secs(5)),
        Err(LauncherError::Protocol(
            "Android SDK output too large".into()
        ))
    );
}

#[test]
fn split_profile_output_times_out_after_stdout_eof_and_kills_the_group() {
    let f = Fixture::new();
    let witness_path = f.home.join("profile_stderr_witness");
    assert!(
        Command::new("/usr/bin/mkfifo")
            .arg(&witness_path)
            .status()
            .unwrap()
            .success()
    );
    let mut witness = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&witness_path)
        .unwrap();
    f.mode("profile-stderr-held");
    // Allow fixture startup under concurrent SDK tests, but return well before
    // the stderr holder could close its descriptors on its own.
    let started = Instant::now();
    assert_eq!(
        f.profile_output(Duration::from_secs(8)),
        Err(LauncherError::Timeout),
    );
    assert!(started.elapsed() < Duration::from_secs(20));
    let leader = fs::read_to_string(f.home.join("profile_leader_pid"))
        .unwrap()
        .trim()
        .parse::<libc::pid_t>()
        .unwrap();
    // SAFETY: signal 0 probes only the recorded fixture leader.
    assert_eq!(unsafe { libc::kill(leader, 0) }, -1);
    assert_eq!(
        std::io::Error::last_os_error().raw_os_error(),
        Some(libc::ESRCH)
    );

    // The descendant marked the FIFO and held it open along with stderr.
    // EOF proves cleanup closed its descriptors, even if it is still a zombie.
    let mut marker = [0];
    witness.read_exact(&mut marker).unwrap();
    assert_eq!(marker, [b'x']);
    let cleanup_deadline = Instant::now() + Duration::from_secs(1);
    loop {
        match witness.read(&mut marker) {
            Ok(0) => break,
            Err(e) if e.kind() == ErrorKind::WouldBlock && Instant::now() < cleanup_deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            result => panic!("descendant's witness did not reach EOF: {result:?}"),
        }
    }
}

#[test]
fn lsof_records_require_one_process_and_at_least_one_descriptor() {
    assert!(avds::listener_is_unique("p100\nf3\n", 100));
    assert!(avds::listener_is_unique("p100\nf3\nf4\n", 100));
    for other in [
        "p100\n",
        "p100\nf3\np200\nf4\n",
        "p101\nf3\n",
        "p100\nfCWD\n",
    ] {
        assert!(!avds::listener_is_unique(other, 100));
    }
}
