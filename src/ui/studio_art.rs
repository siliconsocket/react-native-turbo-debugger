use super::*;
use std::borrow::Cow;

/// Embedded artwork for the Device Studio. Hosts can delegate `studio/`
/// paths here when they already provide an application asset source.
pub struct StudioAssets;

macro_rules! artwork {
    ($($name:literal),+ $(,)?) => {
        const ART: &[(&str, &[u8])] = &[$(
            (concat!("studio/", $name, ".svg"),
             include_bytes!(concat!(env!("OUT_DIR"), "/", $name, ".svg"))),
        )+];
    };
}
artwork!("mark", "layers", "devices", "sim", "refresh", "handset");

impl AssetSource for StudioAssets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        Ok(ART.iter().find_map(|(key, bytes)| {
            (*key == path && !bytes.is_empty()).then_some(Cow::Borrowed(*bytes))
        }))
    }

    fn list(&self, prefix: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(ART
            .iter()
            .filter(|(path, bytes)| path.starts_with(prefix) && !bytes.is_empty())
            .map(|(path, _)| SharedString::from(*path))
            .collect())
    }
}

pub(super) fn art(
    path: &'static str,
    fallback: &'static str,
    width: f32,
    height: f32,
    tone: &str,
    cx: &App,
) -> Div {
    row()
        .flex_none()
        .w(px(width))
        .h(px(height))
        .justify_center()
        .text_color(color(tone))
        .child(if cx.asset_source().load(path).ok().flatten().is_some() {
            svg()
                .path(path)
                .size_full()
                .text_color(color(tone))
                .into_any_element()
        } else {
            div().child(fallback).into_any_element()
        })
}
