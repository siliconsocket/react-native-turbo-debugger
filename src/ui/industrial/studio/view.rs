use super::*;
use gpui_component::input::Input;

use super::super::studio_art::art;

const LAYERS: &str = "studio/layers.svg";
const DEVICES: &str = "studio/devices.svg";
const REFRESH: &str = "studio/refresh.svg";
const PHONE: &str = "studio/phone.svg";

impl Page {
    fn label(self) -> &'static str {
        match self {
            Self::Virtual => "Virtual devices",
            Self::Images => "System images",
        }
    }

    fn artwork(self) -> (&'static str, &'static str) {
        match self {
            Self::Virtual => (DEVICES, "▣"),
            Self::Images => (LAYERS, "◇"),
        }
    }
}

fn text(label: impl Into<SharedString>) -> Div {
    div()
        .min_w_0()
        .whitespace_nowrap()
        .overflow_hidden()
        .child(label.into())
}

fn title(label: &str, size: f32) -> Div {
    heading(label)
        .text_size(px(size))
        .line_height(px(size + 4.))
}

fn frame() -> Div {
    col()
        .w_full()
        .rounded_md()
        .border_1()
        .border_color(color("divider"))
}

fn control(
    id: impl Into<SharedString>,
    label: impl IntoElement,
    selected: bool,
    enabled: bool,
    cx: &Context<Debugger>,
    run: impl Fn(&mut Debugger, &mut Window, &mut Context<Debugger>) + 'static,
) -> Stateful<Div> {
    let id = id.into();
    row()
        .debug_selector(|| id.to_string())
        .id(id)
        .flex_none()
        .h(px(33.))
        .px_3()
        .gap_2()
        .rounded(px(4.))
        .border_1()
        .border_color(color(if selected && enabled {
            "accent"
        } else {
            "divider"
        }))
        .bg(color(if selected { "canvas" } else { "surface" }))
        .text_color(color(if !enabled {
            "secondary"
        } else if selected {
            "accent"
        } else {
            "text"
        }))
        .child(label)
        .when(enabled, |button| {
            button
                .focusable()
                .tab_stop(true)
                .cursor_pointer()
                .hover(|button| button.bg(color("divider")))
                .focus(|button| button.border_color(color("key")))
                .on_click(cx.listener(move |s, _, window, cx| {
                    run(s, window, cx);
                    cx.notify();
                }))
        })
}

