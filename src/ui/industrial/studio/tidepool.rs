//! Devices rendered with the Tidepool shell, tokens and widgets.
//!
//! The workspace state, reads and actions are shared with the Industrial view;
//! only the presentation differs. Controls keep the Industrial debug selectors
//! so the same workflow tests can drive either layout.

use super::{CreateDraft, Draft, Options, Page, Resource, Target, matches_query};
use crate::{
    studio::{CatalogItem, StudioAction, StudioDevice, StudioDeviceState, valid_device_name},
    ui::{
        Btn, Debugger,
        theme::{Tone, col, color, empty_state, icon, kv, mono, muted, pill, row, scroll, section},
    },
};
use gpui::{prelude::FluentBuilder, *};
use gpui_component::input::Input;

/// Shared button for this view: disabled state, and no click-through to the row below.
fn button(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    kind: Btn,
    enabled: bool,
    cx: &Context<Debugger>,
    run: impl Fn(&mut Debugger, &mut Window, &mut Context<Debugger>) + 'static,
) -> Stateful<Div> {
    let id: SharedString = id.into();
    let (bg, fg, border) = match kind {
        Btn::Primary => (color("accent"), color("accent-fg"), color("accent")),
        Btn::Ghost => (transparent_black(), color("muted"), transparent_black()),
        Btn::On => (color("accent-soft"), color("accent"), color("accent")),
        Btn::Default => (color("surface"), color("fg"), color("line")),
    };
    let selector = id.to_string();
    row()
        .debug_selector(move || selector.clone())
        .id(id)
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
        .whitespace_nowrap()
        .child(label.into())
        .when(!enabled, |b| b.opacity(0.5))
        .when(enabled, |b| {
            b.cursor_pointer()
                .focusable()
                .tab_stop(true)
                .focus(|s| s.border_color(color("accent")))
                .when(kind == Btn::Default || kind == Btn::Ghost, |b| {
                    b.hover(|s| s.bg(color("surface-2")).border_color(color("line")))
                })
                .on_click(cx.listener(move |s, _, window, cx| {
                    cx.stop_propagation();
                    run(s, window, cx);
                    cx.notify();
                }))
        })
}

/// Segmented control whose segments carry their own selectors.
fn segments<T: Copy + PartialEq + 'static>(
    items: Vec<(String, T, String)>,
    selected: T,
    enabled: bool,
    cx: &Context<Debugger>,
    run: impl Fn(&mut Debugger, T, &mut Window, &mut Context<Debugger>) + Clone + 'static,
) -> Div {
    let last = items.len().saturating_sub(1);
    row()
        .flex_none()
        .border_1()
        .border_color(color("line"))
        .rounded(px(7.))
        .overflow_hidden()
        .children(
            items
                .into_iter()
                .enumerate()
                .map(|(index, (label, value, id))| {
                    let on = value == selected;
                    let run = run.clone();
                    let selector = id.clone();
                    div()
                        .debug_selector(move || selector.clone())
                        .id(SharedString::from(id))
                        .px(px(9.))
                        .py(px(4.))
                        .text_size(px(12.))
                        .when(index != last, |d| {
                            d.border_r_1().border_color(color("line"))
                        })
                        .bg(color(if on { "accent-soft" } else { "surface" }))
                        .text_color(color(if on { "accent" } else { "muted" }))
                        .when(on, |d| d.font_weight(FontWeight::MEDIUM))
                        .child(label)
                        .when(enabled, |d| {
                            d.cursor_pointer()
                                .when(!on, |d| {
                                    d.hover(|s| s.bg(color("surface-2")).text_color(color("fg")))
                                })
                                .on_click(cx.listener(move |s, _, window, cx| {
                                    run(s, value, window, cx);
                                    cx.notify();
                                }))
                        })
                }),
        )
}

fn tone_colors(tone: Tone) -> (&'static str, &'static str) {
    match tone {
        Tone::Ok => ("ok-soft", "ok"),
        Tone::Warn => ("warn-soft", "warn"),
        Tone::Err => ("err-soft", "err"),
        Tone::Info => ("info-soft", "info"),
        Tone::Plain => ("surface-2", "muted"),
    }
}

