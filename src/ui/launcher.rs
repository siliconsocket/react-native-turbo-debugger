use super::*;
use crate::launcher::{DeviceId, Inventory, LaunchAck, LauncherError, Platform};
use std::sync::{Arc, mpsc};

pub(super) struct LauncherState {
    backend: Option<Arc<dyn LauncherBackend>>,
    inventory: Option<Inventory>,
    selected: Option<DeviceId>,
    pub(super) pending: bool,
    pub(super) loaded: bool,
    status: String,
}

enum Response {
    Inventory(Result<Inventory, LauncherError>),
    Launch(Result<LaunchAck, LauncherError>),
}

impl LauncherState {
    pub(super) fn new(backend: Option<Arc<dyn LauncherBackend>>) -> Self {
        Self {
            backend,
            inventory: None,
            selected: None,
            pending: false,
            loaded: false,
            status: "Open Devices to load inventory".into(),
        }
    }
    fn apply(&mut self, response: Response) {
        self.pending = false;
        match response {
            Response::Inventory(Ok(inventory)) => {
                self.loaded = true;
                if !inventory
                    .devices
                    .iter()
                    .any(|d| Some(&d.id) == self.selected.as_ref())
                {
                    self.selected = None;
                }
                self.status = if inventory.devices.is_empty() {
                    "No devices found".into()
                } else {
                    format!("{} devices", inventory.devices.len())
                };
                self.inventory = Some(inventory);
            }
            Response::Inventory(Err(e)) => {
                self.loaded = true;
                self.inventory = None;
                self.selected = None;
                self.status = format!("Could not list devices: {e}");
            }
            Response::Launch(Ok(ack)) => self.status = format!("{}: {}", ack.id.0, ack.message),
            Response::Launch(Err(e)) => self.status = format!("Could not start device: {e}"),
        }
    }
    fn selected_current(&self) -> Option<DeviceId> {
        self.selected
            .as_ref()
            .filter(|id| {
                self.inventory
                    .as_ref()
                    .is_some_and(|i| i.devices.iter().any(|d| &d.id == *id))
            })
            .cloned()
    }
}