impl Debugger {
    pub(in crate::ui) fn studio_panel(&self, width: f32, cx: &Context<Self>) -> Div {
        let compact = width <= 1000.;
        let resource = self.studio.resource();
        let reading = self.studio.reads.contains(&resource);
        let can_refresh = !reading
            && !self.studio.modal_open()
            && !self
                .studio
                .pending
                .as_ref()
                .is_some_and(|op| op.resource() == resource);
        let nav = [Page::Virtual, Page::Images].into_iter().map(|page| {
            let active = page == self.studio.page;
            let (path, glyph) = page.artwork();
            let label = row()
                .gap_2()
                .child(art(
                    path,
                    glyph,
                    17.,
                    17.,
                    if active { "accent" } else { "secondary" },
                    cx,
                ))
                .child(page.label());
            control(
                page.label(),
                label,
                active,
                !self.studio.modal_open(),
                cx,
                move |s, _, cx| {
                    s.change_studio_page(page, cx);
                },
            )
            .when(!compact, |button| button.w_full().h(px(39.)))
        });
        let refresh = control(
            "studio-refresh",
            row()
                .gap_2()
                .child(art(REFRESH, "↻", 16., 16., "secondary", cx))
                .child(if reading {
                    "Refreshing…"
                } else {
                    "Refresh library"
                }),
            false,
            can_refresh,
            cx,
            |s, _, cx| s.studio_read(s.studio.resource(), cx),
        );
        let identity = row()
            .gap_2()
            .child(art(DEVICES, "▣", 23., 23., "accent", cx))
            .child(title("Devices", 21.));
        let query = self.studio.search.read(cx).value();
        let workspace = col()
            .flex_1()
            .overflow_hidden()
            .child(
                row()
                    .flex_none()
                    .h(px(56.))
                    .gap_2()
                    .px_4()
                    .border_b_1()
                    .border_color(color("divider"))
                    .child(mono(">_", "accent"))
                    .child(mono("Local workspace", "secondary"))
                    .child(muted("/"))
                    .child(text(self.studio.page.label()))
                    .child(div().flex_1())
                    .child(
                        row()
                            .w(px(204.))
                            .border_1()
                            .border_color(color("divider"))
                            .rounded(px(4.))
                            .when(!self.studio.modal_open(), |el| {
                                el.child(
                                    Input::new(&self.studio.search)
                                        .small()
                                        .appearance(false)
                                        .prefix(muted("⌕")),
                                )
                            })
                            .when(self.studio.modal_open(), |el| {
                                el.h(px(28.)).px_2().child(muted(if query.is_empty() {
                                    "Search devices".into()
                                } else {
                                    query.to_string()
                                }))
                            }),
                    ),
            )
            .child(
                scroll(self.studio.page.label())
                    .px(if compact { px(18.) } else { px(28.) })
                    .py_5()
                    .child(
                        col()
                            .max_w(px(1120.))
                            .gap_4()
                            .w_full()
                            .child(self.studio_page(
                                &query,
                                width - if compact { 36. } else { 252. },
                                cx,
                            )),
                    ),
            );

        let nav_surface = || {
            col()
                .flex_none()
                .bg(color("surface"))
                .border_color(color("divider"))
        };
        let content = if compact {
            col()
                .flex_1()
                .child(
                    nav_surface().border_b_1().child(
                        row()
                            .gap_2()
                            .p_2()
                            .child(identity.pr_2())
                            .children(nav)
                            .child(div().flex_1())
                            .child(refresh),
                    ),
                )
                .child(workspace)
        } else {
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .child(
                    nav_surface()
                        .w(px(196.))
                        .border_r_1()
                        .p_3()
                        .gap_2()
                        .child(identity.mt_2().mb_6())
                        .child(mono("WORKSPACE", "secondary"))
                        .children(nav)
                        .child(div().flex_1())
                        .child(refresh.w_full()),
                )
                .child(workspace)
        };
        let read_error = match resource {
            Resource::Devices(target) => self
                .studio
                .library(target)
                .devices
                .as_ref()
                .and_then(|data| data.as_ref().err()),
            Resource::Catalog(target) => self
                .studio
                .library(target)
                .catalog
                .as_ref()
                .and_then(|data| data.as_ref().err()),
        };
        let (status, tone) = if let Some(op) = &self.studio.pending {
            (op.progress().to_owned(), "accent")
        } else if let Some(Err(message)) = &self.studio.message {
            (message.clone(), "error")
        } else if reading {
            (format!("Refreshing {}…", resource.label()), "accent")
        } else if read_error.is_some() {
            (format!("{} unavailable", resource.label()), "error")
        } else if let Some(Ok(message)) = &self.studio.message {
            (message.clone(), "string")
        } else {
            ("Local workspace ready".into(), "secondary")
        };
        col().flex_1().bg(color("canvas")).child(content).child(
            row()
                .flex_none()
                .h(px(32.))
                .px_4()
                .gap_2()
                .border_t_1()
                .border_color(color("divider"))
                .bg(color("surface"))
                .child(mono(">_", "accent"))
                .child(
                    monospace()
                        .min_w_0()
                        .truncate()
                        .text_color(color(tone))
                        .child(status),
                ),
        )
    }