/// Notice under the filters for launch results, progress and warnings.
fn banner(message: impl Into<SharedString>, tone: Tone) -> Div {
    let (bg, fg) = tone_colors(tone);
    row()
        .debug_selector(|| "studio-banner".to_owned())
        .flex_none()
        .items_start()
        .gap(px(10.))
        .mx_4()
        .mt(px(10.))
        .px(px(12.))
        .py(px(8.))
        .rounded(px(7.))
        .bg(color(bg))
        .child(
            div()
                .flex_none()
                .mt(px(6.))
                .size(px(7.))
                .rounded_full()
                .bg(color(fg)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_color(color("fg"))
                .child(message.into()),
        )
}

/// Square glyph in front of each row.
fn tile(name: &str, accent: bool) -> Div {
    let tone = if accent { "accent" } else { "muted" };
    row()
        .flex_none()
        .justify_center()
        .size(px(32.))
        .rounded(px(7.))
        .bg(color(if accent { "accent-soft" } else { "surface-2" }))
        .when(!accent, |d| d.border_1().border_color(color("line-2")))
        .child(icon(name, 16.).text_color(color(tone)))
}

fn header_cell(label: &str) -> Div {
    div()
        .text_size(px(11.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(color("muted"))
        .child(label.to_uppercase())
}

fn table_header(columns: &[(&str, Option<f32>)]) -> Div {
    row()
        .flex_none()
        .gap_3()
        .px_4()
        .py(px(6.))
        .bg(color("surface-2"))
        .border_b_1()
        .border_color(color("line"))
        .children(columns.iter().map(|(label, width)| match width {
            Some(width) => header_cell(label).w(px(*width)).flex_none(),
            None => header_cell(label).flex_1(),
        }))
}

fn table_row(id: String, selected: bool) -> Stateful<Div> {
    row()
        .id(SharedString::from(id))
        .relative()
        .flex_none()
        .gap_3()
        .px_4()
        .min_h(px(52.))
        .py(px(8.))
        .border_b_1()
        .border_color(color("line"))
        .cursor_pointer()
        .when(selected, |d| {
            d.bg(color("sel")).child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(px(3.))
                    .bg(color("accent")),
            )
        })
        .when(!selected, |d| d.hover(|s| s.bg(color("surface-2"))))
}

fn name_block(title: String, detail: String) -> Div {
    col()
        .flex_1()
        .min_w_0()
        .child(
            div()
                .font_weight(FontWeight::MEDIUM)
                .truncate()
                .child(title),
        )
        .when(!detail.is_empty(), |d| {
            d.child(
                muted(detail)
                    .text_size(px(12.))
                    .line_height(px(17.))
                    .truncate(),
            )
        })
}

fn state_pill(device: &StudioDevice, pending: Option<&'static str>) -> Div {
    match pending {
        Some(label) => pill(label, Tone::Warn),
        None => match device.state {
            StudioDeviceState::Running => pill("Running", Tone::Ok),
            StudioDeviceState::Stopped => pill("Stopped", Tone::Plain),
            StudioDeviceState::Busy => pill("Busy", Tone::Warn),
            StudioDeviceState::Unknown => pill("Unknown", Tone::Plain),
        },
    }
}

fn detail_head(title: String, status: Div, summary: String) -> Div {
    col()
        .flex_none()
        .gap(px(6.))
        .px_4()
        .py(px(14.))
        .border_b_1()
        .border_color(color("line"))
        .child(
            row()
                .gap_2()
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(14.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title),
                )
                .child(status),
        )
        .when(!summary.is_empty(), |d| {
            d.child(muted(summary).text_size(px(12.)))
        })
}

fn field_label(label: &str) -> Div {
    div()
        .text_size(px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(color("muted"))
        .child(label.to_uppercase())
}

fn copy(value: String) -> impl Fn(&mut Debugger, &mut Window, &mut Context<Debugger>) + 'static {
    move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(value.clone()))
}

