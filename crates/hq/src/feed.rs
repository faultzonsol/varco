//! [`RunFeed`]: one run's transcript kept complete and in order from a
//! fetch plus the live stream.

use std::sync::atomic::{AtomicU64, Ordering};

use crate::client::Client;
use crate::error::Result;
use crate::models::{Ask, Event, Run, RunDetail, RunId, TaskChange};
use crate::stream::{DeskUpdate, StreamEvent};

/// How many of its latest events a conversation opens with (hq's default
/// page, as the web Desk): on screen in one short request; the ones before
/// them come behind.
pub const OPEN_TAIL: u32 = 400;

/// A mark no feed had before ([`RunFeed::edits`]).
fn next_edit() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    LAST.fetch_add(1, Ordering::Relaxed)
}

/// What [`RunFeed::apply`] did with an update.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Applied {
    /// Not about this run, or nothing to do.
    Ignored,
    /// An event already held (same seq).
    Duplicate,
    /// A new event, in order.
    Event,
    /// A new event after a hole: [`RunFeed::refill`] now.
    Gap,
    /// The run row changed.
    Run,
    /// An ask was added or changed.
    Ask,
    /// The run changed a task.
    Task,
    /// A message was rewritten (the events from it on are gone) or deleted.
    Rewind,
    /// The stream (re)connected: [`RunFeed::refill`] now.
    Stale,
}

impl Applied {
    /// Whether the feed's content changed (worth a re-render).
    pub fn changed(self) -> bool {
        matches!(
            self,
            Applied::Event
                | Applied::Gap
                | Applied::Run
                | Applied::Ask
                | Applied::Task
                | Applied::Rewind
        )
    }

    /// Whether a refill is due.
    pub fn needs_refill(self) -> bool {
        matches!(self, Applied::Gap | Applied::Stale)
    }
}

/// One run's events (ordered by `seq`, no duplicates), its asks and its
/// latest row, kept in sync from fetches plus the live stream.
///
/// Usage:
/// ```no_run
/// # async fn demo(client: varco_hq::Client) -> varco_hq::Result<()> {
/// use futures::StreamExt;
/// let mut feed = varco_hq::RunFeed::open(&client, 42).await?;
/// let mut live = client.stream();
/// while let Some(ev) = live.next().await {
///     feed.handle(&ev);
///     if feed.needs_refill() {
///         feed.refill(&client).await?;
///     }
///     // render feed.events(), feed.asks(), feed.run()
/// }
/// # Ok(()) }
/// ```
///
/// When the feed cannot be borrowed across an `.await` (e.g. it lives in a
/// UI entity), split the refill: read [`RunFeed::refill_after`], fetch with
/// [`Client::run_since`], and hand the result to [`RunFeed::apply_refill`];
/// live updates may keep being applied meanwhile.
#[derive(Debug, Clone)]
pub struct RunFeed {
    id: RunId,
    run: Option<Run>,
    events: Vec<Event>,
    asks: Vec<Ask>,
    /// The changes the run made to tasks, ordered by id.
    tasks: Vec<TaskChange>,
    /// Every event with `seq <= synced` that the server had is held (from
    /// the oldest loaded one on).
    synced: u64,
    stale: bool,
    /// A fetch has landed (before it, a refill would load the whole run).
    loaded: bool,
    /// Every event from the run's first on is held (not only a tail).
    head_complete: bool,
    /// See [`RunFeed::edits`].
    edits: u64,
    total_events: u64,
    runner_online: bool,
}

impl RunFeed {
    /// An empty feed, due for a refill (which then loads the whole run).
    pub fn new(id: RunId) -> Self {
        RunFeed {
            id,
            run: None,
            events: Vec::new(),
            asks: Vec::new(),
            tasks: Vec::new(),
            synced: 0,
            stale: true,
            loaded: false,
            head_complete: false,
            edits: next_edit(),
            total_events: 0,
            runner_online: false,
        }
    }

    /// Fetches the whole run (all events, paged).
    pub async fn open(client: &Client, id: RunId) -> Result<Self> {
        let mut feed = RunFeed::new(id);
        feed.refill(client).await?;
        Ok(feed)
    }

    pub fn id(&self) -> RunId {
        self.id
    }

    /// The latest run row (`None` before the first fetch). Its `asks` field
    /// is empty: see [`RunFeed::asks`].
    pub fn run(&self) -> Option<&Run> {
        self.run.as_ref()
    }

