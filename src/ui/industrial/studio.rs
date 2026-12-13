mod demo;
mod tidepool;
mod view;
#[cfg(all(test, target_os = "macos"))]
mod workflow_tests;

use super::*;
use crate::{
    launcher::{DeviceId, Platform},
    studio::{
        CatalogItem, StudioAction, StudioDevice, StudioDeviceState, StudioInventory,
        StudioProvider, StudioProviders, valid_device_name,
    },
};
use gpui_component::input::InputEvent;
use std::{
    collections::HashSet,
    panic::{AssertUnwindSafe, catch_unwind},
};

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
enum Page {
    #[default]
    Virtual,
    Images,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Android,
    Ios,
}

impl Target {
    fn platform(self) -> Platform {
        match self {
            Self::Android => Platform::Android,
            Self::Ios => Platform::Ios,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Android => "Android",
            Self::Ios => "iOS",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Resource {
    Devices(Target),
    Catalog(Target),
}

impl Resource {
    fn target(self) -> Target {
        match self {
            Self::Devices(target) | Self::Catalog(target) => target,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Devices(Target::Android) => "Android devices",
            Self::Devices(Target::Ios) => "iOS simulators",
            Self::Catalog(Target::Android) => "Android system images",
            Self::Catalog(Target::Ios) => "iOS runtimes",
        }
    }
}

type Read<T> = Result<Vec<T>, LauncherError>;

enum Data {
    Devices(Result<StudioInventory, LauncherError>),
    Catalog(Read<CatalogItem>),
}

fn guarded<T>(f: impl FnOnce() -> Result<T, LauncherError>) -> Result<T, LauncherError> {
    catch_unwind(AssertUnwindSafe(f))
        .unwrap_or_else(|_| Err(LauncherError::Transport("studio worker terminated".into())))
}

fn read_provider(resource: Resource, provider: &dyn StudioProvider) -> Data {
    let invalid = || LauncherError::Protocol("provider returned invalid or duplicate IDs".into());
    match resource {
        Resource::Devices(target) => Data::Devices(guarded(|| {
            let inventory = provider.inventory_with_warnings()?;
            let mut ids = HashSet::new();
            if inventory.devices.iter().any(|device| {
                device.platform != target.platform()
                    || device.id.0.is_empty()
                    || !ids.insert(&device.id.0)
            }) {
                return Err(invalid());
            }
            Ok(inventory)
        })),
        Resource::Catalog(_) => Data::Catalog(guarded(|| {
            let items = provider.catalog()?;
            let mut ids = HashSet::new();
            if items.iter().any(|item| {
                let mut profiles = HashSet::new();
                item.id.is_empty()
                    || !ids.insert(&item.id)
                    || item
                        .profiles
                        .iter()
                        .any(|profile| profile.id.is_empty() || !profiles.insert(&profile.id))
            }) {
                return Err(invalid());
            }
            Ok(items)
        })),
    }
}

#[derive(Default)]
struct Library {
    devices: Option<Result<StudioInventory, LauncherError>>,
    catalog: Option<Read<CatalogItem>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Options {
    Images,
    Profiles,
}

#[derive(Clone)]
struct CreateDraft {
    target: Target,
    image: Option<String>,
    profile: Option<String>,
    options: Option<Options>,
}

impl CreateDraft {
    fn new(target: Target, image: Option<String>) -> Self {
        Self {
            target,
            image,
            profile: None,
            options: None,
        }
    }

    fn choose_image(&mut self, id: String) {
        if self.image.as_ref() != Some(&id) {
            self.image = Some(id);
            self.profile = None;
        }
        self.options = None;
    }

    fn reconcile_catalog(&mut self, items: &[CatalogItem]) {
        let Some(image) = items.iter().find(|item| {
            self.image.as_ref() == Some(&item.id) && item.installed && !item.profiles.is_empty()
        }) else {
            self.image = None;
            self.profile = None;
            self.options = None;
            return;
        };
        if self
            .profile
            .as_ref()
            .is_some_and(|id| !image.profiles.iter().any(|profile| &profile.id == id))
        {
            self.profile = None;
            self.options = None;
        }
    }
}

#[derive(Clone)]
enum Draft {
    Create(CreateDraft),
    Download { target: Target, item: CatalogItem },
    StopIos(StudioDevice),
}

impl Draft {
    fn action(&self, name: &str) -> Option<(Target, StudioAction)> {
        match self {
            Self::Create(draft) => {
                let image = draft.image.clone()?;
                let profile = draft.profile.clone()?;
                valid_device_name(&draft.target.platform(), name).then(|| {
                    (
                        draft.target,
                        StudioAction::Create {
                            image,
                            profile,
                            name: name.to_owned(),
                        },
                    )
                })
            }
            Self::Download { target, item } => {
                Some((*target, StudioAction::Download(item.id.clone())))
            }
            Self::StopIos(device) => Some((Target::Ios, StudioAction::Stop(device.id.clone()))),
        }
    }
}

struct Operation {
    target: Target,
    action: StudioAction,
}

impl Operation {
    fn resource(&self) -> Resource {
        match self.action {
            StudioAction::Download(_) => Resource::Catalog(self.target),
            _ => Resource::Devices(self.target),
        }
    }

    fn progress(&self) -> &'static str {
        match self.action {
            StudioAction::Start(_) => "Starting device…",
            StudioAction::Open(_) => "Per-device Open unavailable",
            StudioAction::Stop(_) => "Stopping device…",
            StudioAction::Download(_) => "Downloading system image…",
            StudioAction::Create { .. } => "Creating virtual device…",
        }
    }
}

pub(in crate::ui) struct Studio {
    providers: StudioProviders,
    page: Page,
    device_tab: Target,
    image_tab: Target,
    android: Library,
    ios: Library,
    reads: Vec<Resource>,
    pending: Option<Operation>,
    message: Option<Result<String, String>>,
    dialog_error: Option<String>,
    dialog: Option<Draft>,
    dialog_focus: FocusHandle,
    origin: Option<FocusHandle>,
    restored_opener: Option<FocusHandle>,
    search: Entity<InputState>,
    name: Entity<InputState>,
    /// Row shown in the Tidepool detail pane; the first visible row when unset.
    selected_device: Option<String>,
    selected_image: Option<String>,
}

impl Studio {
    pub(in crate::ui) fn new(
        providers: StudioProviders,
        window: &mut Window,
        cx: &mut Context<Debugger>,
    ) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search devices"));
        cx.subscribe(&search, |_, _, _: &InputEvent, cx| cx.notify())
            .detach();
        Self {
            providers,
            page: Page::default(),
            device_tab: Target::Android,
            image_tab: Target::Android,
            android: Library::default(),
            ios: Library::default(),
            reads: Vec::new(),
            pending: None,
            message: None,
            dialog_error: None,
            dialog: None,
            dialog_focus: cx.focus_handle(),
            origin: None,
            restored_opener: None,
            search,
            name: Self::name_input(window, cx),
            selected_device: None,
            selected_image: None,
        }
    }

    fn name_input(window: &mut Window, cx: &mut Context<Debugger>) -> Entity<InputState> {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Device name"));
        cx.subscribe(&name, |_, _, _: &InputEvent, cx| cx.notify())
            .detach();
        name
    }

    pub(in crate::ui) fn modal_open(&self) -> bool {
        self.dialog.is_some()
    }

    pub(in crate::ui) fn leave(&mut self) {
        self.dialog = None;
        self.dialog_error = None;
        self.origin = None;
        self.restored_opener = None;
    }

    fn library(&self, target: Target) -> &Library {
        match target {
            Target::Android => &self.android,
            Target::Ios => &self.ios,
        }
    }

    fn resource(&self) -> Resource {
        match self.page {
            Page::Virtual => Resource::Devices(self.device_tab),
            Page::Images => Resource::Catalog(self.image_tab),
        }
    }

    fn loaded(&self, resource: Resource) -> bool {
        let library = self.library(resource.target());
        match resource {
            Resource::Devices(_) => library.devices.is_some(),
            Resource::Catalog(_) => library.catalog.is_some(),
        }
    }

    fn apply(&mut self, resource: Resource, data: Data) {
        self.reads.retain(|read| *read != resource);
        let library = match resource.target() {
            Target::Android => &mut self.android,
            Target::Ios => &mut self.ios,
        };
        match data {
            Data::Devices(devices) => library.devices = Some(devices),
            Data::Catalog(catalog) => {
                if let Ok(items) = &catalog
                    && let Some(Draft::Create(draft)) = &mut self.dialog
                    && draft.target == resource.target()
                {
                    draft.reconcile_catalog(items);
                }
                library.catalog = Some(catalog);
            }
        }
    }

    fn can_act(&self, target: Target, action: &StudioAction) -> bool {
        let library = self.library(target);
        let resource = match action {
            StudioAction::Start(_) | StudioAction::Open(_) | StudioAction::Stop(_) => {
                Resource::Devices(target)
            }
            _ => Resource::Catalog(target),
        };
        if self.pending.is_some() || self.reads.contains(&resource) {
            return false;
        }
        match action {
            StudioAction::Open(_) => false,
            StudioAction::Start(id) | StudioAction::Stop(id) => library
                .devices
                .as_ref()
                .and_then(|result| result.as_ref().ok())
                .is_some_and(|inventory| {
                    inventory.devices.iter().any(|row| {
                        row.id == *id
                            && match action {
                                StudioAction::Start(_) => row.can_start,
                                StudioAction::Stop(_) => target == Target::Ios && row.can_stop,
                                _ => false,
                            }
                    })
                }),
            StudioAction::Download(id) => library
                .catalog
                .as_ref()
                .and_then(|result| result.as_ref().ok())
                .is_some_and(|items| {
                    items
                        .iter()
                        .any(|item| item.id == *id && !item.installed && item.can_download)
                }),
            StudioAction::Create {
                image,
                profile,
                name,
            } => {
                valid_device_name(&target.platform(), name)
                    && !self.reads.contains(&Resource::Devices(target))
                    && library
                        .catalog
                        .as_ref()
                        .and_then(|result| result.as_ref().ok())
                        .is_some_and(|items| {
                            items.iter().any(|item| {
                                item.id == *image
                                    && item.installed
                                    && item.profiles.iter().any(|option| option.id == *profile)
                            })
                        })
            }
        }
    }
}

impl Debugger {
    pub fn with_demo_studio(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::with_studio(window, cx, demo::providers())
    }

    /// Whether the active layout shows the Devices workspace.
    pub(in crate::ui) fn devices_view(&self) -> bool {
        match self.layout {
            Layout::Industrial => self.industrial_view == IView::Devices,
            Layout::Tidepool => self.view == super::super::View::Devices,
        }
    }

    /// Opens Devices in the active layout and remembers the view to return to.
    pub(in crate::ui) fn enter_studio(&mut self, cx: &mut Context<Self>) {
        if !self.devices_view() {
            self.studio.page = Page::Virtual;
            match self.layout {
                Layout::Industrial => {
                    self.industrial_back = self.industrial_view;
                    self.industrial_view = IView::Devices;
                }
                Layout::Tidepool => {
                    self.view_back = self.view;
                    self.view = super::super::View::Devices;
                }
            }
        }
        self.maximized = None;
        self.ensure_studio_read(cx);
    }

    /// Leaves Devices for the view that was open before it.
    fn leave_studio(&mut self) {
        match self.layout {
            Layout::Industrial => self.show_industrial(self.industrial_back),
            Layout::Tidepool => {
                self.studio.leave();
                self.view = self.view_back;
            }
        }
    }

    fn ensure_studio_read(&mut self, cx: &mut Context<Self>) {
        let resource = self.studio.resource();
        if !self.studio.loaded(resource) {
            self.studio_read(resource, cx);
        }
    }

    fn change_studio_page(&mut self, page: Page, cx: &mut Context<Self>) {
        self.studio.page = page;
        self.ensure_studio_read(cx);
    }

    fn change_studio_tab(&mut self, target: Target, cx: &mut Context<Self>) {
        match self.studio.page {
            Page::Virtual => self.studio.device_tab = target,
            Page::Images => self.studio.image_tab = target,
        }
        self.ensure_studio_read(cx);
    }

    fn studio_read(&mut self, resource: Resource, cx: &mut Context<Self>) {
        if self.studio.reads.contains(&resource)
            || self
                .studio
                .pending
                .as_ref()
                .is_some_and(|op| op.resource() == resource)
        {
            return;
        }
        self.studio.reads.push(resource);
        let provider = self
            .studio
            .providers
            .for_platform(&resource.target().platform());
        let task = cx.background_spawn(async move {
            match provider {
                Ok(provider) => read_provider(resource, provider.as_ref()),
                Err(error) => match resource {
                    Resource::Devices(_) => Data::Devices(Err(error)),
                    Resource::Catalog(_) => Data::Catalog(Err(error)),
                },
            }
        });
        cx.spawn(async move |this, cx| {
            let data = task.await;
            let _ = this.update(cx, |this, cx| {
                this.studio.apply(resource, data);
                cx.notify();
            });
        })
        .detach();
    }

    fn studio_perform(
        &mut self,
        target: Target,
        action: StudioAction,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if !self.studio.can_act(target, &action) {
            return;
        }
        self.studio.dialog_error = None;
        self.studio.message = None;
        self.studio.pending = Some(Operation {
            target,
            action: action.clone(),
        });
        let provider = self.studio.providers.for_platform(&target.platform());
        let task = cx.background_spawn(async move { guarded(|| provider?.perform(&action)) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = cx.update(|window, cx| {
                let _ = this.update(cx, |this, cx| this.studio_completed(result, window, cx));
            });
        })
        .detach();
    }

    fn studio_completed(
        &mut self,
        result: Result<String, LauncherError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(op) = self.studio.pending.take() else {
            return;
        };
        let resource = op.resource();
        let creates = matches!(op.action, StudioAction::Create { .. });
        let attempted_in_dialog = self.studio.modal_open();
        match result {
            Ok(message) => {
                self.studio.message = Some(Ok(message));
                if creates && self.devices_view() && attempted_in_dialog {
                    self.close_studio_dialog(false, window);
                    self.studio.page = Page::Virtual;
                    self.studio.device_tab = op.target;
                    // A previous search must not hide the newly created device.
                    self.studio
                        .search
                        .update(cx, |input, cx| input.set_value("", window, cx));
                } else if attempted_in_dialog {
                    self.close_studio_dialog(
                        matches!(op.action, StudioAction::Download(_)),
                        window,
                    );
                }
            }
            Err(error) => {
                let message = if error == LauncherError::Timeout {
                    format!("{error}; outcome unknown. Check refreshed data before retrying.")
                } else {
                    error.to_string()
                };
                self.studio.message = Some(Err(message.clone()));
                if attempted_in_dialog {
                    self.studio.dialog_error = Some(message);
                }
                if creates {
                    // Provider errors don't distinguish stale selections from other
                    // rejections. Re-read before making the form eligible again.
                    self.studio_read(Resource::Catalog(op.target), cx);
                }
            }
        }
        self.studio_read(resource, cx);
        cx.notify();
    }

    fn open_studio_dialog(&mut self, draft: Draft, window: &mut Window, cx: &mut Context<Self>) {
        if self.studio.modal_open() || self.studio.pending.is_some() {
            return;
        }
        let create = match &draft {
            Draft::Create(draft) => Some(draft.target),
            _ => None,
        };
        self.studio.restored_opener = None;
        self.studio.origin = window.focused(cx);
        self.studio.dialog_error = None;
        self.studio.dialog = Some(draft);
        self.studio.dialog_focus.focus(window);
        if let Some(target) = create {
            self.studio.name = Studio::name_input(window, cx);
            self.studio_read(Resource::Catalog(target), cx);
        }
    }

    fn change_create_platform(
        &mut self,
        target: Target,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(Draft::Create(draft)) = &mut self.studio.dialog
            && draft.target != target
            && self.studio.pending.is_none()
        {
            *draft = CreateDraft::new(target, None);
            self.studio.dialog_error = None;
            // Replace the edit state so undo cannot bring back the old platform's name.
            self.studio.name = Studio::name_input(window, cx);
            self.studio_read(Resource::Catalog(target), cx);
        }
    }

    fn close_studio_dialog(&mut self, restore_origin: bool, window: &mut Window) {
        let origin = self.studio.origin.take();
        self.studio.leave();
        if let Some(opener) = origin.filter(|_| restore_origin) {
            opener.focus(window);
            if opener != self.focus {
                self.studio.restored_opener = Some(opener);
            }
        } else {
            self.focus.focus(window);
        }
    }

    pub(in crate::ui) fn defer_studio_focus_check(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(opener) = self.studio.restored_opener.take() else {
            return;
        };
        // The modal frame disables background controls. Check the dispatch tree
        // only after the closing draw has had a chance to restore the opener.
        cx.defer_in(window, move |s, window, cx| {
            if s.devices_view()
                && !s.studio.modal_open()
                && window.focused(cx).as_ref() == Some(&opener)
                && !s.focus.contains(&opener, window)
            {
                s.focus.focus(window);
            }
        });
    }

    fn submit_studio_dialog(&mut self, window: &Window, cx: &mut Context<Self>) {
        let name = self.studio.name.read(cx).value();
        if let Some((target, action)) = self
            .studio
            .dialog
            .as_ref()
            .and_then(|draft| draft.action(&name))
        {
            self.studio_perform(target, action, window, cx);
        }
    }

    pub(in crate::ui) fn studio_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = &event.keystroke.key;
        if self.studio.modal_open() {
            if key == "enter"
                && self
                    .studio
                    .name
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window)
            {
                // Consume Return before the single-line input's native text handler.
                // Some platforms otherwise insert a newline after PressEnter propagates.
                let modifiers = event.keystroke.modifiers;
                if !modifiers.control && !modifiers.platform && !modifiers.alt && !modifiers.shift {
                    self.submit_studio_dialog(window, cx);
                }
            } else if key == "escape" {
                match &mut self.studio.dialog {
                    Some(Draft::Create(draft)) if draft.options.is_some() => {
                        draft.options = None;
                        self.studio.dialog_focus.focus(window);
                    }
                    _ if self.studio.pending.is_none() => self.close_studio_dialog(true, window),
                    _ => {}
                }
            } else {
                // Let Tab and editing keys reach the modal controls.
                return false;
            }
        } else if key == "escape" {
            let search = self.studio.search.read(cx);
            if search.focus_handle(cx).is_focused(window) || !search.value().is_empty() {
                self.studio
                    .search
                    .update(cx, |input, cx| input.set_value("", window, cx));
                self.focus.focus(window);
            } else if self.studio.page != Page::Virtual {
                self.change_studio_page(Page::Virtual, cx);
                self.focus.focus(window);
            } else {
                self.leave_studio();
                self.focus.focus(window);
            }
        } else if key == "f"
            && (event.keystroke.modifiers.platform || event.keystroke.modifiers.control)
        {
            self.studio
                .search
                .update(cx, |input, cx| input.focus(window, cx));
        } else if key == "enter"
            && self
                .studio
                .search
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        {
            // Filtering is immediate; don't insert Return into the single-line search.
        } else {
            return false;
        }
        cx.notify();
        true
    }
}

