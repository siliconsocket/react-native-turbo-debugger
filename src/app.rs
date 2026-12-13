use crate::{
    bridge::{Message, Update},
    mock,
    session::*,
};
use std::collections::HashMap;

pub struct Capture {
    pub session: Session,
    pub pinned: Option<u64>,
    pub stopped: bool,
    pub connected: bool,
    pub action: Option<String>,
    pub request: Option<String>,
    sequence: usize,
    live_origin: Option<u64>,
    pending: HashMap<String, u64>,
    revisions: HashMap<(String, String), u64>,
}
impl Capture {
    pub fn new(session: Session) -> Self {
        let action = session
            .events
            .iter()
            .rev()
            .find(|e| matches!(e.data, Data::State { .. }))
            .map(|e| e.id.clone());
        Self {
            session,
            pinned: None,
            stopped: false,
            connected: true,
            action,
            request: None,
            sequence: 0,
            live_origin: None,
            pending: HashMap::new(),
            revisions: HashMap::new(),
        }
    }
    pub fn live() -> Self {
        let mut capture = Self::new(Session {
            session_id: "live".into(),
            app: "React Native".into(),
            app_icon: None,
            device: "Waiting for app".into(),
            events: Vec::new(),
        });
        capture.connected = false;
        capture
    }

    pub fn ingest(&mut self, update: Update) {
        if self.stopped {
            return;
        }
        match update {
            Update::Message(Message::Hello {
                app,
                device,
                platform,
                ..
            }) => {
                *self = Self::live();
                self.session.app = app;
                self.session.device = format!("{device} · {platform}");
                self.connected = true;
            }
            Update::Message(Message::Start {
                id,
                at_ms,
                method,
                path,
                correlation_id,
            }) => {
                if self.session.events.iter().any(|e| e.id == id) {
                    return;
                }
                let captured_at = self.live_timestamp(at_ms);
                self.retain_history(false);
                self.pending.insert(id.clone(), at_ms);
                self.session.events.push(Event {
                    id,
                    at_ms: captured_at,
                    correlation_id,
                    data: Data::Network {
                        method,
                        path,
                        status: None,
                        duration_ms: None,
                        response: None,
                        result: None,
                    },
                });
            }
            Update::Message(Message::Finish {
                id,
                at_ms,
                status,
                outcome,
            }) => {
                if let Some(started) = self.pending.remove(&id) {
                    let finished = self.live_timestamp(at_ms);
                    self.finish(
                        &id,
                        finished,
                        status,
                        Some(at_ms.saturating_sub(started)),
                        outcome,
                    );
                }
            }
            Update::Message(Message::State { at_ms, transition }) => {
                let StateTransition {
                    source,
                    store,
                    action,
                    before,
                    after,
                    payload,
                    correlation_id,
                } = *transition;
                let captured_at = self.live_timestamp(at_ms);
                self.retain_history(true);
                let revision = self
                    .revisions
                    .entry((source.clone(), store.clone()))
                    .or_default();
                self.sequence += 1;
                self.session.events.push(Event {
                    id: format!("state:{}", self.sequence),
                    at_ms: captured_at,
                    correlation_id,
                    data: Data::State {
                        source,
                        store,
                        action,
                        revision_before: *revision,
                        revision_after: *revision + 1,
                        before,
                        after,
                        payload,
                    },
                });
                *revision += 1;
            }
            Update::Disconnected => {
                self.connected = false;
                let at_ms = self.newest().saturating_add(1);
                let pending = std::mem::take(&mut self.pending);
                for id in pending.into_keys() {
                    self.finish(&id, at_ms, None, None, NetworkOutcome::Disconnected);
                }
            }
        }
    }

    fn retain_history(&mut self, state: bool) {
        const RETAINED_PER_KIND: usize = 500;
        let mut matching = self
            .session
            .events
            .iter()
            .enumerate()
            .filter(|(_, event)| matches!(event.data, Data::State { .. }) == state);
        if let Some((oldest, _)) = matching.next()
            && matching.count() >= RETAINED_PER_KIND - 1
        {
            let removed = self.session.events.remove(oldest);
            self.pending.remove(&removed.id);
        }
    }

    fn live_timestamp(&mut self, at_ms: u64) -> u64 {
        let origin = *self.live_origin.get_or_insert(at_ms);
        let elapsed = at_ms.saturating_sub(origin);
        if self.session.events.is_empty() {
            elapsed
        } else {
            elapsed.max(self.newest().saturating_add(1))
        }
    }