    /// Ordered by `seq`, without duplicates.
    pub fn events(&self) -> &[Event] {
        &self.events
    }

    /// All asks of the run, ordered by id.
    pub fn asks(&self) -> &[Ask] {
        &self.asks
    }

    /// The changes the run made to tasks, oldest first.
    pub fn tasks(&self) -> &[TaskChange] {
        &self.tasks
    }

    pub fn open_asks(&self) -> impl Iterator<Item = &Ask> {
        self.asks.iter().filter(|a| a.is_open())
    }

    /// A mark that changes whenever what is held does in any way but events
    /// added at the end (an ask, a task change, a message rewritten, older
    /// events), and that no two feeds share: while it stays the same, what
    /// was built from the feed still holds, and only its new events are to
    /// be read.
    pub fn edits(&self) -> u64 {
        self.edits
    }

    /// Highest seq held (0 when empty).
    fn max_seq(&self) -> u64 {
        self.events.last().map_or(0, |e| e.seq)
    }

    /// The `after` to fetch from for a refill: events up to this seq are
    /// known to be complete.
    pub fn refill_after(&self) -> u64 {
        self.synced
    }

    /// The server's event count at the last fetch.
    pub fn total_events(&self) -> u64 {
        self.total_events.max(self.events.len() as u64)
    }

    pub fn runner_online(&self) -> bool {
        self.runner_online
    }

    /// Events before the oldest held one exist (after [`RunFeed::apply_tail`]).
    pub fn has_older(&self) -> bool {
        !self.head_complete
            && self
                .events
                .first()
                .is_some_and(|e| e.seq > self.first_seq())
    }

    /// The run's first event number: 1, or after a rewritten brief the one
    /// after the events it dropped ([`Run::events_from`]).
    fn first_seq(&self) -> u64 {
        self.run.as_ref().map_or(1, Run::events_from)
    }

    /// Whether a fetch has landed. Before it, open with a tail
    /// ([`RunFeed::apply_tail`]) rather than a refill, which loads it all.
    pub fn loaded(&self) -> bool {
        self.loaded
    }

    /// The `before` for [`Client::run_before`] and [`Client::run_older`] when
    /// there are older events to load: the oldest held seq.
    pub fn older_before(&self) -> Option<u64> {
        self.has_older()
            .then(|| self.events.first().map(|e| e.seq))
            .flatten()
    }

    /// A gap was seen or the stream reconnected: call [`RunFeed::refill`].
    pub fn needs_refill(&self) -> bool {
        self.stale
    }

    /// Call when the stream (re)connects (done by [`RunFeed::handle`]).
    pub fn mark_stale(&mut self) {
        self.stale = true;
    }

    /// Applies one stream item: `Connected` marks the feed stale, updates
    /// are filtered by run id.
    pub fn handle(&mut self, ev: &StreamEvent) -> Applied {
        match ev {
            StreamEvent::Connected => {
                self.mark_stale();
                Applied::Stale
            }
            StreamEvent::Update(u) => self.apply(u),
            StreamEvent::Disconnected(_) | StreamEvent::Refused(_) => Applied::Ignored,
        }
    }

    /// Applies a live update if it concerns this run.
    pub fn apply(&mut self, update: &DeskUpdate) -> Applied {
        match update {
            DeskUpdate::Event(u) if u.run == self.id => self.push_event(u.event.clone()),
            DeskUpdate::Ask(u) if u.run == self.id || u.ask.run == self.id => {
                self.upsert_ask(u.ask.clone())
            }
            DeskUpdate::Rewind(u) if u.run == self.id => {
                self.rewind(u.seq, u.upto, u.private)
            }
            DeskUpdate::Forgot(u) if u.run == self.id => self.forget(&u.seqs, &u.texts),
            DeskUpdate::Task(u) if u.run == self.id => {
                match self.tasks.binary_search_by_key(&u.task.id, |t| t.id) {
                    Ok(_) => return Applied::Ignored,
                    Err(i) => self.tasks.insert(i, u.task.clone()),
                }
                self.edits = next_edit();
                Applied::Task
            }
            DeskUpdate::Run(r) if r.id == self.id => {
                let mut run = (**r).clone();
                // Until the refill that is due, what is held is from before
                // this row: it keeps the marks of then (`apply_refill`).
                if self.stale && let Some(old) = &self.run {
                    run.keep_rewritten(old);
                }
                run.asks.clear();
                if run.last.is_none() {
                    run.last = self.run.as_ref().and_then(|old| old.last.clone());
                }
                self.run = Some(run);
                Applied::Run
            }
            _ => Applied::Ignored,
        }
    }

