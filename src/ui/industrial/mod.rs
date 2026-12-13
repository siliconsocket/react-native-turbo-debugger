//! The Industrial interface, built from the original handoff mockup: Session Console and State
//! Investigation with a time ruler, Barlow Condensed headings and a Monokai-inspired palette.

pub(super) mod code;
mod console;
mod investigation;
pub(super) mod studio;
mod studio_art;
mod theme;

use super::{Debugger, Layout};
use crate::{launcher::LauncherError, session::*};
use gpui::{prelude::*, *};
use gpui_component::{Sizable, input::InputState, switch::Switch};
pub use studio_art::StudioAssets;
use theme::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Panel {
    Network,
    Preview,
    Logs { native: bool },
    Timeline,
    History,
    Inspector,
    Details,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum IView {
    Console,
    State,
    Devices,
    Settings,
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

/// Routes an Industrial key press. Drawer and selection keys only reach a visible State view.
fn key_action(
    view: IView,
    maximized: bool,
    platform_modifier: bool,
    key: &str,
) -> Option<KeyAction> {
    if key == "escape" && maximized {
        return Some(KeyAction::RestorePanel);
    }
    let state_visible = view == IView::State;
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

impl Debugger {
    fn navigate(&mut self, state: bool) {
        self.show_industrial(if state { IView::State } else { IView::Console });
    }

    /// Switches the Industrial view, closing any Devices dialog and expanded panel.
    pub(super) fn show_industrial(&mut self, view: IView) {
        self.studio.leave();
        self.maximized = None;
        self.industrial_view = view;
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
            .history
            .current
            .visible_states(self.state_sources)
            .map(|e| e.id.clone())
            .collect();
        if ids.is_empty() {
            return;
        }
        let index = ids
            .iter()
            .position(|id| Some(id) == self.history.current.action.as_ref())
            .unwrap_or(0);
        self.history.current.action =
            Some(ids[index.saturating_add_signed(delta).min(ids.len() - 1)].clone());
    }

    fn settings_industrial(&self, cx: &mut Context<Self>) -> Div {
        let mut layouts = col().gap_2().p_3();
        for (layout, label, description) in Layout::OPTIONS {
            let active = self.layout == layout;
            layouts = layouts.child(
                self.button(
                    format!("industrial-layout-{label}"),
                    "",
                    active,
                    cx,
                    move |s, _| s.set_layout(layout),
                )
                .h_auto()
                .py_2()
                .child(
                    col()
                        .gap_1()
                        .child(heading(&label.to_uppercase()))
                        .child(muted(description)),
                ),
            );
        }
        panel()
            .child(head("INTERFACE", "Choose the debugger layout. The choice is saved for the next launch."))
            .child(layouts)
            .child(
                muted("Industrial uses a fixed dark palette. Tidepool offers light, dark and system themes in its own settings.")
                    .px_3()
                    .pb_3(),
            )
    }

    pub(super) fn industrial(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let width = f32::from(window.viewport_size().width);
        let rail = width < 1280.;
        let view = self.industrial_view;
        let title = match view {
            IView::Console => "SESSION CONSOLE",
            IView::State => "STATE INVESTIGATION",
            IView::Devices => "DEVICES",
            IView::Settings => "SETTINGS",
        };
        let session = &self.history.current.session;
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
                } else if self.history.current.connected {
                    "● Live"
                } else {
                    "○ Disconnected"
                },
                if self.history.current.connected {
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
                view == IView::Console,
                cx,
                |s, _| s.navigate(false),
            ))
            .child(self.button(
                "state",
                if rail { "◇" } else { "◇    State" },
                view == IView::State,
                cx,
                |s, _| s.navigate(true),
            ))
            .child(self.button(
                "devices",
                if rail { "Devices" } else { "▣    Devices" },
                view == IView::Devices,
                cx,
                |s, cx| s.enter_studio(cx),
            ))
            .child(div().flex_1())
            .child(self.button(
                "industrial-settings",
                if rail { "⚙" } else { "⚙    Settings" },
                view == IView::Settings,
                cx,
                |s, _| s.show_industrial(IView::Settings),
            ));
        let capture_tools = matches!(view, IView::Console | IView::State);
        let toolbar = row()
            .h(px(44.))
            .flex_none()
            .gap_2()
            .child(heading(title))
            .when(view == IView::State, |d| {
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
            .when(view == IView::Console, |d| d.child(muted("React Native")))
            .child(div().flex_1())
            .when(
                view == IView::State && rail && self.maximized.is_none(),
                |d| {
                    d.child(self.button("details", "Details", self.drawer, cx, |s, _| {
                        s.drawer = !s.drawer
                    }))
                },
            )
            .when(capture_tools && !self.history.stopped(), |d| {
                d.child(self.button(
                    "pause",
                    if self.history.current.pinned.is_some() {
                        "▶ Resume"
                    } else {
                        "Ⅱ Pause"
                    },
                    true,
                    cx,
                    |s, _| {
                        if s.history.current.pinned.is_some() {
                            s.history.current.pinned = None
                        } else {
                            s.history.current.pin(s.history.current.newest())
                        }
                    },
                ))
            })
            .when(capture_tools, |d| {
                d.child(self.button(
                    "stop",
                    if self.history.stopped() {
                        "■ Stopped"
                    } else {
                        "■ Stop"
                    },
                    false,
                    cx,
                    |s, _| s.history.stop(),
                ))
            })
            .when(
                capture_tools
                    && !self.live
                    && !self.history.stopped()
                    && self.history.current.connected,
                |d| {
                    d.child(self.button("append", "+ Demo event", false, cx, |s, _| {
                        s.history.current.append()
                    }))
                },
            );
        let sidebar_width = if rail { 88. } else { 168. };
        let content = match view {
            IView::Console => self.console(width, window, cx),
            IView::State => self.investigation(width, window, cx),
            IView::Devices => self.studio_panel(width - sidebar_width, cx),
            IView::Settings => self.settings_industrial(cx),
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
                if s.devices_view() && s.studio_key(event, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .on_key_down(cx.listener(|s, event: &KeyDownEvent, window, cx| {
                if s.studio.modal_open() {
                    return;
                }
                match key_action(
                    s.industrial_view,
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
            .child(div().flex().flex_1().min_h_0().child(sidebar).child(
                if view == IView::Devices {
                    col().flex_1().child(content)
                } else {
                    col().flex_1().px_3().pb_3().child(toolbar).child(content)
                },
            ))
            .children(self.studio_dialog(window, cx))
    }

    /// The Devices workspace inside Tidepool. It keeps the Industrial palette and type.
    pub(super) fn devices_surface(
        &mut self,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        col()
            .flex_1()
            .min_h_0()
            .font_family("IBM Plex Sans")
            .text_size(px(13.))
            .text_color(color("text"))
            .bg(rgb(0x131617))
            .child(self.studio_panel(width, cx))
            .children(self.studio_dialog(window, cx))
    }
}

#[cfg(test)]
mod navigation_tests {
    use super::{IView, KeyAction, key_action};

    fn assert_keys(view: IView, cases: &[(bool, &str, Option<KeyAction>)]) {
        for (platform, key, expected) in cases {
            assert_eq!(
                &key_action(view, false, *platform, key),
                expected,
                "{key}: platform={platform}, view={view:?}"
            );
        }
    }

    #[test]
    fn state_routes_drawer_and_selection_shortcuts() {
        assert_keys(
            IView::State,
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
    fn console_and_settings_do_not_route_shortcuts_to_hidden_state() {
        for view in [IView::Console, IView::Settings] {
            assert_keys(
                view,
                &[
                    (true, "d", None),
                    (false, "d", None),
                    (false, "up", None),
                    (false, "down", None),
                    (false, "escape", None),
                ],
            );
        }
    }

    #[test]
    fn devices_keep_navigation_but_not_state_shortcuts() {
        assert_keys(
            IView::Devices,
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
        for view in [IView::Console, IView::State, IView::Devices] {
            for platform in [false, true] {
                assert_eq!(
                    key_action(view, true, platform, "escape"),
                    Some(KeyAction::RestorePanel)
                );
            }
        }
    }
}
