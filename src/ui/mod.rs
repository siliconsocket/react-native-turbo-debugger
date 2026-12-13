mod code;
mod console;
mod investigation;
mod studio;
mod studio_art;
mod theme;

use crate::launcher::LauncherError;
use crate::studio::StudioProviders;
use crate::{app::Capture, bridge, mock, session::*};
use gpui::{prelude::*, *};
use gpui_component::{Sizable, Theme, input::InputState, switch::Switch};
use std::collections::HashSet;
pub use studio_art::StudioAssets;
use theme::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Panel {
    Network,
    Preview,
    Logs { native: bool },
    Timeline,
    History,
    Inspector,
    Details,
}

#[derive(Debug, PartialEq, Eq)]
enum KeyAction {
    RestorePanel,
    Navigate { state: bool },
    SetNative(bool),
    ToggleDrawer,
    Move(isize),
    CloseDrawer,
}

fn key_action(
    state_view: bool,
    devices_view: bool,
    maximized: bool,
    platform_modifier: bool,
    key: &str,
) -> Option<KeyAction> {
    if key == "escape" && maximized {
        return Some(KeyAction::RestorePanel);
    }
    let state_visible = state_view && !devices_view;
    if platform_modifier {
        return match key {
            "1" => Some(KeyAction::Navigate { state: false }),
            "2" => Some(KeyAction::Navigate { state: true }),
            "j" => Some(KeyAction::SetNative(false)),
            "n" => Some(KeyAction::SetNative(true)),
            "d" if state_visible => Some(KeyAction::ToggleDrawer),
            _ => None,
        };
    }
    if !state_visible {
        return None;
    }
    match key {
        "up" => Some(KeyAction::Move(-1)),
        "down" => Some(KeyAction::Move(1)),
        "escape" => Some(KeyAction::CloseDrawer),
        _ => None,
    }
}

pub struct Debugger {
    studio: studio::Studio,
    devices_view: bool,
    maximized: Option<Panel>,
    capture: Capture,
    live: bool,
    bridge_error: bool,
    state_view: bool,
    tab: usize,
    native: bool,
    drawer: bool,
    filters: [Entity<InputState>; 2],
    state_sources: [bool; 3],
    levels: [usize; 2],
    expanded: HashSet<String>,
    focus: FocusHandle,
}

