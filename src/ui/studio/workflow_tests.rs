//! Exercise the embedded GPUI workspace through its controls, with the real
//! provider adapters pointed exclusively at subprocess recorders.
use super::{Draft, Resource, Target};
use crate::{
    launcher::DeviceId,
    studio::{StudioAction, StudioDeviceState, StudioProviders},
    studio_android::tests::{DOWNLOADABLE, Fixture as AndroidFixture, IMAGE},
    studio_ios::tests::{BOOTED, Fixture as IosFixture, IOS, SHUTDOWN, TABLET},
    ui::Debugger,
};
use gpui::{App, AppContext, Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use gpui_component::{Root, Theme, ThemeMode};
use serde_json::json;
use std::sync::Arc;

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let bounds = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing {selector}"));
    cx.simulate_mouse_move(bounds.center(), None, Modifiers::none());
    cx.simulate_click(bounds.center(), Modifiers::none());
    cx.run_until_parked();
}

fn inspect<R>(
    view: &Entity<Debugger>,
    cx: &mut VisualTestContext,
    f: impl FnOnce(&Debugger, &App) -> R,
) -> R {
    cx.update(|_, cx| f(view.read(cx), cx))
}

fn target(view: &Entity<Debugger>, cx: &mut VisualTestContext, expected: Resource) {
    inspect(view, cx, |s, _| {
        assert!(s.devices_view);
        assert_eq!(s.studio.resource(), expected);
        assert!(s.studio.reads.is_empty());
        assert!(s.studio.pending.is_none());
    });
}

fn create_selection(cx: &mut VisualTestContext, platform: Target) {
    click(cx, "studio-images");
    click(
        cx,
        match platform {
            Target::Android => "studio-create-image-system-images;android-35;google_apis;arm64-v8a",
            Target::Ios => "studio-create-image-com.apple.CoreSimulator.SimRuntime.iOS-18-1",
        },
    );
    click(cx, "studio-profiles");
    click(
        cx,
        match platform {
            Target::Android => "studio-create-profile-Nexus 10",
            Target::Ios => "studio-create-profile-com.apple.CoreSimulator.SimDeviceType.iPhone-16",
        },
    );
}

fn create_reset(view: &Entity<Debugger>, cx: &mut VisualTestContext, platform: Target) {
    inspect(view, cx, |s, cx| {
        let Some(Draft::Create(draft)) = &s.studio.dialog else {
            panic!("expected create dialog");
        };
        assert_eq!(draft.target, platform);
        assert!(draft.image.is_none() && draft.profile.is_none() && draft.options.is_none());
        assert!(s.studio.name.read(cx).value().is_empty());
        assert!(s.studio.dialog_error.is_none());
    });
}

fn inventory_contains(view: &Entity<Debugger>, cx: &mut VisualTestContext, name: &str) {
    inspect(view, cx, |s, _| {
        let resource = s.studio.resource();
        let rows = s
            .studio
            .library(resource.target())
            .devices
            .as_ref()
            .unwrap()
            .as_ref()
            .unwrap();
        assert!(rows.devices.iter().any(|row| row.name == name));
    });
}

fn open_workspace(
    cx: &mut TestAppContext,
    providers: StudioProviders,
) -> (Entity<Debugger>, &mut VisualTestContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        Theme::change(ThemeMode::Dark, None, cx);
    });
    let mut debugger = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| Debugger::with_session(window, cx, providers, false, "", false));
        debugger = Some(view.clone());
        Root::new(view, window, cx)
    });
    cx.simulate_resize(size(px(1440.), px(900.)));
    cx.run_until_parked();
    (debugger.unwrap(), cx)
}

