//! Exercise the embedded GPUI workspace through its controls, with the real
//! provider adapters pointed exclusively at subprocess recorders.
use super::{super::IView, Draft, Resource, Target};
use crate::{
    launcher::DeviceId,
    studio::{StudioAction, StudioDeviceState, StudioProviders},
    studio_android::tests::{DOWNLOADABLE, Fixture as AndroidFixture, IMAGE},
    studio_ios::tests::{BOOTED, Fixture as IosFixture, IOS, SHUTDOWN, TABLET},
    ui::Debugger,
};
use gpui::{
    App, AppContext, Entity, FocusHandle, Focusable, Keystroke, Modifiers, MouseButton, Pixels,
    Point, TestAppContext, VisualTestContext, Window, px, size,
};
use gpui_component::{Root, Theme, ThemeMode};
use serde_json::json;
use std::{cell::Cell, rc::Rc, sync::Arc};

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let bounds = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing {selector}"));
    cx.simulate_mouse_move(bounds.center(), None, Modifiers::none());
    cx.simulate_click(bounds.center(), Modifiers::none());
    cx.run_until_parked();
}

fn mouse_down(cx: &mut VisualTestContext, selector: &'static str) -> (Point<Pixels>, FocusHandle) {
    let position = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing {selector}"))
        .center();
    cx.simulate_mouse_down(position, MouseButton::Left, Modifiers::none());
    let focus = cx.update(|window, app| {
        window
            .focused(app)
            .expect("mouse down should focus the button")
    });
    (position, focus)
}

fn key(window: &mut Window, app: &mut App, key: &str) {
    window.dispatch_keystroke(Keystroke::parse(key).unwrap(), app);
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
        assert!(s.devices_view());
        assert_eq!(s.studio.resource(), expected);
        assert!(s.studio.reads.is_empty());
        assert!(s.studio.pending.is_none());
    });
}

fn choose_create_image(cx: &mut VisualTestContext, platform: Target) {
    click(cx, "studio-images");
    click(
        cx,
        match platform {
            Target::Android => "studio-create-image-system-images;android-35;google_apis;arm64-v8a",
            Target::Ios => "studio-create-image-com.apple.CoreSimulator.SimRuntime.iOS-18-1",
        },
    );
}