    fn finish(
        &mut self,
        id: &str,
        at_ms: u64,
        status: Option<u16>,
        duration: Option<u64>,
        outcome: NetworkOutcome,
    ) {
        if let Some(Event {
            data:
                Data::Network {
                    status: code,
                    duration_ms,
                    result,
                    ..
                },
            ..
        }) = self.session.events.iter_mut().find(|e| e.id == id)
        {
            *code = status;
            *duration_ms = duration;
            *result = Some(NetworkResult { at_ms, outcome });
        }
    }

    pub fn newest(&self) -> u64 {
        self.session
            .events
            .iter()
            .map(|e| match &e.data {
                Data::Network {
                    result: Some(result),
                    ..
                } => result.at_ms,
                _ => e.at_ms,
            })
            .max()
            .unwrap_or(0)
    }
    pub fn cursor(&self) -> u64 {
        self.pinned.unwrap_or_else(|| self.newest())
    }
    pub fn visible(&self) -> impl DoubleEndedIterator<Item = &Event> {
        let cursor = self.cursor();
        self.session
            .events
            .iter()
            .filter(move |e| e.at_ms <= cursor)
    }
    pub fn visible_states(&self, enabled: [bool; 3]) -> impl DoubleEndedIterator<Item = &Event> {
        self.visible().filter(move |event| {
            let Data::State { source, .. } = &event.data else {
                return false;
            };
            STATE_SOURCES
                .iter()
                .zip(enabled)
                .all(|((key, _), on)| key != source || on)
        })
    }

    pub fn reconcile_action(&mut self, enabled: [bool; 3]) {
        if self
            .visible_states(enabled)
            .any(|event| Some(&event.id) == self.action.as_ref())
        {
            return;
        }
        let newest = self
            .visible_states(enabled)
            .next_back()
            .map(|event| event.id.clone());
        self.action = newest;
    }

    /// Removes captured requests. Requests still in flight are forgotten.
    pub fn clear_network(&mut self) {
        self.session
            .events
            .retain(|event| !matches!(event.data, Data::Network { .. }));
        self.pending.clear();
        self.request = None;
    }

    pub fn clear_logs(&mut self) {
        self.session
            .events
            .retain(|event| !matches!(event.data, Data::Js(_) | Data::Native(_)));
    }

    pub fn selected(&self, id: &Option<String>) -> Option<&Event> {
        self.visible().find(|e| Some(&e.id) == id.as_ref())
    }
    pub fn pin(&mut self, t: u64) {
        self.pinned = Some(t.min(self.newest()));
    }
    pub fn append(&mut self) {
        if self.stopped || !self.connected {
            return;
        }
        self.session
            .events
            .push(mock::next_event(self.sequence, self.newest() + 193));
        self.sequence += 1;
    }
}
/// Sessions captured during this run. `current` is on screen; earlier or background sessions wait in
/// the archive. Bridge updates always go to the newest live session, even while another one is shown,
/// and a new connection comes on screen when it arrives.
pub struct History {
    pub current: Capture,
    current_order: usize,
    archive: Vec<(usize, Capture)>,
    /// Archive index of the session receiving bridge updates, or `None` when it is `current`.
    sink: Option<usize>,
    next_order: usize,
}

/// A session listed in the device and app pickers. `slot` is `None` for the session on screen.
pub struct SessionEntry<'a> {
    pub slot: Option<usize>,
    pub session: &'a Session,
    pub receiving: bool,
    pub connected: bool,
}

const ARCHIVED_SESSIONS: usize = 8;

impl History {
    pub fn new(current: Capture) -> Self {
        Self {
            current,
            current_order: 0,
            archive: Vec::new(),
            sink: None,
            next_order: 1,
        }
    }

    pub fn ingest(&mut self, update: Update) {
        let order = self.next_order;
        let (sink_order, sink) = match self.sink {
            None => (&mut self.current_order, &mut self.current),
            Some(index) => {
                let (order, capture) = &mut self.archive[index];
                (order, capture)
            }
        };
        let connects = matches!(update, Update::Message(Message::Hello { .. })) && !sink.stopped;
        if connects && !sink.session.events.is_empty() {
            let previous = std::mem::replace(sink, Capture::live());
            let previous_order = std::mem::replace(sink_order, order);
            self.next_order += 1;
            self.archive.push((previous_order, previous));
            self.trim();
        }
        match self.sink {
            None => self.current.ingest(update),
            Some(index) => self.archive[index].1.ingest(update),
        }
        // A new connection opens on screen even while an earlier session is
        // being inspected; that session stays in the archive.
        if connects && let Some(index) = self.sink {
            self.show(index);
        }
    }

