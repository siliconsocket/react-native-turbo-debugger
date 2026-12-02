//! The Industrial interface, built from the original handoff mockup: Session Console and State
//! Investigation with a time ruler, Barlow Condensed headings and a Monokai-inspired palette.

pub(super) mod code;
mod console;
mod investigation;
mod theme;

use super::{Debugger, Layout};
use crate::session::*;
use gpui::{prelude::*, *};
use gpui_component::{Sizable, switch::Switch};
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
    Settings,
}

impl Debugger {
    fn navigate(&mut self, state: bool) {
        self.maximized = None;
        self.industrial_view = if state { IView::State } else { IView::Console };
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
        row()
            .id(SharedString::from(id.into()))
            .focusable()
            .tab_stop(true)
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
            .w(px(if rail { 52. } else { 168. }))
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
            .child(div().flex_1())
            .child(self.button(
                "industrial-settings",
                if rail { "⚙" } else { "⚙    Settings" },
                view == IView::Settings,
                cx,
                |s, _| {
                    s.maximized = None;
                    s.industrial_view = IView::Settings;
                },
            ));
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
            .when(
                view != IView::Settings && !self.history.current.stopped,
                |d| {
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
                },
            )
            .when(view != IView::Settings, |d| {
                d.child(self.button(
                    "stop",
                    if self.history.current.stopped {
                        "■ Stopped"
                    } else {
                        "■ Stop"
                    },
                    false,
                    cx,
                    |s, _| s.history.current.stopped = true,
                ))
            })
            .when(
                view != IView::Settings
                    && !self.live
                    && !self.history.current.stopped
                    && self.history.current.connected,
                |d| {
                    d.child(self.button("append", "+ Demo event", false, cx, |s, _| {
                        s.history.current.append()
                    }))
                },
            );
        let content = match view {
            IView::Console => self.console(width, window, cx),
            IView::State => self.investigation(width, window, cx),
            IView::Settings => self.settings_industrial(cx),
        };
        col()
            .id("debugger")
            .track_focus(&self.focus)
            .size_full()
            .font_family("IBM Plex Sans")
            .text_size(px(13.))
            .text_color(color("text"))
            .bg(rgb(0x131617))
            .on_key_down(cx.listener(|s, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" && s.maximized.take().is_some() {
                    cx.notify();
                    return;
                }
                if event.keystroke.modifiers.platform {
                    match event.keystroke.key.as_str() {
                        "1" => s.navigate(false),
                        "2" => s.navigate(true),
                        "j" => s.native = false,
                        "n" => s.native = true,
                        "d" => s.drawer = !s.drawer,
                        _ => return,
                    }
                } else if s.industrial_view == IView::State {
                    match event.keystroke.key.as_str() {
                        "up" => s.move_selection(-1),
                        "down" => s.move_selection(1),
                        "escape" => s.drawer = false,
                        _ => return,
                    }
                } else {
                    return;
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
                    .child(col().flex_1().px_3().pb_3().child(toolbar).child(content)),
            )
    }
}
