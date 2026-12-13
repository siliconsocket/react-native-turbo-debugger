# Engineering handoff

React Native Turbo Debugger is in development on the `develop` branch. The macOS desktop uses Rust and GPUI and opens with the bundled Trailhead session. Live mode receives HTTP metadata and state transitions from the Debug-only React Native package. Version 0.2.0 is available as a local tarball and includes `sendState` and optional Zustand, Redux Toolkit, and Jotai adapters. [Package README](../packages/react-native-turbo-debugger/README.md)

The verified matrix covers React Native 0.76.9 Legacy and 0.83.1 New Architecture on both iOS and Android. It includes live state and Network capture and Release artifact inspection. [Test runbook and screenshots](NETWORK_TEST_RUNBOOK.md#verified-matrix-for-version-020)

## Run and inspect

From the repository root, run `cargo run --locked` with Rust, Cargo and Xcode installed. On first launch, expect six events, two network requests and one Zustand action. Use **+ Demo event** to append a deterministic update. Restart the app to reset the session. The [README](../README.md) lists the launch variables, fixture scenarios and keyboard shortcuts.

Start the desktop with `RNTD_LIVE=1 cargo run --locked` to listen on port 7410. Network and state arrive over the same connection. The desktop keeps the last session after disconnect and opens a new session when the app reconnects. [Contributor guide](../CONTRIBUTING.md)

## Where to make changes

| Area | Entry point | Current behavior |
| --- | --- | --- |
| Mobile state API | [Package entry point](../packages/react-native-turbo-debugger/index.js) and [module spec](../packages/react-native-turbo-debugger/specs/NativeRNTurboDebuggerState.ts) | Adapters send projected JSON through `sendState`. Legacy uses a Native Module and New Architecture uses a generated TurboModule. Android New Architecture links the generated provider into the Debug app. |
| Session data and wire protocol | [Session types](../src/session.rs), [bridge](../src/bridge.rs), and [demo source](../src/mock.rs) | IDs are stable within a session and timestamps are elapsed milliseconds. The bridge accepts version 1 Network clients and state transitions up to 16 KiB. Related events share an explicit correlation ID. |
| Capture and inspection | [Capture model](../src/app.rs) | Revisions are tracked per session, source, and store or atom. Pausing pins the visible cursor while capture continues. Stopping preserves captured data for inspection and always applies to the session receiving bridge updates, even while an earlier one is on screen. `History` keeps up to eight earlier sessions for the Device and App pickers and routes bridge updates to the connected one. |
| Desktop shell | [Startup](../src/main.rs) and [workspace](../src/ui/mod.rs) | macOS owns the window controls. The shell renders the top bar, plugin rail, status bar and ⌘K command palette. Layout, AsyncStorage, Performance and Crashes are placeholders. |
| Plugins | [Network](../src/ui/network.rs), [Logs](../src/ui/logs.rs) and [Store](../src/ui/store.rs) | The three source toggles filter the state history. If a toggle hides the selection, the inspector uses the newest visible transition or shows an empty state. The Diff tab lists nested changed paths from `state_changes` in the session module. |
| Interfaces | [Tidepool shell](../src/ui/mod.rs), [Settings](../src/ui/settings.rs) and [Industrial](../src/ui/industrial/mod.rs) | Settings switches between the Tidepool and Industrial layouts and saves the choice in `~/Library/Application Support/react-native-turbo-debugger/settings.json`. Industrial keeps its own theme, tokens and Monokai highlighting. |
| Devices | [Workspace](../src/ui/industrial/studio.rs), [Android](../src/studio_android.rs), and [iOS](../src/studio_ios.rs) | Both layouts open the same workspace: an Industrial view, and the Devices plugin in Tidepool (⌘8), which keeps the Industrial palette. Escape returns to the previous view. Platform providers are independent and first-party. Inventory and catalog reads run off the UI thread; successful actions refresh the selected resource. |
| Appearance | [Theme](../src/ui/theme.rs), [tokens](../assets/tokens.json), [icons](../assets/icons), and [code renderer](../src/ui/code.rs) | Light and dark palettes follow the macOS appearance unless the theme button overrides it. JSON highlighting uses the same palette. |

## Acceptance walkthrough

1. Open **Store** and select **selectTrail**. Expect revision 4 → 5, with `selectedTrail` changing from `null` to `"ridge-07"`. The Action tab lists the MapKit selection among the related events. The sync failure belongs to a separate operation.
2. In **Network**, select **POST /api/sync**. Expect HTTP 503, a duration of 212 ms and, under **Related**, a JS warning with `retryInMs` set to 5000.
3. Pause, append a demo event and resume. Confirm the cursor stays pinned during pause and advances on resume. Stop capture and inspect the recorded events.
4. Open each plugin from the rail, with ⌘1–⌘8 and from the ⌘K palette. Switch between light and dark. At 1024 × 700, confirm the Network and Store detail panes stay readable.
5. Enter fullscreen with the native green window button and exit. Confirm the original window size returns and the macOS controls remain visible and usable.

### Validate Devices

Run `cargo test --locked` for the headless GPUI and disposable command-fixture checks. Use the [native desktop smoke walkthrough](DEVICE_STUDIO_UI.md#native-desktop-smoke) for the separate screenshot comparison. Neither run requires downloading images, creating or changing real devices, or sending a capture event from a phone.

Live readiness is a separate check, not implied by the fixtures. With explicitly authorized, existing test targets, compare Android inventory with the selected Android SDK emulator's `-list-avds` and iOS with the same Xcode context's `xcrun simctl list -j`. Match the exact AVD to its emulator serial and measure its API; match the exact iOS UUID and measure its runtime. Do not substitute another target. Start and Stop acknowledgements do not prove device readiness. The iOS actions do not launch or select Simulator windows. A timeout may have succeeded; refresh and verify the exact target before retrying. Report which operations were actually run.
