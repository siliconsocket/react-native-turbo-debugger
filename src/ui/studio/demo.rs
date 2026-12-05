//! Disposable in-memory providers. No SDK, subprocesses, network or files.
use super::*;
use crate::studio::{Profile, StudioDeviceState};
use std::sync::{Arc, Mutex};

#[derive(Clone)]
struct Contents {
    devices: Vec<StudioDevice>,
    images: Vec<CatalogItem>,
    created: usize,
}

struct Demo {
    target: Target,
    contents: Mutex<Contents>,
}

fn device(
    target: Target,
    id: &str,
    name: &str,
    system: &str,
    detail: &str,
    running: bool,
) -> StudioDevice {
    StudioDevice {
        id: DeviceId(id.into()),
        name: name.into(),
        platform: target.platform(),
        system: system.into(),
        detail: detail.into(),
        state: if running {
            StudioDeviceState::Running
        } else {
            StudioDeviceState::Stopped
        },
        can_start: !running || target == Target::Ios,
        can_stop: running && target == Target::Ios,
    }
}

impl Demo {
    fn new(target: Target) -> Self {
        let catalog =
            |id: &str, title: &str, detail: &str, installed, profiles: &[(&str, &str)]| {
                CatalogItem {
                    id: id.into(),
                    title: title.into(),
                    detail: detail.into(),
                    installed,
                    can_download: !installed,
                    profiles: profiles
                        .iter()
                        .map(|(id, name)| Profile {
                            id: (*id).into(),
                            name: (*name).into(),
                        })
                        .collect(),
                }
            };
        let (devices, images) = match target {
            Target::Android => {
                let profiles = &[
                    ("p:6", "Pixel 6"),
                    ("p:7", "Pixel 7 Pro"),
                    ("p:tab", "Pixel Tablet"),
                ];
                (
                    vec![
                        device(target, "demo:1", "Pixel 6", "Android 16", "4 GB RAM", false),
                        device(
                            target,
                            "demo:2",
                            "Pixel 7 Pro",
                            "Android 17",
                            "4 GB RAM",
                            true,
                        ),
                        device(
                            target,
                            "demo:3",
                            "Pixel Tablet",
                            "Android 16",
                            "4 GB RAM",
                            false,
                        ),
                    ],
                    vec![
                        catalog(
                            "r:17",
                            "Android 17",
                            "Google Play · arm64-v8a",
                            true,
                            profiles,
                        ),
                        catalog(
                            "r:16",
                            "Android 16",
                            "Google APIs · arm64-v8a",
                            true,
                            profiles,
                        ),
                        catalog(
                            "r:15",
                            "Android 15",
                            "Google APIs · arm64-v8a",
                            false,
                            profiles,
                        ),
                    ],
                )
            }
            Target::Ios => (
                vec![
                    device(
                        target,
                        "demo:1",
                        "iPhone 17 Pro",
                        "iOS 26.1",
                        "iPhone",
                        true,
                    ),
                    device(target, "demo:2", "iPhone 17", "iOS 26.1", "iPhone", false),
                    device(target, "demo:3", "iPad Air", "iOS 26.1", "iPad", false),
                ],
                vec![catalog(
                    "r:26",
                    "iOS 26.1",
                    "Xcode simulator runtime",
                    true,
                    &[("p:17", "iPhone 17"), ("p:air", "iPad Air")],
                )],
            ),
        };
        Self {
            target,
            contents: Mutex::new(Contents {
                devices,
                images,
                created: 0,
            }),
        }
    }
}

impl StudioProvider for Demo {
    fn inventory(&self) -> Read<StudioDevice> {
        Ok(self.contents.lock().unwrap().devices.clone())
    }

    fn catalog(&self) -> Read<CatalogItem> {
        Ok(self.contents.lock().unwrap().images.clone())
    }

