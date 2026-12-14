use super::{code::json_block, *};

const METHODS: [&str; 6] = ["All", "GET", "POST", "PUT", "PATCH", "DELETE"];
const STATUSES: [&str; 3] = ["All", "2xx/3xx", "Errors"];

/// A request failed when the server answered 4xx/5xx or the transport reported a failure.
pub(super) fn failed(event: &Event, cursor: u64) -> bool {
    matches!(
        event.network_status_at(cursor),
        Some((Some(400..), _, _)) | Some((_, _, Some(NetworkOutcome::Failed)))
    )
}

fn status_label(status: Option<u16>, outcome: Option<NetworkOutcome>, live: bool) -> String {
    status
        .map(|value| value.to_string())
        .unwrap_or_else(|| match outcome {
            Some(NetworkOutcome::Failed) => "Failed".into(),
            Some(NetworkOutcome::Cancelled) => "Canceled".into(),
            Some(NetworkOutcome::Disconnected) => "Lost".into(),
            _ if live => "Pending".into(),
            _ => "—".into(),
        })
}

/// Live paths are `host/path`; fixture paths start at `/`.
fn split_host(path: &str) -> (&str, &str) {
    match path.find('/') {
        Some(index) if index > 0 => path.split_at(index),
        _ => ("", path),
    }
}

impl Debugger {
    /// Requests matching the filters, newest first.
    pub(super) fn network_requests(&self) -> Vec<&Event> {
        let cursor = self.history.current.cursor();
        self.history
            .current
            .visible()
            .rev()
            .filter(|e| {
                let Data::Network { method, path, .. } = &e.data else {
                    return false;
                };
                let status = e.network_status_at(cursor).and_then(|(code, ..)| code);
                (self.net_method == 0 || method == METHODS[self.net_method])
                    && match self.net_status {
                        1 => status.is_some_and(|code| code < 400),
                        2 => failed(e, cursor),
                        _ => true,
                    }
                    && path.to_lowercase().contains(&self.net_text)
            })
            .collect()
    }

    pub(super) fn network_view(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut tools: Vec<AnyElement> = Vec::new();
        tools.extend(self.pause_btn(cx).map(IntoElement::into_any_element));
        tools.push(self.stop_btn(cx).into_any_element());
        tools.push(
            self.btn("net-clear", "Clear", Btn::Default, cx, |s, _, _| {
                s.history.current.clear_network()
            })
            .into_any_element(),
        );
        col()
            .flex_1()
            .child(self.view_head(
                "Network",
                "HTTP requests from the app in real time. Select one to see its response, timing and related events.",
                tools,
            ))
            .child(
                self.filters_bar()
                    .child(self.field(&self.net_query, window, cx))
                    .child(self.seg("net-method", &METHODS, self.net_method, cx, |s, i| {
                        s.net_method = i
                    }))
                    .child(self.seg("net-status", &STATUSES, self.net_status, cx, |s, i| {
                        s.net_status = i
                    })),
            )
            .child(self.split(self.request_table(cx), self.request_detail(window, cx)))
    }