#[gpui::test]
fn ios_has_no_per_device_open_and_stale_start_does_not_launch(cx: &mut TestAppContext) {
    let ios = IosFixture::new();
    let providers = StudioProviders::new(
        Err(crate::launcher::LauncherError::Unconfigured),
        Ok(Arc::new(ios.connected_provider())),
    );
    let (view, cx) = open_workspace(cx, providers);
    click(cx, "devices");
    click(cx, "studio-tab-iOS");
    target(&view, cx, Resource::Devices(Target::Ios));
    assert!(cx.debug_bounds("studio-ios-manual-open").is_some());
    assert!(cx.debug_bounds("studio-iOS-open-row-0").is_none());
    assert!(cx.debug_bounds("studio-iOS-start-row-0").is_none());
    assert!(cx.debug_bounds("studio-iOS-stop-row-0").is_some());
    inspect(&view, cx, |s, _| {
        assert!(
            !s.studio
                .can_act(Target::Ios, &StudioAction::Open(DeviceId(BOOTED.into())))
        );
    });
    let device_state = |s: &Debugger, _: &App| {
        s.studio
            .ios
            .devices
            .as_ref()
            .unwrap()
            .as_ref()
            .unwrap()
            .devices
            .iter()
            .find(|row| row.id.0 == SHUTDOWN)
            .unwrap()
            .state
    };
    assert_eq!(inspect(&view, cx, device_state), StudioDeviceState::Stopped);
    ios.mark_stopped_simulator_booted(); // Change the provider after the row renders.
    click(cx, "studio-iOS-start-row-1");

    ios.assert_launches(&[]);
    target(&view, cx, Resource::Devices(Target::Ios));
    inspect(&view, cx, |s, _| {
        assert!(matches!(&s.studio.message, Some(Err(s)) if s.contains("not stopped")));
        // GPUI 0.2.2 retains debug bounds for controls from earlier frames.
        assert!(
            !s.studio
                .can_act(Target::Ios, &StudioAction::Start(DeviceId(SHUTDOWN.into())))
        );
    });
    assert_eq!(inspect(&view, cx, device_state), StudioDeviceState::Running);
    assert!(cx.debug_bounds("studio-iOS-stop-row-1").is_some());
    assert!(cx.debug_bounds("studio-iOS-open-row-1").is_none());
}

#[gpui::test]
fn ios_create_refreshes_catalogs_without_usable_choices(cx: &mut TestAppContext) {
    const NAME: &str = "QA tablet";
    let ios = IosFixture::new();
    ios.flag("record-state");
    let providers = StudioProviders::new(
        Err(crate::launcher::LauncherError::Unconfigured),
        Ok(Arc::new(ios.connected_provider())),
    );
    let (view, cx) = open_workspace(cx, providers);
    let assert_draft = |cx: &mut VisualTestContext, image: Option<&str>| {
        inspect(&view, cx, |s, cx| {
            assert!(s.studio.reads.is_empty() && s.studio.pending.is_none());
            let Some(Draft::Create(draft)) = &s.studio.dialog else {
                panic!("expected to stay in the create dialog");
            };
            assert_eq!(draft.target, Target::Ios);
            assert_eq!(draft.image.as_deref(), image);
            assert!(draft.profile.is_none() && draft.options.is_none());
            assert_eq!(s.studio.name.read(cx).value().as_str(), NAME);
        });
    };
    let assert_create_blocked = |cx: &mut VisualTestContext, image| {
        let lists = ios.list_call_count();
        click(cx, "studio-dialog-submit");
        assert_draft(cx, image);
        assert_eq!(ios.list_call_count(), lists);
        ios.assert_launches(&[]);
    };
    let refresh_catalog = |cx: &mut VisualTestContext| {
        let lists = ios.list_call_count();
        click(cx, "studio-create-refresh-catalog");
        assert_eq!(ios.list_call_count(), lists + 1);
        ios.assert_launches(&[]);
    };

    click(cx, "devices");
    click(cx, "studio-tab-iOS");
    click(cx, "studio-create");
    create_selection(cx, Target::Ios);
    cx.simulate_input(NAME);
    ios.remove_ios_models(); // The selected model disappears before execution.
    click(cx, "studio-dialog-submit");
    assert_draft(cx, None);
    inspect(&view, cx, |s, _| {
        assert!(s.studio.dialog_error.is_some());
        let catalog = s.studio.ios.catalog.as_ref().unwrap().as_ref().unwrap();
        assert!(
            catalog
                .iter()
                .any(|item| item.id == IOS && item.installed && item.profiles.is_empty())
        );
        assert!(
            catalog
                .iter()
                .all(|item| !item.installed || item.profiles.is_empty())
        );
    });
    assert_create_blocked(cx, None);

    ios.clear_runtimes();
    refresh_catalog(cx);
    inspect(&view, cx, |s, _| {
        assert!(matches!(&s.studio.ios.catalog, Some(Ok(items)) if items.is_empty()));
    });
    assert_create_blocked(cx, None);

    ios.replace_phone_with_tablet();
    refresh_catalog(cx);
    inspect(&view, cx, |s, _| {
        let catalog = s.studio.ios.catalog.as_ref().unwrap().as_ref().unwrap();
        let runtime = catalog.iter().find(|item| item.id == IOS).unwrap();
        assert!(runtime.installed);
        let [profile] = runtime.profiles.as_slice() else {
            panic!("expected exactly one compatible model");
        };
        assert_eq!(profile.id, TABLET);
    });
    assert_create_blocked(cx, None);
    click(cx, "studio-images");
    click(
        cx,
        "studio-create-image-com.apple.CoreSimulator.SimRuntime.iOS-18-1",
    );
    assert_create_blocked(cx, Some(IOS));
    click(cx, "studio-profiles");
    click(
        cx,
        "studio-create-profile-com.apple.CoreSimulator.SimDeviceType.iPad-mini-A17-Pro",
    );
    click(cx, "studio-dialog-submit");
    target(&view, cx, Resource::Devices(Target::Ios));
    inventory_contains(&view, cx, NAME);
    ios.assert_launches(&[json!(["simctl", "create", NAME, TABLET, IOS])]);
}

