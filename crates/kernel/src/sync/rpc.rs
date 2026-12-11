//! Stage 5 §17 (同-37): the protocol methods of the sync module (`method_s5`).

use onedesk_formats::identity::compact;
use onedesk_protocol::*;
use serde_json::Value;

use crate::kernel::{parse, Inner};
use crate::util::*;

impl Inner {
    pub(crate) async fn handle_s5(&self, m: &str, params: Value) -> KResult<Value> {
        let v = |x: Result<Value, serde_json::Error>| x.map_err(internal);
        let out = match m {
            method_s5::SYNC_STATUS => return v(serde_json::to_value(self.sync_status()?)),
            method_s5::SHARE_LIST => self.share_list()?,
            method_s5::SYNC_SETUP => {
                let p: SyncSetupParams = parse(params)?;
                self.sync_setup_box(&p.box_id).await?;
                Value::Null
            }
            method_s5::SYNC_JOIN => {
                let p: SyncJoinParams = parse(params)?;
                let r = self.sync_join_kind(&p.kind).await?;
                v(serde_json::to_value(SyncJoinResult {
                    reopen: r["reopen"].as_bool(),
                    waiting: r["waiting"].as_str().map(String::from),
                    joined: r["joined"].as_bool(),
                }))?
            }
            // Stage 7 §6.6 (D767): “Sync now” also does a round with each shared book's box; with no box of one's
            // own it does only that.
            method_s5::SYNC_NOW => {
                let shared = self.share_places()?;
                let own = self.box_in_use()?.is_some();
                if shared.is_empty() || own {
                    Box::pin(self.sync_now()).await?;
                }
                // D843: a shared book kept by this person whose box is a storage place here is connected first.
                let _one = self.sync_state.busy.lock().await;
                let adopted = Box::pin(self.share_adopt()).await?;
                if !shared.is_empty() || adopted > 0 {
                    Box::pin(self.share_now_all()).await?;
                }
                Value::Null
            }
            method_s5::SYNC_HAND_OFF => {
                let p: SyncHandOffParams = parse(params)?;
                let box_id = self.box_in_use()?.ok_or_else(|| invalid("noBox"))?;
                let _one = self.sync_state.busy.lock().await;
                let store = self.plugin_store(&box_id)?;
                self.hand_off(&store, &p.name, &p.device).await?;
                Value::Null
            }
            method_s5::SYNC_TAKE_HAND_OFF => {
                let p: SyncTakeHandOffParams = parse(params)?;
                let box_id = self.box_in_use()?.ok_or_else(|| invalid("noBox"))?;
                let _one = self.sync_state.busy.lock().await;
                let store = self.plugin_store(&box_id)?;
                self.take_handoff(&store, &p.file, p.accept).await?;
                Value::Null
            }
            // Stage 5 §27 (D560): logging another device in through the box.
            method_s5::SYNC_PAIR_START => {
                let p: SyncPairStartParams = parse(params)?;
                let store = self.plugin_store_of_kind(&p.kind)?;
                let (check, device) = self.pair_start(&store, &p.device_name).await?;
                v(serde_json::to_value(SyncPairStart { check, device }))?
            }
            method_s5::SYNC_PAIR_POLL => {
                let p: SyncJoinParams = parse(params)?;
                let store = self.plugin_store_of_kind(&p.kind)?;
                let joined = self.pair_poll(&store).await?;
                v(serde_json::to_value(SyncPairPoll { joined }))?
            }
            method_s5::SYNC_PAIR_RECOVER => {
                let p: SyncPairRecoverParams = parse(params)?;
                let store = self.plugin_store_of_kind(&p.kind)?;
                self.pair_recover(&store, &p.code, &p.device_name).await?;
                Value::Null
            }
            method_s5::SYNC_PAIR_REQUESTS => {
                let Some(box_id) = self.box_in_use()? else { return Ok(Value::Array(vec![])) };
                let store = self.plugin_store(&box_id)?;
                let list: Vec<LoginRequest> = self.pair_requests(&store).await?.into_iter().map(|(r, _)| r).collect();
                return v(serde_json::to_value(list));
            }
            method_s5::SYNC_PAIR_APPROVE => {
                let p: SyncPairApproveParams = parse(params)?;
                let box_id = self.box_in_use()?.ok_or_else(|| invalid("noBox"))?;
                let _one = self.sync_state.busy.lock().await;
                let store = self.plugin_store(&box_id)?;
                self.pair_approve(&store, &p.device, &p.check).await?;
                Value::Null
            }
            _ => return Err(err_p(ErrorCode::UnknownMethod, &[("method", m)])),
        };
        self.emit(topic_s5::SYNC_STATUS, None, None);
        Ok(out)
    }