    fn request_table(&self, cx: &mut Context<Self>) -> Div {
        let requests = self.network_requests();
        let cursor = self.history.current.cursor();
        let slowest = requests
            .iter()
            .filter_map(|e| e.network_status_at(cursor).and_then(|(_, ms, _)| ms))
            .max()
            .unwrap_or(1)
            .max(1);
        let th = |label: &str| {
            div()
                .text_size(px(11.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(color("muted"))
                .child(label.to_uppercase())
        };
        let header = row()
            .flex_none()
            .gap_3()
            .px(px(10.))
            .py(px(6.))
            .bg(color("surface-2"))
            .border_b_1()
            .border_color(color("line"))
            .child(th("Method").w(px(60.)))
            .child(th("Status").w(px(72.)))
            .child(th("URL").flex_1())
            .child(th("Time").w(px(110.)))
            .child(th("Started").w(px(80.)));
        let mut body = scroll("requests");
        if requests.is_empty() {
            let message = if self
                .history
                .current
                .visible()
                .any(|e| matches!(e.data, Data::Network { .. }))
            {
                "No request matches the filters."
            } else {
                "No requests captured yet."
            };
            body = body.child(empty_state("net", message));
        }
        for e in requests {
            let Data::Network { method, path, .. } = &e.data else {
                continue;
            };
            let (status, duration_ms, outcome) = e.network_status_at(cursor).unwrap_or_default();
            let tone = status_tone(status, failed(e, cursor));
            let selected = self.history.current.request.as_ref() == Some(&e.id);
            let (host, rest) = split_host(path);
            let id = e.id.clone();
            body = body.child(
                row()
                    .id(SharedString::from(format!("req-{id}")))
                    .relative()
                    .flex_none()
                    .gap_3()
                    .px(px(10.))
                    .h(px(32.))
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
                        mono(method.clone(), method_tone(method))
                            .text_size(px(11.))
                            .font_weight(FontWeight::MEDIUM)
                            .w(px(60.)),
                    )
                    .child(
                        row()
                            .w(px(72.))
                            .child(status_chip(status_label(status, outcome, self.live), tone)),
                    )
                    .child(
                        row()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .child(mono(host.to_owned(), "faint"))
                            .child(mono(rest.to_owned(), "fg").truncate()),
                    )
                    .child(
                        row()
                            .w(px(110.))
                            .gap(px(6.))
                            .when_some(duration_ms, |d, ms| {
                                d.child(
                                    div()
                                        .h(px(4.))
                                        .w(px((ms as f32 / slowest as f32 * 48.).max(3.)))
                                        .rounded(px(2.))
                                        .bg(if ms > 1000 {
                                            color("warn").opacity(0.9)
                                        } else {
                                            color("accent").opacity(0.6)
                                        }),
                                )
                                .child(duration(ms))
                            })
                            .when(duration_ms.is_none(), |d| d.child(muted("—"))),
                    )
                    .child(mono(time(e.at_ms), "muted").w(px(80.)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.history.current.request = Some(id.clone());
                        cx.notify();
                    })),
            );
        }
        col().flex_1().min_w_0().child(header).child(body)
    }

