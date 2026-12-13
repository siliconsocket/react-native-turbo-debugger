mod code;
mod industrial;
mod logs;
mod network;
mod settings;
mod store;
mod theme;

pub use industrial::StudioAssets;
pub use theme::Assets;

use crate::{
    app::{Capture, History, SessionEntry},
    bridge, mock,
    session::*,
    studio::StudioProviders,
};
use gpui::{prelude::*, *};
use gpui_component::{
    Theme, ThemeMode,
    input::{Input, InputEvent, InputState},
};
use industrial::{IView, Panel, studio::Studio};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, path::PathBuf, time::Duration};
use theme::*;

/// The two interfaces offered in Settings. Both read the same capture model.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Layout {
    Tidepool,
    Industrial,
}
impl Layout {
    const OPTIONS: [(Layout, &'static str, &'static str); 2] = [
        (
            Layout::Tidepool,
            "Tidepool",
            "Plugin rail with Network, Logs, Store and Devices, light and dark themes and a command palette.",
        ),
        (
            Layout::Industrial,
            "Industrial",
            "Session Console and State Investigation instruments with a time ruler, from the original handoff, plus Devices.",
        ),
    ];
}

/// Preferences saved between launches.
#[derive(Default, Serialize, Deserialize)]
struct Prefs {
    layout: Option<Layout>,
    dark: Option<bool>,
}
impl Prefs {
    fn path() -> Option<PathBuf> {
        let home = std::env::var_os("HOME")?;
        Some(
            PathBuf::from(home)
                .join("Library/Application Support/react-native-turbo-debugger/settings.json"),
        )
    }
    fn load() -> Self {
        Self::path()
            .map(|path| Self::load_from(&path))
            .unwrap_or_default()
    }
    fn load_from(path: &std::path::Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }
    /// Changes only the fields `f` sets. A launch override such as `RNTD_LAYOUT`
    /// applies to this run, so it must not be saved along with an unrelated change.
    fn update(f: impl FnOnce(&mut Self)) {
        if let Some(path) = Self::path() {
            Self::update_at(&path, f);
        }
    }
    fn update_at(path: &std::path::Path, f: impl FnOnce(&mut Self)) {
        let mut prefs = Self::load_from(path);
        f(&mut prefs);
        prefs.save_to(path);
    }
    fn save_to(&self, path: &std::path::Path) {
        let result = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|_| {
                std::fs::write(path, serde_json::to_vec_pretty(self).unwrap_or_default())
            });
        if let Err(error) = result {
            eprintln!("Could not save settings to {}: {error}", path.display());
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum View {
    Network,
    Layout,
    Logs,
    Store,
    Storage,
    Performance,
    Crashes,
    Devices,
    Settings,
}

/// Plugin rail entries: view, label, icon and group.
const PLUGINS: [(View, &str, &str, &str); 8] = [
    (View::Network, "Network", "net", "Inspection"),
    (View::Layout, "Layout", "layout", "Inspection"),
    (View::Logs, "Logs", "logs", "Inspection"),
    (View::Store, "Store", "state", "State"),
    (View::Storage, "AsyncStorage", "storage", "State"),
    (View::Performance, "Performance", "perf", "Quality"),
    (View::Crashes, "Crashes", "crash", "Quality"),
    (View::Devices, "Devices", "devices", "Workspace"),
];

/// Width of the Tidepool plugin rail.
const RAIL_WIDTH: f32 = 212.;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Picker {
    Device,
    App,
}

#[derive(Clone, Copy)]
enum Command {
    Open(View),
    TogglePause,
    Stop,
    SwitchLayout,
    FailedRequests,
    ErrorLogs,
    ToggleTheme,
    DemoEvent,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Btn {
    Default,
    Primary,
    Ghost,
    On,
}

pub struct Debugger {
    studio: Studio,
    history: History,
    menu: Option<Picker>,
    live: bool,
    bridge_error: bool,
    view: View,
    /// The Tidepool view to return to when Escape leaves Devices.
    view_back: View,
    layout: Layout,
    dark: Option<bool>,
    applied: Option<(Layout, bool)>,
    maximized: Option<Panel>,
    industrial_view: IView,
    /// The Industrial view to return to when Escape leaves Devices.
    industrial_back: IView,
    tab: usize,
    native: bool,
    drawer: bool,
    filters: [Entity<InputState>; 2],
    levels: [usize; 2],
    net_query: Entity<InputState>,
    net_method: usize,
    net_status: usize,
    net_tab: usize,
    log_query: Entity<InputState>,
    log_levels: [bool; 4],
    log_channel: usize,
    expanded: HashSet<String>,
    state_sources: [bool; 3],
    store_tab: usize,
    palette: Option<usize>,
    palette_query: Entity<InputState>,
    palette_text: String,
    net_text: String,
    focus: FocusHandle,
}

/// How the debugger starts: capture source, layout and first views.
struct Startup {
    live: bool,
    scenario: String,
    layout: Layout,
    dark: Option<bool>,
    view: View,
    industrial_view: IView,
}

impl Startup {
    /// Reads the `RNTD_*` variables, falling back to the saved preferences.
    fn from_env() -> Self {
        let prefs = Prefs::load();
        let view = std::env::var("RNTD_VIEW").ok();
        Self {
            live: std::env::var("RNTD_LIVE").as_deref() == Ok("1"),
            scenario: std::env::var("RNTD_SCENARIO").unwrap_or_default(),
            layout: match std::env::var("RNTD_LAYOUT").as_deref() {
                Ok("industrial") => Layout::Industrial,
                Ok("tidepool") => Layout::Tidepool,
                _ => prefs.layout.unwrap_or(Layout::Industrial),
            },
            dark: match std::env::var("RNTD_THEME").as_deref() {
                Ok("light") => Some(false),
                Ok("dark") => Some(true),
                _ => prefs.dark,
            },
            view: match view.as_deref() {
                Some("state" | "store") => View::Store,
                Some("logs") => View::Logs,
                Some("layout") => View::Layout,
                Some("settings") => View::Settings,
                _ => View::Network,
            },
            industrial_view: match view.as_deref() {
                Some("state" | "store") => IView::State,
                Some("settings") => IView::Settings,
                _ => IView::Console,
            },
        }
    }
}

impl Debugger {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::with_studio(window, cx, StudioProviders::local())
    }

    /// Injects the independently configured Devices platform slots. Constructing the debugger
    /// does not access either provider.
    pub fn with_studio(
        window: &mut Window,
        cx: &mut Context<Self>,
        providers: StudioProviders,
    ) -> Self {
        Self::with_startup(window, cx, providers, Startup::from_env())
    }

    /// A deterministic Industrial debugger for tests: no environment or saved preferences.
    #[cfg(test)]
    fn with_session(
        window: &mut Window,
        cx: &mut Context<Self>,
        providers: StudioProviders,
        live: bool,
        scenario: &str,
        state_view: bool,
    ) -> Self {
        let startup = Startup {
            live,
            scenario: scenario.into(),
            layout: Layout::Industrial,
            dark: None,
            view: View::Network,
            industrial_view: if state_view {
                IView::State
            } else {
                IView::Console
            },
        };
        Self::with_startup(window, cx, providers, startup)
    }

    fn with_startup(
        window: &mut Window,
        cx: &mut Context<Self>,
        providers: StudioProviders,
        startup: Startup,
    ) -> Self {
        let Startup {
            live,
            scenario,
            layout,
            dark,
            view,
            industrial_view,
        } = startup;
        let mut bridge_error = false;
        let capture = if live {
            match bridge::listen() {
                Ok(receiver) => {
                    cx.spawn(async move |this, cx| {
                        loop {
                            Timer::after(Duration::from_millis(40)).await;
                            let updates: Vec<_> = receiver.try_iter().take(256).collect();
                            if updates.is_empty() {
                                continue;
                            }
                            if this
                                .update(cx, |this, cx| {
                                    for update in updates {
                                        this.history.ingest(update);
                                    }
                                    cx.notify();
                                })
                                .is_err()
                            {
                                break;
                            }
                        }
                    })
                    .detach();
                }
                Err(error) => {
                    eprintln!(
                        "Network bridge could not listen on 127.0.0.1:{}: {error}",
                        bridge::PORT
                    );
                    bridge_error = true;
                }
            }
            Capture::live()
        } else {
            let mut capture = Capture::new(mock::scenario(&scenario));
            capture.connected = scenario != "disconnected";
            capture
        };
        let mut input = |placeholder: &'static str| {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
            cx.subscribe(&input, |_, _, _: &InputEvent, cx| cx.notify())
                .detach();
            input
        };
        let net_query = input("Filter by URL…");
        let log_query = input("Search messages or subsystem…");
        let palette_query = input("Go to a plugin or run an action…");
        let filters = [input("Filter text…"), input("Filter text…")];
        cx.observe_window_appearance(window, |_, _, cx| cx.notify())
            .detach();
        let focus = cx.focus_handle();
        focus.focus(window);
        Self {
            studio: Studio::new(providers, window, cx),
            history: History::new(capture),
            menu: None,
            live,
            bridge_error,
            view,
            view_back: view,
            layout,
            dark,
            applied: None,
            maximized: None,
            industrial_view,
            industrial_back: industrial_view,
            tab: 0,
            native: false,
            drawer: false,
            filters,
            levels: [0; 2],
            net_query,
            net_method: 0,
            net_status: 0,
            net_tab: 0,
            log_query,
            log_levels: [true; 4],
            log_channel: 0,
            expanded: HashSet::new(),
            state_sources: [true; 3],
            store_tab: 0,
            palette: None,
            palette_query,
            palette_text: String::new(),
            net_text: String::new(),
            focus,
        }
    }

    fn set_layout(&mut self, layout: Layout) {
        self.layout = layout;
        self.menu = None;
        self.palette = None;
        self.maximized = None;
        Prefs::update(|prefs| prefs.layout = Some(layout));
    }

    fn set_theme(&mut self, dark: Option<bool>) {
        self.dark = dark;
        Prefs::update(|prefs| prefs.dark = dark);
    }

    fn sync_theme(&mut self, window: &Window, cx: &mut Context<Self>) {
        let dark = self.dark.unwrap_or(matches!(
            window.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        ));
        set_dark(dark);
        if self.applied == Some((self.layout, dark)) {
            return;
        }
        self.applied = Some((self.layout, dark));
        if self.layout == Layout::Industrial {
            Theme::change(ThemeMode::Dark, None, cx);
            Theme::global_mut(cx).highlight_theme = industrial::code::syntax_theme();
            return;
        }
        Theme::change(
            if dark {
                ThemeMode::Dark
            } else {
                ThemeMode::Light
            },
            None,
            cx,
        );
        let theme = Theme::global_mut(cx);
        theme.highlight_theme = code::syntax_theme();
        theme.font_family = SANS.into();
        theme.mono_font_family = MONO.into();
        theme.font_size = px(13.);
        theme.background = color("surface");
        theme.foreground = color("fg");
        theme.border = color("line");
        theme.input = color("line");
        theme.ring = color("accent");
        theme.primary = color("accent");
        theme.caret = color("accent");
        theme.muted_foreground = color("faint");
        theme.selection = color("accent").opacity(0.25);
    }

    fn open(&mut self, view: View) {
        self.studio.leave();
        self.view = view;
    }

    /// Opens any Tidepool view, including Devices, which needs a context to start its reads.
    fn open_in(&mut self, view: View, cx: &mut Context<Self>) {
        if view == View::Devices {
            self.enter_studio(cx);
        } else {
            self.open(view);
        }
    }

    fn toggle_pause(&mut self) {
        if self.history.current.pinned.is_some() {
            self.history.current.pinned = None;
        } else {
            self.history.current.pin(self.history.current.newest());
        }
    }

    fn commands(&self) -> Vec<(Command, String, String, &'static str)> {
        let mut commands: Vec<_> = PLUGINS
            .iter()
            .enumerate()
            .map(|(index, (view, name, icon, _))| {
                (
                    Command::Open(*view),
                    format!("Open {name}"),
                    format!("Plugin · ⌘{}", index + 1),
                    *icon,
                )
            })
            .collect();
        if !self.history.stopped() {
            commands.push((
                Command::TogglePause,
                if self.history.current.pinned.is_some() {
                    "Resume capture"
                } else {
                    "Pause capture"
                }
                .into(),
                "Capture".into(),
                "bolt",
            ));
            commands.push((
                Command::Stop,
                "Stop capture".into(),
                "Capture".into(),
                "bolt",
            ));
        }
        commands.push((
            Command::FailedRequests,
            "Show only failed requests".into(),
            "Network".into(),
            "net",
        ));
        commands.push((
            Command::ErrorLogs,
            "Show only errors in Logs".into(),
            "Logs".into(),
            "logs",
        ));
        if !self.live && !self.history.stopped() && self.history.current.connected {
            commands.push((
                Command::DemoEvent,
                "Append a demo state event".into(),
                "Demo".into(),
                "state",
            ));
        }
        commands.push((
            Command::Open(View::Settings),
            "Open Settings".into(),
            "General".into(),
            "gear",
        ));
        commands.push((
            Command::SwitchLayout,
            "Switch to the Industrial interface".into(),
            "Settings".into(),
            "gear",
        ));
        commands.push((
            Command::ToggleTheme,
            "Toggle light or dark theme".into(),
            "Appearance".into(),
            "moon",
        ));
        commands.retain(|(_, label, group, _)| {
            format!("{label} {group}")
                .to_lowercase()
                .contains(&self.palette_text)
        });
        commands
    }

    fn run(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        match command {
            Command::Open(view) => self.open_in(view, cx),
            Command::TogglePause => self.toggle_pause(),
            Command::Stop => self.history.stop(),
            Command::SwitchLayout => self.set_layout(Layout::Industrial),
            Command::FailedRequests => {
                self.net_status = 2;
                self.open(View::Network);
            }
            Command::ErrorLogs => {
                self.log_levels = [false, false, false, true];
                self.open(View::Logs);
            }
            Command::ToggleTheme => self.set_theme(Some(!is_dark())),
            Command::DemoEvent => {
                self.history.current.append();
                self.open(View::Store);
            }
        }
        self.close_palette(window, cx);
    }

    fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette = Some(0);
        self.palette_query.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.focus(window, cx);
        });
    }

    fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.take().is_some() {
            self.focus.focus(window);
        }
        cx.notify();
    }

    fn btn(
        &self,
        id: impl Into<SharedString>,
        label: impl IntoElement,
        kind: Btn,
        cx: &mut Context<Self>,
        f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let (bg, fg, border) = match kind {
            Btn::Default => (color("surface"), color("fg"), color("line")),
            Btn::Primary => (color("accent"), color("accent-fg"), color("accent")),
            Btn::Ghost => (transparent_black(), color("muted"), transparent_black()),
            Btn::On => (
                color("accent-soft"),
                color("accent"),
                color("accent").opacity(0.35),
            ),
        };
        row()
            .id(id.into())
            .flex_none()
            .gap(px(6.))
            .h(px(28.))
            .px(px(10.))
            .rounded(px(7.))
            .border_1()
            .border_color(border)
            .bg(bg)
            .text_color(fg)
            .font_weight(FontWeight::MEDIUM)
            .cursor_pointer()
            .whitespace_nowrap()
            .focusable()
            .tab_stop(true)
            .focus(|s| s.border_color(color("accent")))
            .when(kind != Btn::Primary && kind != Btn::On, |d| {
                d.hover(|s| s.bg(color("surface-2")).border_color(color("line")))
            })
            .child(label)
            .on_click(cx.listener(move |this, _, window, cx| {
                f(this, window, cx);
                cx.notify();
            }))
    }

    fn pause_btn(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        (!self.history.stopped()).then(|| {
            let paused = self.history.current.pinned.is_some();
            self.btn(
                "pause",
                if paused { "▶ Resume" } else { "❚❚ Pause" },
                if paused { Btn::On } else { Btn::Default },
                cx,
                |s, _, _| s.toggle_pause(),
            )
        })
    }

    fn stop_btn(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        self.btn(
            "stop",
            if self.history.stopped() {
                "■ Stopped"
            } else {
                "■ Stop"
            },
            Btn::Default,
            cx,
            |s, _, _| s.history.stop(),
        )
    }

    /// Segmented control; `f` receives the chosen index.
    fn seg(
        &self,
        id: &str,
        labels: &[&str],
        selected: usize,
        cx: &mut Context<Self>,
        f: impl Fn(&mut Self, usize) + Clone + 'static,
    ) -> Div {
        let last = labels.len() - 1;
        row()
            .flex_none()
            .border_1()
            .border_color(color("line"))
            .rounded(px(7.))
            .overflow_hidden()
            .children(labels.iter().enumerate().map(|(index, label)| {
                let on = index == selected;
                let f = f.clone();
                div()
                    .id(SharedString::from(format!("{id}-{index}")))
                    .px(px(9.))
                    .py(px(4.))
                    .text_size(px(12.))
                    .cursor_pointer()
                    .when(index != last, |d| {
                        d.border_r_1().border_color(color("line"))
                    })
                    .bg(color(if on { "accent-soft" } else { "surface" }))
                    .text_color(color(if on { "accent" } else { "muted" }))
                    .when(on, |d| d.font_weight(FontWeight::MEDIUM))
                    .when(!on, |d| {
                        d.hover(|s| s.bg(color("surface-2")).text_color(color("fg")))
                    })
                    .child(label.to_string())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        f(this, index);
                        cx.notify();
                    }))
            }))
    }
}

