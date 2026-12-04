# Device Studio UI handoff

**Devices** embeds a GPUI workspace. Its composition follows the external Yozumi
reference at revision `8b350006d249c7aff56ff406defdaa9e508c7d61` and the local
`app/src/main.rs` working copy inspected alongside it (`nav`, `body`, `ios_body`,
`catalog` and the dialog/status render). Start on **Virtual devices**; switch to
**System images** for Android images and iOS runtimes, or **iOS Simulator** for
the local simulator list. The host debugger keeps its own shell, typography,
semantic colors and capture/navigation controls. No Yozumi source code, palette,
or artwork was imported.

## Offline preview

```sh
RNTD_STUDIO_DEMO=1 cargo run --locked
RNTD_STUDIO_DEMO=1 RNTD_SIZE=1024x700 cargo run --locked
```

The demo uses isolated in-memory providers: Start/Open, Stop, Download and
Create mutate only that window's fixture. There are no SDK, simulator,
subprocess or network calls. Test the following:

1. Open Devices from Console or State. It starts on Virtual devices with
   Android illustrations, system and state columns. Search by name, runtime,
   detail or ID; Command/Ctrl+F focuses search. Escape clears search.
2. Check the iOS list, both System images tabs, and Refresh library. At a compact
   window size the branded navigation moves above the content. Refresh reads
   only the visible resource.
3. Open an installed image's Create dialog. The name is initially focused.
   Choose a profile/model, try a blank name (submission disabled), and submit a
   nonblank name with Enter. The corresponding inventory is refreshed on
   success. Using an existing demo name exercises the inline error.
4. Open a downloadable image's confirmation or confirm a Stop. Cancel or
   Escape dismisses without performing the action; focus returns to the opener.
   While an action is pending it cannot be dismissed or resubmitted.
5. With no active search or dialog, Escape returns from a subpage to Virtual
   devices and then to the previously visible Console or State. Verify capture
   controls and captured events still work on those views.

## Integration seam

- Construct `ui::Debugger::with_studio(window, cx, providers)` with
  `studio::StudioProviders`. `Debugger::new` has two unconfigured slots, while
  `with_demo_studio` injects the offline fixture. Provider wiring for a
  production application is separate from the UI.
- Inventory/catalog reads run off the UI thread and keep independent resource
  states for Android and iOS. The UI submits an opaque ID using its explicit
  provider slot and current capability. An action acknowledgement does not
  mutate displayed rows; the workspace reads fresh inventory or catalog.
  Timeout status says the outcome is unknown.
- `ui::StudioAssets` is the asset source installed by the binary. A different
  GPUI host can delegate its `studio/` paths to that source. Cargo embeds artwork
  when each SVG is present; absent files or a host without those asset paths use
  glyph fallbacks. No runtime dependency on the source checkout is required.