    /// A message was rewritten ([`crate::Client::rewind`]): the events from
    /// `seq` on are gone, and the asks made since; the next event comes after
    /// `upto`, the run's last, so the numbers dropped are no gap to refill.
    /// The app does it as soon as it sends; hq's update then changes nothing.
    /// Only the stretch it was written in changes ([`Run::private`]): what
    /// was said in the others belongs to another session.
    pub fn rewind(&mut self, seq: u64, upto: u64, private: u32) -> Applied {
        let events = self.events.len();
        let asks = self.asks.len();
        self.events.retain(|e| e.seq < seq || e.private != private);
        self.asks
            .retain(|a| a.after_seq.unwrap_or(0) < seq || a.private != private);
        let dropped = (events - self.events.len()) as u64;
        self.total_events = self.total_events.saturating_sub(dropped);
        let before = self.synced;
        // The numbers up to `upto` are all known now, unless a hole below the
        // message was still to be refilled.
        if self.synced + 1 >= seq {
            self.synced = self.synced.max(upto);
        }
        self.advance();
        // A hole above `upto` (live events newer than the rewind) still needs its refill.
        self.stale |= self.max_seq() > self.synced;
        if dropped == 0 && asks == self.asks.len() && before == self.synced {
            return Applied::Ignored;
        }
        self.edits = next_edit();
        Applied::Rewind
    }

    /// Messages were deleted ([`crate::Client::delete_messages`]): the events
    /// `seqs` are gone, and `texts` have the words left to the ones that
    /// repeated them. The numbers they had are no gap to refill.
    pub fn forget(&mut self, seqs: &[u64], texts: &[(u64, String)]) -> Applied {
        let events = self.events.len();
        self.events.retain(|e| !seqs.contains(&e.seq));
        let dropped = (events - self.events.len()) as u64;
        self.total_events = self.total_events.saturating_sub(dropped);
        let mut cut = false;
        for (seq, text) in texts {
            if let Ok(i) = self.events.binary_search_by_key(seq, |e| e.seq) {
                cut |= self.events[i].text != *text;
                self.events[i].text = text.clone();
            }
        }
        if dropped == 0 && !cut {
            return Applied::Ignored;
        }
        self.edits = next_edit();
        Applied::Rewind
    }

    /// Adds one live event: drops duplicates, keeps order, flags gaps.
    fn push_event(&mut self, event: Event) -> Applied {
        let seq = event.seq;
        if !self.insert(event) {
            return Applied::Duplicate;
        }
        if seq == self.synced + 1 {
            self.advance();
            Applied::Event
        } else if seq <= self.synced {
            Applied::Event
        } else {
            self.stale = true;
            Applied::Gap
        }
    }

    /// Fetches everything after [`RunFeed::refill_after`] and merges it.
    /// Returns how many new events arrived.
    pub async fn refill(&mut self, client: &Client) -> Result<usize> {
        let after = self.refill_after();
        let detail = client.run_since(self.id, after).await?;
        Ok(self.apply_refill(after, detail))
    }

    /// Merges a [`Client::run_since`]`(id, after)` result (all events after
    /// `after` the server had). Returns how many events were new.
    ///
    /// If messages were rewritten or deleted while nobody listened, what is
    /// held is no longer the conversation: it goes, and the feed is due for
    /// a load from the start.
    pub fn apply_refill(&mut self, after: u64, mut detail: RunDetail) -> usize {
        if self.loaded && after > 0 && self.run.as_ref().is_some_and(|r| r.rewritten() != detail.run.rewritten()) {
            self.events.clear();
            self.edits = next_edit();
            self.synced = 0;
            self.stale = true;
            self.loaded = false;
            self.head_complete = false;
            detail.events.clear();
            self.take_detail(detail);
            return 0;
        }
        let events = std::mem::take(&mut detail.events);
        let fetched_to = events.last().map_or(after, |e| e.seq);
        let added = events
            .into_iter()
            .fold(0, |n, e| n + usize::from(self.insert(e)));
        // The server had nothing more than `fetched_to`, so holes up to there
        // are holes on the server too: never refetch them.
        self.synced = self.synced.max(fetched_to);
        self.advance();
        // Live events newer than the fetch with a hole before them still need one.
        self.stale = self.max_seq() > self.synced;
        self.loaded = true;
        self.head_complete |= after == 0;
        self.take_detail(detail);
        added
    }

