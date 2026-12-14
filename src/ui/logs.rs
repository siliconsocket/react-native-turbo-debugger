use super::{code::json_block, *};

const LEVELS: [(&str, &str); 4] = [
    ("DEBUG", "purple"),
    ("INFO", "info"),
    ("WARN", "warn"),
    ("ERROR", "err"),
];
const CHANNELS: [&str; 3] = ["All", "JS", "Native"];

fn level_index(level: &str) -> Option<usize> {
    LEVELS
        .iter()
        .position(|(name, _)| name.eq_ignore_ascii_case(level))
}

pub(super) fn level_label(level: &str) -> Div {
    let tone = level_index(level).map_or("muted", |index| LEVELS[index].1);
    mono(level.to_uppercase(), tone)
        .text_size(px(10.5))
        .font_weight(FontWeight::MEDIUM)
}

impl Debugger {
    pub(super) fn logs_view(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let query = self.log_query.read(cx).value().to_lowercase();
        let channel_logs: Vec<(&Event, &Log, bool)> = self
            .history
            .current
            .visible()
            .filter_map(|e| match &e.data {
                Data::Js(log) => Some((e, log, false)),
                Data::Native(log) => Some((e, log, true)),
                _ => None,
            })
            .filter(|(_, _, native)| match self.log_channel {
                1 => !native,
                2 => *native,
                _ => true,
            })
            .collect();
        let mut toggles = row().flex_wrap().gap(px(6.));
        for (index, (name, tone)) in LEVELS.iter().enumerate() {
            let count = channel_logs
                .iter()
                .filter(|(_, log, _)| log.level.eq_ignore_ascii_case(name))
                .count();
            toggles = toggles.child(
                toggle_chip(
                    format!("level-{index}"),
                    &name.to_lowercase(),
                    count,
                    color(tone),
                    self.log_levels[index],
                )
                .on_click(cx.listener(move |s, _, _, cx| {
                    s.log_levels[index] = !s.log_levels[index];
                    cx.notify();
                })),
            );
        }
        let entries: Vec<_> = channel_logs
            .into_iter()
            .filter(|(_, log, _)| level_index(&log.level).is_none_or(|i| self.log_levels[i]))
            .filter(|(_, log, _)| {
                format!(
                    "{} {} {}",
                    log.subsystem.as_deref().unwrap_or(""),
                    log.message,
                    serde_json::json!(log.args)
                )
                .to_lowercase()
                .contains(&query)
            })
            .collect();
        let mut list = scroll("log-list").font_family(MONO).text_size(px(12.));
        if entries.is_empty() {
            list = list.child(empty_state("logs", "No logs match these filters."));
        }
        for (e, log, native) in entries {
            let id = e.id.clone();
            let open = self.expanded.contains(&id);
            let has_args = !log.args.is_empty();
            let background = match level_index(&log.level) {
                Some(2) => Some(color("warn-soft").opacity(0.7)),
                Some(3) => Some(color("err-soft").opacity(0.7)),
                _ => None,
            };
            let source = log
                .subsystem
                .clone()
                .unwrap_or_else(|| if native { "Native" } else { "JS" }.into());
            list =
                list.child(
                    col()
                        .id(SharedString::from(format!("log-{id}")))
                        .flex_none()
                        .px_4()
                        .py_1()
                        .border_b_1()
                        .border_color(color("line"))
                        .when_some(background, |d, bg| d.bg(bg))
                        .when(background.is_none(), |d| {
                            d.hover(|s| s.bg(color("surface-2")))
                        })
                        .when(has_args, |d| {
                            d.cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if !this.expanded.remove(&id) {
                                        this.expanded.insert(id.clone());
                                    }
                                    cx.notify();
                                }))
                        })
                        .child(
                            row()
                                .items_start()
                                .gap(px(10.))
                                .child(mono(time(e.at_ms), "faint").w(px(92.)).flex_none())
                                .child(level_label(&log.level).w(px(54.)).flex_none())
                                .child(div().flex_1().min_w_0().text_color(color("fg")).child(
                                    format!(
                                        "{}{}",
                                        match (has_args, open) {
                                            (false, _) => "",
                                            (true, false) => "▸ ",
                                            (true, true) => "▾ ",
                                        },
                                        log.message
                                    ),
                                ))
                                .child(faint(source).flex_none().whitespace_nowrap()),
                        )
                        .when(open, |d| {
                            d.child(div().pl(px(166.)).pt_1().pb_1().child(json_block(
                                format!("args-{}", e.id),
                                &log.args,
                                window,
                                cx,
                            )))
                        }),
                );
        }
        let mut tools: Vec<AnyElement> = Vec::new();
        tools.extend(self.pause_btn(cx).map(IntoElement::into_any_element));
        tools.push(self.stop_btn(cx).into_any_element());
        tools.push(
            self.btn("logs-clear", "Clear", Btn::Default, cx, |s, _, _| {
                s.history.current.clear_logs()
            })
            .into_any_element(),
        );
        col()
            .flex_1()
            .child(self.view_head(
                "Logs",
                "JavaScript and native log output. Click an entry with arguments to inspect them.",
                tools,
            ))
            .child(
                self.filters_bar()
                    .child(self.field(&self.log_query, window, cx))
                    .child(
                        self.seg("log-channel", &CHANNELS, self.log_channel, cx, |s, i| {
                            s.log_channel = i
                        }),
                    )
                    .child(toggles),
            )
            .child(list)
    }
}
