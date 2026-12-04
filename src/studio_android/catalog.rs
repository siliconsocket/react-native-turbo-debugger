use crate::{launcher::LauncherError, studio::Profile};
use std::collections::{BTreeMap, HashSet};

type ImageTable = BTreeMap<String, String>;

#[derive(Default)]
pub(super) struct Images {
    pub installed: ImageTable,
    pub available: ImageTable,
}

#[derive(PartialEq, Eq, Hash, Clone, Copy)]
enum Section {
    Installed,
    Available,
    Updates,
}

fn token(value: &str) -> bool {
    value
        .as_bytes()
        .first()
        .is_some_and(u8::is_ascii_alphanumeric)
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        && !value.ends_with('.')
        && !value.contains("..")
}

pub(super) fn image_parts(id: &str) -> Option<(&str, &str, &str)> {
    let mut parts = id.split(';');
    if id.len() > 255 || parts.next()? != "system-images" {
        return None;
    }
    let (target, tag, abi) = (parts.next()?, parts.next()?, parts.next()?);
    let api = target.strip_prefix("android-")?;
    (parts.next().is_none() && [api, tag, abi].into_iter().all(token)).then_some((api, tag, abi))
}

pub(super) fn images(text: &str, installed_only: bool) -> Result<Images, LauncherError> {
    let invalid =
        || LauncherError::Protocol("Malformed or incomplete Android system image catalog".into());
    let mut images = Images::default();
    let mut section = None;
    let mut sections = HashSet::new();
    for line in text.split(['\n', '\r']).map(str::trim) {
        let lower = line.to_ascii_lowercase();
        if lower.starts_with("error:")
            || (lower.starts_with("warning:")
                && [
                    "failed",
                    "exception",
                    "inconsistent",
                    "parse",
                    "could not",
                    "unable",
                ]
                .iter()
                .any(|word| lower.contains(word)))
        {
            return Err(LauncherError::Provider(
                "Android SDK could not read its package catalog".into(),
            ));
        }
        if let Some(next) = match lower.as_str() {
            "installed packages:" => Some(Section::Installed),
            "available packages:" => Some(Section::Available),
            "available updates:" => Some(Section::Updates),
            _ => None,
        } {
            if !sections.insert(next) {
                return Err(invalid());
            }
            section = Some(next);
            continue;
        }
        if !line.starts_with("system-images;") || section == Some(Section::Updates) {
            continue;
        }
        let table = match section {
            Some(Section::Installed) => &mut images.installed,
            Some(Section::Available) if !installed_only => &mut images.available,
            _ => return Err(invalid()),
        };
        let mut columns = line.split('|').map(str::trim);
        let id = columns.next().ok_or_else(invalid)?;
        let version = columns.next().ok_or_else(invalid)?;
        let title = columns.next().ok_or_else(invalid)?;
        if image_parts(id).is_none()
            || version.is_empty()
            || !display_label(title)
            || table.len() >= 2048
            || table.insert(id.into(), title.into()).is_some()
        {
            return Err(invalid());
        }
    }
    if !sections.contains(&Section::Installed)
        || (!installed_only && !sections.contains(&Section::Available))
    {
        return Err(invalid());
    }
    Ok(images)
}

pub(super) fn valid_profile(id: &str) -> bool {
    id.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && id.len() <= 128
        && id == id.trim()
        // Numeric index arguments would select a position, not a stable ID.
        && !id.bytes().all(|b| b.is_ascii_digit())
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || b" ._()-".contains(&b))
}

pub(super) fn display_label(value: &str) -> bool {
    !value.is_empty() && value.len() <= 256 && !value.chars().any(char::is_control)
}

pub(super) fn profiles(text: &str) -> Result<Vec<Profile>, LauncherError> {
    let invalid =
        || LauncherError::Protocol("Malformed or ambiguous Android hardware profiles".into());
    let mut saw_header = false;
    let mut pending = None;
    let mut ids = HashSet::new();
    let mut indexes = HashSet::new();
    let mut profiles = Vec::new();
    for line in text
        .split(['\n', '\r'])
        .map(str::trim)
        .filter(|line| !line.is_empty())
    {
        if line == "Available devices definitions:" {
            if saw_header {
                return Err(invalid());
            }
            saw_header = true;
        } else if let Some(value) = line.strip_prefix("id:") {
            let (index, quoted) = value.trim().split_once(" or ").ok_or_else(invalid)?;
            let index = index.parse::<u32>().map_err(|_| invalid())?;
            let id = quoted
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
                .ok_or_else(invalid)?;
            if !saw_header
                || pending.is_some()
                || !valid_profile(id)
                || !ids.insert(id)
                || !indexes.insert(index)
            {
                return Err(invalid());
            }
            pending = Some(id);
        } else if let Some(name) = line.strip_prefix("Name:").map(str::trim) {
            let id = pending.take().ok_or_else(invalid)?;
            if !display_label(name) || profiles.len() >= 256 {
                return Err(invalid());
            }
            profiles.push(Profile {
                id: id.into(),
                name: name.into(),
            });
        } else if !line.starts_with("OEM")
            && !line.starts_with("Tag")
            && !line.bytes().all(|b| b == b'-')
        {
            return Err(invalid());
        }
    }
    if !saw_header || pending.is_some() {
        return Err(invalid());
    }
    Ok(profiles)
}