    /// `sync.status`.
    pub(crate) fn sync_status(&self) -> KResult<SyncStatus> {
        let last = self.sync_state.last.lock().unwrap().clone();
        let me = self.my_writer()?;
        let box_kinds: Vec<SyncBoxKind> = self
            .implementers(super::plugin_store::INTERFACE)
            .into_iter()
            .filter_map(|p| {
                let k = p.manifest.implements[super::plugin_store::INTERFACE].kind.as_deref()?;
                let label = p.kind(k).map(|d| p.label(&d.label)).unwrap_or(Label::Text(k.to_string()));
                Some(SyncBoxKind { kind: p.full(k), plugin: p.id.clone(), label })
            })
            .collect();
        let mut boxes = Vec::new();
        for k in &box_kinds {
            for r in self.read(|c| crate::store::of_kind(c, &k.kind))? {
                if r.deleted_at.is_none() {
                    boxes.push(SyncBoxResource { id: r.id, name: r.name, kind: r.kind });
                }
            }
        }
        let units = self.read(|c| {
            c.prepare(
                "SELECT u.unit, u.synced_at, COALESCE((SELECT s.upto FROM journal_seen s WHERE s.unit = u.unit AND s.writer = ?1), 0) - u.sent_to, u.mismatch IS NOT NULL FROM unit_sync u ORDER BY u.unit",
            )?
            .query_map([&me], |r| {
                Ok(SyncUnit { unit: r.get(0)?, synced_at: r.get::<_, Option<i64>>(1)?.map(|x| x as f64), unsent: r.get::<_, i64>(2)?.max(0) as f64, mismatch: r.get(3)? })
            })?
            .collect()
        })?;
        let revoked = self.revoked_devices();
        let devices = self.read(|c| {
            c.prepare("SELECT device, MAX(last_tips), MIN(away) FROM peers GROUP BY device ORDER BY device")?
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<i64>>(1)?, r.get::<_, i64>(2)?)))?
                .collect::<Result<Vec<_>, _>>()
        })?
        .into_iter()
        .map(|(d, at, away)| SyncDevice { revoked: revoked.contains(&compact(&d)), device: d, last_seen: at.map(|x| x as f64), away: away != 0 })
        .collect();
        let kinds: Vec<String> = self.read(|c| {
            c.prepare("SELECT DISTINCT kind FROM resources WHERE tree IS NOT ?1 AND external_key IS NULL ORDER BY kind")?.query_map([crate::store::TREE_PLUGIN_STATE], |r| r.get(0))?.collect()
        })?;
        let missing_kinds = kinds.into_iter().filter(|k| k.contains(':') && !k.starts_with("core:") && self.registry.kind(k).is_none()).collect();
        let hand_offs = self.read(|c| {
            c.prepare("SELECT file, secret FROM handoffs WHERE dir = 'in' AND done IS NULL ORDER BY at")?.query_map([], |r| Ok(SyncHandOff { file: r.get(0)?, name: r.get(1)? }))?.collect()
        })?;
        Ok(SyncStatus {
            box_id: self.box_in_use()?,
            joining: self.joining()?,
            join_kind: self.join_kind()?,
            join_waiting: if self.joining()? { self.sync_state.join_waiting.lock().unwrap().clone() } else { None },
            last_at: last.as_ref().and_then(|l| l["at"].as_f64()),
            last_ok: last.as_ref().and_then(|l| l["ok"].as_bool()),
            last_error: last.as_ref().and_then(|l| l["error"]["params"]["reason"].as_str().or(l["error"]["code"].as_str()).map(String::from)),
            box_kinds,
            boxes,
            units,
            devices,
            missing_kinds,
            hand_offs,
            encryption: self.suite_state()?.map(|e| onedesk_protocol::SyncEncryption {
                newest: e.newest,
                waiting: e.waiting,
                left_out: e.left_out,
                old_files: e.old_files as f64,
                old_bytes: e.old_bytes as f64,
                reencrypt_off: e.reencrypt_off,
                rekeyed_at: e.rekeyed_at.map(|x| x as f64),
            }),
        })
    }
}
