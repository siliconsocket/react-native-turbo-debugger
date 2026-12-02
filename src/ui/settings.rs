use super::*;

/// Swatches that preview each interface: canvas, surface, accent and two syntax colors.
fn swatches(layout: Layout) -> [Hsla; 5] {
    match layout {
        Layout::Tidepool => [
            color("bg"),
            color("surface-2"),
            color("accent"),
            color("purple"),
            color("ok"),
        ],
        Layout::Industrial => {
            [0x181b1d, 0x24282b, 0xeba54a, 0xa6bdcf, 0x88bbad].map(|hex| rgb(hex).into())
        }
    }
}

impl Debugger {
    pub(super) fn settings_view(&self, cx: &mut Context<Self>) -> Div {
        let mut layouts = div().flex().flex_wrap().items_start().gap_3();
        for (layout, label, description) in Layout::OPTIONS {
            let active = self.layout == layout;
            layouts = layouts.child(
                col()
                    .id(SharedString::from(format!("layout-{label}")))
                    .w(px(300.))
                    .gap_2()
                    .p_3()
                    .rounded(px(10.))
                    .border_1()
                    .border_color(color(if active { "accent" } else { "line" }))
                    .bg(color(if active { "sel" } else { "surface" }))
                    .cursor_pointer()
                    .when(!active, |d| d.hover(|s| s.border_color(color("line-2"))))
                    .child(
                        row()
                            .h(px(36.))
                            .rounded(px(6.))
                            .overflow_hidden()
                            .border_1()
                            .border_color(color("line"))
                            .children(
                                swatches(layout).map(|swatch| div().flex_1().h_full().bg(swatch)),
                            ),
                    )
                    .child(
                        row()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(px(14.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(label),
                            )
                            .when(active, |d| d.child(pill("Active", Tone::Ok))),
                    )
                    .child(muted(description).text_size(px(12.)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_layout(layout);
                        cx.notify();
                    })),
            );
        }
        let theme = match self.dark {
            None => 0,
            Some(false) => 1,
            Some(true) => 2,
        };
        let saved_to = Prefs::path().map_or("—".into(), |path| path.display().to_string());
        col()
            .flex_1()
            .child(self.view_head(
                "Settings",
                "Interface and appearance. Changes apply immediately and are saved for the next launch.",
                Vec::new(),
            ))
            .child(
                scroll("settings")
                    .border_t_1()
                    .border_color(color("line"))
                    .px_4()
                    .pb_4()
                    .child(section("Interface"))
                    .child(layouts)
                    .child(section("Theme"))
                    .child(row().child(self.seg(
                        "settings-theme",
                        &["System", "Light", "Dark"],
                        theme,
                        cx,
                        |s, index| s.set_theme([None, Some(false), Some(true)][index]),
                    )))
                    .child(
                        muted("Applies to Tidepool. Industrial always uses its dark palette.")
                            .text_size(px(12.))
                            .mt_2(),
                    )
                    .child(section("Saved to"))
                    .child(mono(saved_to, "faint").whitespace_normal()),
            )
    }
}
