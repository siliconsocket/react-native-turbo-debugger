use gpui::*;
use std::{
    borrow::Cow,
    collections::HashMap,
    sync::{
        LazyLock,
        atomic::{AtomicBool, Ordering},
    },
};

pub const SANS: &str = "IBM Plex Sans";
pub const MONO: &str = "IBM Plex Mono";

static DARK: AtomicBool = AtomicBool::new(true);
static PALETTES: LazyLock<[HashMap<String, Hsla>; 2]> = LazyLock::new(|| {
    let tokens: serde_json::Value =
        serde_json::from_str(include_str!("../../assets/tokens.json")).expect("valid tokens");
    ["light", "dark"].map(|mode| {
        tokens[mode]
            .as_object()
            .expect("palette")
            .iter()
            .map(|(name, value)| (name.clone(), parse(value.as_str().expect("hex color"))))
            .collect()
    })
});

fn parse(value: &str) -> Hsla {
    rgb(u32::from_str_radix(&value[1..], 16).expect("hex color")).into()
}

/// Selects the palette used by every later `color` call in this frame.
pub fn set_dark(dark: bool) {
    DARK.store(dark, Ordering::Relaxed);
}
pub fn is_dark() -> bool {
    DARK.load(Ordering::Relaxed)
}
pub fn palette_color(name: &str, dark: bool) -> Hsla {
    PALETTES[usize::from(dark)][name]
}
pub fn color(name: &str) -> Hsla {
    palette_color(name, is_dark())
}

const ICONS: [(&str, &[u8]); 16] = [
    (
        "icons/gear.svg",
        include_bytes!("../../assets/icons/gear.svg"),
    ),
    (
        "icons/caret.svg",
        include_bytes!("../../assets/icons/caret.svg"),
    ),
    (
        "icons/check.svg",
        include_bytes!("../../assets/icons/check.svg"),
    ),
    (
        "icons/bolt.svg",
        include_bytes!("../../assets/icons/bolt.svg"),
    ),
    (
        "icons/chev.svg",
        include_bytes!("../../assets/icons/chev.svg"),
    ),
    (
        "icons/crash.svg",
        include_bytes!("../../assets/icons/crash.svg"),
    ),
    (
        "icons/layout.svg",
        include_bytes!("../../assets/icons/layout.svg"),
    ),
    (
        "icons/logs.svg",
        include_bytes!("../../assets/icons/logs.svg"),
    ),
    (
        "icons/moon.svg",
        include_bytes!("../../assets/icons/moon.svg"),
    ),
    (
        "icons/net.svg",
        include_bytes!("../../assets/icons/net.svg"),
    ),
    (
        "icons/perf.svg",
        include_bytes!("../../assets/icons/perf.svg"),
    ),
    (
        "icons/search.svg",
        include_bytes!("../../assets/icons/search.svg"),
    ),
    (
        "icons/state.svg",
        include_bytes!("../../assets/icons/state.svg"),
    ),
    (
        "icons/devices.svg",
        include_bytes!("../../assets/icons/devices.svg"),
    ),
    (
        "icons/storage.svg",
        include_bytes!("../../assets/icons/storage.svg"),
    ),
    (
        "icons/waves.svg",
        include_bytes!("../../assets/icons/waves.svg"),
    ),
];

/// Serves the embedded interface icons and the Devices artwork.
pub struct Assets;
impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match ICONS.iter().find(|(name, _)| *name == path) {
            Some((_, bytes)) => Ok(Some(Cow::Borrowed(*bytes))),
            None => super::StudioAssets.load(path),
        }
    }
    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths: Vec<_> = ICONS
            .iter()
            .filter(|(name, _)| name.starts_with(path))
            .map(|(name, _)| SharedString::from(*name))
            .collect();
        paths.extend(super::StudioAssets.list(path)?);
        Ok(paths)
    }
}

pub fn icon(name: &str, size: f32) -> Svg {
    svg()
        .path(SharedString::from(format!("icons/{name}.svg")))
        .size(px(size))
        .flex_none()
}