/// Toggle chip with a colored swatch and a count, used for log levels and state sources.
fn toggle_chip(
    id: impl Into<SharedString>,
    label: &str,
    count: usize,
    swatch: Hsla,
    on: bool,
) -> Stateful<Div> {
    {
        row()
            .id(id.into())
            .flex_none()
            .gap(px(6.))
            .px(px(9.))
            .py(px(4.))
            .rounded(px(7.))
            .border_1()
            .border_color(color(if on { "line-2" } else { "line" }))
            .bg(color(if on { "surface-2" } else { "surface" }))
            .text_color(color(if on { "fg" } else { "muted" }))
            .text_size(px(12.))
            .cursor_pointer()
            .child(
                div()
                    .size(px(8.))
                    .rounded(px(2.))
                    .bg(swatch.opacity(if on { 1. } else { 0.3 })),
            )
            .child(label.to_owned())
            .child(muted(count.to_string()))
    }
}

impl Debugger {
    fn tabs(
        &self,
        id: &str,
        labels: &[String],
        selected: usize,
        cx: &mut Context<Self>,
        f: impl Fn(&mut Self, usize) + Clone + 'static,
    ) -> Div {
        row()
            .gap(px(2.))
            .children(labels.iter().enumerate().map(|(index, label)| {
                let on = index == selected;
                let f = f.clone();
                div()
                    .id(SharedString::from(format!("{id}-{index}")))
                    .px(px(10.))
                    .py(px(7.))
                    .border_b_2()
                    .border_color(if on {
                        color("accent")
                    } else {
                        transparent_black()
                    })
                    .text_color(color(if on { "fg" } else { "muted" }))
                    .when(on, |d| d.font_weight(FontWeight::MEDIUM))
                    .cursor_pointer()
                    .whitespace_nowrap()
                    .child(label.clone())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        f(this, index);
                        cx.notify();
                    }))
            }))
    }

    fn field(&self, input: &Entity<InputState>, window: &Window, cx: &App) -> Div {
        let focused = input.read(cx).focus_handle(cx).is_focused(window);
        row()
            .gap(px(6.))
            .px(px(9.))
            .h(px(30.))
            .flex_1()
            .min_w(px(180.))
            .max_w(px(340.))
            .border_1()
            .border_color(color(if focused { "accent" } else { "line" }))
            .rounded(px(7.))
            .bg(color("surface"))
            .child(icon("search", 14.).text_color(color("faint")))
            .child(Input::new(input).appearance(false).flex_1())
    }

    fn view_head(&self, title: &str, description: &str, tools: Vec<AnyElement>) -> Div {
        row()
            .flex_none()
            .items_end()
            .gap_3()
            .px_4()
            .pt(px(14.))
            .pb(px(10.))
            .child(
                col()
                    .flex_1()
                    .child(
                        div()
                            .text_size(px(17.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title.to_owned()),
                    )
                    .child(muted(description.to_owned()).mt(px(2.)).max_w(px(560.))),
            )
            .child(row().flex_none().gap(px(6.)).children(tools))
    }

    fn filters_bar(&self) -> Div {
        row()
            .flex_none()
            .flex_wrap()
            .gap_2()
            .px_4()
            .pb(px(10.))
            .border_b_1()
            .border_color(color("line"))
    }

    fn split(&self, pane: impl IntoElement, detail: impl IntoElement) -> Div {
        div().flex().flex_1().min_h_0().child(pane).child(
            col()
                .w(relative(0.4))
                .min_w(px(320.))
                .flex_none()
                .border_l_1()
                .border_color(color("line"))
                .bg(color("surface"))
                .child(detail),
        )
    }

    /// Detail header with a title, optional actions and tabs.
    fn detail_head(&self, title: impl IntoElement, actions: Option<Div>, tabs: Option<Div>) -> Div {
        col()
            .flex_none()
            .px(px(14.))
            .pt(px(12.))
            .border_b_1()
            .border_color(color("line"))
            .child(row().gap_2().child(title))
            .child(match actions {
                Some(actions) => actions.my(px(10.)),
                None => div().h(px(10.)),
            })
            .children(tabs)
    }

    fn placeholder(&self, view: View) -> Div {
        let (title, description, icon_name, message) = match view {
            View::Layout => (
                "Layout",
                "Component tree, live preview and style inspector for the visible screen.",
                "layout",
                "Layout inspection is not captured yet. It needs a component tree protocol in the React Native package.",
            ),
            View::Storage => (
                "AsyncStorage",
                "Key/value pairs persisted on the device.",
                "storage",
                "AsyncStorage is not captured yet. Reading and editing keys needs a storage bridge in the React Native package.",
            ),
            View::Performance => (
                "Performance",
                "UI and JS thread frame rate, memory and slow renders.",
                "perf",
                "Performance metrics are not captured yet. Frame rate and memory sampling need native collectors.",
            ),
            _ => (
                "Crashes",
                "Fatal errors and JS exceptions, grouped with symbolicated traces.",
                "crash",
                "Crash reports are not captured yet. Exceptions need an error handler in the React Native package.",
            ),
        };
        col()
            .flex_1()
            .child(self.view_head(
                title,
                description,
                vec![pill("Coming soon", Tone::Plain).into_any_element()],
            ))
            .child(
                col()
                    .flex_1()
                    .border_t_1()
                    .border_color(color("line"))
                    .child(empty_state(icon_name, message)),
            )
    }

    /// Sessions offered by a picker: slot to show, label, detail and whether it is on screen.
    fn picker_options(&self, kind: Picker) -> Vec<PickerOption> {
        picker_options(kind, &self.history.sessions(), self.live)
    }

    fn picker(&self, kind: Picker, cx: &mut Context<Self>) -> Stateful<Div> {
        let label = match kind {
            Picker::Device => "Device",
            Picker::App => "App",
        };
        let value = self
            .picker_options(kind)
            .into_iter()
            .find(|option| option.selected)
            .map(|option| option.label)
            .unwrap_or_default();
        let open = self.menu == Some(kind);
        row()
            .id(SharedString::from(format!("picker-{label}")))
            .debug_selector(move || format!("picker-{label}"))
            .relative()
            // Long device and app names truncate so the palette and theme
            // buttons stay on screen at the minimum window width.
            .flex_shrink()
            .min_w(px(96.))
            .max_w(px(240.))
            .items_end()
            .gap_2()
            .px(px(10.))
            .py(px(5.))
            .border_1()
            .border_color(color(if open { "accent" } else { "line" }))
            .rounded(px(8.))
            .bg(color("surface"))
            .cursor_pointer()
            .when(!open, |d| d.hover(|s| s.border_color(color("line-2"))))
            .child(
                col()
                    .flex_1()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(10.))
                            .line_height(px(10.))
                            .text_color(color("faint"))
                            .child(label.to_uppercase()),
                    )
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .line_height(px(16.))
                            .truncate()
                            .child(value),
                    ),
            )
            .child(icon("caret", 14.).mb(px(1.)).text_color(color("muted")))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.menu = if this.menu == Some(kind) {
                    None
                } else {
                    Some(kind)
                };
                cx.notify();
            }))
            .when(open, |d| {
                d.child(
                    div().absolute().top(relative(1.)).left(px(-1.)).child(
                        deferred(
                            anchored()
                                .snap_to_window()
                                .child(self.picker_menu(kind, cx)),
                        )
                        .with_priority(2),
                    ),
                )
            })
    }

    fn picker_menu(&self, kind: Picker, cx: &mut Context<Self>) -> Stateful<Div> {
        let options = self.picker_options(kind);
        let single = options.len() == 1;
        let mut menu = col()
            .id("picker-menu")
            .mt_1()
            .min_w(px(260.))
            .p_1()
            .bg(color("surface"))
            .border_1()
            .border_color(color("line-2"))
            .rounded(px(8.))
            .shadow_lg()
            .occlude();
        for (
            index,
            PickerOption {
                slot,
                label,
                detail,
                selected,
            },
        ) in options.into_iter().enumerate()
        {
            let live = detail.starts_with('●');
            menu = menu.child(
                row()
                    .id(SharedString::from(format!("picker-option-{index}")))
                    .gap_2()
                    .px_2()
                    .py(px(6.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .when(selected, |d| d.bg(color("sel")))
                    .when(!selected, |d| d.hover(|s| s.bg(color("surface-2"))))
                    .child(if selected {
                        icon("check", 14.)
                            .text_color(color("accent"))
                            .into_any_element()
                    } else {
                        div().size(px(14.)).flex_none().into_any_element()
                    })
                    .child(
                        col()
                            .min_w_0()
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .whitespace_nowrap()
                                    .child(label),
                            )
                            .child(
                                text(detail, if live { "ok" } else { "faint" })
                                    .text_size(px(11.5))
                                    .whitespace_nowrap(),
                            ),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(slot) = slot {
                            this.history.show(slot);
                        }
                        this.menu = None;
                        cx.notify();
                    })),
            );
        }
        if single {
            menu = menu.child(
                faint(match kind {
                    Picker::Device => "Other devices appear here when they connect.",
                    Picker::App => "Other apps on this device appear here when they connect.",
                })
                .text_size(px(11.5))
                .px_2()
                .pt_1()
                .pb(px(6.))
                .mt_1()
                .border_t_1()
                .border_color(color("line")),
            );
        }
        menu
    }

    fn top_bar(&self, cx: &mut Context<Self>) -> Div {
        let session = &self.history.current.session;
        let (connection, tone) = if self.bridge_error {
            ("Port 7410 unavailable", Tone::Err)
        } else if self.history.current.connected {
            (
                if self.live {
                    "Connected · Live"
                } else {
                    "Connected · Demo"
                },
                Tone::Ok,
            )
        } else if self.live && session.events.is_empty() {
            ("Waiting for app", Tone::Warn)
        } else {
            ("Disconnected", Tone::Err)
        };
        let fg = match tone {
            Tone::Ok => color("ok"),
            Tone::Warn => color("warn"),
            _ => color("err"),
        };
        let bg = match tone {
            Tone::Ok => color("ok-soft"),
            Tone::Warn => color("warn-soft"),
            _ => color("err-soft"),
        };
        row()
            .flex_none()
            .gap_3()
            .pl(px(84.))
            .pr_3()
            .py_2()
            .min_h(px(52.))
            .bg(color("surface-2"))
            .border_b_1()
            .border_color(color("line"))
            .window_control_area(WindowControlArea::Drag)
            .child(
                row()
                    .flex_none()
                    .gap_2()
                    .mr_1()
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(
                        row()
                            .size(px(22.))
                            .rounded_full()
                            .justify_center()
                            .bg(color("accent"))
                            .child(icon("waves", 18.).text_color(color("accent-fg"))),
                    )
                    .child("React Native Turbo Debugger"),
            )
            .child(self.picker(Picker::Device, cx))
            .child(self.picker(Picker::App, cx))
            .child(
                row()
                    .flex_none()
                    .gap(px(6.))
                    .px(px(10.))
                    .py(px(4.))
                    .rounded_full()
                    .bg(bg)
                    .text_color(fg)
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .whitespace_nowrap()
                    .child(
                        div()
                            .size(px(7.))
                            .rounded_full()
                            .bg(fg)
                            .border_2()
                            .border_color(fg.opacity(0.25)),
                    )
                    .child(connection),
            )
            .child(div().flex_1())
            .child(
                self.btn(
                    "open-palette",
                    row()
                        .gap(px(6.))
                        .child(icon("search", 14.).text_color(color("muted")))
                        .child("Search or run…"),
                    Btn::Ghost,
                    cx,
                    |s, window, cx| s.open_palette(window, cx),
                )
                .debug_selector(|| "open-palette".to_owned())
                .min_w(px(200.))
                .justify_between()
                .font_weight(FontWeight::NORMAL)
                .child(kbd("⌘K")),
            )
            .child(
                self.btn(
                    "theme",
                    icon("moon", 14.).text_color(color("muted")),
                    Btn::Default,
                    cx,
                    |s, _, _| s.set_theme(Some(!is_dark())),
                )
                .debug_selector(|| "theme".to_owned()),
            )
    }

    fn rail(&self, cx: &mut Context<Self>) -> Div {
        let network_failures = self
            .history
            .current
            .visible()
            .filter(|e| network::failed(e, self.history.current.cursor()))
            .count();
        let networks = self
            .history
            .current
            .visible()
            .filter(|e| matches!(e.data, Data::Network { .. }))
            .count();
        let level_count = |level: &str| {
            self.history
                .current
                .visible()
                .filter_map(|e| e.log(false).or_else(|| e.log(true)))
                .filter(|log| log.level.eq_ignore_ascii_case(level))
                .count()
        };
        let (errors, warnings) = (level_count("ERROR"), level_count("WARN"));
        let states = self.history.current.visible_states([true; 3]).count();
        let mut rail = col()
            .w(px(RAIL_WIDTH))
            .flex_none()
            .gap(px(14.))
            .px_2()
            .py(px(10.))
            .border_r_1()
            .border_color(color("line"))
            .bg(color("surface"));
        let mut group: Option<(&str, Div)> = None;
        for (index, (view, name, icon_name, heading)) in PLUGINS.iter().enumerate() {
            if group.as_ref().is_none_or(|(current, _)| current != heading) {
                if let Some((_, finished)) = group.take() {
                    rail = rail.child(finished);
                }
                group = Some((
                    heading,
                    col().gap(px(1.)).child(
                        div()
                            .px_2()
                            .mb_1()
                            .text_size(px(10.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(color("faint"))
                            .child(heading.to_uppercase()),
                    ),
                ));
            }
            let badge = match view {
                View::Network if network_failures > 0 => {
                    Some(badge(network_failures.to_string(), Tone::Err))
                }
                View::Network => Some(badge(networks.to_string(), Tone::Plain)),
                View::Logs if errors > 0 => Some(badge(errors.to_string(), Tone::Err)),
                View::Logs if warnings > 0 => Some(badge(warnings.to_string(), Tone::Warn)),
                View::Store => Some(badge(states.to_string(), Tone::Plain)),
                _ => None,
            };
            let active = self.view == *view;
            let view = *view;
            let item = row()
                .id(SharedString::from(format!("rail-{index}")))
                .gap(px(9.))
                .px_2()
                .py(px(6.))
                .rounded(px(7.))
                .cursor_pointer()
                .text_color(color(if active { "fg" } else { "muted" }))
                .when(active, |d| {
                    d.bg(color("sel")).font_weight(FontWeight::MEDIUM)
                })
                .when(!active, |d| {
                    d.hover(|s| s.bg(color("surface-2")).text_color(color("fg")))
                })
                .child(icon(icon_name, 16.).text_color(color(if active {
                    "accent"
                } else {
                    "muted"
                })))
                .child(div().flex_1().whitespace_nowrap().child(*name))
                .children(badge)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.open_in(view, cx);
                    cx.notify();
                }));
            group = group.map(|(heading, d)| (heading, d.child(item)));
        }
        if let Some((_, finished)) = group {
            rail = rail.child(finished);
        }
        let active = self.view == View::Settings;
        rail.child(
            col()
                .gap(px(1.))
                .child(
                    div()
                        .px_2()
                        .mb_1()
                        .text_size(px(10.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(color("faint"))
                        .child("GENERAL"),
                )
                .child(
                    row()
                        .id("rail-settings")
                        .gap(px(9.))
                        .px_2()
                        .py(px(6.))
                        .rounded(px(7.))
                        .cursor_pointer()
                        .text_color(color(if active { "fg" } else { "muted" }))
                        .when(active, |d| {
                            d.bg(color("sel")).font_weight(FontWeight::MEDIUM)
                        })
                        .when(!active, |d| {
                            d.hover(|s| s.bg(color("surface-2")).text_color(color("fg")))
                        })
                        .child(icon("gear", 16.).text_color(color(if active {
                            "accent"
                        } else {
                            "muted"
                        })))
                        .child(div().flex_1().child("Settings"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.open(View::Settings);
                            cx.notify();
                        })),
                ),
        )
        .child(
            row()
                .mt_auto()
                .flex_wrap()
                .gap_1()
                .p(px(10.))
                .border_1()
                .border_color(color("line-2"))
                .rounded(px(8.))
                .text_size(px(12.))
                .text_color(color("muted"))
                .child(
                    div()
                        .text_color(color("fg"))
                        .font_weight(FontWeight::MEDIUM)
                        .child("Tip:"),
                )
                .child("press")
                .child(kbd("⌘K"))
                .child("to jump to any plugin or action."),
        )
    }

    fn status_bar(&self) -> Div {
        let (label, recording) = if self.history.stopped() {
            ("Stopped", false)
        } else if self.history.current.pinned.is_some() {
            ("Paused", false)
        } else {
            ("Recording", true)
        };
        let dot =
            div()
                .size(px(7.))
                .rounded_full()
                .bg(color(if recording { "err" } else { "faint" }));
        let dot = if recording {
            dot.with_animation(
                "recording",
                Animation::new(Duration::from_millis(1600)).repeat(),
                |d, t| d.opacity(1. - 0.65 * (1. - (2. * t - 1.).abs())),
            )
            .into_any_element()
        } else {
            dot.into_any_element()
        };
        let session = &self.history.current.session;
        row()
            .flex_none()
            .gap_4()
            .px_3()
            .py(px(5.))
            .border_t_1()
            .border_color(color("line"))
            .bg(color("surface-2"))
            .text_size(px(11.5))
            .text_color(color("muted"))
            .whitespace_nowrap()
            .overflow_hidden()
            .child(row().gap(px(5.)).child(dot).child(label))
            .child(if self.live {
                if self.bridge_error {
                    text("● Bridge unavailable", "err")
                } else {
                    text(format!("● Bridge 127.0.0.1:{}", bridge::PORT), "ok")
                }
            } else {
                text("● Demo session", "ok")
            })
            .child(format!("{} · {}", session.app, session.device))
            .child(format!("Cursor {}", time(self.history.current.cursor())))
            .child(format!("{} events", self.history.current.visible().count()))
    }

    fn palette_overlay(&self, selected: usize, cx: &mut Context<Self>) -> Stateful<Div> {
        let commands = self.commands();
        let selected = selected.min(commands.len().saturating_sub(1));
        let mut list = scroll("palette-list").max_h(px(340.)).p(px(6.));
        if commands.is_empty() {
            list = list.child(empty_state("search", "No results"));
        }
        for (index, (command, label, group, icon_name)) in commands.into_iter().enumerate() {
            list = list.child(
                row()
                    .id(SharedString::from(format!("palette-{index}")))
                    .gap(px(10.))
                    .px(px(10.))
                    .py_2()
                    .rounded(px(7.))
                    .cursor_pointer()
                    .when(index == selected, |d| d.bg(color("sel")))
                    .hover(|s| s.bg(color("sel")))
                    .child(icon(icon_name, 15.).text_color(color("muted")))
                    .child(label)
                    .child(div().flex_1())
                    .child(faint(group).text_size(px(11.)))
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.run(command, window, cx)),
                    ),
            );
        }
        div()
            .id("palette-backdrop")
            .absolute()
            .inset_0()
            .flex()
            .justify_center()
            .pt(relative(0.12))
            .bg(color("fg").opacity(0.28))
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.close_palette(window, cx)),
            )
            .child(
                col()
                    .id("palette")
                    .w(px(560.))
                    .h_auto()
                    .max_h(px(460.))
                    .bg(color("surface"))
                    .border_1()
                    .border_color(color("line-2"))
                    .rounded(px(12.))
                    .shadow_lg()
                    .overflow_hidden()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .px_4()
                            .py_3()
                            .text_size(px(15.))
                            .border_b_1()
                            .border_color(color("line"))
                            .child(Input::new(&self.palette_query).appearance(false)),
                    )
                    .child(list)
                    .child(
                        row()
                            .gap(px(14.))
                            .px(px(14.))
                            .py_2()
                            .border_t_1()
                            .border_color(color("line"))
                            .bg(color("surface-2"))
                            .text_size(px(11.5))
                            .text_color(color("muted"))
                            .child(row().gap_1().child(kbd("↑")).child(kbd("↓")).child("move"))
                            .child(row().gap_1().child(kbd("↵")).child("open"))
                            .child(row().gap_1().child(kbd("esc")).child("close")),
                    ),
            )
    }

    fn move_request(&mut self, delta: isize) {
        let ids: Vec<_> = self
            .network_requests()
            .into_iter()
            .map(|e| e.id.clone())
            .collect();
        move_in(&ids, &mut self.history.current.request, delta);
    }

    fn move_action(&mut self, delta: isize) {
        let ids: Vec<_> = self
            .history
            .current
            .visible_states(self.state_sources)
            .rev()
            .map(|e| e.id.clone())
            .collect();
        move_in(&ids, &mut self.history.current.action, delta);
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // A Devices dialog owns the keyboard until it closes.
        if self.studio.modal_open() {
            return;
        }
        let keystroke = &event.keystroke;
        let key = keystroke.key.as_str();
        if keystroke.modifiers.platform && key == "k" {
            if self.palette.is_some() {
                self.close_palette(window, cx);
            } else {
                self.open_palette(window, cx);
            }
            cx.stop_propagation();
            return;
        }
        if key == "escape" && self.menu.take().is_some() {
            cx.notify();
            return;
        }
        if let Some(selected) = self.palette {
            let count = self.commands().len();
            match key {
                "escape" => self.close_palette(window, cx),
                "up" => self.palette = Some(selected.saturating_sub(1)),
                "down" => self.palette = Some((selected + 1).min(count.saturating_sub(1))),
                "enter" => {
                    if let Some((command, ..)) = self.commands().get(selected) {
                        self.run(*command, window, cx);
                    }
                }
                _ => return,
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if keystroke.modifiers.platform || keystroke.modifiers.alt {
            if let Some((view, ..)) = key
                .parse::<usize>()
                .ok()
                .and_then(|n| PLUGINS.get(n.wrapping_sub(1)))
            {
                self.open_in(*view, cx);
                cx.notify();
            }
            return;
        }
        let delta = match key {
            "up" => -1,
            "down" => 1,
            _ => return,
        };
        match self.view {
            View::Network => self.move_request(delta),
            View::Store => self.move_action(delta),
            _ => return,
        }
        cx.notify();
    }
}

fn move_in(ids: &[String], selected: &mut Option<String>, delta: isize) {
    if ids.is_empty() {
        return;
    }
    let next = match ids.iter().position(|id| Some(id) == selected.as_ref()) {
        Some(index) => index.saturating_add_signed(delta).min(ids.len() - 1),
        None => 0,
    };
    *selected = Some(ids[next].clone());
}

/// A row in the Device or App picker. `slot` is the archive slot to show, or `None` for the session
/// on screen.
#[derive(Debug, PartialEq)]
struct PickerOption {
    slot: Option<usize>,
    label: String,
    detail: String,
    selected: bool,
}

/// Device rows group every session from one device. App rows list each session on the current device
/// separately, numbering repeated runs of the same app so every session stays reachable.
fn picker_options(kind: Picker, sessions: &[SessionEntry], live_bridge: bool) -> Vec<PickerOption> {
    let Some(current) = sessions.iter().find(|entry| entry.slot.is_none()) else {
        return Vec::new();
    };
    let state = |entries: &[&SessionEntry]| {
        if entries
            .iter()
            .any(|entry| entry.receiving && entry.connected)
        {
            "● Live"
        } else if !live_bridge {
            "Demo session"
        } else {
            "Ended"
        }
    };
    match kind {
        Picker::Device => {
            let mut options: Vec<PickerOption> = Vec::new();
            for entry in sessions {
                let label = &entry.session.device;
                if options.iter().any(|option| option.label == *label) {
                    continue;
                }
                let matching: Vec<_> = sessions
                    .iter()
                    .filter(|other| other.session.device == *label)
                    .collect();
                let selected = matching.iter().any(|other| other.slot.is_none());
                // Prefer the session on screen, then the one receiving updates, then the newest.
                let slot = if selected {
                    None
                } else {
                    matching
                        .iter()
                        .find(|other| other.receiving)
                        .or(matching.last())
                        .and_then(|other| other.slot)
                };
                let mut apps: Vec<_> = matching
                    .iter()
                    .map(|other| other.session.app.clone())
                    .collect();
                apps.dedup();
                options.push(PickerOption {
                    slot,
                    label: label.clone(),
                    detail: format!("{} · {}", state(&matching), apps.join(", ")),
                    selected,
                });
            }
            options
        }
        Picker::App => {
            let on_device: Vec<_> = sessions
                .iter()
                .filter(|entry| entry.session.device == current.session.device)
                .collect();
            on_device
                .iter()
                .map(|entry| {
                    let runs: Vec<_> = on_device
                        .iter()
                        .filter(|other| other.session.app == entry.session.app)
                        .collect();
                    let label = if runs.len() > 1 {
                        let run = runs
                            .iter()
                            .position(|other| other.slot == entry.slot)
                            .unwrap_or(0);
                        format!("{} · run {}", entry.session.app, run + 1)
                    } else {
                        entry.session.app.clone()
                    };
                    PickerOption {
                        slot: entry.slot,
                        label,
                        detail: format!(
                            "{} · {} event{}",
                            state(&[*entry]),
                            entry.session.events.len(),
                            if entry.session.events.len() == 1 {
                                ""
                            } else {
                                "s"
                            }
                        ),
                        selected: entry.slot.is_none(),
                    }
                })
                .collect()
        }
    }
}

impl Render for Debugger {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_theme(window, cx);
        self.defer_studio_focus_check(window, cx);
        self.history.current.reconcile_action(self.state_sources);
        match self.layout {
            Layout::Tidepool => self.tidepool(window, cx),
            Layout::Industrial => self.industrial(window, cx),
        }
    }
}

