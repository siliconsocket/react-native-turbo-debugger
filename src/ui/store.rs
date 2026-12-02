use super::{
    code::{json_block, json_line},
    *,
};
use serde_json::Value;

const SOURCE_TONES: [&str; 3] = ["accent", "purple", "info"];

fn value_line(value: &Option<Value>, tone: &str, struck: bool) -> Div {
    match value {
        Some(value) => json_line(value).whitespace_normal().when(struck, |d| {
            d.line_through()
                .text_decoration_color(color(tone).opacity(0.5))
        }),
        None => mono("(absent)", "faint"),
    }
}

impl Debugger {
    pub(super) fn store_view(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut toggles = row().flex_wrap().gap(px(6.));
        for (index, (source, label)) in STATE_SOURCES.iter().enumerate() {
            let count = self
                .history
                .current
                .visible()
                .filter(|e| matches!(&e.data, Data::State { source: s, .. } if s == source))
                .count();
            toggles = toggles.child(
                toggle_chip(
                    format!("source-{index}"),
                    label,
                    count,
                    color(SOURCE_TONES[index]),
                    self.state_sources[index],
                )
                .on_click(cx.listener(move |s, _, _, cx| {
                    s.state_sources[index] = !s.state_sources[index];
                    cx.notify();
                })),
            );
        }
        let mut tools: Vec<AnyElement> = Vec::new();
        if !self.live && !self.history.current.stopped && self.history.current.connected {
            tools.push(
                self.btn("append", "+ Demo event", Btn::Default, cx, |s, _, _| {
                    s.history.current.append()
                })
                .into_any_element(),
            );
        }
        tools.extend(self.pause_btn(cx).map(IntoElement::into_any_element));
        if let Some(Event {
            data: Data::State { after, .. },
            ..
        }) = self.history.current.selected(&self.history.current.action)
        {
            let json = serde_json::to_string_pretty(after).expect("valid JSON data");
            tools.push(
                self.btn(
                    "export",
                    "Export state",
                    Btn::Default,
                    cx,
                    move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(json.clone())),
                )
                .into_any_element(),
            );
        }
        col()
            .flex_1()
            .child(self.view_head(
                "Store",
                "Zustand, Redux Toolkit and Jotai transitions. Select an action to compare the state before and after it.",
                tools,
            ))
            .child(self.filters_bar().child(toggles))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(self.action_list(cx))
                    .child(self.action_detail(window, cx)),
            )
    }

    fn action_list(&self, cx: &mut Context<Self>) -> Div {
        let mut list = scroll("actions");
        let events: Vec<_> = self
            .history
            .current
            .visible_states(self.state_sources)
            .collect();
        if events.is_empty() {
            list = list.child(empty_state("state", "No state transitions captured yet."));
        }
        for e in events.into_iter().rev() {
            let Data::State {
                source,
                store,
                action,
                ..
            } = &e.data
            else {
                continue;
            };
            let selected = self.history.current.action.as_ref() == Some(&e.id);
            let id = e.id.clone();
            list = list.child(
                row()
                    .id(SharedString::from(format!("action-{id}")))
                    .relative()
                    .flex_none()
                    .gap_2()
                    .px_3()
                    .py(px(7.))
                    .border_b_1()
                    .border_color(color("line"))
                    .cursor_pointer()
                    .when(selected, |d| {
                        d.bg(color("sel")).child(
                            div()
                                .absolute()
                                .left_0()
                                .top_0()
                                .bottom_0()
                                .w(px(3.))
                                .bg(color("accent")),
                        )
                    })
                    .when(!selected, |d| d.hover(|s| s.bg(color("surface-2"))))
                    .child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .child(mono(action.clone(), "fg").truncate())
                            .child(
                                faint(format!("{} · {store}", state_source_label(source)))
                                    .text_size(px(11.))
                                    .truncate(),
                            ),
                    )
                    .child(faint(time(e.at_ms)).text_size(px(11.)).flex_none())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.history.current.action = Some(id.clone());
                        cx.notify();
                    })),
            );
        }
        col()
            .w(px(300.))
            .flex_none()
            .border_r_1()
            .border_color(color("line"))
            .child(list)
    }

    fn action_detail(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let Some(e) = self.history.current.selected(&self.history.current.action) else {
            return col()
                .flex_1()
                .child(empty_state("state", "Select an action to inspect it."));
        };
        let Data::State {
            source,
            store,
            action,
            revision_before,
            revision_after,
            before,
            after,
            payload,
        } = &e.data
        else {
            return col().flex_1();
        };
        let ids: Vec<_> = self
            .history
            .current
            .visible_states(self.state_sources)
            .map(|e| e.id.as_str())
            .collect();
        let position = ids.iter().position(|id| *id == e.id).unwrap_or(0);
        let latest = position + 1 == ids.len();
        let mut actions = row().gap(px(6.));
        if latest {
            actions = actions.child(pill("Latest transition", Tone::Ok));
        } else {
            actions = actions
                .child(pill(
                    format!("Earlier transition ({}/{})", position + 1, ids.len()),
                    Tone::Warn,
                ))
                .child(
                    self.btn("latest", "Jump to latest", Btn::Default, cx, |s, _, _| {
                        let newest = s
                            .history
                            .current
                            .visible_states(s.state_sources)
                            .next_back()
                            .map(|e| e.id.clone());
                        s.history.current.action = newest;
                    }),
                );
        }
        actions = actions.child(
            muted(format!(
                "{} · {store} · revision {revision_before} → {revision_after}",
                state_source_label(source)
            ))
            .text_size(px(12.))
            .ml_1(),
        );
        let labels = ["Diff", "Action", "State", "Previous", "Raw"].map(str::to_owned);
        let tabs = self.tabs("store-tab", &labels, self.store_tab, cx, |s, i| {
            s.store_tab = i
        });
        let mut body = scroll("action-body").px(px(14.)).py_3();
        let snapshot = |label: &str| format!("{label}-{}", e.id);
        match self.store_tab {
            0 => {
                let changes = state_changes(before, after);
                if changes.is_empty() {
                    body = body.child(empty_state(
                        "state",
                        "This action did not change the state.",
                    ));
                }
                for change in changes {
                    body = body.child(
                        col()
                            .gap(px(2.))
                            .px(px(10.))
                            .py_2()
                            .mb_2()
                            .border_1()
                            .border_color(color("line"))
                            .rounded(px(8.))
                            .child(mono(change.path, "purple"))
                            .child(row().gap_2().child(mono("−", "err")).child(value_line(
                                &change.before,
                                "err",
                                true,
                            )))
                            .child(row().gap_2().child(mono("+", "ok")).child(value_line(
                                &change.after,
                                "ok",
                                false,
                            ))),
                    );
                }
            }
            1 => {
                body = body.child(section("Payload").mt_0());
                body = match payload {
                    Some(payload) => {
                        body.child(json_block(snapshot("payload"), payload, window, cx))
                    }
                    None => body.child(muted("No payload captured.")),
                };
                body = body
                    .child(section("Details"))
                    .child(kv("Time", mono(time(e.at_ms), "fg")))
                    .child(kv(
                        "Source",
                        mono(state_source_label(source).to_owned(), "fg"),
                    ))
                    .child(kv("Store / atom", mono(store.clone(), "fg")))
                    .child(kv("Action", mono(action.clone(), "fg")))
                    .child(kv(
                        "Revision",
                        mono(format!("{revision_before} → {revision_after}"), "fg"),
                    ))
                    .child(kv(
                        "Correlation ID",
                        mono(e.correlation_id.clone().unwrap_or("—".into()), "fg"),
                    ))
                    .child(section("Related events"));
                let related: Vec<_> = self
                    .history
                    .current
                    .visible()
                    .filter(|o| e.related(o))
                    .collect();
                if related.is_empty() {
                    body = body.child(muted(
                        "None. Events are related when they share a correlation ID.",
                    ));
                }
                for other in related {
                    body = body.child(self.related_event(other, window, cx));
                }
            }
            2 => body = body.child(json_block(snapshot("after"), after, window, cx)),
            3 => body = body.child(json_block(snapshot("before"), before, window, cx)),
            _ => body = body.child(json_block(snapshot("raw"), e, window, cx)),
        }
        col()
            .flex_1()
            .min_w_0()
            .child(self.detail_head(
                mono(action.clone(), "fg").truncate(),
                Some(actions),
                Some(tabs),
            ))
            .child(body)
    }
}
