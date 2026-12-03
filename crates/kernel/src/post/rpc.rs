//! Stage 6 §6.7: the protocol methods of mailboxes (`method_s6::POST_*`).

use onedesk_formats::identity::compact;
use onedesk_protocol::*;
use serde_json::Value;

use crate::kernel::{parse, Inner};
use crate::util::*;

impl Inner {
    pub(crate) async fn handle_post(&self, m: &str, params: Value) -> KResult<Value> {
        let v = |x: Result<Value, serde_json::Error>| x.map_err(internal);
        match m {
            method_s6::POST_STATUS => v(serde_json::to_value(self.post_status()?)),
            method_s6::POST_SETUP => {
                let p: PostSetupParams = parse(params)?;
                if !self.is_mailbox(&p.id)? {
                    return Err(invalid("notMailbox"));
                }
                {
                    let _one = self.post_state.busy.lock().await;
                    let store = self.plugin_store(&p.id)?;
                    self.post_setup(&store, &p.id).await?;
                }
                if let Some(d) = p.receive_on.as_deref().filter(|d| !d.is_empty()) {
                    let me = self.person().ok_or_else(|| invalid("noIdentity"))?;
                    if !me.devices.values().any(|(c, _)| compact(&c.device) == compact(d) && me.revoked_at("device", &c.device).is_none()) {
                        return Err(invalid_params("receiveOn"));
                    }
                    self.set_receive_on(&p.id, d).await?;
                }
                self.emit(topic_s6::POST_STATUS, None, None);
                Ok(Value::Null)
            }
            method_s6::POST_NOW => {
                let p: PostIdParams = parse(params)?;
                self.post_now(&p.id).await
            }
            method_s6::POST_CARDS => {
                let p: PostIdParams = parse(params)?;
                if !self.is_mailbox(&p.id)? {
                    return Err(invalid("notMailbox"));
                }
                let store = self.plugin_store(&p.id)?;
                v(serde_json::to_value(self.post_new_cards(&store).await?))
            }
            method_s6::POST_ADD_CARD => {
                let p: PostAddCardParams = parse(params)?;
                if !self.is_mailbox(&p.id)? {
                    return Err(invalid("notMailbox"));
                }
                let store = self.plugin_store(&p.id)?;
                v(serde_json::to_value(self.post_take_card(&store, &p.fingerprint, p.checked).await?))
            }
            _ => Err(err_p(ErrorCode::UnknownMethod, &[("method", m)])),
        }
    }

    /// The cards in the mailbox of people not in the contacts yet.
    pub(crate) async fn post_new_cards(&self, store: &dyn crate::sync::BoxStore) -> KResult<Vec<PostCard>> {
        let mut out = Vec::new();
        for (root, person) in self.post_cards_in(store).await? {
            if self.known_person(&root).is_some() {
                continue;
            }
            out.push(PostCard { fingerprint: root, name: person.name.clone(), org: person.org.clone(), devices: crate::letters::live_devices(&person).len() as f64 });
        }
        Ok(out)
    }

    /// One of the mailbox's cards into the contacts; `checked`: the user compared the fingerprint with that person.
    pub(crate) async fn post_take_card(&self, store: &dyn crate::sync::BoxStore, fingerprint: &str, checked: bool) -> KResult<ContactImportResult> {
        let person = self.post_cards_in(store).await?.into_iter().find(|(r, _)| compact(r) == compact(fingerprint)).map(|(_, x)| x).ok_or_else(|| not_found("card"))?;
        let r = self.contact_person(&person, "post", None).await?;
        if checked {
            use crate::pipeline::{Actor, Command};
            let changes = crate::pipeline::Changes { body: [("checked".to_string(), serde_json::json!(true))].into_iter().collect(), ..Default::default() };
            self.execute(Actor::User, Command::Update { id: r.id.clone(), changes, basis: None, overwrite: vec![] }).await?;
        }
        Ok(r)
    }

    fn post_status(&self) -> KResult<PostStatus> {
        let kinds = self.mailbox_kinds();
        let last = self.post_state.last.lock().unwrap().clone();
        let mut mailboxes = Vec::new();
        for (kind, _) in &kinds {
            for r in self.read(|c| crate::store::of_kind(c, kind))?.into_iter().filter(|r| r.deleted_at.is_none()) {
                let l = last.get(&r.id);
                let (waiting, oldest): (i64, Option<i64>) = self.read(|c| {
                    c.query_row("SELECT COUNT(*), MIN(at) FROM post_sent WHERE mailbox = ?1 AND taken IS NULL", [&r.id], |x| Ok((x.get(0)?, x.get(1)?)))
                })?;
                mailboxes.push(PostMailbox {
                    id: r.id.clone(),
                    name: r.name.clone(),
                    kind: r.kind.clone(),
                    receive_on: r.body.get("receiveOn").and_then(Value::as_str).filter(|s| !s.is_empty()).map(String::from),
                    receives_here: self.receives(&r.id).unwrap_or(false),
                    last_at: l.and_then(|x| x["at"].as_f64()),
                    last_ok: l.and_then(|x| x["ok"].as_bool()),
                    last_error: l.and_then(|x| x["error"]["params"]["reason"].as_str().or(x["error"]["code"].as_str())).map(String::from),
                    notices: l.and_then(|x| x["round"]["notices"].as_array().cloned()).unwrap_or_default(),
                    waiting: waiting as f64,
                    oldest_waiting: oldest.map(|x| x as f64),
                });
            }
        }
        let kinds = kinds
            .into_iter()
            .map(|(kind, plugin)| {
                let short = crate::manifest::Registry::split(&kind).map(|(_, k)| k.to_string()).unwrap_or_default();
                let label = self.registry.plugin(&plugin).and_then(|p| p.kind(&short).map(|d| p.label(&d.label))).unwrap_or(Label::Text(short.clone()));
                PostKind { kind, plugin, label }
            })
            .collect();
        Ok(PostStatus { kinds, mailboxes, device: self.this_device() })
    }
}