#[gpui::test]
fn embedded_devices_runs_all_four_views_and_exact_fixture_actions(cx: &mut TestAppContext) {
    let android = AndroidFixture::new();
    android.seed_running();
    android.seed_stopped();
    android.mode("record-state");
    let ios = IosFixture::new();
    ios.flag("record-state");
    let providers = StudioProviders::new(
        Ok(Arc::new(android.connected_provider())),
        Ok(Arc::new(ios.connected_provider())),
    );
    let (view, cx) = open_workspace(cx, providers);

    click(cx, "pause");
    let before = inspect(&view, cx, |s, _| {
        (s.capture.pinned, s.capture.session.events.len())
    });
    assert!(before.0.is_some());
    click(cx, "state");
    click(cx, "devices");
    target(&view, cx, Resource::Devices(Target::Android));
    inventory_contains(&view, cx, "Pixel_Test");
    assert!(cx.debug_bounds("iOS Simulator").is_none());

    cx.simulate_keystrokes("cmd-f");
    cx.simulate_input("nonmatching");
    inspect(&view, cx, |s, cx| {
        assert_eq!(s.studio.search.read(cx).value().as_str(), "nonmatching");
    });
    assert!(cx.debug_bounds("No matching devices").is_some());
    cx.simulate_keystrokes("escape");
    let call_count = android.calls().len();
    click(cx, "studio-refresh");
    assert_eq!(android.calls()[call_count]["args"], json!(["-list-avds"]));
    assert!(cx.debug_bounds("studio-Android-stop-row-0").is_none());
    assert!(cx.debug_bounds("studio-Android-start-row-0").is_none());
    click(cx, "studio-Android-start-row-1");
    inspect(&view, cx, |s, _| {
        assert!(matches!(&s.studio.message, Some(Ok(s)) if s.contains("launch requested")));
    });

    click(cx, "System images");
    target(&view, cx, Resource::Catalog(Target::Android));
    let download = "studio-Android-image-system-images;android-36;google_apis_playstore;arm64-v8a";
    click(cx, download);
    cx.simulate_keystrokes("escape");
    assert!(
        !android
            .calls()
            .iter()
            .any(|call| call["args"][1] == "--install")
    );
    click(cx, download);
    click(cx, "studio-dialog-submit");
    inspect(&view, cx, |s, _| {
        let catalog = s.studio.android.catalog.as_ref().unwrap().as_ref().unwrap();
        assert!(
            catalog
                .iter()
                .any(|row| row.id == DOWNLOADABLE && row.installed && !row.can_download)
        );
    });
    click(cx, "studio-tab-iOS");
    target(&view, cx, Resource::Catalog(Target::Ios));
    inspect(&view, cx, |s, _| {
        let catalog = s.studio.ios.catalog.as_ref().unwrap().as_ref().unwrap();
        assert!(catalog.iter().any(|row| row.id == IOS && row.installed));
        assert!(catalog.iter().all(|row| !row.can_download));
    });
    click(
        cx,
        "studio-iOS-image-com.apple.CoreSimulator.SimRuntime.iOS-18-1",
    );
    inspect(&view, cx, |s, _| {
        let Some(Draft::Create(draft)) = &s.studio.dialog else {
            panic!("expected create from catalog");
        };
        assert_eq!(draft.target, Target::Ios);
        assert_eq!(draft.image.as_deref(), Some(IOS));
        assert!(draft.profile.is_none());
    });
    click(cx, "studio-dialog-cancel");
    target(&view, cx, Resource::Catalog(Target::Ios));
    ios.assert_launches(&[]);

    click(cx, "Virtual devices");
    target(&view, cx, Resource::Devices(Target::Android));
    click(cx, "studio-tab-iOS");
    target(&view, cx, Resource::Devices(Target::Ios));
    click(cx, "studio-iOS-start-row-1");
    inspect(&view, cx, |s, _| {
        assert!(matches!(&s.studio.message, Some(Ok(s)) if s.contains("boot requested")));
    });
    assert!(cx.debug_bounds("studio-iOS-open-row-1").is_none());
    assert!(cx.debug_bounds("studio-iOS-stop-row-1").is_some());
    click(cx, "studio-iOS-stop-row-0");
    cx.simulate_keystrokes("escape");
    click(cx, "studio-iOS-stop-row-0");
    click(cx, "studio-dialog-submit");
    ios.assert_launches(&[
        json!(["simctl", "boot", SHUTDOWN]),
        json!(["simctl", "shutdown", BOOTED]),
    ]);

    click(cx, "studio-create");
    create_reset(&view, cx, Target::Ios);
    click(cx, "studio-create-Android");
    create_reset(&view, cx, Target::Android);
    create_selection(cx, Target::Android);
    cx.simulate_input("New_Pixel");
    // The profile disappears at execution time and the follow-up catalog read fails.
    android.mode("profile-removed-catalog-error");
    click(cx, "studio-dialog-submit");
    inspect(&view, cx, |s, _| {
        assert!(
            s.studio
                .dialog_error
                .as_deref()
                .unwrap()
                .contains("no longer available")
        );
        assert!(s.studio.reads.is_empty());
        assert!(matches!(s.studio.android.catalog, Some(Err(_))));
    });
    assert!(!android.calls().iter().any(|row| row["args"][0] == "create"));
    let calls = android.calls();
    click(cx, "studio-dialog-submit"); // Failed refresh must not allow a send.
    assert_eq!(android.calls(), calls);
    android.mode("profile-removed");
    click(cx, "studio-create-refresh-catalog");
    inspect(&view, cx, |s, cx| {
        let Some(Draft::Create(draft)) = &s.studio.dialog else {
            panic!("expected to stay in the create dialog");
        };
        assert_eq!(draft.target, Target::Android);
        assert_eq!(draft.image.as_deref(), Some(IMAGE));
        assert_eq!(draft.profile, None);
        assert_eq!(s.studio.name.read(cx).value().as_str(), "New_Pixel");
    });
    let calls = android.calls();
    click(cx, "studio-dialog-submit"); // Disabled; don't even ask the provider again.
    assert_eq!(android.calls(), calls);
    click(cx, "studio-profiles");
    click(cx, "studio-create-profile-pixel_8");
    inspect(&view, cx, |s, cx| {
        let Some(Draft::Create(draft)) = &s.studio.dialog else {
            panic!("expected create dialog");
        };
        assert_eq!(draft.profile.as_deref(), Some("pixel_8"));
        let (target, action) = s
            .studio
            .dialog
            .as_ref()
            .unwrap()
            .action(&s.studio.name.read(cx).value())
            .unwrap();
        assert!(s.studio.can_act(target, &action));
    });
    click(cx, "studio-create-iOS");
    create_reset(&view, cx, Target::Ios);
    click(cx, "studio-dialog-submit"); // No stale cross-platform send.
    create_selection(cx, Target::Ios);
    cx.simulate_keystrokes("cmd-z");
    inspect(&view, cx, |s, cx| {
        assert!(s.studio.name.read(cx).value().is_empty())
    });
    cx.simulate_input("QA phone");
    ios.replace_phone_with_tablet(); // The simulator model changes after selection.
    click(cx, "studio-dialog-submit");
    ios.assert_launches(&[
        json!(["simctl", "boot", SHUTDOWN]),
        json!(["simctl", "shutdown", BOOTED]),
    ]);
    inspect(&view, cx, |s, cx| {
        let Some(Draft::Create(draft)) = &s.studio.dialog else {
            panic!("expected to stay in the create dialog");
        };
        assert_eq!(draft.target, Target::Ios);
        assert_eq!(draft.image.as_deref(), Some(IOS));
        assert_eq!(draft.profile, None);
        assert_eq!(s.studio.name.read(cx).value().as_str(), "QA phone");
    });
    click(cx, "studio-profiles");
    click(
        cx,
        "studio-create-profile-com.apple.CoreSimulator.SimDeviceType.iPad-mini-A17-Pro",
    );
    click(cx, "studio-dialog-submit");
    target(&view, cx, Resource::Devices(Target::Ios));
    inventory_contains(&view, cx, "QA phone");
    ios.assert_launches(&[
        json!(["simctl", "boot", SHUTDOWN]),
        json!(["simctl", "shutdown", BOOTED]),
        json!(["simctl", "create", "QA phone", TABLET, IOS]),
    ]);

    // Use the compact layout to create on Android; verify success switches the inventory tab.
    cx.simulate_resize(size(px(1024.), px(700.)));
    cx.run_until_parked();
    android.mode("record-state");
    click(cx, "studio-create");
    create_reset(&view, cx, Target::Ios);
    click(cx, "studio-create-Android");
    create_selection(cx, Target::Android);
    cx.simulate_input("New_Pixel");
    cx.simulate_keystrokes("enter");
    target(&view, cx, Resource::Devices(Target::Android));
    inventory_contains(&view, cx, "New_Pixel");

    let mutating: Vec<_> = android
        .calls()
        .into_iter()
        .filter(|row| !row["stdin"].is_null())
        .collect();
    let mut actual: Vec<_> = mutating.iter().map(|row| row["args"].to_string()).collect();
    let mut expected: Vec<_> = [
        json!(["-avd", "Pixel_Z_Stopped"]),
        json!([android.expected_sdk_arg(), "--install", DOWNLOADABLE]),
        json!([
            "create",
            "avd",
            "--name",
            "New_Pixel",
            "--package",
            IMAGE,
            "--device",
            "Nexus 10",
            "--path",
            android.expected_create_path()
        ]),
    ]
    .iter()
    .map(serde_json::Value::to_string)
    .collect();
    actual.sort();
    expected.sort();
    assert_eq!(actual, expected);
    assert!(mutating.iter().all(|row| row["stdin"] == ""));

    click(cx, "System images");
    click(cx, "studio-refresh");
    cx.simulate_keystrokes("escape escape");
    inspect(&view, cx, |s, app| {
        assert!(!s.devices_view && s.state_view);
        assert_eq!(app.windows().len(), 1);
        assert_eq!((s.capture.pinned, s.capture.session.events.len()), before);
    });
    cx.simulate_keystrokes("cmd-1");
    click(cx, "append");
    click(cx, "pause");
    click(cx, "stop");
    inspect(&view, cx, |s, _| {
        assert!(!s.state_view && s.capture.stopped);
        assert!(s.capture.pinned.is_none());
        assert_eq!(s.capture.session.events.len(), before.1 + 1);
    });
}