fn create_selection(cx: &mut VisualTestContext, platform: Target) {
    choose_create_image(cx, platform);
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

fn check_image_selection_escape(
    cx: &mut TestAppContext,
    providers: StudioProviders,
    platform: Target,
    image: &str,
) {
    let (view, cx) = open_workspace(cx, providers);
    click(cx, "devices");
    if platform == Target::Ios {
        click(cx, "studio-tab-iOS");
    }
    let (position, opener) = mouse_down(cx, "studio-create");
    cx.simulate_mouse_up(position, MouseButton::Left, Modifiers::none());
    choose_create_image(cx, platform);
    cx.update(|window, app| {
        window.draw(app).clear();
        let s = view.read(app);
        let Some(Draft::Create(draft)) = &s.studio.dialog else {
            panic!("expected the Create dialog after selection");
        };
        assert_eq!(draft.target, platform);
        assert_eq!(draft.image.as_deref(), Some(image));
        assert!(draft.options.is_none());
        let focus_stayed_in_dialog = s.studio.dialog_focus.contains_focused(window, app);
        key(window, app, "escape");
        window.draw(app).clear();
        assert_eq!(
            (focus_stayed_in_dialog, !view.read(app).studio.modal_open()),
            (true, true),
            "selecting an option must preserve focus and allow one Escape to close Create"
        );
        assert!(opener.is_focused(window));
        key(window, app, "cmd-f");
        let search = &view.read(app).studio.search;
        assert!(search.read(app).focus_handle(app).is_focused(window));
    });
    target(&view, cx, Resource::Devices(platform));
}

#[gpui::test]
fn create_image_selection_keeps_escape_working_on_android(cx: &mut TestAppContext) {
    let android = AndroidFixture::new();
    let providers = StudioProviders::new(
        Ok(Arc::new(android.connected_provider())),
        Err(crate::launcher::LauncherError::Unconfigured),
    );
    check_image_selection_escape(cx, providers, Target::Android, IMAGE);
    assert!(!android.calls().iter().any(|row| row["args"][0] == "create"));
}

#[gpui::test]
fn create_image_selection_keeps_escape_working_on_ios(cx: &mut TestAppContext) {
    let ios = IosFixture::new();
    let providers = StudioProviders::new(
        Err(crate::launcher::LauncherError::Unconfigured),
        Ok(Arc::new(ios.connected_provider())),
    );
    check_image_selection_escape(cx, providers, Target::Ios, IOS);
    ios.assert_launches(&[]);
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

const DRAFT_NAME: &str = "New_Pixel";
const SEARCH_QUERY: &str = "unchanged-filter";

fn reject_stale_create(
    view: &Entity<Debugger>,
    cx: &mut VisualTestContext,
    platform: Target,
    invalidate_catalog: impl FnOnce(),
) -> FocusHandle {
    click(cx, "pause");
    click(cx, "state");
    click(cx, "devices");
    if platform == Target::Ios {
        click(cx, "studio-tab-iOS");
    }
    cx.simulate_keystrokes("cmd-f");
    cx.simulate_input(SEARCH_QUERY);
    let (position, opener) = mouse_down(cx, "studio-create");
    cx.simulate_mouse_up(position, MouseButton::Left, Modifiers::none());
    assert!(inspect(view, cx, |s, _| s.studio.origin.as_ref() == Some(&opener)));
    create_selection(cx, platform);
    cx.simulate_input(DRAFT_NAME);
    invalidate_catalog();
    click(cx, "studio-dialog-submit");
    inspect(view, cx, |s, _| {
        assert!(s.studio.dialog_error.is_some());
        assert!(s.studio.reads.is_empty() && s.studio.pending.is_none());
    });
    opener
}

fn check_catalog_refresh_shortcuts(
    view: &Entity<Debugger>,
    cx: &mut VisualTestContext,
    opener: &FocusHandle,
    platform: Target,
    settled: bool,
    expected_image: Option<&'static str>,
) {
    let catalog = Resource::Catalog(platform);
    let capture = inspect(view, cx, |s, _| {
        assert!(s.history.current.pinned.is_some());
        (
            s.history.current.pinned,
            s.history.current.session.events.len(),
        )
    });
    let assert_background = move |s: &Debugger, app: &App| {
        assert!(s.devices_view() && s.industrial_back == IView::State);
        assert_eq!(s.studio.resource(), Resource::Devices(platform));
        assert_eq!(
            (
                s.history.current.pinned,
                s.history.current.session.events.len()
            ),
            capture
        );
        assert_eq!(s.studio.search.read(app).value().as_str(), SEARCH_QUERY);
    };

    let opener = opener.clone();
    let probe = move |view: &Entity<Debugger>, window: &mut Window, app: &mut App| {
        let focused = view.read(app).studio.dialog_focus.is_focused(window);
        key(window, app, "cmd-f");
        key(window, app, "cmd-1");
        key(window, app, "enter"); // Never submit a pending read or a reconciled draft.
        let s = view.read(app);
        assert_background(s, app);
        assert!(
            !s.studio
                .search
                .read(app)
                .focus_handle(app)
                .is_focused(window)
        );
        assert_eq!(s.studio.reads.is_empty(), settled);
        assert!(s.studio.pending.is_none());
        assert_eq!(s.studio.name.read(app).value().as_str(), DRAFT_NAME);
        let Some(Draft::Create(draft)) = &s.studio.dialog else {
            panic!("expected shortcuts to leave the create dialog open");
        };
        assert_eq!(draft.target, platform);
        if settled {
            assert_eq!(draft.image.as_deref(), expected_image);
            assert!(draft.profile.is_none() && draft.options.is_none());
        }
        key(window, app, "escape");
        window.draw(app).clear();
        let s = view.read(app);
        assert_eq!(
            (focused, !s.studio.modal_open()),
            (true, true),
            "modal focus and Escape dismissal (settled={settled})"
        );
        assert!(opener.is_focused(window));
        assert_background(s, app);
        if !settled {
            key(window, app, "cmd-f");
            let s = view.read(app);
            assert_eq!(s.studio.reads, [catalog]);
            assert!(
                s.studio
                    .search
                    .read(app)
                    .focus_handle(app)
                    .is_focused(window)
            );
        }
    };

    let (position, button) = mouse_down(cx, "studio-create-refresh-catalog");
    let saw_loading = Rc::new(Cell::new(false));
    let subscription = cx.update(|window, app| {
        assert!(view.read(app).studio.dialog_focus.contains(&button, window));
        let handle = window.window_handle();
        let saw_loading = saw_loading.clone();
        let probe = probe.clone();
        let mut button = Some(button);
        // Mouse-up drains GPUI's executor after dispatch. Observe the click's
        // notification synchronously so we can redraw and exercise loading first.
        app.observe(view, move |view, app| {
            let Some(button) = button.take() else { return };
            handle
                .update(app, |_, window, app| {
                    window.draw(app).clear();
                    let s = view.read(app);
                    assert_eq!(s.studio.reads, [catalog]);
                    assert!(!s.studio.dialog_focus.contains(&button, window));
                    saw_loading.set(true);
                    drop(button);
                    if !settled {
                        probe(&view, window, app);
                    }
                })
                .unwrap();
        })
    });
    cx.simulate_mouse_up(position, MouseButton::Left, Modifiers::none());
    assert!(saw_loading.get());
    drop(subscription);
    if settled {
        cx.update(|window, app| {
            window.draw(app).clear();
            probe(view, window, app);
        });
    } else {
        cx.update(|window, app| {
            window.draw(app).clear();
            let s = view.read(app);
            assert!(!s.studio.modal_open());
            assert!(
                s.studio
                    .search
                    .read(app)
                    .focus_handle(app)
                    .is_focused(window)
            );
            assert_background(s, app);
        });
    }
    target(view, cx, Resource::Devices(platform));
    inspect(view, cx, |s, _| {
        assert!(matches!(s.studio.library(platform).catalog, Some(Ok(_))));
    });
}

fn empty_refresh_shortcuts(cx: &mut TestAppContext, settled: bool) {
    let ios = IosFixture::new();
    let providers = StudioProviders::new(
        Err(crate::launcher::LauncherError::Unconfigured),
        Ok(Arc::new(ios.connected_provider())),
    );
    let (view, cx) = open_workspace(cx, providers);
    let opener = reject_stale_create(&view, cx, Target::Ios, || ios.clear_runtimes());
    inspect(&view, cx, |s, _| {
        assert!(matches!(&s.studio.ios.catalog, Some(Ok(items)) if items.is_empty()));
    });
    ios.replace_phone_with_tablet();
    let lists = ios.list_call_count();
    check_catalog_refresh_shortcuts(&view, cx, &opener, Target::Ios, settled, None);
    assert_eq!(ios.list_call_count(), lists + 1);
    ios.assert_launches(&[]);
}

fn error_retry_shortcuts(cx: &mut TestAppContext, settled: bool) {
    let android = AndroidFixture::new();
    let providers = StudioProviders::new(
        Ok(Arc::new(android.connected_provider())),
        Err(crate::launcher::LauncherError::Unconfigured),
    );
    let (view, cx) = open_workspace(cx, providers);
    let opener = reject_stale_create(&view, cx, Target::Android, || {
        android.mode("profile-removed-catalog-error");
    });
    inspect(&view, cx, |s, _| {
        assert!(matches!(s.studio.android.catalog, Some(Err(_))));
        let Some(Draft::Create(draft)) = &s.studio.dialog else {
            panic!("expected the rejected create draft");
        };
        assert_eq!(draft.profile.as_deref(), Some("Nexus 10"));
    });
    android.mode("profile-removed");
    let calls = android.calls().len();
    check_catalog_refresh_shortcuts(&view, cx, &opener, Target::Android, settled, Some(IMAGE));
    let recorded = android.calls();
    assert_eq!(recorded.len(), calls + 2); // Image and profile lists only.
    assert!(!recorded.iter().any(|row| row["args"][0] == "create"));
}

#[gpui::test]
fn empty_catalog_refresh_shortcuts_while_loading(cx: &mut TestAppContext) {
    empty_refresh_shortcuts(cx, false);
}

#[gpui::test]
fn empty_catalog_refresh_shortcuts_after_settling(cx: &mut TestAppContext) {
    empty_refresh_shortcuts(cx, true);
}

#[gpui::test]
fn catalog_error_retry_shortcuts_while_loading(cx: &mut TestAppContext) {
    error_retry_shortcuts(cx, false);
}

#[gpui::test]
fn catalog_error_retry_shortcuts_after_settling(cx: &mut TestAppContext) {
    error_retry_shortcuts(cx, true);
}

enum CatalogOpener {
    Restored,
    Removed,
    RemovedWithNewerSearchFocus,
}

fn check_catalog_opener_after_refresh(cx: &mut TestAppContext, case: CatalogOpener) {
    let ios = IosFixture::new();
    let providers = StudioProviders::new(
        Err(crate::launcher::LauncherError::Unconfigured),
        Ok(Arc::new(ios.connected_provider())),
    );
    let (view, cx) = open_workspace(cx, providers);
    click(cx, "devices");
    click(cx, "System images");
    click(cx, "studio-tab-iOS");
    let resource = Resource::Catalog(Target::Ios);
    target(&view, cx, resource);
    let (position, opener) = mouse_down(
        cx,
        "studio-iOS-image-com.apple.CoreSimulator.SimRuntime.iOS-18-1",
    );
    cx.simulate_mouse_up(position, MouseButton::Left, Modifiers::none());
    inspect(&view, cx, |s, _| {
        assert_eq!(s.studio.origin.as_ref(), Some(&opener));
        let Some(Draft::Create(draft)) = &s.studio.dialog else {
            panic!("expected Create from the catalog row");
        };
        assert_eq!(draft.image.as_deref(), Some(IOS));
    });
    click(cx, "studio-profiles");
    click(
        cx,
        "studio-create-profile-com.apple.CoreSimulator.SimDeviceType.iPhone-16",
    );
    cx.simulate_input("QA phone");
    let restored = matches!(case, CatalogOpener::Restored);
    let newer_search_focus = matches!(case, CatalogOpener::RemovedWithNewerSearchFocus);
    if restored {
        ios.replace_phone_with_tablet(); // Same row, different compatible model.
    } else {
        ios.remove_ios_models(); // The row loses its Create control.
    }
    let lists_before_submit = ios.list_call_count();
    cx.simulate_keystrokes("enter");
    assert_eq!(ios.list_call_count(), lists_before_submit + 3); // Revalidation, catalog, inventory.
    inspect(&view, cx, |s, _| {
        assert!(
            matches!(&s.studio.dialog_error, Some(message) if message.contains("no longer available"))
        );
        assert!(s.studio.reads.is_empty() && s.studio.pending.is_none());
        let Some(Draft::Create(draft)) = &s.studio.dialog else {
            panic!("expected Create to stay open after stale rejection");
        };
        assert_eq!(draft.image.as_deref(), restored.then_some(IOS));
        assert!(draft.profile.is_none());
        let catalog = s.studio.ios.catalog.as_ref().unwrap().as_ref().unwrap();
        let row = catalog.iter().find(|item| item.id == IOS).unwrap();
        assert!(row.installed);
        assert_eq!(
            row.profiles.first().map(|p| p.id.as_str()),
            restored.then_some(TABLET)
        );
    });
    ios.assert_launches(&[]);

    let before_refresh = ios.list_call_count();
    if !restored {
        ios.clear_runtimes();
        click(cx, "studio-create-refresh-catalog");
        inspect(&view, cx, |s, _| {
            assert!(matches!(&s.studio.ios.catalog, Some(Ok(items)) if items.is_empty()));
        });
    }
    let lists = before_refresh + usize::from(!restored);
    let (root, search) = cx.update(|window, app| {
        let s = view.read(app);
        assert!(s.studio.dialog_focus.contains_focused(window, app));
        assert!(!s.focus.contains(&opener, window)); // Background is not interactive yet.
        let root = s.focus.clone();
        let search_input = s.studio.search.clone();
        let search = search_input.read(app).focus_handle(app);
        key(window, app, "escape");
        assert!(!view.read(app).studio.modal_open());
        assert_eq!(window.focused(app).as_ref(), Some(&opener));
        window.draw(app).clear();
        assert_eq!(root.contains(&opener, window), restored);
        assert!(root.contains(&search, window));
        if newer_search_focus {
            // Change focus after the closing draw but before its deferred effects.
            search_input.update(app, |input, cx| input.focus(window, cx));
            assert_eq!(window.focused(app).as_ref(), Some(&search));
        }
        (root, search)
    });
    cx.update(|window, app| {
        let expected = if newer_search_focus {
            &search
        } else if restored {
            &opener
        } else {
            &root
        };
        assert_eq!(root.contains(&opener, window), restored);
        assert_eq!(window.focused(app).as_ref(), Some(expected));
    });
    cx.simulate_keystrokes("cmd-f");
    cx.update(|window, app| {
        assert!(root.contains(&search, window));
        assert_eq!(window.focused(app).as_ref(), Some(&search));
        assert!(!view.read(app).studio.modal_open());
    });
    target(&view, cx, resource);
    assert_eq!(ios.list_call_count(), lists); // Escape and Cmd+F are focus-only.
    ios.assert_launches(&[]);
}

#[gpui::test]
fn catalog_create_escape_keeps_restored_opener_and_cmd_f(cx: &mut TestAppContext) {
    check_catalog_opener_after_refresh(cx, CatalogOpener::Restored);
}

#[gpui::test]
fn catalog_create_escape_falls_back_to_root_if_opener_removed(cx: &mut TestAppContext) {
    check_catalog_opener_after_refresh(cx, CatalogOpener::Removed);
}

#[gpui::test]
fn catalog_create_escape_does_not_steal_newer_search_focus(cx: &mut TestAppContext) {
    check_catalog_opener_after_refresh(cx, CatalogOpener::RemovedWithNewerSearchFocus);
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
        (
            s.history.current.pinned,
            s.history.current.session.events.len(),
        )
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
        assert_eq!(s.industrial_view, IView::State);
        assert_eq!(app.windows().len(), 1);
        assert_eq!(
            (
                s.history.current.pinned,
                s.history.current.session.events.len()
            ),
            before
        );
    });
    cx.simulate_keystrokes("cmd-1");
    click(cx, "append");
    click(cx, "pause");
    click(cx, "stop");
    inspect(&view, cx, |s, _| {
        assert!(s.industrial_view == IView::Console && s.history.stopped());
        assert!(s.history.current.pinned.is_none());
        assert_eq!(s.history.current.session.events.len(), before.1 + 1);
    });
}

