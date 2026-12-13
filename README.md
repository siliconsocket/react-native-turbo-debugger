# React Native Turbo Debugger

**Status: In development.** The macOS desktop supports live network and state capture from React Native Debug builds and includes a bundled demo session. The development branch is `develop`. [Engineering handoff](docs/HANDOFF.md)

A native Rust and GPUI desktop prototype for inspecting a captured React Native session. It opens with six bundled Trailhead events from an iPhone 16 Pro.

## Run on macOS

Install Rust with Cargo and select a full Xcode installation. The first build downloads dependencies. GPUI compiles its Metal shaders at runtime. Fonts, theme tokens and demo data are embedded in the executable.

```sh
cargo run --locked
```

## Inspect a React Native app

Install the debug package from a local npm tarball, configure the app's Debug build and start the desktop with `RNTD_LIVE=1 cargo run --locked`. [Package setup](packages/react-native-turbo-debugger/README.md)

To reproduce the four iOS and Android cases and verify that Release builds exclude the collector, follow the [network and state test runbook](docs/NETWORK_TEST_RUNBOOK.md).

### Manage local virtual devices (optional)

Open **Devices** in the debugger window: from the Industrial sidebar, or from the Tidepool plugin rail with ⌘8. **Virtual devices** and **System images** each have **Android** and **iOS** tabs. Start an existing device or use **Create device** to choose a platform, installed image or runtime, compatible hardware profile or model, and a name. Creating a device does not start it or attach the capture session.

- **Android:** Install the Android Studio SDK emulator. Set `ANDROID_HOME` or `ANDROID_SDK_ROOT` to the SDK root, or put the emulator directory on `PATH`. This uses the normal AVD lookup; use `ANDROID_AVD_HOME` to select an existing AVD directory. Catalog and creation require the SDK Command-line Tools. Android image installation may require accepting the license separately in Android Studio. Stop Android emulators in Android Studio. The debugger can start them and display their state.
- **iOS:** Install full Xcode and select it in **Xcode → Settings → Locations**, or set an absolute `DEVELOPER_DIR` when launching the debugger. Inventory, boot, shutdown and creation use that Xcode's `simctl`. To view a running device, open Simulator from Xcode and select the device there; the debugger does not open or select Simulator windows. Only installed, available runtimes with confirmed compatible models support creation. Install runtimes in **Xcode → Settings → Components**; downloading iOS runtimes is not supported in the debugger.

Tool availability and errors are independent by platform. A start or stop acknowledgement is not a readiness check; refresh and verify the exact target before retrying. To explore without invoking either SDK, use `RNTD_LIVE=0 RNTD_STUDIO_DEMO=1 cargo run --locked`. See the [Devices walkthrough](docs/DEVICE_STUDIO_UI.md).

## Inspect the demo

The desktop offers two interfaces, chosen in **Settings** and saved for the next launch: **Industrial** (the default), the original Session Console and State Investigation from the first handoff, with its time ruler and Expand/Restore panels, and **Tidepool**, described below. `RNTD_LAYOUT=industrial` or `RNTD_LAYOUT=tidepool` overrides the saved choice for one launch.

In Tidepool, the window has a top bar with the device, app and connection status, a plugin rail, the selected plugin and a status bar. It follows the macOS light or dark appearance, and the moon button switches between them.

The **Device** and **App** pickers list every session captured during the run. When the same app reconnects from the same device, the App picker numbers each run (`run 1`, `run 2`) so every session stays reachable. When another app or device connects, the previous session stays available for inspection and the new one opens. Live updates keep reaching the connected session while you inspect an earlier one.

- **Network** lists requests newest first. Filter by URL, method or status, then select a request to see its overview and timing, response body and related events.
- **Logs** merges the JS and native streams. Filter by text, channel or level, and click an entry with arguments to expand them.
- **Store** lists state transitions with Zustand, Redux and Jotai source toggles. The Diff tab shows each changed path, such as `cart.items[1].qty`. Action, State, Previous and Raw show the payload, related events and snapshots. **Export state** copies the selected snapshot as JSON. Related events require a matching correlation ID within the session.
- **Layout**, **AsyncStorage**, **Performance** and **Crashes** are placeholders until the React Native package captures that data.
- **+ Demo event** (Store) appends a deterministic Zustand update. **Pause** pins the inspection cursor while capture continues. Add another event, then **Resume** to see it. **Stop** ends capture for the current run and preserves inspection. **Clear** removes captured requests or logs.
- **⌘K** opens the command palette. **⌘1–⌘8** or **⌥1–⌥8** opens a plugin, and the arrow keys move the selection in Network and Store. Tab moves focus between controls.

### Demo scenarios

```sh
RNTD_SCENARIO=pending cargo run --locked
RNTD_SCENARIO=long RNTD_VIEW=store cargo run --locked
RNTD_SIZE=1024x700 cargo run --locked
```

Available scenarios are `empty`, `disconnected`, `pending` and `long`. `RNTD_VIEW` opens `network`, `logs`, `store`, `layout` or `settings` (Industrial accepts `state` and `settings`), and `RNTD_THEME` forces `light` or `dark`. The default session exercises the missing app icon, missing action payload and HTTP 503 response. All times are elapsed session time.

## Project layout

| Module | Responsibility |
| --- | --- |
| `session` | Typed session and event data, log channels and correlation |
| `mock` | Bundled fixture and deterministic appended events |
| `app` | Capture lifecycle, cursor, visible events and selection |
| `ui` | GPUI window shell, Network, Logs and Store plugins, and the light and dark theme |

```sh
cargo fmt --check
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
```

## Window captures

These captures show the previous interface and need to be retaken.

| Window | Session Console | State Investigation |
| --- | --- | --- |
| 1440 × 900 | [Console](docs/screenshots/console-1440x900.png) | [State](docs/screenshots/state-1440x900.png) |
| 1280 × 800 | [Console](docs/screenshots/console-1280x800.png) | [State](docs/screenshots/state-1280x800.png) |

The green macOS window button enters and exits native fullscreen. The verified round trip went from 1280 × 800 to 2560 × 1440 and restored the original window size with its native controls visible. [Fullscreen capture](docs/screenshots/fullscreen.png) · [Restored window](docs/screenshots/restored-1280x800.png)

The bundled Barlow Condensed and IBM Plex fonts are distributed with their licenses in `assets/fonts`.