fn matches_query(query: &str, fields: &[&str]) -> bool {
    let query = query.trim().to_lowercase();
    query.is_empty()
        || fields
            .iter()
            .any(|field| field.to_lowercase().contains(&query))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn studio_reads_refuse_cross_platform_rows_without_touching_the_other_slot() {
        let providers = demo::providers();
        let android = providers.for_platform(&Platform::Android).unwrap();
        let ios = providers.for_platform(&Platform::Ios).unwrap();
        assert!(matches!(
            read_provider(Resource::Devices(Target::Ios), android.as_ref()),
            Data::Devices(Err(LauncherError::Protocol(_)))
        ));
        assert!(matches!(
            read_provider(Resource::Devices(Target::Ios), ios.as_ref()),
            Data::Devices(Ok(inventory)) if inventory.devices.len() == 3
                && inventory.devices.iter().all(|device| device.platform == Platform::Ios)
        ));
    }

    #[::core::prelude::v1::test]
    fn studio_create_draft_uses_selected_profile_and_requires_a_name() {
        let provider = demo::providers().for_platform(&Platform::Ios).unwrap();
        let item = provider.catalog().unwrap().remove(0);
        let expected = StudioAction::Create {
            image: item.id.clone(),
            profile: item.profiles[1].id.clone(),
            name: "New name".into(),
        };
        let mut draft = CreateDraft::new(Target::Ios, Some(item.id));
        draft.profile = Some(item.profiles[1].id.clone());
        let draft = Draft::Create(draft);
        assert_eq!(draft.action("      "), None);
        assert_eq!(draft.action(" New name "), None);
        assert_eq!(draft.action("New name"), Some((Target::Ios, expected)));
    }

    #[::core::prelude::v1::test]
    fn studio_create_draft_clears_unavailable_image_and_its_profile() {
        let provider = demo::providers().for_platform(&Platform::Ios).unwrap();
        let mut items = provider.catalog().unwrap();
        let mut draft = CreateDraft::new(Target::Ios, Some(items[0].id.clone()));
        draft.profile = Some(items[0].profiles[0].id.clone());
        draft.reconcile_catalog(&items);
        assert_eq!(draft.image.as_deref(), Some(items[0].id.as_str()));
        assert_eq!(
            draft.profile.as_deref(),
            Some(items[0].profiles[0].id.as_str())
        );

        items[0].installed = false;
        draft.reconcile_catalog(&items);
        assert!(draft.image.is_none() && draft.profile.is_none());
    }

    #[::core::prelude::v1::test]
    fn studio_search_matches_metadata_case_insensitively() {
        assert!(matches_query("  aNdRoId 17 ", &["My phone", "Android 17"]));
        assert!(matches_query(" ", &["My phone"]));
        assert!(!matches_query("tablet", &["My phone", "Android 17"]));
    }
}