#[gpui::test]
fn tidepool_opens_devices_from_the_rail_and_escape_returns(cx: &mut TestAppContext) {
    use crate::ui::{Layout, Startup, View};

    cx.update(|cx| {
        gpui_component::init(cx);
        Theme::change(ThemeMode::Dark, None, cx);
    });
    let mut debugger = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let startup = Startup {
            live: false,
            scenario: String::new(),
            layout: Layout::Tidepool,
            dark: Some(true),
            view: View::Logs,
            industrial_view: IView::Console,
        };
        let view =
            cx.new(|cx| Debugger::with_startup(window, cx, super::demo::providers(), startup));
        debugger = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = debugger.unwrap();
    cx.simulate_resize(size(px(1440.), px(900.)));
    cx.run_until_parked();

    cx.simulate_keystrokes("cmd-8");
    cx.run_until_parked();
    inspect(&view, cx, |s, _| {
        assert!(s.devices_view() && s.view == View::Devices);
        assert_eq!(
            s.industrial_view,
            IView::Console,
            "Industrial keeps its own view"
        );
        assert!(s.studio.reads.is_empty());
        let rows = s.studio.library(Target::Android).devices.as_ref();
        assert!(
            rows.is_some_and(Result::is_ok),
            "the Android inventory was read"
        );
    });

    click(cx, "studio-create");
    inspect(&view, cx, |s, _| assert!(s.studio.modal_open()));
    cx.simulate_keystrokes("cmd-k");
    inspect(&view, cx, |s, _| {
        assert!(s.palette.is_none(), "the dialog keeps the palette closed");
    });
    cx.simulate_keystrokes("escape");
    inspect(&view, cx, |s, _| {
        assert!(!s.studio.modal_open() && s.devices_view());
    });

    cx.simulate_keystrokes("escape");
    inspect(&view, cx, |s, _| {
        assert_eq!(s.view, View::Logs, "Escape returns to the previous plugin");
        assert!(!s.devices_view());
    });
}

