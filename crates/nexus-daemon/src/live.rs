//! Live text of running turns: what the dashboard shows while a model writes.
//!
//! Frames are ephemeral (never in the ledger) and complete: each one carries the
//! whole speech of the current step plus what the earlier steps said, so a client
//! that missed frames, or connected mid-turn, is right again on the next one.

use std::sync::{Arc, Mutex};
use std::time::Instant;

use nexus_security::DlpRedactor;
use serde_json::{Value, json};

use crate::state::{CodeRunnerHub, LIVE_PARTIAL_INTERVAL, LIVE_PARTIAL_MAX_CHARS};

/// Caps the raw text buffered for one model step (tool arguments included).
const MAX_RAW_BYTES: usize = 256 * 1024;
/// What earlier steps said, kept next to the current one.
const MAX_NOTES: usize = 8;
const NOTE_MAX_CHARS: usize = 400;
/// Turns remembered for clients that connect later. A paused turn stays until it
/// resumes, so the oldest one is dropped instead of growing forever.
const MAX_TURNS: usize = 64;

/// How a live turn stands. Only `Writing` still expects more text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LivePhase {
    Writing,
    /// Waiting for an approval, quota or subagents: the turn goes on later.
    Paused,
    Done,
    Failed,
}

impl LivePhase {
    fn as_str(self) -> &'static str {
        match self {
            Self::Writing => "writing",
            Self::Paused => "paused",
            Self::Done => "done",
            Self::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone)]
struct LiveTurn {
    task_id: String,
    thread_id: Option<String>,
    swarm_id: Option<String>,
    node_key: Option<String>,
    source: String,
    step: usize,
    text: String,
    clipped: bool,
    notes: Vec<String>,
    phase: LivePhase,
}

impl LiveTurn {
    fn frame(&self) -> Value {
        let mut frame = json!({
            "event_type": "ASSISTANT_PARTIAL",
            "task_id": self.task_id,
            "thread_id": self.thread_id,
            "source": self.source,
            "text": self.text,
            "done": self.phase != LivePhase::Writing,
            "phase": self.phase.as_str(),
            "step": self.step,
            "notes": self.notes,
            "clipped": self.clipped,
        });
        if let Some(sid) = &self.swarm_id {
            frame["swarm_id"] = json!(sid);
        }
        if let Some(nk) = &self.node_key {
            frame["node_key"] = json!(nk);
        }
        frame
    }
}

/// The turns being written right now, oldest first.
#[derive(Debug, Default)]
pub(crate) struct LiveTurns(Vec<LiveTurn>);

impl LiveTurns {
    /// Records the speech of `step` and returns the frame to broadcast.
    pub(crate) fn write(
        &mut self,
        task_id: &str,
        thread_id: Option<&str>,
        source: &str,
        step: usize,
        text: &str,
    ) -> Value {
        self.write_with_meta(task_id, thread_id, None, None, source, step, text)
    }

