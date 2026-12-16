//! Stage 5 §7.1, §0.5: rounds by themselves. Every few seconds: when this copy has entries the box does not, or when
//! the box's interval has passed since the last round, a round — if a box is in use and its `auto` switch is on.
//! One round at a time (a round asked for by hand waits for the one going on).

use std::sync::{Mutex, Weak};
use std::time::Duration;

use rusqlite::OptionalExtension;
use serde_json::{json, Value};

use crate::kernel::Inner;
use crate::util::*;

/// How often the loop looks.
const TICK: Duration = Duration::from_secs(3);
/// The interval when the box says none.
const DEFAULT_EVERY_S: i64 = 30;

/// One round at a time, and how the last one went.
#[derive(Default)]
pub struct SyncState {
    pub busy: tokio::sync::Mutex<()>,
    pub last: Mutex<Option<Value>>,
    /// When snapshots and cleaning were last looked at (every few minutes, not every round).
    pub maintained: Mutex<i64>,
    /// What the last try to join said it waits for (`key`), while joining.
    pub join_waiting: Mutex<Option<String>>,
    /// For the tests only (D887, §28): this copy writes snapshots as the version before did.
    pub as_before_d887: std::sync::atomic::AtomicBool,
}

/// How often a round also writes due snapshots and cleans (stage 5 §9.2, §10).
const MAINTAIN_EVERY_MS: i64 = 10 * 60 * 1000;

impl Inner {
    /// A round with the box in use (its resource's plugin keeps it).
    pub(crate) async fn sync_now(&self) -> KResult<Value> {
        let box_id = self.box_in_use()?.ok_or_else(|| invalid("noBox"))?;
        let _one = self.sync_state.busy.lock().await;
        let store = self.plugin_store(&box_id)?;
        let mut res = self.sync_round(&store).await;
        // D891 (stage 5 §28.1): another copy waits for a whole set of snapshots — written at once, not in ten minutes.
        let wanted = self
            .read(|c| c.query_row("SELECT 1 FROM meta w WHERE w.key = 'sync.setWanted' AND w.value > COALESCE((SELECT value FROM meta WHERE key = 'sync.setServed'), '')", [], |_| Ok(())).optional())?
            .is_some();
        let due = wanted || now_ms() - *self.sync_state.maintained.lock().unwrap() >= MAINTAIN_EVERY_MS;
        if due && res.is_ok() {
            *self.sync_state.maintained.lock().unwrap() = now_ms();
            let away = self.read(|c| crate::store::get(c, &box_id))?.and_then(|r| r.body.get("awayDays").and_then(Value::as_i64)).filter(|d| *d > 0).unwrap_or(super::clean::DEFAULT_AWAY_DAYS);
            let me = self.my_writer()?;
            if let Err(e) = self.maintain(&store, &me, away).await {
                res = Err(e);
            }
        }
        let report = match &res {
            Ok(r) => json!({ "at": now_ms(), "ok": true, "round": r.json() }),
            Err(e) => json!({ "at": now_ms(), "ok": false, "error": { "code": e.code, "params": e.params } }),
        };
        *self.sync_state.last.lock().unwrap() = Some(report);
        self.emit(onedesk_protocol::topic_s5::SYNC_STATUS, None, None);
        for n in res.as_ref().map(|r| r.notices.clone()).unwrap_or_default() {
            if matches!(n["code"].as_str(), Some("selfCheckMismatch" | "waitingForKey" | "badBoxFile" | "loadedCheckpoint" | "waitingForCheckpoint" | "gapInBox" | "unreadableEntries" | "badCutoff")) {
                self.emit(onedesk_protocol::topic_s4::JOURNAL_NOTICE, Some(n), None);
            }
        }
        Ok(res?.json())
    }

    /// Stage 5 §11.1 with the box the resource `box_id` stands for (its plugin keeps it).
    pub(crate) async fn sync_setup_box(&self, box_id: &str) -> KResult<Value> {
        let _one = self.sync_state.busy.lock().await;
        let store = self.plugin_store(box_id)?;
        self.sync_setup(&store, box_id).await
    }

    /// Stage 5 §11.2 with a box of kind `kind` (kept by its plugin; this copy has no resource for it yet): `{ reopen: true }` after taking the box's
    /// workspace id (the main process opens the workspace again and asks again), `{ waiting: "key" }`, or joined.
    ///
    /// The kind is noted, so that once the workspace is open again the join goes on by itself (`run`), whether or not
    /// the page that asked is still there (§25.14 item 5); asked when it has joined already, it says so.
    pub(crate) async fn sync_join_kind(&self, kind: &str) -> KResult<Value> {
        let _one = self.sync_state.busy.lock().await;
        if !self.joining()? && self.box_in_use()?.is_some() {
            return Ok(json!({ "joined": true }));
        }
        let store = self.plugin_store_of_kind(kind)?;
        let reopen = self.sync_adopt(&store).await?;
        self.sync_local(vec![(
            "INSERT INTO meta (key, value) VALUES ('sync.joinKind', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value".into(),
            vec![rusqlite::types::Value::Text(kind.into())],
        )])
        .await?;
        if reopen {
            return Ok(json!({ "reopen": true }));
        }
        let r = self.sync_join(&store).await;
        *self.sync_state.join_waiting.lock().unwrap() = r.as_ref().ok().and_then(|v| v["waiting"].as_str().map(String::from));
        r
    }