    fn studio_page(&self, query: &str, width: f32, cx: &Context<Self>) -> Div {
        let resource = self.studio.resource();
        let target = resource.target();
        let read = self.studio.reads.contains(&resource);
        let library = self.studio.library(target);
        let interactive = !self.studio.modal_open();
        let top = col()
            .gap_2()
            .child(
                row()
                    .gap_3()
                    .child(title(self.studio.page.label(), 38.))
                    .when_some(
                        library
                            .devices
                            .as_ref()
                            .and_then(|data| data.as_ref().ok())
                            .filter(|_| self.studio.page == Page::Virtual),
                        |row, inventory| {
                            row.child(mono(
                                format!("{} devices", inventory.devices.len()),
                                "secondary",
                            ))
                        },
                    ),
            )
            .child(
                row()
                    .gap_2()
                    .mt_2()
                    .children([Target::Android, Target::Ios].into_iter().map(|tab| {
                        control(
                            format!("studio-tab-{}", tab.label()),
                            tab.label(),
                            tab == target,
                            interactive,
                            cx,
                            move |s, _, cx| s.change_studio_tab(tab, cx),
                        )
                    }))
                    .child(div().flex_1())
                    .when(self.studio.page == Page::Virtual, |row| {
                        row.child(control(
                            "studio-create",
                            "Create device",
                            true,
                            interactive && self.studio.pending.is_none(),
                            cx,
                            move |s, window, cx| {
                                s.open_studio_dialog(
                                    Draft::Create(CreateDraft::new(target, None)),
                                    window,
                                    cx,
                                )
                            },
                        ))
                    }),
            );
        let body = match resource {
            Resource::Devices(target) => match &library.devices {
                None => studio_note("Checking inventory…", resource.label(), "secondary"),
                Some(Err(error)) => {
                    studio_note("Could not read inventory", error.to_string(), "error")
                }
                Some(Ok(inventory)) => col().gap_2()
                    .children(inventory.warnings.iter().map(|warning| studio_note(
                        "Some actions are unavailable", warning.clone(), "error"
                    )))
                    .child(if !inventory.devices.is_empty() {
                        self.device_rows(target, &inventory.devices, query, width, cx)
                    } else { match target {
                    Target::Android => studio_note(
                        "Your library is empty",
                        "Choose a system image to create your first device.",
                        "secondary",
                    )
                    .child(control(
                        "studio-empty-images",
                        "Browse system images",
                        false,
                        !self.studio.modal_open(),
                        cx,
                        |s, _, cx| {
                            s.studio.image_tab = Target::Android;
                            s.change_studio_page(Page::Images, cx);
                        },
                    )),
                    Target::Ios => studio_note(
                        "No local simulators",
                        "Install an iOS runtime in Xcode Settings, then add a simulator or refresh.",
                        "secondary",
                    ),
                }}),
            },
            Resource::Catalog(target) => match &library.catalog {
                None => studio_note("Checking available images…", resource.label(), "secondary"),
                Some(Err(error)) => {
                    studio_note("Could not read system images", error.to_string(), "error")
                }
                Some(Ok(items)) if items.is_empty() => match target {
                    Target::Android => studio_note(
                        "No Android system images",
                        "Check the Android SDK configuration and refresh.",
                        "secondary",
                    ),
                    Target::Ios => studio_note(
                        "No iOS runtimes",
                        "Install an iOS simulator runtime in Xcode Settings, then refresh.",
                        "secondary",
                    ),
                },
                Some(Ok(items)) => self.catalog_rows(target, items, query, cx),
            },
        };
        col()
            .gap_4()
            .child(top)
            .when(read && self.studio.loaded(resource), |el| {
                el.child(mono("Refreshing library…", "accent"))
            })
            .child(body)
    }

