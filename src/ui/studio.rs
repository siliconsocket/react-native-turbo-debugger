mod demo;
mod view;

use super::*;
use crate::{
    launcher::{DeviceId, Platform},
    studio::{CatalogItem, StudioAction, StudioDevice, StudioProvider},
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
    Simulators,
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
    Devices(Read<StudioDevice>),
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
            let devices = provider.inventory()?;
            let mut ids = HashSet::new();
            if devices.iter().any(|device| {
                device.platform != target.platform()
                    || device.id.0.is_empty()
                    || !ids.insert(&device.id.0)
            }) {
                return Err(invalid());
            }
            Ok(devices)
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
    devices: Option<Read<StudioDevice>>,
    catalog: Option<Read<CatalogItem>>,
}

#[derive(Clone)]
enum Draft {
    Create {
        target: Target,
        item: CatalogItem,
        profile: usize,
        profiles_open: bool,
    },
    Download {
        target: Target,
        item: CatalogItem,
    },
    Stop {
        target: Target,
        device: StudioDevice,
    },
}

impl Draft {
    fn action(&self, name: &str) -> Option<(Target, StudioAction)> {
        match self {
            Self::Create {
                target,
                item,
                profile,
                ..
            } => {
                let name = name.trim();
                let profile = item.profiles.get(*profile)?;
                (!name.is_empty()).then(|| {
                    (
                        *target,
                        StudioAction::Create {
                            image: item.id.clone(),
                            profile: profile.id.clone(),
                            name: name.to_owned(),
                        },
                    )
                })
            }
            Self::Download { target, item } => {
                Some((*target, StudioAction::Download(item.id.clone())))
            }
            Self::Stop { target, device } => Some((*target, StudioAction::Stop(device.id.clone()))),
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
            StudioAction::Stop(_) => "Stopping device…",
            StudioAction::Download(_) => "Downloading system image…",
            StudioAction::Create { .. } => "Creating virtual device…",
        }
    }
}

pub(super) struct Studio {
    providers: StudioProviders,
    page: Page,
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
    search: Entity<InputState>,
    name: Entity<InputState>,
}

impl Studio {
    pub(super) fn new(
        providers: StudioProviders,
        window: &mut Window,
        cx: &mut Context<Debugger>,
    ) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search devices"));
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Device name"));
        for input in [&search, &name] {
            cx.subscribe(input, |_, _, _: &InputEvent, cx| cx.notify())
                .detach();
        }
        cx.subscribe_in(&name, window, |debugger, _, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { secondary: false })
                && debugger.devices_view
                && debugger.studio.modal_open()
            {
                debugger.submit_studio_dialog(window, cx);
                cx.notify();
            }
        })
        .detach();
        Self {
            providers,
            page: Page::default(),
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
            search,
            name,
        }
    }

    pub(super) fn modal_open(&self) -> bool {
        self.dialog.is_some()
    }

    pub(super) fn leave(&mut self) {
        self.dialog = None;
        self.dialog_error = None;
        self.origin = None;
    }

    fn library(&self, target: Target) -> &Library {
        match target {
            Target::Android => &self.android,
            Target::Ios => &self.ios,
        }
    }

    fn resource(&self) -> Resource {
        match self.page {
            Page::Virtual => Resource::Devices(Target::Android),
            Page::Images => Resource::Catalog(self.image_tab),
            Page::Simulators => Resource::Devices(Target::Ios),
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
            Data::Catalog(catalog) => library.catalog = Some(catalog),
        }
    }

    fn can_act(&self, target: Target, action: &StudioAction) -> bool {
        let library = self.library(target);
        let resource = match action {
            StudioAction::Start(_) | StudioAction::Stop(_) => Resource::Devices(target),
            _ => Resource::Catalog(target),
        };
        if self.pending.is_some() || self.reads.contains(&resource) {
            return false;
        }
        match action {
            StudioAction::Start(id) | StudioAction::Stop(id) => library
                .devices
                .as_ref()
                .and_then(|result| result.as_ref().ok())
                .is_some_and(|rows| {
                    rows.iter().any(|row| {
                        row.id == *id
                            && match action {
                                StudioAction::Start(_) => row.can_start,
                                _ => row.can_stop,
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
                !name.trim().is_empty()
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

    pub(super) fn enter_studio(&mut self, cx: &mut Context<Self>) {
        if !self.devices_view {
            self.studio.page = Page::Virtual;
        }
        self.devices_view = true;
        self.maximized = None;
        self.ensure_studio_read(cx);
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
                if creates && self.devices_view && attempted_in_dialog {
                    self.close_studio_dialog(false, window);
                    self.studio.page = match op.target {
                        Target::Android => Page::Virtual,
                        Target::Ios => Page::Simulators,
                    };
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
            }
        }
        self.studio_read(resource, cx);
        cx.notify();
    }

    fn open_studio_dialog(&mut self, draft: Draft, window: &mut Window, cx: &mut Context<Self>) {
        if self.studio.modal_open() || self.studio.pending.is_some() {
            return;
        }
        let default_name = match &draft {
            Draft::Create { target, item, .. } => Some(match target {
                Target::Android => format!("{} phone", item.title),
                Target::Ios => format!("{} · {}", item.profiles[0].name, item.title),
            }),
            _ => None,
        };
        self.studio.origin = window.focused(cx);
        self.studio.dialog_error = None;
        self.studio.dialog = Some(draft);
        if let Some(name) = default_name {
            self.studio.name.update(cx, |input, cx| {
                input.set_value(name, window, cx);
                input.focus(window, cx);
            });
        } else {
            self.studio.dialog_focus.focus(window);
        }
    }

    fn close_studio_dialog(&mut self, restore_origin: bool, window: &mut Window) {
        let origin = self.studio.origin.take();
        self.studio.leave();
        if restore_origin {
            origin.as_ref().unwrap_or(&self.focus).focus(window);
        } else {
            self.focus.focus(window);
        }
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

    pub(super) fn studio_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = &event.keystroke.key;
        if self.studio.modal_open() {
            if key == "escape" {
                match &mut self.studio.dialog {
                    Some(Draft::Create { profiles_open, .. }) if *profiles_open => {
                        *profiles_open = false;
                        self.studio
                            .name
                            .update(cx, |input, cx| input.focus(window, cx));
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
                self.navigate(self.state_view);
                self.focus.focus(window);
            }
        } else if key == "f"
            && (event.keystroke.modifiers.platform || event.keystroke.modifiers.control)
        {
            self.studio
                .search
                .update(cx, |input, cx| input.focus(window, cx));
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
            Data::Devices(Ok(devices)) if devices.len() == 3
                && devices.iter().all(|device| device.platform == Platform::Ios)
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
        let draft = Draft::Create {
            target: Target::Ios,
            item,
            profile: 1,
            profiles_open: false,
        };
        assert_eq!(draft.action("      "), None);
        assert_eq!(draft.action(" New name "), Some((Target::Ios, expected)));
    }

    #[::core::prelude::v1::test]
    fn studio_search_matches_metadata_case_insensitively() {
        assert!(matches_query("  aNdRoId 17 ", &["My phone", "Android 17"]));
        assert!(matches_query(" ", &["My phone"]));
        assert!(!matches_query("tablet", &["My phone", "Android 17"]));
    }
}