pub fn row() -> Div {
    div().flex().items_center()
}
pub fn col() -> Div {
    div().flex().flex_col().min_h_0().min_w_0()
}
pub fn scroll(id: &str) -> Stateful<Div> {
    col()
        .id(SharedString::from(id.to_owned()))
        .flex_1()
        .overflow_y_scroll()
}
pub fn text(s: impl Into<SharedString>, tone: &str) -> Div {
    div().text_color(color(tone)).child(s.into())
}
pub fn muted(s: impl Into<SharedString>) -> Div {
    text(s, "muted")
}
pub fn faint(s: impl Into<SharedString>) -> Div {
    text(s, "faint")
}
pub fn monospace() -> Div {
    div()
        .font_family(MONO)
        .text_size(px(12.))
        .line_height(px(18.))
        .whitespace_nowrap()
}
pub fn mono(s: impl Into<SharedString>, tone: &str) -> Div {
    monospace().text_color(color(tone)).child(s.into())
}
/// Uppercase section caption above a block of details.
pub fn section(label: &str) -> Div {
    div()
        .mt_3()
        .mb(px(6.))
        .text_size(px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(color("faint"))
        .child(label.to_uppercase())
}
pub fn kv(label: impl Into<SharedString>, value: impl IntoElement) -> Div {
    row()
        .items_start()
        .gap(px(14.))
        .py(px(2.))
        .font_family(MONO)
        .text_size(px(12.))
        .child(
            div()
                .w(px(130.))
                .flex_none()
                .text_color(color("muted"))
                .child(label.into()),
        )
        .child(div().flex_1().min_w_0().child(value))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Plain,
    Ok,
    Warn,
    Err,
    Info,
}
impl Tone {
    fn colors(self) -> (Hsla, Hsla) {
        match self {
            Tone::Plain => (color("surface-2"), color("muted")),
            Tone::Ok => (color("ok-soft"), color("ok")),
            Tone::Warn => (color("warn-soft"), color("warn")),
            Tone::Err => (color("err-soft"), color("err")),
            Tone::Info => (color("info-soft"), color("info")),
        }
    }
}

/// Rounded count shown in the plugin rail.
pub fn badge(label: impl Into<SharedString>, tone: Tone) -> Div {
    let (bg, fg) = tone.colors();
    div()
        .flex_none()
        .px(px(6.))
        .h(px(18.))
        .line_height(px(17.))
        .rounded_full()
        .text_size(px(10.5))
        .bg(bg)
        .text_color(fg)
        .border_1()
        .border_color(if tone == Tone::Plain {
            color("line")
        } else {
            transparent_black()
        })
        .child(label.into())
}
pub fn pill(label: impl Into<SharedString>, tone: Tone) -> Div {
    let (bg, fg) = tone.colors();
    div()
        .flex_none()
        .px(px(6.))
        .h(px(17.))
        .line_height(px(17.))
        .rounded_full()
        .text_size(px(10.5))
        .font_weight(FontWeight::MEDIUM)
        .bg(bg)
        .text_color(fg)
        .child(label.into())
}
/// HTTP status or request outcome chip.
pub fn status_chip(label: impl Into<SharedString>, tone: Tone) -> Div {
    let (bg, fg) = tone.colors();
    monospace()
        .flex_none()
        .text_size(px(11.))
        .px(px(6.))
        .rounded(px(4.))
        .bg(bg)
        .text_color(fg)
        .child(label.into())
}
pub fn status_tone(status: Option<u16>, failed: bool) -> Tone {
    match status {
        Some(200..300) => Tone::Ok,
        Some(300..400) => Tone::Info,
        Some(400..500) => Tone::Warn,
        Some(_) => Tone::Err,
        None if failed => Tone::Err,
        None => Tone::Plain,
    }
}
pub fn method_tone(method: &str) -> &'static str {
    match method {
        "GET" => "info",
        "POST" => "ok",
        "PUT" | "PATCH" => "warn",
        "DELETE" => "err",
        _ => "muted",
    }
}
pub fn kbd(label: &str) -> Div {
    div()
        .flex_none()
        .font_family(MONO)
        .text_size(px(10.5))
        .px(px(5.))
        .rounded(px(4.))
        .border_1()
        .border_b_2()
        .border_color(color("line-2"))
        .text_color(color("muted"))
        .bg(color("surface"))
        .child(label.to_owned())
}
pub fn empty_state(icon_name: &str, message: impl Into<SharedString>) -> Div {
    col()
        .flex_1()
        .items_center()
        .justify_center()
        .gap_2()
        .p_8()
        .text_color(color("muted"))
        .child(icon(icon_name, 34.).text_color(color("faint")))
        .child(div().max_w(px(420.)).text_center().child(message.into()))
}
pub fn time(ms: u64) -> String {
    format!(
        "{:02}:{:02}.{:03}",
        ms / 60_000,
        (ms / 1000) % 60,
        ms % 1000
    )
}
pub fn duration(ms: u64) -> String {
    if ms >= 1000 {
        format!("{:.2} s", ms as f64 / 1000.)
    } else {
        format!("{ms} ms")
    }
}