    /// Merges every event the server had after `after` and before the oldest
    /// held one: a [`Client::run_older`] page, or all of them (`after` 0,
    /// [`Client::run_before`]). Only the events are taken: the run row and
    /// asks the live stream brought meanwhile may be newer than the fetch.
    /// Returns how many were new.
    pub fn apply_older(&mut self, after: u64, detail: RunDetail) -> usize {
        let added = detail
            .events
            .into_iter()
            .fold(0, |n, e| n + usize::from(self.insert(e)));
        self.head_complete |= after < self.first_seq();
        self.advance();
        added
    }

    /// Seeds from a "latest N events" page ([`EventsQuery::last`](crate::client::EventsQuery::last)). Live
    /// events that came while it was fetched stay; one past a hole after
    /// the page still needs a refill.
    pub fn apply_tail(&mut self, mut detail: RunDetail) {
        let events = std::mem::take(&mut detail.events);
        let first = events.first().map(|e| e.seq);
        if let Some(last) = events.last() {
            self.synced = self.synced.max(last.seq);
        }
        for e in events {
            self.insert(e);
        }
        self.advance();
        self.stale = self.max_seq() > self.synced;
        self.loaded = true;
        // A page shorter than the run's count would not start at its first.
        let from = detail.run.events_from();
        self.head_complete |= first.is_none_or(|f| f <= from);
        self.take_detail(detail);
    }

    fn take_detail(&mut self, detail: RunDetail) {
        let RunDetail {
            mut run,
            total_events,
            runner_online,
            mut tasks,
            ..
        } = detail;
        // A run detail carries all the asks and task changes; replace ours.
        let mut asks = std::mem::take(&mut run.asks);
        asks.sort_by_key(|a| a.id);
        tasks.sort_by_key(|t| t.id);
        if asks != self.asks || tasks != self.tasks {
            self.asks = asks;
            self.tasks = tasks;
            self.edits = next_edit();
        }
        if run.last.is_none() {
            run.last = self.run.as_ref().and_then(|old| old.last.clone());
        }
        self.run = Some(run);
        self.total_events = total_events;
        self.runner_online = runner_online;
    }

    fn upsert_ask(&mut self, ask: Ask) -> Applied {
        match self.asks.binary_search_by_key(&ask.id, |a| a.id) {
            Ok(i) if self.asks[i] == ask => return Applied::Ignored,
            Ok(i) => self.asks[i] = ask,
            Err(i) => self.asks.insert(i, ask),
        }
        self.edits = next_edit();
        Applied::Ask
    }

    /// Inserts in seq order; false if that seq is already held.
    fn insert(&mut self, event: Event) -> bool {
        match self.events.last() {
            None => {}
            Some(last) if last.seq < event.seq => {}
            Some(_) => match self.events.binary_search_by_key(&event.seq, |e| e.seq) {
                Ok(_) => return false,
                Err(i) => {
                    self.events.insert(i, event);
                    self.edits = next_edit();
                    return true;
                }
            },
        }
        self.events.push(event);
        true
    }