    /// Variant of [`Self::write`] carrying optional `swarm_id` and `node_key`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn write_with_meta(
        &mut self,
        task_id: &str,
        thread_id: Option<&str>,
        swarm_id: Option<&str>,
        node_key: Option<&str>,
        source: &str,
        step: usize,
        text: &str,
    ) -> Value {
        let (text, clipped) = crate::state::tail_chars(text, LIVE_PARTIAL_MAX_CHARS);
        let i = match self.0.iter().position(|t| t.task_id == task_id) {
            Some(i) => i,
            None => {
                if self.0.len() >= MAX_TURNS {
                    self.0.remove(0);
                }
                self.0.push(LiveTurn {
                    task_id: task_id.to_owned(),
                    thread_id: thread_id.map(str::to_owned),
                    swarm_id: swarm_id.map(str::to_owned),
                    node_key: node_key.map(str::to_owned),
                    source: source.to_owned(),
                    step,
                    text: String::new(),
                    clipped: false,
                    notes: Vec::new(),
                    phase: LivePhase::Writing,
                });
                self.0.len() - 1
            }
        };
        let t = &mut self.0[i];
        if t.swarm_id.is_none() && swarm_id.is_some() {
            t.swarm_id = swarm_id.map(str::to_owned);
        }
        if t.node_key.is_none() && node_key.is_some() {
            t.node_key = node_key.map(str::to_owned);
        }
        if t.step != step {
            let said = t.text.trim();
            if !said.is_empty() {
                let (head, cut) = crate::state::head_chars(said, NOTE_MAX_CHARS);
                t.notes.push(if cut { format!("{head}…") } else { head });
                if t.notes.len() > MAX_NOTES {
                    t.notes.remove(0);
                }
            }
            t.step = step;
        }
        t.text = text;
        t.clipped = clipped;
        t.phase = LivePhase::Writing;
        t.frame()
    }

    /// Closes a turn. A paused one is kept, so its text is still there on resume.
    pub(crate) fn finish(
        &mut self,
        task_id: &str,
        thread_id: Option<&str>,
        source: &str,
        phase: LivePhase,
    ) -> Value {
        self.finish_with_meta(task_id, thread_id, None, None, source, phase)
    }

    pub(crate) fn finish_with_meta(
        &mut self,
        task_id: &str,
        thread_id: Option<&str>,
        swarm_id: Option<&str>,
        node_key: Option<&str>,
        source: &str,
        phase: LivePhase,
    ) -> Value {
        let Some(i) = self.0.iter().position(|t| t.task_id == task_id) else {
            return LiveTurn {
                task_id: task_id.to_owned(),
                thread_id: thread_id.map(str::to_owned),
                swarm_id: swarm_id.map(str::to_owned),
                node_key: node_key.map(str::to_owned),
                source: source.to_owned(),
                step: 0,
                text: String::new(),
                clipped: false,
                notes: Vec::new(),
                phase,
            }
            .frame();
        };
        if self.0[i].swarm_id.is_none() && swarm_id.is_some() {
            self.0[i].swarm_id = swarm_id.map(str::to_owned);
        }
        if self.0[i].node_key.is_none() && node_key.is_some() {
            self.0[i].node_key = node_key.map(str::to_owned);
        }
        self.0[i].phase = phase;
        let frame = self.0[i].frame();
        if phase != LivePhase::Paused {
            self.0.remove(i);
        }
        frame
    }

    /// Everything still open, for a client that just connected or fell behind.
    /// A turn it knows that is not listed here has ended.
    pub(crate) fn snapshot(&self) -> Value {
        json!({
            "event_type": "LIVE_SYNC",
            "turns": self.0.iter().map(LiveTurn::frame).collect::<Vec<_>>(),
        })
    }
}

/// Raw model output of one step and when it was last shown.
#[derive(Debug, Default)]
struct StepText {
    raw: String,
    shown_at: Option<Instant>,
    dirty: bool,
    closed: bool,
}

impl StepText {
    fn push(&mut self, delta: &str) {
        if !self.closed && self.raw.len() < MAX_RAW_BYTES {
            self.raw.push_str(delta);
            self.dirty = true;
        }
    }

    /// True when there is unseen text and the last frame is old enough.
    fn due(&self, now: Instant) -> bool {
        !self.closed
            && self.dirty
            && self
                .shown_at
                .is_none_or(|at| now.saturating_duration_since(at) >= LIVE_PARTIAL_INTERVAL)
    }
}

/// Speech safe to show. DLP sees all of it first (multi-word secrets); while the
/// step is still being written the unfinished last word is held back, because DLP
/// cannot classify a prefix.
fn visible_speech(dlp: &DlpRedactor, raw: &str, complete: bool) -> Option<String> {
    let safe = dlp.redact(&crate::agent::live_speech(raw)).ok()?.text;
    let shown = if complete || raw.ends_with(char::is_whitespace) {
        safe.trim()
    } else {
        crate::state::hold_back_partial_token(&safe).trim()
    };
    (!shown.is_empty()).then(|| shown.to_owned())
}

struct FeedCtx {
    hub: CodeRunnerHub,
    dlp: DlpRedactor,
    task_id: String,
    thread_id: Option<String>,
    source: &'static str,
    step: usize,
}

impl FeedCtx {
    fn publish(&self, raw: &str, complete: bool) {
        if let Some(text) = visible_speech(&self.dlp, raw, complete) {
            self.hub.publish_partial(
                &self.task_id,
                self.thread_id.as_deref(),
                self.source,
                self.step,
                &text,
            );
        }
    }
}

