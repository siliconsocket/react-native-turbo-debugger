//! Device Studio contract. The existing launcher is a separate API.
//!
//! Studio reads one platform at a time. The caller can show a failed read
//! alongside usable results for the other platform. Consumers that can show
//! partial inventory use `inventory_with_warnings` and present its warnings
//! alongside the usable rows. The vector-only read must not discard warnings
//! to present a partial result as a complete success.

use std::sync::Arc;

use crate::launcher::{DeviceId, LauncherError, Platform};

/// Synchronous operations; callers should run them off the UI thread.
///
/// When registered in [`StudioProviders`], a provider lists and acts on only
/// its assigned platform. Device, image and profile IDs are opaque; callers
/// retain the owning platform alongside IDs instead of routing by ID prefix.
pub trait StudioProvider: Send + Sync {
    /// Returns current devices. An empty list means a successful empty read.
    fn inventory(&self) -> Result<Vec<StudioDevice>, LauncherError>;

    /// Returns current usable devices and any inventory or capability warnings.
    fn inventory_with_warnings(&self) -> Result<StudioInventory, LauncherError> {
        Ok(StudioInventory {
            devices: self.inventory()?,
            warnings: Vec::new(),
        })
    }

    /// Returns available images. A platform without a catalog returns an empty list.
    fn catalog(&self) -> Result<Vec<CatalogItem>, LauncherError>;