    fn request_detail(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let Some(e) = self.history.current.selected(&self.history.current.request) else {
            return col().flex_1().child(empty_state(
                "net",
                "Select a request to see its response, timing and related events.",
            ));
        };
        let Data::Network {
            method,
            path,
            response,
            ..
        } = &e.data
        else {
            return col().flex_1();
        };
        let cursor = self.history.current.cursor();
        let (status, duration_ms, outcome) = e.network_status_at(cursor).unwrap_or_default();
        let related: Vec<_> = self
            .history
            .current
            .visible()
            .filter(|o| e.related(o))
            .collect();
        let url = path.clone();
        let title = row()
            .gap_2()
            .min_w_0()
            .child(
                mono(method.clone(), method_tone(method))
                    .text_size(px(11.))
                    .font_weight(FontWeight::MEDIUM),
            )
            .child(status_chip(
                status_label(status, outcome, self.live),
                status_tone(status, failed(e, cursor)),
            ))
            .child(mono(path.clone(), "fg").truncate());
        let actions = row().gap(px(6.)).child(self.btn(
            "copy-url",
            "Copy URL",
            Btn::Default,
            cx,
            move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(url.clone())),
        ));
        let labels = [
            "Overview".to_owned(),
            "Response".to_owned(),
            format!("Related ({})", related.len()),
        ];
        let tabs = self.tabs("net-tab", &labels, self.net_tab, cx, |s, i| s.net_tab = i);
        let mut body = scroll("request-body").px(px(14.)).pb_3();
        match self.net_tab {
            0 => {
                let outcome_label = match outcome {
                    Some(NetworkOutcome::Response) => "Response",
                    Some(NetworkOutcome::Failed) => "Failed",
                    Some(NetworkOutcome::Cancelled) => "Canceled",
                    Some(NetworkOutcome::Disconnected) => "App disconnected",
                    None if status.is_some() => "Response",
                    None => "Pending",
                };
                body = body
                    .child(section("General"))
                    .child(kv("URL", mono(path.clone(), "fg")))
                    .child(kv("Method", mono(method.clone(), "fg")))
                    .child(kv(
                        "Status",
                        mono(status.map_or("—".into(), |s| s.to_string()), "fg"),
                    ))
                    .child(kv("Outcome", mono(outcome_label, "fg")))
                    .child(kv("Started", mono(time(e.at_ms), "fg")))
                    .child(kv(
                        "Duration",
                        mono(duration_ms.map_or("—".into(), duration), "fg"),
                    ))
                    .child(kv(
                        "Correlation ID",
                        mono(e.correlation_id.clone().unwrap_or("—".into()), "fg"),
                    ))
                    .child(section("Timing"));
                let end = self.history.current.newest().max(1) as f32;
                body = body
                    .child(
                        row()
                            .gap(px(10.))
                            .child(muted("Request").w(px(110.)).flex_none())
                            .child(
                                div()
                                    .flex_1()
                                    .h(px(10.))
                                    .relative()
                                    .rounded(px(3.))
                                    .bg(color("surface-2"))
                                    .border_1()
                                    .border_color(color("line"))
                                    .when_some(duration_ms, |d, ms| {
                                        d.child(
                                            div()
                                                .absolute()
                                                .top_0()
                                                .bottom_0()
                                                .rounded(px(3.))
                                                .left(relative(e.at_ms as f32 / end))
                                                .w(relative((ms as f32 / end).max(0.01)))
                                                .bg(color("accent")),
                                        )
                                    }),
                            )
                            .child(
                                mono(duration_ms.map_or("—".into(), duration), "fg")
                                    .w(px(64.))
                                    .flex_none()
                                    .text_right(),
                            ),
                    )
                    .child(
                        muted("Position within the session. Duration is measured until the response headers arrive.")
                            .text_size(px(12.))
                            .mt_2(),
                    );
            }
            1 => {
                body = body.child(section("Body"));
                body = match response {
                    Some(response) => body.child(json_block(
                        format!("response-{}", e.id),
                        response,
                        window,
                        cx,
                    )),
                    None => body.child(muted(
                        "No response body captured. Live capture records request metadata only.",
                    )),
                };
            }
            _ => {
                if related.is_empty() {
                    body = body.child(empty_state(
                        "net",
                        "No related events. Events are related when they share a correlation ID.",
                    ));
                }
                for other in related {
                    body = body.child(self.related_event(other, window, cx));
                }
            }
        }
        col()
            .flex_1()
            .child(self.detail_head(title, Some(actions), Some(tabs)))
            .child(body)
    }

    /// A correlated log or state transition, shown in request and action details.
    pub(super) fn related_event(
        &self,
        event: &Event,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let card = col()
            .mt_2()
            .gap_1()
            .px(px(10.))
            .py_2()
            .border_1()
            .border_color(color("line"))
            .rounded(px(8.));
        match &event.data {
            Data::Js(log) | Data::Native(log) => {
                let channel = if matches!(event.data, Data::Js(_)) {
                    "JS"
                } else {
                    "Native"
                };
                card.child(
                    row()
                        .gap_2()
                        .child(mono(time(event.at_ms), "faint"))
                        .child(logs::level_label(&log.level))
                        .child(
                            faint(log.subsystem.clone().unwrap_or(channel.into()))
                                .text_size(px(12.)),
                        ),
                )
                .child(mono(log.message.clone(), "fg").whitespace_normal())
                .when(!log.args.is_empty(), |d| {
                    d.child(json_block(
                        format!("related-{}", event.id),
                        &log.args,
                        window,
                        cx,
                    ))
                })
            }
            Data::State {
                source,
                store,
                action,
                ..
            } => {
                let id = event.id.clone();
                card.child(
                    row()
                        .gap_2()
                        .child(mono(time(event.at_ms), "faint"))
                        .child(pill(state_source_label(source).to_owned(), Tone::Info))
                        .child(faint(store.clone()).text_size(px(12.))),
                )
                .child(row().child(self.btn(
                    format!("related-state-{id}"),
                    action.clone(),
                    Btn::Default,
                    cx,
                    move |s, _, _| {
                        s.history.current.action = Some(id.clone());
                        s.open(View::Store);
                    },
                )))
            }
            Data::Network { method, path, .. } => {
                let id = event.id.clone();
                card.child(row().child(self.btn(
                    format!("related-request-{id}"),
                    format!("{method} {path}"),
                    Btn::Default,
                    cx,
                    move |s, _, _| {
                        s.history.current.request = Some(id.clone());
                        s.open(View::Network);
                    },
                )))
            }
        }
    }
}