impl Debugger {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::with_studio(window, cx, StudioProviders::local())
    }

    /// Inject the independently configured platform slots; constructing the
    /// debugger does not access either provider.
    pub fn with_studio(
        window: &mut Window,
        cx: &mut Context<Self>,
        providers: StudioProviders,
    ) -> Self {
        Self::with_session(
            window,
            cx,
            providers,
            std::env::var("RNTD_LIVE").as_deref() == Ok("1"),
            &std::env::var("RNTD_SCENARIO").unwrap_or_default(),
            std::env::var("RNTD_VIEW").as_deref() == Ok("state"),
        )
    }

    fn with_session(
        window: &mut Window,
        cx: &mut Context<Self>,
        providers: StudioProviders,
        live: bool,
        scenario: &str,
        state_view: bool,
    ) -> Self {
        Theme::global_mut(cx).highlight_theme = code::syntax_theme();
        let mut bridge_error = false;
        let capture = if live {
            match bridge::listen() {
                Ok(receiver) => {
                    cx.spawn(async move |this, cx| {
                        loop {
                            Timer::after(std::time::Duration::from_millis(40)).await;
                            let updates: Vec<_> = receiver.try_iter().take(256).collect();
                            if updates.is_empty() {
                                continue;
                            }
                            if this
                                .update(cx, |this, cx| {
                                    for update in updates {
                                        this.capture.ingest(update);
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
            let mut capture = Capture::new(mock::scenario(scenario));
            capture.connected = scenario != "disconnected";
            capture
        };
        let filters = std::array::from_fn(|_| {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder("Filter text…"));
            cx.subscribe(&input, |_, _, _: &gpui_component::input::InputEvent, cx| {
                cx.notify()
            })
            .detach();
            input
        });
        let focus = cx.focus_handle();
        focus.focus(window);
        Self {
            studio: studio::Studio::new(providers, window, cx),
            devices_view: false,
            maximized: None,
            capture,
            live,
            bridge_error,
            state_view,
            tab: 0,
            native: false,
            drawer: false,
            filters,
            state_sources: [true; 3],
            levels: [0; 2],
            expanded: HashSet::new(),
            focus,
        }
    }

    fn navigate(&mut self, state: bool) {
        self.studio.leave();
        self.maximized = None;
        self.devices_view = false;
        self.state_view = state;
    }

    fn panel_control(&self, panel: Panel, cx: &mut Context<Self>) -> Stateful<Div> {
        let active = self.maximized == Some(panel);
        self.button(
            format!("maximize-{panel:?}"),
            if active { "Restore" } else { "Expand" },
            active,
            cx,
            move |s, _| s.maximized = if active { None } else { Some(panel) },
        )
    }

    fn button(
        &self,
        id: impl Into<String>,
        label: impl Into<String>,
        active: bool,
        cx: &mut Context<Self>,
        f: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let id = id.into();
        row()
            .debug_selector(|| id.clone())
            .id(SharedString::from(id))
            .when(!self.studio.modal_open(), |button| {
                button.focusable().tab_stop(true)
            })
            .cursor_pointer()
            .h(px(27.))
            .px_2()
            .rounded(px(3.))
            .border_1()
            .border_color(color(if active { "accent" } else { "divider" }))
            .bg(if active {
                rgb(0x392f23)
            } else {
                color("surface")
            })
            .text_color(color(if active { "accent" } else { "text" }))
            .hover(|s| s.bg(rgb(0x383c3e)))
            .focus(|s| s.border_color(color("key")))
            .child(label.into())
            .on_click(cx.listener(move |this, _, window, cx| {
                if this.studio.modal_open() {
                    return;
                }
                let previous_panel = this.maximized;
                f(this, cx);
                if this.maximized != previous_panel {
                    this.focus.focus(window);
                }
                cx.notify()
            }))
    }
    fn move_selection(&mut self, delta: isize) {
        let ids: Vec<_> = self
            .capture
            .visible_states(self.state_sources)
            .map(|e| e.id.clone())
            .collect();
        if ids.is_empty() {
            return;
        }
        let index = ids
            .iter()
            .position(|id| Some(id) == self.capture.action.as_ref())
            .unwrap_or(0);
        self.capture.action =
            Some(ids[index.saturating_add_signed(delta).min(ids.len() - 1)].clone());
    }
}
impl Render for Debugger {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.defer_studio_focus_check(window, cx);
        self.capture.reconcile_action(self.state_sources);
        let width = f32::from(window.viewport_size().width);
        let rail = width < 1280.;
        let title = if self.state_view {
            "STATE INVESTIGATION"
        } else {
            "SESSION CONSOLE"
        };
        let session = &self.capture.session;
        let header = row()
            .h(px(48.))
            .flex_none()
            .pl(px(88.))
            .pr_4()
            .gap_3()
            .bg(gradient())
            .window_control_area(WindowControlArea::Drag)
            .child(heading("React Native Turbo Debugger"))
            .child(div().flex_1())
            .child(
                row()
                    .size(px(32.))
                    .rounded(px(5.))
                    .justify_center()
                    .bg(color("accent"))
                    .text_color(color("canvas"))
                    .child(match &session.app_icon {
                        Some(path) => img(std::path::PathBuf::from(path))
                            .size_full()
                            .into_any_element(),
                        None => div()
                            .child(
                                session
                                    .app
                                    .split_whitespace()
                                    .filter_map(|part| part.chars().next())
                                    .take(2)
                                    .collect::<String>(),
                            )
                            .into_any_element(),
                    }),
            )
            .child(session.app.clone())
            .child(muted("│"))
            .child(session.device.clone())
            .child(muted("│"))
            .child(mono(
                if self.bridge_error {
                    "○ Port unavailable"
                } else if self.capture.connected {
                    "● Live"
                } else {
                    "○ Disconnected"
                },
                if self.capture.connected {
                    "string"
                } else {
                    "error"
                },
            ));
        let sidebar = col()
            .w(px(if rail { 88. } else { 168. }))
            .flex_none()
            .bg(rgb(0x202326))
            .border_r_1()
            .border_color(color("divider"))
            .p_2()
            .gap_2()
            .child(self.button(
                "console",
                if rail { "›_" } else { "›_    Console" },
                !self.state_view && !self.devices_view,
                cx,
                |s, _| s.navigate(false),
            ))
            .child(self.button(
                "state",
                if rail { "◇" } else { "◇    State" },
                self.state_view && !self.devices_view,
                cx,
                |s, _| s.navigate(true),
            ))
            .child(self.button(
                "devices",
                if rail { "Devices" } else { "▣    Devices" },
                self.devices_view,
                cx,
                |s, cx| s.enter_studio(cx),
            ));
        let toolbar = row()
            .h(px(44.))
            .flex_none()
            .gap_2()
            .child(heading(title))
            .when(self.state_view && !self.devices_view, |d| {
                d.child(
                    row()
                        .gap_3()
                        .pl_2()
                        .children(STATE_SOURCES.iter().enumerate().map(
                            |(index, (source, label))| {
                                Switch::new(*source)
                                    .small()
                                    .label(*label)
                                    .checked(self.state_sources[index])
                                    .on_click(cx.listener(move |s, enabled, _, cx| {
                                        s.state_sources[index] = *enabled;
                                        cx.notify();
                                    }))
                            },
                        )),
                )
            })
            .when(!self.state_view && !self.devices_view, |d| {
                d.child(muted("React Native"))
            })
            .child(div().flex_1())
            .when(
                !self.devices_view && self.state_view && rail && self.maximized.is_none(),
                |d| {
                    d.child(self.button("details", "Details", self.drawer, cx, |s, _| {
                        s.drawer = !s.drawer
                    }))
                },
            )
            .when(!self.devices_view && !self.capture.stopped, |d| {
                d.child(self.button(
                    "pause",
                    if self.capture.pinned.is_some() {
                        "▶ Resume"
                    } else {
                        "Ⅱ Pause"
                    },
                    true,
                    cx,
                    |s, _| {
                        if s.capture.pinned.is_some() {
                            s.capture.pinned = None
                        } else {
                            s.capture.pin(s.capture.newest())
                        }
                    },
                ))
            })
            .when(!self.devices_view, |d| {
                d.child(self.button(
                    "stop",
                    if self.capture.stopped {
                        "■ Stopped"
                    } else {
                        "■ Stop"
                    },
                    false,
                    cx,
                    |s, _| s.capture.stopped = true,
                ))
            })
            .when(
                !self.devices_view && !self.live && !self.capture.stopped && self.capture.connected,
                |d| {
                    d.child(self.button("append", "+ Demo event", false, cx, |s, _| {
                        s.capture.append()
                    }))
                },
            );
        let content = if self.devices_view {
            self.studio_panel(width - if rail { 88. } else { 168. }, cx)
        } else if self.state_view {
            self.investigation(width, window, cx)
        } else {
            self.console(width, window, cx)
        };
        col()
            .id("debugger")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .font_family("IBM Plex Sans")
            .text_size(px(13.))
            .text_color(color("text"))
            .bg(rgb(0x131617))
            .capture_key_down(cx.listener(|s, event: &KeyDownEvent, window, cx| {
                if s.devices_view && s.studio_key(event, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .on_key_down(cx.listener(|s, event: &KeyDownEvent, window, cx| {
                if s.studio.modal_open() {
                    return;
                }
                match key_action(
                    s.state_view,
                    s.devices_view,
                    s.maximized.is_some(),
                    event.keystroke.modifiers.platform,
                    &event.keystroke.key,
                ) {
                    Some(KeyAction::RestorePanel) => s.maximized = None,
                    Some(KeyAction::Navigate { state }) => {
                        s.navigate(state);
                        s.focus.focus(window);
                    }
                    Some(KeyAction::SetNative(native)) => s.native = native,
                    Some(KeyAction::ToggleDrawer) => s.drawer = !s.drawer,
                    Some(KeyAction::Move(delta)) => s.move_selection(delta),
                    Some(KeyAction::CloseDrawer) => s.drawer = false,
                    None => return,
                }
                cx.notify()
            }))
            .child(header)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(sidebar)
                    .child(if self.devices_view {
                        col().flex_1().child(content)
                    } else {
                        col().flex_1().px_3().pb_3().child(toolbar).child(content)
                    }),
            )
            .children(self.studio_dialog(window, cx))
    }
}

#[cfg(test)]
mod navigation_tests {
    use super::{KeyAction, key_action};

    fn assert_keys(
        state_view: bool,
        devices_view: bool,
        cases: &[(bool, &str, Option<KeyAction>)],
    ) {
        for (platform, key, expected) in cases {
            assert_eq!(
                &key_action(state_view, devices_view, false, *platform, key),
                expected,
                "{key}: platform={platform}, state_view={state_view}, devices_view={devices_view}"
            );
        }
    }

    #[test]
    fn state_routes_drawer_and_selection_shortcuts() {
        assert_keys(
            true,
            false,
            &[
                (true, "d", Some(KeyAction::ToggleDrawer)),
                (false, "d", None),
                (false, "up", Some(KeyAction::Move(-1))),
                (false, "down", Some(KeyAction::Move(1))),
                (false, "escape", Some(KeyAction::CloseDrawer)),
            ],
        );
    }

    #[test]
    fn console_does_not_route_shortcuts_to_hidden_state() {
        assert_keys(
            false,
            false,
            &[
                (true, "d", None),
                (false, "d", None),
                (false, "up", None),
                (false, "down", None),
                (false, "escape", None),
            ],
        );
    }

    #[test]
    fn devices_over_state_keep_navigation_but_not_hidden_state_shortcuts() {
        assert_keys(
            true,
            true,
            &[
                (true, "d", None),
                (false, "d", None),
                (false, "up", None),
                (false, "down", None),
                (false, "escape", None),
                (true, "1", Some(KeyAction::Navigate { state: false })),
                (true, "2", Some(KeyAction::Navigate { state: true })),
                (true, "j", Some(KeyAction::SetNative(false))),
                (true, "n", Some(KeyAction::SetNative(true))),
            ],
        );
    }

    #[test]
    fn maximized_escape_restores_before_any_view_specific_action() {
        for (state_view, devices_view) in [(true, false), (false, false), (true, true)] {
            for platform in [false, true] {
                assert_eq!(
                    key_action(state_view, devices_view, true, platform, "escape"),
                    Some(KeyAction::RestorePanel)
                );
            }
        }
    }
}
