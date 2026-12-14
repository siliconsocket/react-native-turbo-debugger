use super::theme::*;
use gpui::*;
use gpui_component::{
    highlighter::{HighlightTheme, SyntaxHighlighter},
    input::Rope,
    text::{TextView, TextViewStyle},
};
use serde::Serialize;
use serde_json::{Value, json};
use std::sync::{Arc, LazyLock};

fn hex(name: &str, dark: bool) -> String {
    let rgba = Rgba::from(palette_color(name, dark));
    let channel = |value: f32| (value * 255.).round() as u8;
    format!(
        "#{:02x}{:02x}{:02x}",
        channel(rgba.r),
        channel(rgba.g),
        channel(rgba.b)
    )
}

fn build(dark: bool) -> Arc<HighlightTheme> {
    let token = |name| json!({ "color": hex(name, dark) });
    let theme = json!({
        "name": if dark { "Tidepool Dark" } else { "Tidepool Light" },
        "appearance": if dark { "dark" } else { "light" },
        "style": {
            "editor.background": hex("surface-2", dark),
            "editor.foreground": hex("fg", dark),
            "syntax": {
                "property": token("purple"),
                "string": token("ok"),
                "string.escape": token("info"),
                "number": token("info"),
                "boolean": token("warn"),
                "constant": token("faint"),
                "keyword": token("warn"),
                "punctuation": token("muted"),
                "comment": token("faint")
            }
        }
    });
    Arc::new(serde_json::from_value(theme).expect("valid syntax theme"))
}

/// JSON highlighting that follows the active light or dark palette.
pub(super) fn syntax_theme() -> Arc<HighlightTheme> {
    static THEMES: LazyLock<[Arc<HighlightTheme>; 2]> =
        LazyLock::new(|| [build(false), build(true)]);
    THEMES[usize::from(is_dark())].clone()
}

pub(super) fn json_block(
    id: String,
    value: &impl Serialize,
    window: &mut Window,
    cx: &mut App,
) -> TextView {
    let json = serde_json::to_string_pretty(value).expect("valid JSON data");
    // JSON escapes newlines inside strings, so its content cannot close the fence.
    let markdown = format!("```json\n{json}\n```");
    let block_style = monospace()
        .line_height(px(19.))
        .bg(color("surface-2"))
        .border_1()
        .border_color(color("line"))
        .rounded(px(8.))
        .px_3()
        .py(px(10.))
        .style()
        .clone();
    TextView::markdown(SharedString::from(id), markdown, window, cx)
        .style(TextViewStyle::default().code_block(block_style))
        .whitespace_nowrap()
        .selectable(true)
}

pub(super) fn json_line(value: &Value) -> Div {
    let json = value.to_string();
    let theme = syntax_theme();
    let token = match value {
        Value::Null => Some("constant"),
        Value::Bool(_) => Some("boolean"),
        Value::Number(_) => Some("number"),
        _ => None,
    };
    let styles = if let Some(token) = token {
        theme
            .style(token)
            .map(|style| (0..json.len(), style))
            .into_iter()
            .collect()
    } else {
        let mut highlighter = SyntaxHighlighter::new("json");
        highlighter.update(None, &Rope::from_str(&json));
        highlighter.styles(&(0..json.len()), &theme)
    };
    monospace()
        .text_color(color("fg"))
        .child(StyledText::new(json).with_highlights(styles))
}