impl Debugger {
    fn tidepool(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        self.palette_text = self.palette_query.read(cx).value().to_lowercase();
        self.net_text = self.net_query.read(cx).value().to_lowercase();
        let content = match self.view {
            View::Network => self.network_view(window, cx),
            View::Logs => self.logs_view(window, cx),
            View::Store => self.store_view(window, cx),
            View::Settings => self.settings_view(cx),
            View::Devices => self.tidepool_devices(window, cx),
            view => self.placeholder(view),
        };
        col()
            .id("debugger")
            .relative()
            .track_focus(&self.focus)
            .size_full()
            .font_family(SANS)
            .text_size(px(13.))
            .line_height(px(19.))
            .text_color(color("fg"))
            .bg(color("surface"))
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if this.palette.is_none()
                    && this.devices_view()
                    && this.studio_key(event, window, cx)
                {
                    cx.stop_propagation();
                    return;
                }
                let key = event.keystroke.key.as_str();
                let palette_key =
                    this.palette.is_some() && matches!(key, "escape" | "up" | "down" | "enter");
                if palette_key || (event.keystroke.modifiers.platform && key == "k") {
                    this.on_key(event, window, cx);
                }
            }))
            .on_key_down(cx.listener(Self::on_key))
            .child(self.top_bar(cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(self.rail(cx))
                    .child(col().flex_1().child(content)),
            )
            .child(self.status_bar())
            .when(self.menu.is_some(), |d| {
                let viewport = window.viewport_size();
                d.child(
                    deferred(
                        anchored().position(point(px(0.), px(0.))).child(
                            div()
                                .id("picker-backdrop")
                                .w(viewport.width)
                                .h(viewport.height)
                                .occlude()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.menu = None;
                                        cx.notify();
                                    }),
                                ),
                        ),
                    )
                    .with_priority(1),
                )
            })
            .when(self.devices_view(), |d| {
                d.children(self.tidepool_dialog(window, cx))
            })
            .when_some(self.palette, |d, selected| {
                d.child(self.palette_overlay(selected, cx))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{Layout, Picker, PickerOption, Prefs, picker_options};
    use crate::{
        app::{Capture, History},
        bridge::{Message, Update},
    };

    #[test]
    fn prefs_round_trip_and_tolerate_missing_fields() {
        let json = serde_json::to_string(&Prefs {
            layout: Some(Layout::Industrial),
            dark: Some(false),
        })
        .unwrap();
        assert_eq!(json, r#"{"layout":"industrial","dark":false}"#);
        let empty: Prefs = serde_json::from_str("{}").unwrap();
        assert!(empty.layout.is_none() && empty.dark.is_none());
    }

    #[test]
    fn changing_one_preference_keeps_the_other_saved_value() {
        let dir = std::env::temp_dir().join(format!("rntd-prefs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        Prefs {
            layout: Some(Layout::Industrial),
            dark: None,
        }
        .save_to(&path);

        // A run launched with RNTD_LAYOUT=tidepool changes only the theme.
        Prefs::update_at(&path, |prefs| prefs.dark = Some(true));
        let saved = Prefs::load_from(&path);
        assert_eq!(saved.layout, Some(Layout::Industrial));
        assert_eq!(saved.dark, Some(true));

        // An explicit layout change is still saved, and keeps the theme.
        Prefs::update_at(&path, |prefs| prefs.layout = Some(Layout::Tidepool));
        let saved = Prefs::load_from(&path);
        assert_eq!(saved.layout, Some(Layout::Tidepool));
        assert_eq!(saved.dark, Some(true));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn every_run_of_the_same_app_and_device_can_be_reopened() {
        let hello = || {
            Update::Message(Message::Hello {
                version: 1,
                app: "Demo".into(),
                device: "iPhone".into(),
                platform: "iOS".into(),
            })
        };
        let start = |id: &str| {
            Update::Message(Message::Start {
                id: id.into(),
                at_ms: 1,
                method: "GET".into(),
                path: format!("localhost/{id}"),
                correlation_id: None,
            })
        };
        let mut history = History::new(Capture::live());
        history.ingest(hello());
        history.ingest(start("first"));
        history.ingest(Update::Disconnected);
        history.ingest(hello());
        history.ingest(start("second"));

        let apps = |history: &History| picker_options(Picker::App, &history.sessions(), true);
        let options = apps(&history);
        let labels: Vec<_> = options.iter().map(|option| option.label.as_str()).collect();
        assert_eq!(labels, ["Demo · run 1", "Demo · run 2"]);
        assert_eq!(
            options[1],
            PickerOption {
                slot: None,
                label: "Demo · run 2".into(),
                detail: "● Live · 1 event".into(),
                selected: true,
            }
        );
        let devices = picker_options(Picker::Device, &history.sessions(), true);
        assert_eq!(devices.len(), 1);

        let mut opened = Vec::new();
        for run in 0..2 {
            if let Some(slot) = apps(&history)[run].slot {
                history.show(slot);
            }
            assert!(apps(&history)[run].selected);
            opened.push(history.current.session.events[0].id.clone());
        }
        assert_eq!(opened, ["first", "second"]);
    }
}
