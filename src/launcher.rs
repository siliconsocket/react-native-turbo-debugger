//! Provider-independent device inventory and launch contract.

use std::error::Error;
use std::fmt;

pub trait LauncherBackend: Send + Sync {
    fn list_devices(&self) -> Result<Inventory, LauncherError>;
    fn start_device(&self, id: &DeviceId) -> Result<LaunchAck, LauncherError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceId(pub String);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Platform {
    Android,
    Ios,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub id: DeviceId,
    pub platform: Platform,
    pub name: String,
    pub version: String,
    pub state: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inventory {
    pub devices: Vec<Device>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchAck {
    pub id: DeviceId,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LauncherError {
    Unconfigured,
    InvalidConfiguration(String),
    Transport(String),
    Protocol(String),
    Provider(String),
    Timeout,
    ActionTimeout(&'static str),
}

impl fmt::Display for LauncherError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unconfigured => write!(f, "launcher is not configured"),
            Self::InvalidConfiguration(message) => {
                write!(f, "invalid launcher configuration: {message}")
            }
            Self::Transport(message) => write!(f, "launcher transport error: {message}"),
            Self::Protocol(message) => write!(f, "launcher protocol error: {message}"),
            Self::Provider(message) => write!(f, "launcher provider error: {message}"),
            Self::Timeout => write!(f, "launcher request timed out"),
            Self::ActionTimeout(action) => write!(
                f,
                "{action} timed out; the outcome is unknown. Refresh devices before retrying."
            ),
        }
    }
}

impl Error for LauncherError {}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeBackend;

    impl LauncherBackend for FakeBackend {
        fn list_devices(&self) -> Result<Inventory, LauncherError> {
            Ok(Inventory {
                devices: vec![Device {
                    id: DeviceId("device-1".into()),
                    platform: Platform::Ios,
                    name: "Phone".into(),
                    version: "1".into(),
                    state: None,
                }],
                warnings: vec!["partial inventory".into()],
            })
        }

        fn start_device(&self, id: &DeviceId) -> Result<LaunchAck, LauncherError> {
            Ok(LaunchAck {
                id: id.clone(),
                message: "started".into(),
            })
        }
    }

    #[test]
    fn backend_contract_supports_trait_objects() {
        let backend: Box<dyn LauncherBackend> = Box::new(FakeBackend);
        let inventory = backend.list_devices().unwrap();
        assert_eq!(inventory.warnings, ["partial inventory"]);
        let id = &inventory.devices[0].id;
        assert_eq!(backend.start_device(id).unwrap().id, *id);
    }

    #[test]
    fn errors_implement_error_and_preserve_details() {
        fn is_error<T: Error + Send + Sync>() {}
        is_error::<LauncherError>();
        for error in [
            LauncherError::InvalidConfiguration("detail".into()),
            LauncherError::Transport("detail".into()),
            LauncherError::Protocol("detail".into()),
            LauncherError::Provider("detail".into()),
        ] {
            assert!(error.to_string().contains("detail"));
            assert_eq!(error, error.clone());
        }
        assert!(!LauncherError::Unconfigured.to_string().is_empty());
        assert!(!LauncherError::Timeout.to_string().is_empty());
    }
}