    /// The session that bridge updates reach, whether or not it is on screen.
    fn receiving(&self) -> &Capture {
        match self.sink {
            None => &self.current,
            Some(index) => &self.archive[index].1,
        }
    }

    /// Stops the session receiving bridge updates, even while an archived one is on screen.
    pub fn stop(&mut self) {
        match self.sink {
            None => self.current.stopped = true,
            Some(index) => self.archive[index].1.stopped = true,
        }
    }

    /// Whether capture has stopped. Reflects the receiving session, not the one on screen.
    pub fn stopped(&self) -> bool {
        self.receiving().stopped
    }

    fn trim(&mut self) {
        while self.archive.len() > ARCHIVED_SESSIONS {
            let oldest = self
                .archive
                .iter()
                .enumerate()
                .filter(|(index, _)| Some(*index) != self.sink)
                .min_by_key(|(_, (order, _))| *order)
                .map(|(index, _)| index)
                .expect("an archived session that is not receiving updates");
            self.archive.remove(oldest);
            if let Some(sink) = &mut self.sink
                && *sink > oldest
            {
                *sink -= 1;
            }
        }
    }

    /// Puts the archived session at `slot` on screen.
    pub fn show(&mut self, slot: usize) {
        let (order, capture) = &mut self.archive[slot];
        std::mem::swap(&mut self.current, capture);
        std::mem::swap(&mut self.current_order, order);
        self.sink = match self.sink {
            None => Some(slot),
            Some(index) if index == slot => None,
            other => other,
        };
    }