    /// Validates the exact IDs and supported operation before making changes.
    ///
    /// An `Ok` message acknowledges the operation; it is not a replacement for
    /// refreshed inventory or catalog data. A timeout leaves the outcome unknown.
    fn perform(&self, action: &StudioAction) -> Result<String, LauncherError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StudioInventory {
    pub devices: Vec<StudioDevice>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StudioDevice {
    pub id: DeviceId,
    pub name: String,
    pub platform: Platform,
    pub system: String,
    pub detail: String,
    pub state: StudioDeviceState,
    /// Enables Start, or Open for an already running iOS simulator.
    pub can_start: bool,
    pub can_stop: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StudioDeviceState {
    Unknown,
    Stopped,
    Running,
    Busy,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogItem {
    pub id: String,
    pub title: String,
    pub detail: String,
    pub installed: bool,
    pub can_download: bool,
    pub profiles: Vec<Profile>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StudioAction {
    Start(DeviceId),
    /// Open an already-running device without starting it.
    Open(DeviceId),
    Stop(DeviceId),
    Download(String),
    Create {
        image: String,
        profile: String,
        name: String,
    },
}

/// Validate the editable name consistently in the form and at the tool boundary.
pub(crate) fn valid_device_name(platform: &Platform, name: &str) -> bool {
    match platform {
        Platform::Android => {
            name.len() <= 80
                && name.starts_with(|c: char| c.is_ascii_alphanumeric())
                && name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
        }
        Platform::Ios => {
            !name.is_empty()
                && name.len() <= 100
                && name.trim() == name
                && !name.starts_with('-')
                && !name.contains(['/', '\\'])
                && !matches!(name, "." | "..")
                && !name.chars().any(char::is_control)
        }
    }
}

/// Independent Android and iOS provider slots. A slot without a configured
/// provider is `Err(LauncherError::Unconfigured)`; do not use the other slot
/// as a fallback. Other configuration errors are preserved as supplied.
#[derive(Clone)]
pub struct StudioProviders {
    android: Result<Arc<dyn StudioProvider>, LauncherError>,
    ios: Result<Arc<dyn StudioProvider>, LauncherError>,
}

impl StudioProviders {
    /// Discover the debugger's first-party providers without querying either inventory.
    /// A missing toolchain affects only its own slot.
    pub fn local() -> Self {
        #[cfg(unix)]
        let android = crate::studio_android::StudioAndroid::from_env()
            .map(|provider| Arc::new(provider) as Arc<dyn StudioProvider>);
        #[cfg(not(unix))]
        let android = Err(LauncherError::Unconfigured);
        #[cfg(target_os = "macos")]
        let ios =
            Ok(Arc::new(crate::studio_ios::IosStudioProvider::from_env())
                as Arc<dyn StudioProvider>);
        #[cfg(not(target_os = "macos"))]
        let ios = Err(LauncherError::Unconfigured);
        Self::new(android, ios)
    }

    pub fn new(
        android: Result<Arc<dyn StudioProvider>, LauncherError>,
        ios: Result<Arc<dyn StudioProvider>, LauncherError>,
    ) -> Self {
        Self { android, ios }
    }

    /// Gets the selected platform's provider without talking to either backend.
    pub fn for_platform(
        &self,
        platform: &Platform,
    ) -> Result<Arc<dyn StudioProvider>, LauncherError> {
        match platform {
            Platform::Android => self.android.clone(),
            Platform::Ios => self.ios.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct FakeProvider {
        inventory: Result<Vec<StudioDevice>, LauncherError>,
        catalog: Vec<CatalogItem>,
        actions: Mutex<Vec<StudioAction>>,
    }

    impl FakeProvider {
        fn with_inventory(inventory: Result<Vec<StudioDevice>, LauncherError>) -> Self {
            Self {
                inventory,
                catalog: Vec::new(),
                actions: Mutex::new(Vec::new()),
            }
        }
    }

    impl StudioProvider for FakeProvider {
        fn inventory(&self) -> Result<Vec<StudioDevice>, LauncherError> {
            self.inventory.clone()
        }

        fn catalog(&self) -> Result<Vec<CatalogItem>, LauncherError> {
            Ok(self.catalog.clone())
        }

        fn perform(&self, action: &StudioAction) -> Result<String, LauncherError> {
            self.actions.lock().unwrap().push(action.clone());
            Ok("acknowledged".into())
        }
    }

    fn device(platform: Platform, state: StudioDeviceState) -> StudioDevice {
        StudioDevice {
            id: DeviceId("same-id".into()),
            name: "Test device".into(),
            platform,
            system: "test runtime".into(),
            detail: "test details".into(),
            state,
            can_start: state == StudioDeviceState::Stopped,
            can_stop: state == StudioDeviceState::Running,
        }
    }

    #[test]
    fn platform_slots_keep_equal_device_ids_and_actions_separate() {
        let android_device = device(Platform::Android, StudioDeviceState::Stopped);
        let ios_device = device(Platform::Ios, StudioDeviceState::Running);
        let android = Arc::new(FakeProvider::with_inventory(Ok(vec![
            android_device.clone(),
        ])));
        let ios = Arc::new(FakeProvider::with_inventory(Ok(vec![ios_device.clone()])));
        let providers = StudioProviders::new(Ok(android.clone()), Ok(ios.clone()));
        let android_provider = providers.for_platform(&Platform::Android).unwrap();
        let ios_provider = providers.for_platform(&Platform::Ios).unwrap();
        let start = StudioAction::Start(android_device.id.clone());
        let stop = StudioAction::Stop(ios_device.id.clone());

        assert_eq!(android_device.id, ios_device.id);
        assert_eq!(android_provider.inventory().unwrap(), [android_device]);
        assert_eq!(ios_provider.inventory().unwrap(), [ios_device]);
        assert_eq!(android_provider.perform(&start).unwrap(), "acknowledged");
        assert_eq!(ios_provider.perform(&stop).unwrap(), "acknowledged");
        assert_eq!(*android.actions.lock().unwrap(), [start]);
        assert_eq!(*ios.actions.lock().unwrap(), [stop]);
    }

    #[test]
    fn catalog_and_image_actions_use_opaque_ids_from_the_selected_platform() {
        let item = CatalogItem {
            id: "image-id".into(),
            title: "Test image".into(),
            detail: "test details".into(),
            installed: false,
            can_download: true,
            profiles: vec![Profile {
                id: "profile-id".into(),
                name: "Test phone".into(),
            }],
        };
        let fake = Arc::new(FakeProvider {
            catalog: vec![item.clone()],
            ..FakeProvider::with_inventory(Ok(Vec::new()))
        });
        let providers = StudioProviders::new(Ok(fake.clone()), Err(LauncherError::Unconfigured));
        let android_provider = providers.for_platform(&Platform::Android).unwrap();
        let catalog = android_provider.catalog().unwrap();
        assert_eq!(catalog, [item]);

        let download = StudioAction::Download(catalog[0].id.clone());
        let create = StudioAction::Create {
            image: catalog[0].id.clone(),
            profile: catalog[0].profiles[0].id.clone(),
            name: "Custom name".into(),
        };
        assert_eq!(android_provider.perform(&download).unwrap(), "acknowledged");
        assert_eq!(android_provider.perform(&create).unwrap(), "acknowledged");
        assert_eq!(*fake.actions.lock().unwrap(), [download, create]);
        assert!(matches!(
            providers.for_platform(&Platform::Ios),
            Err(LauncherError::Unconfigured)
        ));
    }

    #[test]
    fn a_failed_read_is_not_empty_success_and_does_not_mask_other_platform() {
        let warning = LauncherError::Provider("inventory was incomplete".into());
        let android = Arc::new(FakeProvider::with_inventory(Err(warning.clone())));
        let ios = Arc::new(FakeProvider::with_inventory(Ok(Vec::new())));
        let providers = StudioProviders::new(Ok(android), Ok(ios));

        assert_eq!(
            providers
                .for_platform(&Platform::Android)
                .unwrap()
                .inventory(),
            Err(warning)
        );
        assert!(
            providers
                .for_platform(&Platform::Ios)
                .unwrap()
                .inventory()
                .unwrap()
                .is_empty()
        );
        assert!(
            providers
                .for_platform(&Platform::Ios)
                .unwrap()
                .catalog()
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn invalid_configuration_is_preserved_without_falling_back() {
        let error = LauncherError::InvalidConfiguration("fake configuration".into());
        let ios = Arc::new(FakeProvider::with_inventory(Ok(Vec::new())));
        let providers = StudioProviders::new(Err(error.clone()), Ok(ios));
        assert_eq!(
            providers.for_platform(&Platform::Android).err(),
            Some(error)
        );
        assert!(providers.for_platform(&Platform::Ios).is_ok());
    }
}