/// Publishes one model step as it streams: at most one frame per
/// [`LIVE_PARTIAL_INTERVAL`], and never leaving text behind when the model goes
/// quiet or the step ends.
pub(crate) struct LiveFeed {
    ctx: Arc<FeedCtx>,
    text: Arc<Mutex<StepText>>,
    ticker: tokio::task::JoinHandle<()>,
}

impl LiveFeed {
    pub(crate) fn start(
        hub: CodeRunnerHub,
        dlp: DlpRedactor,
        task_id: &str,
        thread_id: Option<&str>,
        source: &'static str,
        step: usize,
    ) -> Self {
        let ctx = Arc::new(FeedCtx {
            hub,
            dlp,
            task_id: task_id.to_owned(),
            thread_id: thread_id.map(str::to_owned),
            source,
            step,
        });
        let text = Arc::new(Mutex::new(StepText::default()));
        let ticker = tokio::spawn({
            let (ctx, text) = (Arc::clone(&ctx), Arc::clone(&text));
            async move {
                let mut every = tokio::time::interval(LIVE_PARTIAL_INTERVAL);
                every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                loop {
                    every.tick().await;
                    Self::publish_due(&ctx, &text);
                }
            }
        });
        Self { ctx, text, ticker }
    }

    /// Publishes under the lock, so frames never go out of order.
    fn publish_due(ctx: &FeedCtx, text: &Mutex<StepText>) {
        let mut t = text.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        if t.due(now) {
            ctx.publish(&t.raw, false);
            t.shown_at = Some(now);
            t.dirty = false;
        }
    }

    pub(crate) fn push(&self, delta: &str) {
        self.text
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(delta);
        Self::publish_due(&self.ctx, &self.text);
    }

    /// The step ended well: shows its full text, last word included.
    pub(crate) fn complete(self, full: &str) {
        let mut t = self.text.lock().unwrap_or_else(|e| e.into_inner());
        t.closed = true;
        self.ctx.publish(full, true);
    }
}