    /// The kind of box a join under way goes through: noted by `sync_join_kind`, once this workspace is open with the
    /// box's id (until then the main process is to open it again).
    pub(crate) fn join_kind(&self) -> KResult<Option<String>> {
        if !self.joining()? {
            return Ok(None);
        }
        self.read(|c| {
            let kind: Option<String> = c.query_row("SELECT value FROM meta WHERE key = 'sync.joinKind'", [], |r| r.get(0)).optional()?;
            let id: Option<String> = c.query_row("SELECT value FROM meta WHERE key = 'workspace_id'", [], |r| r.get(0)).optional()?;
            Ok(kind.filter(|_| id.as_deref() == Some(self.ws.id.as_str())))
        })
    }

    /// One try of the join under way, by itself: how it went is in the status (`sync.status`).
    async fn join_by_itself(&self, kind: &str) {
        let res = self.sync_join_kind(kind).await;
        if let Err(e) = &res {
            *self.sync_state.last.lock().unwrap() = Some(json!({ "at": now_ms(), "ok": false, "error": { "code": e.code, "params": e.params } }));
        }
        self.emit(onedesk_protocol::topic_s5::SYNC_STATUS, None, None);
    }

    /// Whether this copy has entries the box does not have yet (its own, or an earlier writer's of it).
    fn unsent(&self) -> KResult<bool> {
        for (w, sent) in self.old_writers()? {
            let behind: bool = self.read(|c| {
                c.prepare("SELECT unit, upto FROM journal_seen WHERE writer = ?1")?
                    .query_map([&w], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?
                    .collect::<Result<Vec<_>, _>>()
                    .map(|v| v.iter().any(|(u, n)| sent.get(u).is_some_and(|s| s < n)))
            })?;
            if behind {
                return Ok(true);
            }
        }
        let me = self.my_writer()?;
        self.read(|c| {
            c.query_row(
                "SELECT 1 FROM journal_seen s LEFT JOIN unit_sync u ON u.unit = s.unit WHERE s.writer = ?1 AND s.upto > COALESCE(u.sent_to, 0) LIMIT 1",
                [me],
                |_| Ok(()),
            )
            .optional()
            .map(|x| x.is_some())
        })
    }

    /// `(auto, every seconds)` of the box in use.
    fn box_switches(&self, box_id: &str) -> KResult<(bool, i64)> {
        let row = self.read(|c| crate::store::get(c, box_id))?;
        let body = row.map(|r| r.body).unwrap_or_default();
        let auto = body.get("auto").and_then(Value::as_bool).unwrap_or(true);
        let every = body.get("every").and_then(Value::as_i64).filter(|s| *s >= 5).unwrap_or(DEFAULT_EVERY_S);
        Ok((auto, every))
    }
}

/// The loop, held weakly: it ends with the kernel.
pub(crate) async fn run(me: Weak<Inner>) {
    let mut last = 0i64;
    let mut shared_last = 0i64;
    loop {
        tokio::time::sleep(TICK).await;
        let Some(k) = me.upgrade() else { return };
        // Stage 7 §6.6 (D750): the shared books' boxes, every interval, whether or not this person has a box of their
        // own (one round at a time with the own box's).
        // D843: on another device of a book's custodian, the book's box is found among the storage places first.
        if now_ms() - shared_last >= DEFAULT_EVERY_S * 1000 {
            shared_last = now_ms();
            let _one = k.sync_state.busy.lock().await;
            let _ = Box::pin(k.share_adopt()).await;
            if k.share_places().is_ok_and(|p| !p.is_empty()) {
                let _ = k.share_now_all().await;
            }
        }
        // Stage 5 §11.2, §25.14 item 5: a join under way goes on here, opened again or not.
        if let Ok(Some(kind)) = k.join_kind() {
            k.join_by_itself(&kind).await;
            continue;
        }
        let Ok(Some(box_id)) = k.box_in_use() else { continue };
        if k.joining().unwrap_or(true) {
            continue;
        }
        let Ok((auto, every)) = k.box_switches(&box_id) else { continue };
        if !auto {
            continue;
        }
        let due = now_ms() - last >= every * 1000;
        if due || k.unsent().unwrap_or(false) {
            last = now_ms();
            let _ = k.sync_now().await;
        }
    }
}