    fn perform(&self, action: &StudioAction) -> Result<String, LauncherError> {
        let unsupported =
            || LauncherError::Provider("This demo item does not support that action.".into());
        let mut state = self.contents.lock().unwrap();
        match action {
            StudioAction::Open(id) => {
                let item = state
                    .devices
                    .iter()
                    .find(|device| {
                        self.target == Target::Ios
                            && &device.id == id
                            && device.state == StudioDeviceState::Running
                            && device.can_start
                    })
                    .ok_or_else(unsupported)?;
                Ok(format!("Demo: {} opened.", item.name))
            }
            StudioAction::Start(id) | StudioAction::Stop(id) => {
                let item = state
                    .devices
                    .iter_mut()
                    .find(|device| &device.id == id)
                    .ok_or_else(unsupported)?;
                let start = matches!(action, StudioAction::Start(_));
                if (start && !item.can_start) || (!start && !item.can_stop) {
                    return Err(unsupported());
                }
                item.state = if start {
                    StudioDeviceState::Running
                } else {
                    StudioDeviceState::Stopped
                };
                item.can_start = !start || self.target == Target::Ios;
                item.can_stop = start && self.target == Target::Ios;
                Ok(format!(
                    "Demo: {} is {}.",
                    item.name,
                    if start { "running" } else { "stopped" }
                ))
            }
            StudioAction::Download(id) => {
                let item = state
                    .images
                    .iter_mut()
                    .find(|item| &item.id == id && item.can_download && !item.installed)
                    .ok_or_else(unsupported)?;
                item.installed = true;
                item.can_download = false;
                Ok(format!("Demo: {} is installed.", item.title))
            }
            StudioAction::Create {
                image,
                profile,
                name,
            } => {
                let item = state
                    .images
                    .iter()
                    .find(|item| &item.id == image && item.installed)
                    .ok_or_else(unsupported)?;
                let option = item
                    .profiles
                    .iter()
                    .find(|option| &option.id == profile)
                    .ok_or_else(unsupported)?;
                let name = name.trim();
                if name.is_empty() {
                    return Err(unsupported());
                }
                if state.devices.iter().any(|device| device.name == name) {
                    return Err(LauncherError::Provider(
                        "A demo device already uses this name.".into(),
                    ));
                }
                let row = device(
                    self.target,
                    &format!("created:{}", state.created),
                    name,
                    &item.title,
                    &option.name,
                    false,
                );
                state.created += 1;
                state.devices.push(row);
                Ok(format!("Demo: {name} is ready to start."))
            }
        }
    }
}

pub(super) fn providers() -> StudioProviders {
    StudioProviders::new(
        Ok(Arc::new(Demo::new(Target::Android))),
        Ok(Arc::new(Demo::new(Target::Ios))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn start_and_stop_affect_only_the_exact_platform_and_id() {
        let providers = providers();
        let android = providers.for_platform(&Platform::Android).unwrap();
        let ios = providers.for_platform(&Platform::Ios).unwrap();
        let id = DeviceId("demo:1".into());
        android.perform(&StudioAction::Start(id.clone())).unwrap();
        assert_eq!(
            android.inventory().unwrap()[0].state,
            StudioDeviceState::Running
        );
        assert!(!android.inventory().unwrap()[0].can_stop);
        assert!(android.perform(&StudioAction::Stop(id.clone())).is_err());
        assert!(ios.inventory().unwrap()[0].can_stop);
        ios.perform(&StudioAction::Stop(id.clone())).unwrap();
        assert!(!ios.inventory().unwrap()[0].can_stop);
        assert_eq!(
            android.inventory().unwrap()[0].state,
            StudioDeviceState::Running
        );
        assert!(ios.perform(&StudioAction::Stop(id)).is_err());
    }

    #[::core::prelude::v1::test]
    fn install_create_and_validate_names_and_opaque_profile_ids() {
        let providers = providers();
        let android = providers.for_platform(&Platform::Android).unwrap();
        let item = android
            .catalog()
            .unwrap()
            .into_iter()
            .find(|item| !item.installed)
            .unwrap();
        let create = |profile: &str, name: &str| StudioAction::Create {
            image: item.id.clone(),
            profile: profile.into(),
            name: name.into(),
        };
        assert!(
            android
                .perform(&create(&item.profiles[1].id, "My device"))
                .is_err()
        );
        assert_eq!(android.inventory().unwrap().len(), 3);
        android
            .perform(&StudioAction::Download(item.id.clone()))
            .unwrap();
        assert!(
            android
                .catalog()
                .unwrap()
                .iter()
                .find(|current| current.id == item.id)
                .unwrap()
                .installed
        );
        assert!(android.perform(&create("unknown", "My device")).is_err());
        assert!(android.perform(&create(&item.profiles[1].id, " ")).is_err());
        android
            .perform(&create(&item.profiles[1].id, " My device "))
            .unwrap();
        let devices = android.inventory().unwrap();
        assert_eq!(devices.len(), 4);
        assert_eq!(devices[3].name, "My device");
        assert_eq!(devices[3].detail, item.profiles[1].name);
        assert!(
            android
                .perform(&create(&item.profiles[1].id, "My device"))
                .is_err()
        );
    }
}