impl Drop for LiveFeed {
    /// Error path: shows what had arrived. After `complete` there is nothing left.
    fn drop(&mut self) {
        self.ticker.abort();
        let mut t = self.text.lock().unwrap_or_else(|e| e.into_inner());
        if !t.closed && t.dirty {
            self.ctx.publish(&t.raw, false);
        }
        t.closed = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dlp() -> DlpRedactor {
        DlpRedactor::new(nexus_protocol::PoliciesConfig::default().dlp)
    }

    fn drain(rx: &mut tokio::sync::broadcast::Receiver<String>) -> Vec<Value> {
        let mut out = Vec::new();
        while let Ok(raw) = rx.try_recv() {
            out.push(serde_json::from_str(&raw).unwrap());
        }
        out
    }

    #[test]
    fn a_new_step_keeps_what_the_earlier_ones_said() {
        let mut turns = LiveTurns::default();
        turns.write("t1", Some("th"), "theonebot", 0, "Reading the file.");
        let f = turns.write("t1", Some("th"), "theonebot", 1, "Now");
        assert_eq!(f["notes"], json!(["Reading the file."]));
        assert_eq!(f["text"], "Now");
        // Same step: the text grows and nothing is noted twice.
        let f = turns.write("t1", Some("th"), "theonebot", 1, "Now the tests.");
        assert_eq!(f["notes"], json!(["Reading the file."]));
        assert_eq!(f["done"], false);
    }

    #[test]
    fn notes_and_turns_stay_bounded() {
        let mut turns = LiveTurns::default();
        for step in 0..30 {
            turns.write("t1", None, "theonebot", step, &"x".repeat(1_000));
        }
        let f = turns.write("t1", None, "theonebot", 30, "end");
        let notes = f["notes"].as_array().unwrap();
        assert_eq!(notes.len(), MAX_NOTES);
        assert!(
            notes
                .iter()
                .all(|n| n.as_str().unwrap().chars().count() <= NOTE_MAX_CHARS + 1)
        );
        for i in 0..200 {
            turns.write(&format!("t{i}"), None, "theonebot", 0, "x");
        }
        assert_eq!(turns.0.len(), MAX_TURNS);
    }

    #[test]
    fn snapshot_lists_open_and_paused_turns_but_not_finished_ones() {
        let mut turns = LiveTurns::default();
        turns.write("open", Some("th"), "theonebot", 0, "a");
        turns.write("paused", Some("th"), "theonebot", 0, "b");
        turns.write("over", Some("th"), "theonebot", 0, "c");
        let f = turns.finish("paused", Some("th"), "theonebot", LivePhase::Paused);
        assert_eq!(
            (f["phase"].as_str(), f["text"].as_str()),
            (Some("paused"), Some("b"))
        );
        let f = turns.finish("over", Some("th"), "theonebot", LivePhase::Done);
        assert_eq!(f["done"], true);
        let snap = turns.snapshot();
        let ids: Vec<&str> = snap["turns"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["task_id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, ["open", "paused"]);
        // Resuming keeps the earlier speech as a note.
        let f = turns.write("paused", Some("th"), "theonebot", 1, "go on");
        assert_eq!(f["notes"], json!(["b"]));
        assert_eq!(f["phase"], "writing");
    }

    #[tokio::test]
    async fn text_left_by_the_throttle_goes_out_when_the_model_goes_quiet() {
        let hub = CodeRunnerHub::new();
        let mut rx = hub.subscribe_live();
        let feed = LiveFeed::start(hub.clone(), dlp(), "t1", Some("th"), "theonebot", 0);
        feed.push("One ");
        feed.push("two ");
        feed.push("three ");
        // No further delta: only the ticker can publish the rest.
        tokio::time::sleep(LIVE_PARTIAL_INTERVAL * 3).await;
        let frames = drain(&mut rx);
        assert_eq!(frames.first().unwrap()["text"], "One");
        assert_eq!(frames.last().unwrap()["text"], "One two three");
        drop(feed);
    }

    #[tokio::test]
    async fn the_last_word_is_held_back_only_until_the_step_ends() {
        let hub = CodeRunnerHub::new();
        let mut rx = hub.subscribe_live();
        let feed = LiveFeed::start(hub.clone(), dlp(), "t1", Some("th"), "theonebot", 0);
        feed.push("All done");
        assert_eq!(drain(&mut rx).last().unwrap()["text"], "All");
        feed.complete("All done.<nexus_tool>{\"name\":\"fs.list\"}</nexus_tool>");
        assert_eq!(drain(&mut rx).last().unwrap()["text"], "All done.");
    }

    #[tokio::test]
    async fn a_failed_step_still_shows_what_had_arrived() {
        let hub = CodeRunnerHub::new();
        let mut rx = hub.subscribe_live();
        let feed = LiveFeed::start(hub.clone(), dlp(), "t1", Some("th"), "theonebot", 0);
        feed.push("Half ");
        feed.push("an answer ");
        drop(feed);
        assert_eq!(drain(&mut rx).last().unwrap()["text"], "Half an answer");
    }

    #[tokio::test]
    async fn a_client_that_connects_later_gets_the_text_so_far() {
        let hub = CodeRunnerHub::new();
        // Nobody is listening yet.
        hub.publish_partial("t1", Some("th"), "theonebot", 0, "Already written");
        let snap: Value = serde_json::from_str(&hub.live_snapshot()).unwrap();
        assert_eq!(snap["event_type"], "LIVE_SYNC");
        assert_eq!(snap["turns"][0]["text"], "Already written");
        hub.finish_live("t1", Some("th"), "theonebot", LivePhase::Done);
        let snap: Value = serde_json::from_str(&hub.live_snapshot()).unwrap();
        assert_eq!(snap["turns"], json!([]));
    }

    #[test]
    fn swarm_live_frames_include_swarm_id_and_node_key_when_present() {
        let mut turns = LiveTurns::default();
        let plain = turns.write("t_plain", Some("th"), "theonebot", 0, "hello");
        assert!(plain.get("swarm_id").is_none());
        assert!(plain.get("node_key").is_none());

        let swarm_f = turns.write_with_meta(
            "t_sw",
            None,
            Some("swm_123"),
            Some("api"),
            "claude",
            0,
            "editing routes",
        );
        assert_eq!(swarm_f["swarm_id"], "swm_123");
        assert_eq!(swarm_f["node_key"], "api");
        let done_f = turns.finish_with_meta(
            "t_sw",
            None,
            Some("swm_123"),
            Some("api"),
            "claude",
            LivePhase::Done,
        );
        assert_eq!(done_f["swarm_id"], "swm_123");
        assert_eq!(done_f["node_key"], "api");
        assert_eq!(done_f["done"], true);
    }
}