#[gpui::test]
fn tidepool_top_bar_keeps_its_actions_on_screen_with_long_names(cx: &mut TestAppContext) {
    use crate::{
        bridge::{Message, Update},
        ui::{Layout, Startup, View},
    };

    cx.update(|cx| {
        gpui_component::init(cx);
        Theme::change(ThemeMode::Light, None, cx);
    });
    let mut debugger = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let startup = Startup {
            live: true,
            scenario: String::new(),
            layout: Layout::Tidepool,
            dark: Some(false),
            view: View::Network,
            industrial_view: IView::Console,
        };
        let view =
            cx.new(|cx| Debugger::with_startup(window, cx, super::demo::providers(), startup));
        debugger = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = debugger.unwrap();
    cx.simulate_resize(size(px(1024.), px(700.)));
    view.update(cx, |s, cx| {
        s.history.ingest(Update::Message(Message::Hello {
            version: 1,
            app: "Acme Commerce Internal QA".into(),
            device: "iPhone 16 Pro Max Simulator".into(),
            platform: "iOS".into(),
        }));
        cx.notify();
    });
    cx.run_until_parked();

    let bounds = |cx: &mut VisualTestContext, selector: &'static str| {
        cx.debug_bounds(selector)
            .unwrap_or_else(|| panic!("missing {selector}"))
    };
    let app = bounds(cx, "picker-App");
    let palette = bounds(cx, "open-palette");
    let theme = bounds(cx, "theme");
    assert!(
        app.right() <= palette.left(),
        "pickers overlap the palette button"
    );
    assert!(
        palette.size.width >= px(200.),
        "the palette button keeps its width"
    );
    assert!(
        theme.right() <= px(1024.),
        "the theme button stays in the window"
    );
}