    /// All sessions, oldest first.
    pub fn sessions(&self) -> Vec<SessionEntry<'_>> {
        let mut entries: Vec<_> = std::iter::once((self.current_order, None, &self.current))
            .chain(
                self.archive
                    .iter()
                    .enumerate()
                    .map(|(index, (order, capture))| (*order, Some(index), capture)),
            )
            .collect();
        entries.sort_by_key(|(order, ..)| *order);
        entries
            .into_iter()
            .map(|(_, slot, capture)| SessionEntry {
                slot,
                session: &capture.session,
                receiving: slot == self.sink,
                connected: capture.connected,
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn correlation_and_fixture() {
        let c = Capture::new(mock::fixture());
        let a = c.selected(&c.action).unwrap();
        assert_eq!(
            c.visible()
                .filter(|e| a.related(e))
                .map(|e| e.id.as_str())
                .collect::<Vec<_>>(),
            ["j1", "n1", "r1"]
        );
        let orphan = mock::next_event(0, 900);
        assert!(!orphan.related(&mock::next_event(1, 1000)));
    }
    #[test]
    fn failed_sync_links_to_retry_warning() {
        let c = Capture::new(mock::fixture());
        let sync = c
            .visible()
            .find(|e| matches!(&e.data, Data::Network{path,..} if path=="/api/sync"))
            .unwrap();
        assert!(matches!(
            sync.data,
            Data::Network {
                status: Some(503),
                duration_ms: Some(212),
                ..
            }
        ));
        let related: Vec<_> = c.visible().filter(|e| sync.related(e)).collect();
        assert_eq!(related.len(), 1);
        let warning = related[0].log(false).unwrap();
        assert_eq!(warning.level, "WARN");
        assert_eq!(warning.args[0]["retryInMs"], 5000);
    }
    #[test]
    fn live_request_updates_preserve_the_pinned_inspection() {
        let mut capture = Capture::live();
        capture.ingest(Update::Message(Message::Hello {
            version: 1,
            app: "Demo".into(),
            device: "Simulator".into(),
            platform: "iOS".into(),
        }));
        capture.ingest(Update::Message(Message::Start {
            id: "1".into(),
            at_ms: 100,
            method: "GET".into(),
            path: "localhost/demo".into(),
            correlation_id: None,
        }));
        capture.request = Some("1".into());
        capture.pin(capture.newest());
        capture.ingest(Update::Message(Message::Finish {
            id: "1".into(),
            at_ms: 160,
            status: Some(200),
            outcome: NetworkOutcome::Response,
        }));
        let status = |c: &Capture| {
            c.selected(&c.request)
                .unwrap()
                .network_status_at(c.cursor())
        };
        assert_eq!(status(&capture), Some((None, None, None)));
        capture.pinned = None;
        assert_eq!(
            status(&capture),
            Some((Some(200), Some(60), Some(NetworkOutcome::Response)))
        );
        capture.ingest(Update::Disconnected);
        assert!(!capture.connected);
        assert_eq!(capture.session.events.len(), 1);
    }

    #[test]
    fn state_revisions_and_filters_follow_the_session_and_cursor() {
        use serde_json::json;

        let mut c = Capture::live();
        let add = |c: &mut Capture, at_ms, source: &str, store: &str, correlation_id| {
            c.ingest(Update::Message(Message::State {
                at_ms,
                transition: Box::new(StateTransition {
                    source: source.into(),
                    store: store.into(),
                    action: "Increment".into(),
                    before: json!(0),
                    after: json!(1),
                    payload: None,
                    correlation_id,
                }),
            }));
        };
        add(&mut c, 100, "zustand", "counter", Some("trace".into()));
        c.ingest(Update::Message(Message::Start {
            id: "request".into(),
            at_ms: 101,
            method: "GET".into(),
            path: "localhost/counter".into(),
            correlation_id: Some("trace".into()),
        }));
        add(&mut c, 102, "redux", "counter", None);
        c.reconcile_action([true; 3]);
        assert_eq!(c.action.as_deref(), Some("state:2"));
        c.pin(c.newest());
        add(&mut c, 103, "jotai", "atom", None);
        add(&mut c, 104, "zustand", "counter", None);
        c.reconcile_action([true, false, true]);
        let selected = c.selected(&c.action).unwrap();
        assert_eq!(selected.id, "state:1");
        assert!(selected.related(&c.session.events[1]));
        assert!(!selected.related(&c.session.events[2]));
        c.reconcile_action([false, false, true]);
        assert!(c.action.is_none());
        c.pinned = None;
        c.reconcile_action([false, false, true]);
        assert_eq!(c.action.as_deref(), Some("state:3"));
        let revisions = |capture: &Capture| {
            capture
                .visible_states([true; 3])
                .map(|event| match &event.data {
                    Data::State {
                        revision_before,
                        revision_after,
                        ..
                    } => (*revision_before, *revision_after),
                    _ => unreachable!(),
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(revisions(&c), [(0, 1), (0, 1), (0, 1), (1, 2)]);
        c.ingest(Update::Disconnected);
        assert_eq!(revisions(&c).len(), 4);
        c.ingest(Update::Message(Message::Hello {
            version: 1,
            app: "Demo".into(),
            device: "Emulator".into(),
            platform: "Android".into(),
        }));
        add(&mut c, 110, "zustand", "counter", None);
        assert_eq!(revisions(&c), [(0, 1)]);
    }

    #[test]
    fn cursor_and_selection_survive_arrivals() {
        let mut c = Capture::new(mock::fixture());
        c.pin(c.newest());
        c.append();
        assert_eq!(c.visible().count(), 6);
        c.pinned = None;
        assert_eq!(c.visible().count(), 7);
        assert_eq!(c.selected(&c.action).unwrap().id, "a1");
        c.stopped = true;
        c.append();
        assert_eq!(c.visible().count(), 7);
    }

    #[test]
    fn clearing_keeps_other_event_kinds() {
        let mut c = Capture::new(mock::fixture());
        c.request = Some("r2".into());
        c.clear_network();
        assert!(c.request.is_none());
        assert!(c.visible().all(|e| !matches!(e.data, Data::Network { .. })));
        c.clear_logs();
        assert!(c.visible().all(|e| matches!(e.data, Data::State { .. })));
        assert_eq!(c.selected(&c.action).unwrap().id, "a1");
    }

    #[test]
    fn reconnecting_archives_the_previous_session_and_keeps_live_updates_flowing() {
        let hello = |device: &str| {
            Update::Message(Message::Hello {
                version: 1,
                app: "Demo".into(),
                device: device.into(),
                platform: "iOS".into(),
            })
        };
        let start = |id: &str| {
            Update::Message(Message::Start {
                id: id.into(),
                at_ms: 1,
                method: "GET".into(),
                path: "localhost/demo".into(),
                correlation_id: None,
            })
        };
        let mut history = History::new(Capture::live());
        history.ingest(hello("iPhone"));
        history.ingest(start("a"));
        history.ingest(Update::Disconnected);
        history.ingest(hello("Pixel"));
        let devices: Vec<_> = history
            .sessions()
            .iter()
            .map(|entry| entry.session.device.clone())
            .collect();
        assert_eq!(devices, ["iPhone · iOS", "Pixel · iOS"]);
        assert!(history.current.session.device.starts_with("Pixel"));

        history.show(0);
        assert!(history.current.session.device.starts_with("iPhone"));
        history.ingest(start("b"));
        assert_eq!(history.current.session.events.len(), 1);
        let receiving: Vec<_> = history.sessions().iter().map(|e| e.receiving).collect();
        assert_eq!(receiving, [false, true]);

        let pixel = history.sessions()[1].slot.unwrap();
        history.show(pixel);
        assert_eq!(history.current.session.events.len(), 1);
        assert!(history.sessions()[1].receiving);
    }

    #[test]
    fn a_hello_before_any_event_reuses_the_session() {
        let mut history = History::new(Capture::live());
        for device in ["iPhone", "iPhone"] {
            history.ingest(Update::Message(Message::Hello {
                version: 1,
                app: "Demo".into(),
                device: device.into(),
                platform: "iOS".into(),
            }));
        }
        assert_eq!(history.sessions().len(), 1);
    }

    #[test]
    fn stopping_from_an_archived_session_stops_the_receiving_one() {
        use serde_json::json;

        let hello = |device: &str| {
            Update::Message(Message::Hello {
                version: 1,
                app: "Demo".into(),
                device: device.into(),
                platform: "iOS".into(),
            })
        };
        let start = |id: &str| {
            Update::Message(Message::Start {
                id: id.into(),
                at_ms: 1,
                method: "GET".into(),
                path: "localhost/demo".into(),
                correlation_id: None,
            })
        };
        let mut history = History::new(Capture::live());
        history.ingest(hello("PhoneA"));
        history.ingest(start("a"));
        history.ingest(hello("PhoneB"));
        history.ingest(start("b"));
        let phone_a = history.sessions()[0].slot.unwrap();
        history.show(phone_a);
        assert!(history.current.session.device.starts_with("PhoneA"));

        history.stop();
        assert!(history.stopped());
        assert!(
            !history.current.stopped,
            "the archived session on screen is not the one stopped"
        );
        history.ingest(start("late"));
        history.ingest(Update::Message(Message::State {
            at_ms: 2,
            transition: Box::new(StateTransition {
                source: "zustand".into(),
                store: "counter".into(),
                action: "Increment".into(),
                before: json!(0),
                after: json!(1),
                payload: None,
                correlation_id: None,
            }),
        }));

        let events: Vec<_> = history
            .sessions()
            .iter()
            .map(|entry| entry.session.events.len())
            .collect();
        assert_eq!(events, [1, 1]);
        let phone_b = history.sessions()[1].slot.unwrap();
        history.show(phone_b);
        assert!(history.current.session.device.starts_with("PhoneB"));
        assert!(history.stopped() && history.current.stopped);
        assert_eq!(history.current.session.events[0].id, "b");
    }

    #[test]
    fn a_new_connection_opens_while_an_earlier_session_is_on_screen() {
        let hello = |device: &str| {
            Update::Message(Message::Hello {
                version: 1,
                app: "Demo".into(),
                device: device.into(),
                platform: "iOS".into(),
            })
        };
        let start = |id: &str| {
            Update::Message(Message::Start {
                id: id.into(),
                at_ms: 1,
                method: "GET".into(),
                path: format!("localhost/{id}"),
                correlation_id: None,
            })
        };
        let ids = |capture: &Capture| -> Vec<String> {
            capture
                .session
                .events
                .iter()
                .map(|e| e.id.clone())
                .collect()
        };
        let mut history = History::new(Capture::live());
        history.ingest(hello("PhoneA"));
        history.ingest(start("a"));
        history.ingest(hello("PhoneB"));
        history.ingest(start("b"));
        let phone_a = history.sessions()[0].slot.unwrap();
        history.show(phone_a);
        assert!(history.current.session.device.starts_with("PhoneA"));

        history.ingest(hello("PhoneC"));
        assert!(history.current.session.device.starts_with("PhoneC"));
        assert!(
            history
                .sessions()
                .iter()
                .any(|e| e.slot.is_none() && e.receiving)
        );
        history.ingest(start("c"));
        assert_eq!(ids(&history.current), ["c"]);

        let devices: Vec<_> = history
            .sessions()
            .iter()
            .map(|e| (e.session.device.clone(), e.session.events.len()))
            .collect();
        assert_eq!(
            devices,
            [
                ("PhoneA · iOS".to_owned(), 1),
                ("PhoneB · iOS".to_owned(), 1),
                ("PhoneC · iOS".to_owned(), 1),
            ]
        );
        let phone_a = history.sessions()[0].slot.unwrap();
        history.show(phone_a);
        assert!(history.current.session.device.starts_with("PhoneA"));
        assert_eq!(ids(&history.current), ["a"]);
    }
}
