# Devices workspace

**Devices** runs inside the debugger's existing GPUI window. **Virtual devices**
and **System images** each have independent Android and iOS tabs. Refresh reads
the visible resource. Search matches names, metadata, and IDs. Command/Ctrl+F
focuses search. Escape clears search, then returns from System images to Virtual
devices, then returns to the capture view you came from.

**Create device** in Virtual devices defaults to the current tab. Switching the
form's platform clears the image, profile, and name and reloads the chosen
platform's catalog. Only installed images/runtimes with compatible choices are
offered. Confirmation revalidates the chosen IDs with the provider; success
refreshes Virtual devices on the platform that created the device. Cancel makes
no changes. iOS Stop and Android image download also require confirmation.

## Provider limits

- Android uses the configured Android SDK's tools and the normal AVD lookup.
  The Android catalog may contact the SDK's package sources. No license is
  accepted automatically; resolve license and tool installation problems in
  Android Studio. Creation needs an existing, unambiguous AVD home and does not
  overwrite an existing AVD. The form filters profiles by image family; the
  Android tools remain the final authority on whether a package and profile
  can be used together. Stop Android emulators from Android Studio. The debugger
  verifies AVD registration and console identity before showing Running. An
  unknown state is not the same as stopped.
- iOS pins the resolved Xcode location for the debugger session. Restart the
  debugger after changing Xcode selection. Only iOS simulators are shown. Start
  requests a boot for the selected available UUID. The debugger does not launch
  Simulator or offer per-device Open because it cannot reliably select the
  requested window in an already-running Simulator. To view a device, choose
  **Xcode → Open Developer Tool → Simulator**, then select it in Simulator.
  Stop targets an available, currently booted UUID. Creation uses only available
  runtimes and model compatibility reported by Xcode. Get additional runtimes in
  Xcode Settings → Components. No runtime download, cloning, erasure, or deletion
  is offered for iOS.
- No device action attaches or changes a React Native capture session.
  Acknowledgements are not readiness checks. If an action times out or cannot be
  confirmed, refresh and check the exact target before retrying.

## Offline regression

```sh
cargo fmt --check
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
```

The GPUI fixture drives the actual debugger window tree with the Android and
iOS adapters pointed at disposable command recorders. It checks both tabs of
each view, search/refresh, Android Start/Download/Create, iOS Start/Stop/Create,
absence of per-device Open, cancel, stale profiles, cross-platform form resets,
exact action arguments, refreshed target inventories, and capture navigation.
The command fixtures never invoke actual platform tools. Headless coverage
does not establish native rendering, real SDK compatibility, or device readiness.

## Native desktop smoke

Have an independent validator run the exact candidate in a macOS desktop
session. Do not use the real providers or a running capture bridge in this run:

```sh
RNTD_LIVE=0 RNTD_STUDIO_DEMO=1 RNTD_SIZE=1440x900 cargo run --locked
# Quit the same debugger normally before repeating at the compact size.
RNTD_LIVE=0 RNTD_STUDIO_DEMO=1 RNTD_SIZE=1024x700 cargo run --locked
```

1. Capture Console before opening Devices. Open Devices and capture the
   two Virtual devices tabs and the two System images tabs. At 1440 × 900
   the workspace navigation is on the left; at 1024 × 700 it moves above the
   content. In both sizes there is one debugger window with the host title bar.
2. Capture Create on Android and again just after switching to iOS. Verify
   previous choices and typed name are gone. Use an installed image/runtime,
   select a compatible profile/model, edit the name and verify Cancel/Escape.
   Repeat and confirm with a unique demo name. Capture the resulting inventory.
3. Verify that a running Android demo emulator offers no Stop. Try Android
   Start and Download, then iOS Start and Stop. Verify that running iOS rows offer
   Stop but not Open. Check the updated rows. Capture one confirmation with the
   cancel and confirm buttons visible. Command+F, search, and Escape must
   remain usable. Use Command+1 and Command+2 to return to capture views; append
   a demo event while paused, resume, and verify inspection still works.
4. Save window-only PNGs in a scratch directory outside the checkout. Record
   the candidate commit and tree, executable hash, macOS version, actual window
   sizes, the steps taken, and the screenshot filenames and SHA-256 hashes.
   Compare Console and State against the [checked-in host captures](../README.md#window-captures)
   at a matching size. Compare the normal and compact Devices frames for
   readable tabs, intact toolbars, complete action labels, dismissible dialogs,
   and no clipped inputs or footer. Record what matched and any differences;
   do not infer a visual match from headless tests. If no desktop or window
   capture is available, record that gap separately from fixture results.