    fn device_rows(
        &self,
        target: Target,
        devices: &[StudioDevice],
        query: &str,
        width: f32,
        cx: &Context<Self>,
    ) -> Div {
        let visible: Vec<_> = devices
            .iter()
            .filter(|d| matches_query(query, &[&d.name, &d.system, &d.detail, &d.id.0]))
            .collect();
        if visible.is_empty() {
            return studio_note(
                "No matching devices",
                "Try a different search.",
                "secondary",
            );
        }
        let android = target == Target::Android;
        let inline_system = width < if android { 560. } else { 635. };
        let mut list = frame();
        if android {
            list = list.child(
                row()
                    .h(px(32.))
                    .px_3()
                    .gap_3()
                    .bg(color("surface"))
                    .child(mono("DEVICE", "secondary").flex_1())
                    .when(!inline_system, |el| {
                        el.child(mono("SYSTEM", "secondary").w(px(144.)))
                    })
                    .child(mono("STATE", "secondary").w(px(110.)))
                    .child(div().w(px(82.))),
            );
        }
        for (index, device) in visible.into_iter().enumerate() {
            let id = &device.id;
            let pending = self
                .studio
                .pending
                .as_ref()
                .filter(|op| op.target == target)
                .and_then(|op| match &op.action {
                    StudioAction::Start(item) if item == id => Some("Starting…"),
                    StudioAction::Stop(item) if item == id => Some("Stopping…"),
                    _ => None,
                });
            let (status, tone) = if let Some(status) = pending {
                (status, "accent")
            } else {
                match device.state {
                    StudioDeviceState::Running => ("● Running", "string"),
                    StudioDeviceState::Stopped => ("○ Stopped", "secondary"),
                    StudioDeviceState::Unknown => ("Unknown", "secondary"),
                    StudioDeviceState::Busy => ("Busy", "accent"),
                }
            };
            let actions_enabled = !self.studio.modal_open();
            let mut actions =
                row()
                    .flex_none()
                    .justify_end()
                    .gap_2()
                    .w(px(if android { 82. } else { 146. }));
            if !android && device.can_stop {
                let stop = StudioAction::Stop(id.clone());
                let device = device.clone();
                actions = actions.child(
                    control(
                        format!("studio-{}-stop-{}", target.label(), id.0),
                        "Stop",
                        false,
                        actions_enabled && self.studio.can_act(target, &stop),
                        cx,
                        move |s, window, cx| {
                            s.open_studio_dialog(Draft::StopIos(device.clone()), window, cx)
                        },
                    )
                    .debug_selector(|| format!("studio-{}-stop-row-{index}", target.label())),
                );
            }
            if device.state != StudioDeviceState::Running {
                let action = StudioAction::Start(id.clone());
                actions = actions.child(
                    control(
                        format!("studio-{}-start-{}", target.label(), id.0),
                        "Start",
                        android,
                        actions_enabled && self.studio.can_act(target, &action),
                        cx,
                        move |s, window, cx| s.studio_perform(target, action.clone(), window, cx),
                    )
                    .debug_selector(|| format!("studio-{}-start-row-{index}", target.label())),
                );
            }
            let detail = match (inline_system, device.detail.is_empty()) {
                (true, false) => format!("{} · {}", device.system, device.detail),
                (true, true) => device.system.clone(),
                (false, _) => device.detail.clone(),
            };
            list = list.child(
                row()
                    .h(px(if android { 78. } else { 49. }))
                    .px_3()
                    .gap_3()
                    .border_t_1()
                    .border_color(color("divider"))
                    .child(if android {
                        art(
                            PHONE,
                            "▯",
                            35.,
                            57.,
                            if device.state == StudioDeviceState::Running {
                                "string"
                            } else {
                                "key"
                            },
                            cx,
                        )
                    } else {
                        art(DEVICES, "▣", 16., 16., "secondary", cx)
                    })
                    .child(
                        col()
                            .flex_1()
                            .child(text(device.name.clone()).text_size(px(16.)))
                            .when(!detail.is_empty(), |el| {
                                el.child(
                                    text(detail)
                                        .text_size(px(11.))
                                        .text_color(color("secondary")),
                                )
                            }),
                    )
                    .when(!inline_system, |el| {
                        el.child(
                            mono(
                                device.system.clone(),
                                if android { "key" } else { "secondary" },
                            )
                            .truncate()
                            .w(px(144.)),
                        )
                    })
                    .child(mono(status, tone).w(px(110.)))
                    .child(actions),
            );
        }
        col()
            .gap_2()
            .when(!android, |el| {
                el.child(mono(
                    format!("LOCAL SIMULATORS   {:02}", devices.len()),
                    "secondary",
                ))
                .child(
                    muted("To view a device, open Simulator from Xcode and select it there.")
                        .debug_selector(|| "studio-ios-manual-open".to_owned()),
                )
            })
            .child(list)
    }

    fn catalog_rows(
        &self,
        target: Target,
        items: &[CatalogItem],
        query: &str,
        cx: &Context<Self>,
    ) -> Div {
        let mut rows: Vec<_> = items
            .iter()
            .filter(|item| matches_query(query, &[&item.title, &item.detail, &item.id]))
            .collect();
        if rows.is_empty() {
            return studio_note("No matching images", "Try a different search.", "secondary");
        }
        let mut list = frame();
        for (index, item) in rows.drain(..).enumerate() {
            let modal = if item.installed && !item.profiles.is_empty() {
                Some((
                    Draft::Create(CreateDraft::new(target, Some(item.id.clone()))),
                    "Create device",
                ))
            } else if !item.installed && item.can_download {
                Some((
                    Draft::Download {
                        target,
                        item: item.clone(),
                    },
                    "Download",
                ))
            } else {
                None
            };
            let enabled = !self.studio.modal_open()
                && self.studio.pending.is_none()
                && !self.studio.reads.contains(&Resource::Catalog(target));
            list = list.child(
                row()
                    .min_h(px(52.))
                    .px_3()
                    .gap_3()
                    .when(index > 0, |el| {
                        el.border_t_1().border_color(color("divider"))
                    })
                    .child(
                        col()
                            .flex_1()
                            .child(text(item.title.clone()).text_size(px(16.)))
                            .child(mono(item.detail.clone(), "secondary").truncate()),
                    )
                    .child(mono(
                        if item.installed {
                            "Installed"
                        } else {
                            "Not installed"
                        },
                        if item.installed {
                            "string"
                        } else {
                            "secondary"
                        },
                    ))
                    .when_some(modal, |row, (draft, label)| {
                        row.child(control(
                            format!("studio-{}-image-{}", target.label(), item.id),
                            label,
                            false,
                            enabled,
                            cx,
                            move |s, window, cx| s.open_studio_dialog(draft.clone(), window, cx),
                        ))
                    }),
            );
        }
        list
    }