impl Debugger {
    fn run_launcher(&mut self, id: Option<DeviceId>, cx: &mut Context<Self>) {
        if self.launcher.pending {
            return;
        }
        let Some(backend) = self.launcher.backend.clone() else {
            self.launcher.loaded = true;
            self.launcher.status = "Launcher is not configured".into();
            return;
        };
        self.launcher.pending = true;
        self.launcher.status = if id.is_some() {
            "Starting device…"
        } else {
            "Loading devices…"
        }
        .into();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let result = match id {
                Some(id) => Response::Launch(backend.start_device(&id)),
                None => Response::Inventory(backend.list_devices()),
            };
            let _ = tx.send(result);
        });
        cx.spawn(async move |this, cx| {
            loop {
                Timer::after(std::time::Duration::from_millis(40)).await;
                match rx.try_recv() {
                    Ok(result) => {
                        let _ = this.update(cx, |this, cx| {
                            this.launcher.apply(result);
                            cx.notify();
                        });
                        break;
                    }
                    Err(mpsc::TryRecvError::Disconnected) => {
                        let _ = this.update(cx, |this, cx| {
                            this.launcher.apply(Response::Inventory(Err(
                                LauncherError::Transport("worker terminated".into()),
                            )));
                            cx.notify();
                        });
                        break;
                    }
                    Err(mpsc::TryRecvError::Empty) => {}
                }
            }
        })
        .detach();
    }
    pub(super) fn refresh_devices(&mut self, cx: &mut Context<Self>) {
        self.run_launcher(None, cx);
    }
    fn start_selected(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.launcher.selected_current() {
            self.run_launcher(Some(id), cx);
        }
    }
    pub(super) fn devices_panel(&self, cx: &mut Context<Self>) -> Div {
        let pending = self.launcher.pending;
        let can_start = !pending && self.launcher.selected_current().is_some();
        let mut body = scroll("devices-list").p_3().gap_2();
        body = body.child(muted(self.launcher.status.clone()));
        if let Some(inventory) = &self.launcher.inventory {
            for warning in &inventory.warnings {
                body = body.child(
                    div()
                        .text_color(color("error"))
                        .child(format!("Warning: {warning}")),
                );
            }
            for (index, device) in inventory.devices.iter().enumerate() {
                let id = device.id.clone();
                let selected = self.launcher.selected.as_ref() == Some(&id);
                let platform = match device.platform {
                    Platform::Android => "Android",
                    Platform::Ios => "iOS",
                };
                let label = format!(
                    "{} · {} {} · {} · {}",
                    device.name,
                    platform,
                    device.version,
                    device.state.as_deref().unwrap_or("unknown"),
                    device.id.0
                );
                body = body.child(self.button(
                    format!("device-{index}"),
                    label,
                    selected,
                    cx,
                    move |s, _| {
                        if !s.launcher.pending {
                            s.launcher.selected = Some(id.clone());
                        }
                    },
                ));
            }
        }
        panel()
            .child(head("DEVICES", "Select a device by ID"))
            .child(
                row()
                    .gap_2()
                    .p_3()
                    .child(self.button(
                        "refresh-devices",
                        if pending { "Working…" } else { "Refresh" },
                        false,
                        cx,
                        |s, cx| s.refresh_devices(cx),
                    ))
                    .child(self.button(
                        "start-device",
                        if can_start {
                            "Start selected"
                        } else {
                            "Start selected (unavailable)"
                        },
                        can_start,
                        cx,
                        |s, cx| {
                            if !s.launcher.pending {
                                s.start_selected(cx);
                            }
                        },
                    )),
            )
            .child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::launcher::Device;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Fake {
        calls: Mutex<Vec<DeviceId>>,
    }
    impl LauncherBackend for Fake {
        fn list_devices(&self) -> Result<Inventory, LauncherError> {
            Ok(Inventory {
                devices: ["id-one", "id-two"]
                    .into_iter()
                    .map(|id| Device {
                        id: DeviceId(id.into()),
                        platform: Platform::Android,
                        name: "same long label".repeat(20),
                        version: "16".into(),
                        state: None,
                    })
                    .collect(),
                warnings: vec!["iOS unavailable".into()],
            })
        }
        fn start_device(&self, id: &DeviceId) -> Result<LaunchAck, LauncherError> {
            self.calls.lock().unwrap().push(id.clone());
            Ok(LaunchAck {
                id: id.clone(),
                message: "accepted".into(),
            })
        }
    }
    #[::core::prelude::v1::test]
    fn inventory_selection_and_partial_results() {
        let fake = Arc::new(Fake::default());
        let mut state = LauncherState::new(Some(fake.clone()));
        state.apply(Response::Inventory(fake.list_devices()));
        assert_eq!(
            state.inventory.as_ref().unwrap().warnings,
            ["iOS unavailable"]
        );
        state.selected = Some(DeviceId("id-two".into()));
        let id = state.selected_current().unwrap();
        state.apply(Response::Launch(fake.start_device(&id)));
        assert_eq!(*fake.calls.lock().unwrap(), [DeviceId("id-two".into())]);
        assert!(state.status.contains("accepted"));
        state.apply(Response::Inventory(Ok(Inventory {
            devices: vec![],
            warnings: vec![],
        })));
        assert!(state.selected_current().is_none());
        assert!(state.selected.is_none());
    }
    #[::core::prelude::v1::test]
    fn errors_clear_stale_inventory_and_pending() {
        let mut state = LauncherState::new(None);
        state.pending = true;
        state.selected = Some(DeviceId("stale".into()));
        state.apply(Response::Inventory(Err(LauncherError::Timeout)));
        assert!(!state.pending);
        assert!(state.selected.is_none());
        assert!(state.status.contains("timed out"));
        state.pending = true;
        state.apply(Response::Launch(Err(LauncherError::Provider(
            "failed".into(),
        ))));
        assert!(!state.pending);
        assert!(state.status.contains("failed"));
    }
}