    /// Moves `synced` over events already held right after it.
    fn advance(&mut self) {
        let mut i = self.events.partition_point(|e| e.seq <= self.synced);
        while self.events.get(i).is_some_and(|e| e.seq == self.synced + 1) {
            self.synced += 1;
            i += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{AskStatus, EventKind, RunStatus};
    use crate::stream::{AskUpdate, EventUpdate};

    fn ev(seq: u64) -> Event {
        Event {
            seq,
            kind: EventKind::Text,
            text: format!("e{seq}"),
            ..Default::default()
        }
    }

    fn seqs(f: &RunFeed) -> Vec<u64> {
        f.events().iter().map(|e| e.seq).collect()
    }

    fn detail(id: RunId, events: impl IntoIterator<Item = u64>) -> RunDetail {
        let events: Vec<Event> = events.into_iter().map(ev).collect();
        RunDetail {
            run: Run {
                id,
                status: RunStatus::Running,
                ..Default::default()
            },
            total_events: events.last().map_or(0, |e| e.seq),
            events,
            runner_online: true,
            tasks: Vec::new(),
        }
    }

    fn live(run: RunId, seq: u64) -> StreamEvent {
        StreamEvent::Update(DeskUpdate::Event(Box::new(EventUpdate {
            run,
            event: ev(seq),
            ..Default::default()
        })))
    }

    fn seeded(n: u64) -> RunFeed {
        let mut f = RunFeed::new(1);
        f.apply_refill(0, detail(1, 1..=n));
        f
    }

    #[test]
    fn seed_then_in_order_live_events() {
        let mut f = seeded(3);
        assert!(!f.needs_refill());
        assert_eq!(f.refill_after(), 3);
        assert_eq!(f.handle(&live(1, 4)), Applied::Event);
        assert_eq!(f.handle(&live(1, 5)), Applied::Event);
        assert_eq!(seqs(&f), vec![1, 2, 3, 4, 5]);
        assert_eq!(f.refill_after(), 5);
        assert!(!f.needs_refill());
    }

    #[test]
    fn duplicates_are_dropped() {
        let mut f = seeded(3);
        assert_eq!(f.handle(&live(1, 2)), Applied::Duplicate);
        assert_eq!(f.handle(&live(1, 3)), Applied::Duplicate);
        assert_eq!(f.handle(&live(1, 4)), Applied::Event);
        assert_eq!(f.handle(&live(1, 4)), Applied::Duplicate);
        assert_eq!(seqs(&f), vec![1, 2, 3, 4]);
        // A refill overlapping what is held adds nothing twice.
        assert_eq!(f.apply_refill(2, detail(1, 3..=4)), 0);
        assert_eq!(seqs(&f), vec![1, 2, 3, 4]);
    }

    #[test]
    fn other_runs_are_ignored() {
        let mut f = seeded(3);
        assert_eq!(f.handle(&live(2, 4)), Applied::Ignored);
        assert_eq!(f.handle(&live(2, 99)), Applied::Ignored);
        assert_eq!(seqs(&f), vec![1, 2, 3]);
        assert!(!f.needs_refill());
    }

    #[test]
    fn gap_triggers_refill_from_the_last_contiguous_seq() {
        let mut f = seeded(3);
        assert_eq!(f.handle(&live(1, 6)), Applied::Gap);
        assert!(f.needs_refill());
        // The out-of-order event is shown at once, in order.
        assert_eq!(seqs(&f), vec![1, 2, 3, 6]);
        assert_eq!(f.refill_after(), 3);
        // Another live event while the gap is open: still pending.
        assert_eq!(f.handle(&live(1, 7)), Applied::Gap);
        // The refill (after=3) brings 4..=7; 6 and 7 are not duplicated.
        assert_eq!(f.apply_refill(3, detail(1, 4..=7)), 2);
        assert_eq!(seqs(&f), vec![1, 2, 3, 4, 5, 6, 7]);
        assert_eq!(f.refill_after(), 7);
        assert!(!f.needs_refill());
    }

    #[test]
    fn late_arrival_closes_the_gap_without_refill() {
        let mut f = seeded(3);
        assert_eq!(f.handle(&live(1, 5)), Applied::Gap);
        assert_eq!(f.handle(&live(1, 4)), Applied::Event);
        assert_eq!(f.refill_after(), 5);
        assert_eq!(seqs(&f), vec![1, 2, 3, 4, 5]);
        // The flag stays until a refill confirms; that refill is a no-op.
        assert!(f.needs_refill());
        assert_eq!(f.apply_refill(5, detail(1, [])), 0);
        assert!(!f.needs_refill());
    }

    fn rewind(run: RunId, seq: u64, upto: u64) -> StreamEvent {
        StreamEvent::Update(DeskUpdate::Rewind(Box::new(crate::stream::RewindUpdate {
            run,
            seq,
            upto,
            ..Default::default()
        })))
    }

    #[test]
    fn a_rewind_drops_the_message_and_what_came_after_without_a_gap() {
        let mut f = seeded(6);
        f.upsert_ask(Ask {
            id: 1,
            after_seq: Some(2),
            ..Default::default()
        });
        f.upsert_ask(Ask {
            id: 2,
            after_seq: Some(5),
            ..Default::default()
        });
        assert_eq!(f.handle(&rewind(2, 4, 6)), Applied::Ignored);
        // Done at once by the app that sends it: the events and asks go.
        assert_eq!(f.rewind(4, 6, 0), Applied::Rewind);
        assert_eq!(seqs(&f), vec![1, 2, 3]);
        assert_eq!(f.asks().iter().map(|a| a.id).collect::<Vec<_>>(), vec![1]);
        assert_eq!(f.total_events(), 3);
        // hq's own update finds nothing more to do but learn its last number.
        assert_eq!(f.handle(&rewind(1, 4, 7)), Applied::Rewind);
        assert_eq!(f.handle(&rewind(1, 4, 7)), Applied::Ignored);
        assert_eq!(f.refill_after(), 7);
        // The next event is in order: no refill for the numbers dropped.
        assert_eq!(f.handle(&live(1, 8)), Applied::Event);
        assert!(!f.needs_refill());
        assert_eq!(seqs(&f), vec![1, 2, 3, 8]);
    }

    #[test]
    fn a_rewind_leaves_what_was_said_in_private() {
        let mut f = seeded(3);
        for (seq, private) in [(4, 1), (5, 1), (6, 0), (7, 0)] {
            let mut e = ev(seq);
            e.private = private;
            f.handle(&StreamEvent::Update(DeskUpdate::Event(Box::new(
                crate::stream::EventUpdate {
                    run: 1,
                    event: e,
                    ..Default::default()
                },
            ))));
        }
        f.upsert_ask(Ask {
            id: 1,
            after_seq: Some(5),
            private: 1,
            ..Default::default()
        });
        // The message at 3, from before Privacy, is rewritten after it.
        assert_eq!(f.rewind(3, 7, 0), Applied::Rewind);
        assert_eq!(seqs(&f), vec![1, 2, 4, 5]);
        assert_eq!(f.asks().len(), 1);
        assert_eq!(f.refill_after(), 7);
    }

    #[test]
    fn a_deleted_message_goes_without_a_gap_and_what_repeats_it_is_cut() {
        let mut f = seeded(6);
        let forgot = |seqs: &[u64], texts: &[(u64, &str)]| {
            StreamEvent::Update(DeskUpdate::Forgot(Box::new(crate::stream::ForgotUpdate {
                run: 1,
                seqs: seqs.to_vec(),
                texts: texts.iter().map(|(s, t)| (*s, (*t).to_owned())).collect(),
                ..Default::default()
            })))
        };
        assert_eq!(f.handle(&forgot(&[3, 6], &[(5, "what is left")])), Applied::Rewind);
        assert_eq!(seqs(&f), vec![1, 2, 4, 5]);
        assert_eq!(f.events()[3].text, "what is left");
        assert_eq!(f.total_events(), 4);
        assert!(!f.needs_refill());
        assert_eq!(f.handle(&live(1, 7)), Applied::Event);
        assert!(!f.needs_refill());
        assert_eq!(f.handle(&forgot(&[3], &[])), Applied::Ignored);
    }

    #[test]
    fn what_was_deleted_while_away_is_not_kept() {
        let mut f = seeded(4);
        f.handle(&StreamEvent::Connected);
        // The row can come before the refill: it does not hide the change.
        let mut row = Run { id: 1, ..Default::default() };
        row.meta = serde_json::json!({ "forgot_at": "2026-12-22 17:00:00" });
        f.handle(&StreamEvent::Update(DeskUpdate::Run(Box::new(row.clone()))));
        let mut after = detail(1, []);
        after.run.meta = row.meta.clone();
        f.apply_refill(4, after.clone());
        assert!(f.events().is_empty() && !f.loaded() && f.needs_refill());
        let mut whole = detail(1, [1, 2, 4]);
        whole.run.meta = row.meta;
        f.apply_tail(whole);
        assert_eq!(seqs(&f), vec![1, 2, 4]);
        // Told live, it is known already: the next refill is the usual one.
        f.handle(&StreamEvent::Connected);
        f.apply_refill(4, after);
        assert_eq!(seqs(&f), vec![1, 2, 4]);
        assert!(!f.needs_refill());
    }

    #[test]
    fn a_rewind_above_a_hole_still_refills_it() {
        let mut f = seeded(3);
        assert_eq!(f.handle(&live(1, 6)), Applied::Gap);
        assert_eq!(f.handle(&rewind(1, 6, 6)), Applied::Rewind);
        assert_eq!(seqs(&f), vec![1, 2, 3]);
        // 4 and 5 were never held: the refill still asks from 3.
        assert_eq!(f.refill_after(), 3);
        assert!(f.needs_refill());
    }

    #[test]
    fn a_rewritten_brief_starts_the_run_after_the_dropped_events() {
        let mut page = detail(1, [8, 9]);
        page.run.meta = serde_json::json!({ "events_from": 8 });
        let mut f = RunFeed::new(1);
        f.apply_tail(page);
        assert!(!f.has_older());
    }

    #[test]
    fn server_side_holes_do_not_loop() {
        let mut f = seeded(3);
        assert_eq!(f.handle(&live(1, 5)), Applied::Gap);
        // The server never had 4.
        f.apply_refill(3, detail(1, [5, 6]));
        assert_eq!(seqs(&f), vec![1, 2, 3, 5, 6]);
        assert_eq!(f.refill_after(), 6);
        assert!(!f.needs_refill());
        assert_eq!(f.handle(&live(1, 7)), Applied::Event);
    }

    #[test]
    fn events_newer_than_the_refill_with_a_hole_keep_it_stale() {
        let mut f = seeded(3);
        f.handle(&live(1, 9)); // gap
        // The fetch was answered before 9 existed on the server, up to 5.
        f.apply_refill(3, detail(1, 4..=5));
        assert_eq!(f.refill_after(), 5);
        assert!(f.needs_refill());
        f.apply_refill(5, detail(1, 6..=9));
        assert!(!f.needs_refill());
        assert_eq!(seqs(&f), (1..=9).collect::<Vec<_>>());
    }

    #[test]
    fn reconnect_marks_stale_and_refill_continues_from_synced() {
        let mut f = seeded(3);
        assert_eq!(
            f.handle(&StreamEvent::Disconnected("x".into())),
            Applied::Ignored
        );
        assert_eq!(f.handle(&StreamEvent::Connected), Applied::Stale);
        assert!(f.needs_refill());
        assert_eq!(f.refill_after(), 3);
        assert_eq!(f.apply_refill(3, detail(1, 4..=4)), 1);
        assert!(!f.needs_refill());
    }

    #[test]
    fn new_feed_is_stale_and_live_events_before_seed_are_kept() {
        let mut f = RunFeed::new(1);
        assert!(f.needs_refill());
        assert_eq!(f.handle(&live(1, 4)), Applied::Gap);
        assert_eq!(f.refill_after(), 0);
        f.apply_refill(0, detail(1, 1..=5));
        assert_eq!(seqs(&f), vec![1, 2, 3, 4, 5]);
        assert!(!f.needs_refill());
    }

    #[test]
    fn tail_seed_and_older_bookkeeping() {
        let mut f = RunFeed::new(1);
        f.apply_tail(detail(1, 401..=800));
        assert!(!f.needs_refill());
        assert!(f.has_older());
        assert_eq!(f.refill_after(), 800);
        assert_eq!(f.handle(&live(1, 801)), Applied::Event);
        // A page of older events merges in front without disturbing sync
        // state, and there are more before it.
        assert_eq!(f.apply_older(200, detail(1, 201..=400)), 200);
        assert_eq!(f.older_before(), Some(201));
        assert_eq!(f.refill_after(), 801);
        assert_eq!(f.apply_older(0, detail(1, 1..=200)), 200);
        assert!(!f.has_older());
    }

    #[test]
    fn asks_and_run_rows() {
        let mut f = RunFeed::new(1);
        let mut d = detail(1, 1..=2);
        d.run.last = Some(Default::default());
        d.run.asks = vec![
            Ask {
                id: 5,
                run: 1,
                status: AskStatus::Answered,
                ..Default::default()
            },
            Ask {
                id: 3,
                run: 1,
                status: AskStatus::Open,
                ..Default::default()
            },
        ];
        f.apply_refill(0, d);
        assert_eq!(
            f.asks().iter().map(|a| a.id).collect::<Vec<_>>(),
            vec![3, 5]
        );
        assert!(f.run().unwrap().asks.is_empty());
        assert_eq!(f.open_asks().count(), 1);

        let answered = Ask {
            id: 3,
            run: 1,
            status: AskStatus::Answered,
            ..Default::default()
        };
        let upd = DeskUpdate::Ask(Box::new(AskUpdate {
            run: 1,
            ask: answered.clone(),
            ..Default::default()
        }));
        assert_eq!(f.apply(&upd), Applied::Ask);
        assert_eq!(f.apply(&upd), Applied::Ignored);
        assert_eq!(f.open_asks().count(), 0);
        let other = DeskUpdate::Ask(Box::new(AskUpdate {
            run: 2,
            ask: Ask {
                id: 9,
                run: 2,
                ..Default::default()
            },
            ..Default::default()
        }));
        assert_eq!(f.apply(&other), Applied::Ignored);

        // A stream run row (no `last`) replaces the row but keeps `last` and asks.
        let row = Run {
            id: 1,
            status: RunStatus::Waiting,
            ..Default::default()
        };
        assert_eq!(f.apply(&DeskUpdate::Run(Box::new(row))), Applied::Run);
        assert_eq!(f.run().unwrap().status, RunStatus::Waiting);
        assert!(f.run().unwrap().last.is_some());
        assert_eq!(f.asks().len(), 2);
        assert_eq!(
            f.apply(&DeskUpdate::Run(Box::new(Run {
                id: 2,
                ..Default::default()
            }))),
            Applied::Ignored
        );
    }

    #[test]
    fn tail_first_then_the_older_events() {
        let mut f = RunFeed::new(1);
        assert!(!f.loaded());
        // A live event lands while the tail is fetched.
        assert_eq!(f.handle(&live(1, 11)), Applied::Gap);
        f.apply_tail(detail(1, 7..=10));
        assert!(f.loaded());
        assert!(!f.needs_refill());
        assert_eq!(seqs(&f), vec![7, 8, 9, 10, 11]);
        assert_eq!(f.refill_after(), 11);
        assert_eq!(f.older_before(), Some(7));
        assert_eq!(f.handle(&live(1, 12)), Applied::Event);

        assert_eq!(f.apply_older(0, detail(1, 1..=6)), 6);
        assert_eq!(seqs(&f), (1..=12).collect::<Vec<_>>());
        assert!(!f.has_older());
        assert_eq!(f.older_before(), None);
        assert_eq!(f.refill_after(), 12);
    }

    #[test]
    fn a_tail_past_a_hole_still_refills() {
        let mut f = RunFeed::new(1);
        f.handle(&live(1, 14));
        f.apply_tail(detail(1, 7..=10));
        assert!(f.needs_refill());
        assert_eq!(f.refill_after(), 10);
    }

    #[test]
    fn a_tail_from_the_first_event_has_nothing_older() {
        let mut f = RunFeed::new(1);
        f.apply_tail(detail(1, 1..=3));
        assert!(!f.has_older());
        // A run whose first events are gone on the server is still whole
        // once the older load came back.
        let mut g = RunFeed::new(1);
        g.apply_tail(detail(1, 5..=8));
        g.apply_older(0, detail(1, std::iter::empty()));
        assert_eq!(g.older_before(), None);
    }

    #[test]
    fn task_changes_follow_the_stream_once() {
        use crate::models::TaskChange;
        use crate::stream::TaskUpdate;
        let mut feed = RunFeed::new(129);
        let up = |id| {
            DeskUpdate::Task(Box::new(TaskUpdate {
                run: 129,
                task: TaskChange {
                    id,
                    item: 7,
                    did: "added".into(),
                    ..Default::default()
                },
                ..Default::default()
            }))
        };
        assert_eq!(feed.apply(&up(5)), Applied::Task);
        assert_eq!(feed.apply(&up(5)), Applied::Ignored);
        assert_eq!(feed.apply(&up(3)), Applied::Task);
        assert_eq!(
            feed.tasks().iter().map(|t| t.id).collect::<Vec<_>>(),
            [3, 5]
        );
        let other = DeskUpdate::Task(Box::new(TaskUpdate {
            run: 1,
            ..Default::default()
        }));
        assert_eq!(feed.apply(&other), Applied::Ignored);
        assert!(
            DeskUpdate::parse(
                r#"{"type":"task","run":129,"task":{"id":9,"item":7,"did":"moved","to":"wip"}}"#
            )
            .is_ok_and(|u| matches!(u, DeskUpdate::Task(t) if t.task.to.as_deref() == Some("wip")))
        );
    }
}