    pub(in crate::ui) fn studio_dialog(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let draft = self.studio.dialog.as_ref()?;
        let pending = self.studio.pending.is_some();
        let viewport = window.viewport_size();
        let mut form = frame()
            .id("studio-modal")
            .track_focus(&self.studio.dialog_focus)
            .tab_group()
            .occlude()
            .relative()
            .w(px(426.))
            .max_w(viewport.width * 0.9)
            .max_h(viewport.height * 0.94)
            .overflow_y_scroll()
            .bg(color("surface"))
            .p_5()
            .gap_3()
            .child(mono("LOCAL WORKSPACE", "accent"));
        let title_text;
        let submit;
        match draft {
            Draft::Create(draft) => {
                title_text = "Create a virtual device";
                submit = "Create device";
                form = form
                    .child(title(title_text, 31.))
                    .child(self.create_form(draft, pending, cx));
            }
            Draft::Download { item, .. } => {
                title_text = "Install system image";
                submit = "Download";
                form = form
                    .child(title(title_text, 31.))
                    .child(div().child(format!("Download {} ({})?", item.title, item.detail)))
                    .child(muted("System images can use several GB of disk space."));
            }
            Draft::StopIos(device) => {
                title_text = "Stop device";
                submit = "Stop device";
                form = form
                    .child(title(title_text, 31.))
                    .child(div().child(format!("Stop {}?", device.name)));
            }
        }
        let can_submit = draft
            .action(&self.studio.name.read(cx).value())
            .is_some_and(|(target, action)| self.studio.can_act(target, &action));
        let form = form
            .when_some(self.studio.dialog_error.clone(), |el, message| {
                el.child(div().text_color(color("error")).child(message))
            })
            .child(
                row()
                    .gap_2()
                    .justify_end()
                    .mt_2()
                    .child(control(
                        "studio-dialog-cancel",
                        "Cancel",
                        false,
                        !pending,
                        cx,
                        |s, window, _| {
                            s.close_studio_dialog(true, window);
                        },
                    ))
                    .child(control(
                        "studio-dialog-submit",
                        if pending {
                            self.studio.pending.as_ref().unwrap().progress()
                        } else {
                            submit
                        },
                        true,
                        can_submit,
                        cx,
                        |s, window, cx| s.submit_studio_dialog(window, cx),
                    )),
            );
        Some(
            div()
                .id("studio-dialog-overlay")
                .absolute()
                .top_0()
                .left_0()
                .w(viewport.width)
                .h(viewport.height)
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .bg(Hsla::from(color("canvas")).opacity(0.88))
                        .occlude(),
                )
                .child(form),
        )
    }

    fn create_form(&self, draft: &CreateDraft, pending: bool, cx: &Context<Self>) -> Div {
        let target = draft.target;
        let android = target == Target::Android;
        let catalog = self.studio.library(target).catalog.as_ref();
        let reading = self.studio.reads.contains(&Resource::Catalog(target));
        let images: Vec<_> = catalog
            .and_then(|catalog| catalog.as_ref().ok())
            .into_iter()
            .flatten()
            .filter(|item| item.installed && !item.profiles.is_empty())
            .collect();
        let image = images
            .iter()
            .copied()
            .find(|image| Some(&image.id) == draft.image.as_ref());
        let profiles = image.map_or(&[][..], |image| image.profiles.as_slice());
        let profile = profiles
            .iter()
            .find(|profile| Some(&profile.id) == draft.profile.as_ref());
        let form = col()
            .gap_2()
            .child(muted("Platform"))
            .child(
                row()
                    .gap_2()
                    .children([Target::Android, Target::Ios].into_iter().map(|tab| {
                        control(
                            format!("studio-create-{}", tab.label()),
                            tab.label(),
                            tab == target,
                            !pending,
                            cx,
                            move |s, window, cx| s.change_create_platform(tab, window, cx),
                        )
                    })),
            );
        if reading {
            return form.child(muted("Checking installed images and compatible devices…"));
        }
        let refresh_catalog = |label| {
            control(
                "studio-create-refresh-catalog",
                label,
                false,
                !pending,
                cx,
                move |s, window, cx| {
                    // The loading form removes this button; keep keys in the dialog.
                    s.studio.dialog_focus.focus(window);
                    s.studio_read(Resource::Catalog(target), cx);
                },
            )
        };
        if let Some(Err(error)) = catalog {
            return form
                .child(div().text_color(color("error")).child(error.to_string()))
                .child(refresh_catalog("Retry catalog refresh"));
        }
        if images.is_empty() {
            return form
                .child(muted(if android {
                    "No installed Android image with hardware profiles. Check System images and SDK Command-line Tools."
                } else {
                    "No installed iOS runtime with compatible models. Check Xcode Settings → Components."
                }))
                .when(matches!(catalog, Some(Ok(_))), |form| {
                    form.child(refresh_catalog("Refresh catalog"))
                });
        }
        let dropdown = |id, label: &str, options, available| {
            control(
                id,
                text(format!("{label}  ⌄")),
                draft.options == Some(options),
                !pending && available,
                cx,
                move |s, _, _| {
                    if let Some(Draft::Create(draft)) = &mut s.studio.dialog {
                        draft.options = (draft.options != Some(options)).then_some(options);
                    }
                },
            )
            .w_full()
        };
        let menu = |id, count: usize| {
            col()
                .id(id)
                .flex_none()
                .h(px((count as f32 * 37. - 4.).clamp(33., 144.)))
                .overflow_y_scroll()
                .gap_1()
        };
        let name = self.studio.name.read(cx).value();
        form.child(muted(if android { "System image" } else { "iOS runtime" }))
            .child(dropdown("studio-images", image.map_or(if android { "Choose an installed image" } else { "Choose an installed runtime" }, |i| &i.title), Options::Images, true))
            .when_some(image, |form, image| form.child(muted(image.detail.clone())))
            .when(draft.options == Some(Options::Images), |form| {
                form.child(menu("studio-image-options", images.len()).children(
                    images.iter().map(|image| {
                        let id = image.id.clone();
                        control(
                            format!("studio-create-image-{id}"),
                            text(format!("{} · {}", image.title, image.detail)),
                            Some(&id) == draft.image.as_ref(),
                            !pending,
                            cx,
                            move |s, window, _| {
                                if let Some(Draft::Create(draft)) = &mut s.studio.dialog {
                                    // The selected option disappears when its menu closes.
                                    s.studio.dialog_focus.focus(window);
                                    draft.choose_image(id.clone());
                                }
                            },
                        ).w_full()
                    }),
                ))
            })
            .child(muted(if android { "Hardware profile" } else { "Simulator model" }))
            .child(dropdown("studio-profiles", profile.map_or("Choose a compatible option", |p| &p.name), Options::Profiles, image.is_some()))
            .when(draft.options == Some(Options::Profiles) && !profiles.is_empty(), |form| {
                form.child(menu("studio-profile-options", profiles.len()).children(
                    profiles.iter().map(|option| {
                        let id = option.id.clone();
                        control(
                            format!("studio-create-profile-{id}"),
                            text(option.name.clone()),
                            Some(&id) == draft.profile.as_ref(),
                            !pending,
                            cx,
                            move |s, window, cx| {
                                if let Some(Draft::Create(draft)) = &mut s.studio.dialog {
                                    draft.profile = Some(id.clone());
                                    draft.options = None;
                                    s.studio.name.update(cx, |input, cx| input.focus(window, cx));
                                }
                            },
                        ).w_full()
                    }),
                ))
            })
            .child(muted("Device name"))
            .child(row().w_full().rounded(px(4.)).border_1().border_color(color("divider"))
                .child(Input::new(&self.studio.name).appearance(false).disabled(pending)))
            .when(!valid_device_name(&target.platform(), &name), |form| {
                form.child(muted(if android {
                    "Use up to 80 letters, digits, dots, underscores or hyphens. Start with a letter or digit."
                } else {
                    "Enter up to 100 bytes without surrounding spaces, a leading dash or path separators."
                }))
            })
    }
}

fn studio_note(label: &str, detail: impl Into<String>, tone: &str) -> Div {
    frame()
        .debug_selector(|| label.to_owned())
        .p_4()
        .gap_2()
        .items_start()
        .child(title(label, 21.))
        .child(div().text_color(color(tone)).child(detail.into()))
}