impl Debugger {
    fn device_pending(&self, target: Target, device: &StudioDevice) -> Option<&'static str> {
        self.studio
            .pending
            .as_ref()
            .filter(|op| op.target == target)
            .and_then(|op| match &op.action {
                StudioAction::Start(id) if *id == device.id => Some("Starting…"),
                StudioAction::Stop(id) if *id == device.id => Some("Stopping…"),
                _ => None,
            })
    }

    fn downloading(&self, target: Target, item: &CatalogItem) -> bool {
        self.studio.pending.as_ref().is_some_and(|op| {
            op.target == target && op.action == StudioAction::Download(item.id.clone())
        })
    }

    /// The Devices plugin as Tidepool renders it.
    pub(in crate::ui) fn tidepool_devices(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let resource = self.studio.resource();
        let target = resource.target();
        let modal = self.studio.modal_open();
        let reading = self.studio.reads.contains(&resource);
        let can_refresh = !reading
            && !modal
            && !self
                .studio
                .pending
                .as_ref()
                .is_some_and(|op| op.resource() == resource);
        let can_create = !modal && self.studio.pending.is_none();
        let tools = vec![
            button(
                "studio-refresh",
                if reading { "Refreshing…" } else { "Refresh" },
                Btn::Default,
                can_refresh,
                cx,
                |s, _, cx| s.studio_read(s.studio.resource(), cx),
            )
            .into_any_element(),
            button(
                "studio-create",
                "Create device",
                Btn::Primary,
                can_create,
                cx,
                move |s, window, cx| {
                    let target = s.studio.resource().target();
                    let query = s.studio.search.read(cx).value().to_string();
                    let image = match s.studio.page {
                        Page::Images => {
                            s.selected_image(target, &query).map(|item| item.id.clone())
                        }
                        Page::Virtual => None,
                    };
                    s.open_studio_dialog(Draft::Create(CreateDraft::new(target, image)), window, cx)
                },
            )
            .into_any_element(),
        ];
        let count = self
            .studio
            .library(target)
            .devices
            .as_ref()
            .and_then(|data| data.as_ref().ok())
            .map(|inventory| inventory.devices.len());
        let summary = match (resource, count) {
            (Resource::Devices(_), Some(count)) => format!(
                "{count} {}",
                match target {
                    Target::Android if count == 1 => "Android device",
                    Target::Android => "Android devices",
                    Target::Ios if count == 1 => "simulator",
                    Target::Ios => "simulators",
                }
            ),
            _ => resource.label().to_owned(),
        };
        let filters = self
            .filters_bar()
            .items_center()
            .child(self.field(&self.studio.search, window, cx))
            .child(segments(
                vec![
                    (
                        match count {
                            Some(count) => format!("Virtual devices · {count}"),
                            None => "Virtual devices".into(),
                        },
                        Page::Virtual,
                        "Virtual devices".into(),
                    ),
                    ("System images".into(), Page::Images, "System images".into()),
                ],
                self.studio.page,
                !modal,
                cx,
                |s, page, _, cx| s.change_studio_page(page, cx),
            ))
            .child(segments(
                [Target::Android, Target::Ios]
                    .into_iter()
                    .map(|tab| {
                        (
                            tab.label().to_owned(),
                            tab,
                            format!("studio-tab-{}", tab.label()),
                        )
                    })
                    .collect(),
                target,
                !modal,
                cx,
                |s, tab, _, cx| s.change_studio_tab(tab, cx),
            ))
            .child(div().flex_1())
            .child(mono(summary, "faint").text_size(px(11.)));
        let query = self.studio.search.read(cx).value().to_string();
        let (pane, detail) = match resource {
            Resource::Devices(target) => (
                self.device_table(target, &query, cx),
                self.device_detail(target, &query, cx),
            ),
            Resource::Catalog(target) => (
                self.image_table(target, &query, cx),
                self.image_detail(target, &query, cx),
            ),
        };
        col()
            .flex_1()
            .min_h_0()
            .child(self.view_head(
                "Devices",
                "Virtual devices and system images on this Mac. Start a device, or create one from an installed image.",
                tools,
            ))
            .child(filters)
            .children(self.studio_banners(resource))
            .child(self.split(pane, detail))
    }

    fn studio_banners(&self, resource: Resource) -> Vec<Div> {
        let mut banners = Vec::new();
        if let Some(op) = &self.studio.pending {
            banners.push(banner(op.progress(), Tone::Info));
        } else if let Some(message) = &self.studio.message {
            banners.push(match message {
                Ok(message) => banner(message.clone(), Tone::Info),
                Err(message) => banner(message.clone(), Tone::Err),
            });
        }
        if let Resource::Devices(target) = resource
            && let Some(Ok(inventory)) = &self.studio.library(target).devices
        {
            banners.extend(inventory.warnings.iter().map(|warning| {
                banner(
                    format!("Some actions are unavailable. {warning}"),
                    Tone::Warn,
                )
            }));
        }
        banners
    }

    fn visible_devices<'a>(&'a self, target: Target, query: &str) -> Option<Vec<&'a StudioDevice>> {
        let inventory = self
            .studio
            .library(target)
            .devices
            .as_ref()?
            .as_ref()
            .ok()?;
        Some(
            inventory
                .devices
                .iter()
                .filter(|d| matches_query(query, &[&d.name, &d.system, &d.detail, &d.id.0]))
                .collect(),
        )
    }

    fn selected_device(&self, target: Target, query: &str) -> Option<&StudioDevice> {
        let visible = self.visible_devices(target, query)?;
        visible
            .iter()
            .copied()
            .find(|d| self.studio.selected_device.as_ref() == Some(&d.id.0))
            .or_else(|| visible.first().copied())
    }

    fn visible_images<'a>(&'a self, target: Target, query: &str) -> Option<Vec<&'a CatalogItem>> {
        let items = self
            .studio
            .library(target)
            .catalog
            .as_ref()?
            .as_ref()
            .ok()?;
        Some(
            items
                .iter()
                .filter(|item| matches_query(query, &[&item.title, &item.detail, &item.id]))
                .collect(),
        )
    }

    fn selected_image(&self, target: Target, query: &str) -> Option<&CatalogItem> {
        let visible = self.visible_images(target, query)?;
        visible
            .iter()
            .copied()
            .find(|item| self.studio.selected_image.as_ref() == Some(&item.id))
            .or_else(|| visible.first().copied())
    }

    fn device_actions(
        &self,
        target: Target,
        device: &StudioDevice,
        index: Option<usize>,
        primary: bool,
        cx: &Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let enabled = !self.studio.modal_open();
        let mut actions = Vec::new();
        let suffix = |kind: &str| match index {
            Some(index) => format!("studio-{}-{kind}-row-{index}", target.label()),
            None => format!("studio-detail-{kind}"),
        };
        if target == Target::Ios && device.can_stop {
            let stop = StudioAction::Stop(device.id.clone());
            let draft = Draft::StopIos(device.clone());
            let selector = suffix("stop");
            actions.push(
                button(
                    format!("{selector}-{}", device.id.0),
                    if primary { "Stop device" } else { "Stop" },
                    Btn::Default,
                    enabled && self.studio.can_act(target, &stop),
                    cx,
                    move |s, window, cx| s.open_studio_dialog(draft.clone(), window, cx),
                )
                .debug_selector(move || selector.clone()),
            );
        }
        if device.state != StudioDeviceState::Running {
            let start = StudioAction::Start(device.id.clone());
            let enabled = enabled && self.studio.can_act(target, &start);
            let selector = suffix("start");
            actions.push(
                button(
                    format!("{selector}-{}", device.id.0),
                    match (self.device_pending(target, device), primary) {
                        (Some(label), _) => label,
                        (None, true) => "Start device",
                        (None, false) => "Start",
                    },
                    if primary {
                        Btn::Primary
                    } else if enabled {
                        Btn::Default
                    } else {
                        Btn::Ghost
                    },
                    enabled,
                    cx,
                    move |s, window, cx| s.studio_perform(target, start.clone(), window, cx),
                )
                .debug_selector(move || selector.clone()),
            );
        }
        actions
    }

    fn device_table(&self, target: Target, query: &str, cx: &Context<Self>) -> Div {
        let resource = Resource::Devices(target);
        let mut body = scroll("studio-devices");
        let library = self.studio.library(target);
        match &library.devices {
            None => body = body.child(empty_state("devices", "Checking inventory…")),
            Some(Err(error)) => {
                body = body.child(
                    empty_state("devices", format!("Could not read {}. {error}", resource.label()))
                        .debug_selector(|| "Could not read inventory".to_owned()),
                )
            }
            Some(Ok(inventory)) if inventory.devices.is_empty() => {
                body = body.child(match target {
                    Target::Android => empty_state(
                        "devices",
                        "Your library is empty. Choose a system image to create your first device.",
                    )
                    .child(button(
                        "studio-empty-images",
                        "Browse system images",
                        Btn::Default,
                        !self.studio.modal_open(),
                        cx,
                        |s, _, cx| {
                            s.studio.image_tab = Target::Android;
                            s.change_studio_page(Page::Images, cx);
                        },
                    )),
                    Target::Ios => empty_state(
                        "devices",
                        "No local simulators. Install an iOS runtime in Xcode Settings, then add a simulator or refresh.",
                    ),
                })
            }
            Some(Ok(_)) => {
                let visible = self.visible_devices(target, query).unwrap_or_default();
                if visible.is_empty() {
                    body = body.child(
                        empty_state("search", "No device matches the search.")
                            .debug_selector(|| "No matching devices".to_owned()),
                    );
                }
                let selected = self.selected_device(target, query).map(|d| d.id.clone());
                for (index, device) in visible.into_iter().enumerate() {
                    let id = device.id.0.clone();
                    let running = device.state == StudioDeviceState::Running;
                    body = body.child(
                        table_row(format!("studio-device-{id}"), selected.as_ref() == Some(&device.id))
                            .child(tile("devices", running))
                            .child(name_block(device.name.clone(), device.detail.clone()))
                            .child(mono(device.system.clone(), "fg").truncate().w(px(160.)).flex_none())
                            .child(
                                row()
                                    .w(px(110.))
                                    .flex_none()
                                    .child(state_pill(device, self.device_pending(target, device))),
                            )
                            .child(
                                row()
                                    .w(px(150.))
                                    .flex_none()
                                    .justify_end()
                                    .gap(px(6.))
                                    .children(self.device_actions(target, device, Some(index), false, cx)),
                            )
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.studio.selected_device = Some(id.clone());
                                cx.notify();
                            })),
                    );
                }
            }
        }
        col()
            .flex_1()
            .min_w_0()
            .child(table_header(&[
                ("Device", None),
                ("System", Some(160.)),
                ("State", Some(110.)),
                ("", Some(150.)),
            ]))
            .child(body)
    }

    fn device_detail(&self, target: Target, query: &str, cx: &Context<Self>) -> Div {
        let Some(device) = self.selected_device(target, query) else {
            return empty_state("devices", "Select a device to see its details.");
        };
        let pending = self.device_pending(target, device);
        col()
            .flex_1()
            .child(detail_head(
                device.name.clone(),
                state_pill(device, pending),
                device.system.clone(),
            ))
            .child(
                col()
                    .px_4()
                    .py(px(12.))
                    .gap(px(4.))
                    .child(kv("Platform", target.label().to_owned()))
                    .child(kv("System", device.system.clone()))
                    .when(!device.detail.is_empty(), |d| {
                        d.child(kv("Detail", device.detail.clone()))
                    })
                    .child(kv(
                        if target == Target::Android { "AVD ID" } else { "UDID" },
                        device.id.0.clone(),
                    )),
            )
            .child(
                row()
                    .px_4()
                    .gap(px(6.))
                    .children(self.device_actions(target, device, None, true, cx))
                    .child(button(
                        "studio-copy-id",
                        "Copy ID",
                        Btn::Default,
                        true,
                        cx,
                        copy(device.id.0.clone()),
                    )),
            )
            .child(
                muted(match target {
                    Target::Android => {
                        "Starting a device does not attach capture. Open your app on it and it appears in the App picker."
                    }
                    Target::Ios => "To view a device, open Simulator from Xcode and select it there.",
                })
                .debug_selector(move || match target {
                    Target::Android => "studio-capture-note".to_owned(),
                    Target::Ios => "studio-ios-manual-open".to_owned(),
                })
                .px_4()
                .py(px(12.))
                .text_size(px(12.)),
            )
    }

    fn image_action(
        &self,
        target: Target,
        item: &CatalogItem,
        primary: bool,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let enabled = !self.studio.modal_open()
            && self.studio.pending.is_none()
            && !self.studio.reads.contains(&Resource::Catalog(target));
        let (draft, label) = if item.installed && !item.profiles.is_empty() {
            (
                Draft::Create(CreateDraft::new(target, Some(item.id.clone()))),
                if primary {
                    "Create device from image"
                } else {
                    "Create device"
                },
            )
        } else if !item.installed && item.can_download {
            (
                Draft::Download {
                    target,
                    item: item.clone(),
                },
                "Download",
            )
        } else {
            return None;
        };
        let id = if primary {
            format!("studio-detail-image-{}", item.id)
        } else {
            format!("studio-{}-image-{}", target.label(), item.id)
        };
        Some(button(
            id,
            label,
            if primary { Btn::Primary } else { Btn::Default },
            enabled,
            cx,
            move |s, window, cx| s.open_studio_dialog(draft.clone(), window, cx),
        ))
    }

    fn image_status(&self, target: Target, item: &CatalogItem) -> Div {
        if self.downloading(target, item) {
            pill("Downloading…", Tone::Info)
        } else if item.installed {
            pill("Installed", Tone::Ok)
        } else if item.can_download {
            pill("Available", Tone::Plain)
        } else {
            pill("Unavailable", Tone::Plain)
        }
    }

    fn image_table(&self, target: Target, query: &str, cx: &Context<Self>) -> Div {
        let mut body = scroll("studio-images");
        match &self.studio.library(target).catalog {
            None => body = body.child(empty_state("storage", "Checking available images…")),
            Some(Err(error)) => {
                body = body.child(
                    empty_state("storage", format!("Could not read system images. {error}"))
                        .debug_selector(|| "Could not read system images".to_owned()),
                )
            }
            Some(Ok(items)) if items.is_empty() => {
                body = body.child(empty_state(
                    "storage",
                    match target {
                        Target::Android => "No Android system images. Check the Android SDK configuration and refresh.",
                        Target::Ios => "No iOS runtimes. Install an iOS simulator runtime in Xcode Settings, then refresh.",
                    },
                ))
            }
            Some(Ok(_)) => {
                let visible = self.visible_images(target, query).unwrap_or_default();
                if visible.is_empty() {
                    body = body.child(
                        empty_state("search", "No image matches the search.")
                            .debug_selector(|| "No matching images".to_owned()),
                    );
                }
                let selected = self.selected_image(target, query).map(|item| item.id.clone());
                for item in visible {
                    let id = item.id.clone();
                    body = body.child(
                        table_row(format!("studio-image-row-{id}"), selected.as_ref() == Some(&item.id))
                            .child(tile("storage", false))
                            .child(name_block(item.title.clone(), String::new()))
                            .child(mono(item.detail.clone(), "muted").truncate().w(px(220.)).flex_none())
                            .child(row().w(px(110.)).flex_none().child(self.image_status(target, item)))
                            .child(
                                row()
                                    .w(px(130.))
                                    .flex_none()
                                    .justify_end()
                                    .children(self.image_action(target, item, false, cx)),
                            )
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.studio.selected_image = Some(id.clone());
                                cx.notify();
                            })),
                    );
                }
            }
        }
        col()
            .flex_1()
            .min_w_0()
            .child(table_header(&[
                ("Image", None),
                ("Variant", Some(220.)),
                ("Status", Some(110.)),
                ("", Some(130.)),
            ]))
            .child(body)
    }

    fn image_detail(&self, target: Target, query: &str, cx: &Context<Self>) -> Div {
        let Some(item) = self.selected_image(target, query) else {
            return empty_state("storage", "Select an image to see its details.");
        };
        col()
            .flex_1()
            .child(detail_head(
                item.title.clone(),
                self.image_status(target, item),
                item.detail.clone(),
            ))
            .child(
                col()
                    .px_4()
                    .py(px(12.))
                    .gap(px(4.))
                    .child(kv("Platform", target.label().to_owned()))
                    .child(kv("Package", item.id.clone())),
            )
            .when(!item.profiles.is_empty(), |d| {
                d.child(
                    col()
                        .px_4()
                        .child(section(match target {
                            Target::Android => "Compatible profiles",
                            Target::Ios => "Compatible models",
                        }))
                        .child(
                            row()
                                .flex_wrap()
                                .gap(px(6.))
                                .children(item.profiles.iter().map(|profile| {
                                    div()
                                        .px(px(8.))
                                        .py(px(2.))
                                        .rounded_full()
                                        .border_1()
                                        .border_color(color("line"))
                                        .bg(color("surface-2"))
                                        .text_size(px(12.))
                                        .child(profile.name.clone())
                                })),
                        ),
                )
            })
            .child(
                row()
                    .px_4()
                    .pt(px(14.))
                    .gap(px(6.))
                    .children(self.image_action(target, item, true, cx))
                    .child(button(
                        "studio-copy-package",
                        "Copy package",
                        Btn::Default,
                        true,
                        cx,
                        copy(item.id.clone()),
                    )),
            )
            .when(!item.installed, |d| {
                d.child(
                    muted("System images can use several GB of disk space.")
                        .px_4()
                        .py(px(12.))
                        .text_size(px(12.)),
                )
            })
    }

    /// The Devices dialog, drawn over the whole Tidepool window.
    pub(in crate::ui) fn tidepool_dialog(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let draft = self.studio.dialog.as_ref()?;
        let pending = self.studio.pending.is_some();
        let viewport = window.viewport_size();
        let (title, description, submit): (&str, String, &str) = match draft {
            Draft::Create(_) => (
                "Create device",
                "Creating a device does not start it or attach capture.".into(),
                "Create device",
            ),
            Draft::Download { item, .. } => (
                "Download system image",
                format!(
                    "Download {} ({})? System images can use several GB of disk space.",
                    item.title, item.detail
                ),
                "Download",
            ),
            Draft::StopIos(device) => (
                "Stop device",
                format!("Stop {}?", device.name),
                "Stop device",
            ),
        };
        let can_submit = draft
            .action(&self.studio.name.read(cx).value())
            .is_some_and(|(target, action)| self.studio.can_act(target, &action));
        let body = match draft {
            Draft::Create(draft) => Some(self.tidepool_create_form(draft, pending, cx)),
            _ => None,
        };
        let form = col()
            .id("studio-modal")
            .track_focus(&self.studio.dialog_focus)
            .tab_group()
            .occlude()
            .w(px(520.))
            .max_w(viewport.width * 0.9)
            .max_h(viewport.height * 0.9)
            .overflow_hidden()
            .rounded(px(12.))
            .border_1()
            .border_color(color("line"))
            .bg(color("surface"))
            .shadow_lg()
            .child(
                col()
                    .flex_none()
                    .gap(px(2.))
                    .px_4()
                    .pt(px(16.))
                    .pb(px(14.))
                    .border_b_1()
                    .border_color(color("line"))
                    .child(
                        div()
                            .text_size(px(17.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(muted(description).text_size(px(12.))),
            )
            .when_some(body, |d, body| {
                d.child(
                    col()
                        .id("studio-dialog-body")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .px_4()
                        .py(px(16.))
                        .child(body),
                )
            })
            .when_some(self.studio.dialog_error.clone(), |d, message| {
                d.child(
                    div()
                        .mx_4()
                        .mb(px(12.))
                        .text_size(px(12.))
                        .text_color(color("err"))
                        .child(message),
                )
            })
            .child(
                row()
                    .flex_none()
                    .justify_end()
                    .gap_2()
                    .px_4()
                    .py(px(12.))
                    .bg(color("surface-2"))
                    .border_t_1()
                    .border_color(color("line"))
                    .child(button(
                        "studio-dialog-cancel",
                        "Cancel",
                        Btn::Default,
                        !pending,
                        cx,
                        |s, window, _| s.close_studio_dialog(true, window),
                    ))
                    .child(button(
                        "studio-dialog-submit",
                        match &self.studio.pending {
                            Some(op) => op.progress(),
                            None => submit,
                        },
                        Btn::Primary,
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
                        .bg(color("fg").opacity(0.35))
                        .occlude(),
                )
                .child(form),
        )
    }

    fn tidepool_create_form(&self, draft: &CreateDraft, pending: bool, cx: &Context<Self>) -> Div {
        let target = draft.target;
        let android = target == Target::Android;
        let catalog = self.studio.library(target).catalog.as_ref();
        let reading = self.studio.reads.contains(&Resource::Catalog(target));
        let platform = col().gap(px(6.)).child(field_label("Platform")).child(
            row().child(segments(
                [Target::Android, Target::Ios]
                    .into_iter()
                    .map(|tab| {
                        (
                            tab.label().to_owned(),
                            tab,
                            format!("studio-create-{}", tab.label()),
                        )
                    })
                    .collect(),
                target,
                !pending,
                cx,
                |s, tab, window, cx| s.change_create_platform(tab, window, cx),
            )),
        );
        let form = col().gap(px(16.)).child(platform);
        if reading {
            return form.child(muted("Checking installed images and compatible devices…"));
        }
        let refresh = |label: &'static str| {
            button(
                "studio-create-refresh-catalog",
                label,
                Btn::Default,
                !pending,
                cx,
                move |s, window, cx| {
                    s.studio.dialog_focus.focus(window);
                    s.studio_read(Resource::Catalog(target), cx);
                },
            )
        };
        if let Some(Err(error)) = catalog {
            return form
                .child(div().text_color(color("err")).child(error.to_string()))
                .child(row().child(refresh("Retry catalog refresh")));
        }
        let images: Vec<_> = catalog
            .and_then(|catalog| catalog.as_ref().ok())
            .into_iter()
            .flatten()
            .filter(|item| item.installed && !item.profiles.is_empty())
            .collect();
        if images.is_empty() {
            return form
                .child(muted(if android {
                    "No installed Android image with hardware profiles. Check System images and SDK Command-line Tools."
                } else {
                    "No installed iOS runtime with compatible models. Check Xcode Settings → Components."
                }))
                .when(matches!(catalog, Some(Ok(_))), |form| {
                    form.child(row().child(refresh("Refresh catalog")))
                });
        }
        let image = images
            .iter()
            .copied()
            .find(|image| Some(&image.id) == draft.image.as_ref());
        let profiles = image.map_or(&[][..], |image| image.profiles.as_slice());
        let profile = profiles
            .iter()
            .find(|profile| Some(&profile.id) == draft.profile.as_ref());
        let options = col().gap(px(6.)).children(images.iter().map(|item| {
            let selected = Some(&item.id) == draft.image.as_ref();
            let id = item.id.clone();
            let selector = format!("studio-create-image-{id}");
            row()
                .debug_selector({
                    let selector = selector.clone();
                    move || selector.clone()
                })
                .id(SharedString::from(selector))
                .gap(px(10.))
                .px(px(12.))
                .py(px(8.))
                .rounded(px(7.))
                .border_1()
                .border_color(color(if selected { "accent" } else { "line" }))
                .bg(color(if selected { "sel" } else { "surface" }))
                .child(
                    div()
                        .flex_none()
                        .size(px(14.))
                        .rounded_full()
                        .border_color(color(if selected { "accent" } else { "line-2" }))
                        .when(selected, |d| d.border_4())
                        .when(!selected, |d| d.border_1()),
                )
                .child(
                    col()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .child(item.title.clone()),
                        )
                        .child(
                            mono(item.detail.clone(), "muted")
                                .text_size(px(11.))
                                .truncate(),
                        ),
                )
                .when(!pending, |d| {
                    d.cursor_pointer()
                        .when(!selected, |d| d.hover(|s| s.bg(color("surface-2"))))
                        .on_click(cx.listener(move |s, _, window, cx| {
                            if let Some(Draft::Create(draft)) = &mut s.studio.dialog {
                                s.studio.dialog_focus.focus(window);
                                draft.choose_image(id.clone());
                            }
                            cx.notify();
                        }))
                })
        }));
        let open = draft.options == Some(Options::Profiles);
        let select = row()
            .debug_selector(|| "studio-profiles".to_owned())
            .id("studio-profiles")
            .gap_2()
            .h(px(30.))
            .px(px(10.))
            .rounded(px(7.))
            .border_1()
            .border_color(color(if open { "accent" } else { "line-2" }))
            .bg(color("surface"))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(color(if profile.is_some() { "fg" } else { "muted" }))
                    .child(
                        profile
                            .map_or(
                                if image.is_some() {
                                    "Choose a compatible option"
                                } else {
                                    "Choose an image first"
                                },
                                |p| p.name.as_str(),
                            )
                            .to_owned(),
                    ),
            )
            .child(icon("chev", 12.).text_color(color("muted")))
            .when(!pending && image.is_some(), |d| {
                d.cursor_pointer().on_click(cx.listener(|s, _, _, cx| {
                    if let Some(Draft::Create(draft)) = &mut s.studio.dialog {
                        draft.options =
                            (draft.options != Some(Options::Profiles)).then_some(Options::Profiles);
                    }
                    cx.notify();
                }))
            });
        let menu = (open && !profiles.is_empty()).then(|| {
            col()
                .id("studio-profile-options")
                .max_h(px(180.))
                .overflow_y_scroll()
                .rounded(px(7.))
                .border_1()
                .border_color(color("line"))
                .bg(color("surface"))
                .children(profiles.iter().map(|option| {
                    let id = option.id.clone();
                    let selector = format!("studio-create-profile-{id}");
                    let selected = Some(&id) == draft.profile.as_ref();
                    row()
                        .debug_selector({
                            let selector = selector.clone();
                            move || selector.clone()
                        })
                        .id(SharedString::from(selector))
                        .px(px(10.))
                        .py(px(6.))
                        .cursor_pointer()
                        .when(selected, |d| d.bg(color("sel")).text_color(color("accent")))
                        .when(!selected, |d| d.hover(|s| s.bg(color("surface-2"))))
                        .child(option.name.clone())
                        .on_click(cx.listener(move |s, _, window, cx| {
                            if let Some(Draft::Create(draft)) = &mut s.studio.dialog {
                                draft.profile = Some(id.clone());
                                draft.options = None;
                                s.studio
                                    .name
                                    .update(cx, |input, cx| input.focus(window, cx));
                            }
                            cx.notify();
                        }))
                }))
        });
        let name = self.studio.name.read(cx).value();
        let invalid = !name.is_empty() && !valid_device_name(&target.platform(), &name);
        form.child(
            col()
                .gap(px(6.))
                .child(field_label(if android { "System image" } else { "iOS runtime" }))
                .child(options)
                .child(
                    div()
                        .id("studio-browse-images")
                        .text_size(px(12.))
                        .text_color(color("accent"))
                        .when(!pending, |d| {
                            d.cursor_pointer().on_click(cx.listener(move |s, _, window, cx| {
                                s.close_studio_dialog(false, window);
                                s.studio.image_tab = target;
                                s.change_studio_page(Page::Images, cx);
                                cx.notify();
                            }))
                        })
                        .child("Download another image in System images →"),
                ),
        )
        .child(
            col()
                .gap(px(6.))
                .child(field_label(if android { "Hardware profile" } else { "Simulator model" }))
                .child(select)
                .children(menu),
        )
        .child(
            col()
                .gap(px(6.))
                .child(field_label("Name"))
                .child(
                    row()
                        .h(px(30.))
                        .px(px(4.))
                        .rounded(px(7.))
                        .border_1()
                        .border_color(color(if invalid { "err" } else { "line-2" }))
                        .bg(color("surface"))
                        .font_family(crate::ui::theme::MONO)
                        .child(Input::new(&self.studio.name).appearance(false).disabled(pending)),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(color(if invalid { "err" } else { "muted" }))
                        .child(if android {
                            "Up to 80 letters, digits, dots, underscores or hyphens. Start with a letter or digit."
                        } else {
                            "Up to 100 bytes, without surrounding spaces, a leading dash or path separators."
                        }),
                ),
        )
    }
}
