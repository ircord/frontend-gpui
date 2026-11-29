//! Adding a device to encrypted chats with a passkey (ircord/issues#236; the
//! core's `docs/wire.md` section 12): the account record's JSON and how a
//! device merges it, which devices a device holding the identity key signs
//! into the account's device list, which devices a member lets into a
//! conversation, and the passkey hand-offs a browser page returned to this
//! app. Everything here is pure (or a small in-memory hold), so it is tested
//! without the core. The web client keeps the same rules in its
//! `shared/e2ee/passkey.ts`.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Mutex;
use std::sync::atomic::AtomicU64;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::core::PasskeyUnlock;

/// The largest record JSON the core seals: 65,536 bytes of UTF-8.
pub const RECORD_MAX_BYTES: usize = 65_536;
/// How long the record keeps a conversation turned off, and a removed mark.
pub const RECORD_OFF_KEEP: i64 = 30 * 24 * 60 * 60_000;
/// How long this device vouches for a device it approved that no list names.
pub const APPROVED_KEEP: i64 = 24 * 60 * 60_000;
/// How long another account's member waits for the account's own devices to
/// let a device in (`docs/wire.md` 7.4.5).
pub const LET_IN_GRACE: Duration = Duration::from_secs(60);
/// How long a member waits before trying again to let in a device it failed
/// to add.
pub const LET_IN_BACKOFF: Duration = Duration::from_secs(10 * 60);
/// How long a device a passkey added waits to be let into a conversation
/// before it may start a new group there.
pub const LET_IN_WAIT: i64 = 7 * 24 * 60 * 60_000;
/// After this long waiting in a direct chat, the person may start a new
/// encrypted chat instead: the other person's client may predate the rule.
pub const LET_IN_OFFER: i64 = 10 * 60_000;
/// What a test set the grace to, in milliseconds; `u64::MAX` for
/// [`LET_IN_GRACE`].
pub(crate) static GRACE_MS: AtomicU64 = AtomicU64::new(u64::MAX);

/// Let another account's member add a device after `grace` instead of a
/// minute, so a test need not wait.
#[cfg(any(test, feature = "test-support"))]
pub fn set_let_in_grace(grace: Duration) {
    GRACE_MS.store(
        grace.as_millis() as u64,
        std::sync::atomic::Ordering::Relaxed,
    );
}

/// How long a hand-off from a browser page is kept for the engine to use.
pub const HELD_FOR: Duration = Duration::from_secs(5 * 60);

/// How a device of the account was added (`docs/wire.md` 12.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AddedWith {
    First,
    Code,
    Passkey,
}

/// One device entry of the account record.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordDevice {
    /// 32 hex digits.
    #[serde(rename = "deviceId")]
    pub device_id: String,
    pub added: AddedWith,
    /// The passkey's name, when it was one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub passkey: Option<String>,
    /// Milliseconds since 1970.
    pub at: i64,
}

/// A verification mark this device set or removed, kept until the record
/// carries it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarkChange {
    pub account: String,
    /// Standard base64.
    pub identity_key: String,
    pub verified: bool,
    /// When the person changed it, in milliseconds.
    pub at: i64,
}

/// Reads a record's JSON text; anything but an object reads as an empty
/// record.
pub fn parse_record(json: &str) -> Map<String, Value> {
    match serde_json::from_str::<Value>(json) {
        Ok(Value::Object(m)) => m,
        _ => Map::new(),
    }
}

fn list(record: &Map<String, Value>, key: &str) -> Vec<Value> {
    record
        .get(key)
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn at_of(v: &Value) -> i64 {
    v.get("at").and_then(Value::as_i64).unwrap_or(0)
}

fn is_hex32(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// The record's device entries that are well formed.
pub fn record_devices(record: &Map<String, Value>) -> Vec<RecordDevice> {
    list(record, "devices")
        .into_iter()
        .filter_map(|d| serde_json::from_value::<RecordDevice>(d).ok())
        .filter(|d| is_hex32(&d.device_id))
        .collect()
}

/// A verified identity in the record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordMark {
    pub account: String,
    /// Standard base64.
    pub identity_key: String,
}

/// The verified identities the record carries.
pub fn record_verified(record: &Map<String, Value>) -> Vec<RecordMark> {
    list(record, "verified")
        .iter()
        .filter_map(|v| {
            Some(RecordMark {
                account: v.get("account")?.as_str()?.to_string(),
                identity_key: v.get("identityKey")?.as_str()?.to_string(),
            })
        })
        .collect()
}

/// What this device merges into the record.
#[derive(Clone, Debug, Default)]
pub struct RecordUpdate {
    /// The marks this device changed since its last write (all its marks
    /// when the record is new).
    pub marks: Vec<MarkChange>,
    /// This device's encrypted conversations, as the code handover carries
    /// them (`conversationId`, `groupId`, `peer`, `on`, `by`, `at`).
    pub conversations: Vec<Value>,
    pub devices: Vec<RecordDevice>,
    /// Devices the account has now: entries of other devices are dropped.
    pub current: Option<Vec<String>>,
    /// Now, in milliseconds: what was turned off long ago is dropped.
    pub now: Option<i64>,
}

/// Merges this device's changes into the server's record, keeping fields
/// this client does not know (`docs/wire.md` 12.4).
///
/// - Marks: only what this device changed counts, and per account the
///   newest of the record's mark, the record's removal and this device's
///   change wins. A removed mark stays as a dated removal (`unverified`, a
///   field older readers ignore), so another device's older "verified" does
///   not bring it back.
/// - Conversations: this device's entry wins unless the server's is newer
///   by `at`.
/// - Devices: entries are added or updated; with `current`, those of
///   devices the account no longer has are dropped. With `now`,
///   conversations turned off and removals more than [`RECORD_OFF_KEEP`]
///   old are dropped, so the record does not only grow.
pub fn merge_record(server: &Map<String, Value>, update: &RecordUpdate) -> Map<String, Value> {
    struct Entry {
        mark: Value,
        verified: bool,
        at: i64,
        mine: bool,
    }
    let mut newest: BTreeMap<String, Entry> = BTreeMap::new();
    let mut order: Vec<String> = Vec::new();
    let mut offer = |account: &str, entry: Entry, newest: &mut BTreeMap<String, Entry>| {
        let key = account.to_lowercase();
        let take = match newest.get(&key) {
            None => {
                order.push(key.clone());
                true
            }
            // On equal times this device's change wins: it is the one written.
            Some(held) => entry.at > held.at || (entry.at == held.at && entry.mine),
        };
        if take {
            newest.insert(key, entry);
        }
    };
    let valid = |v: &Value| {
        v.get("account").and_then(Value::as_str).is_some()
            && v.get("identityKey").and_then(Value::as_str).is_some()
    };
    for (key, verified) in [("verified", true), ("unverified", false)] {
        for v in list(server, key).into_iter().filter(valid) {
            let account = v["account"].as_str().unwrap_or_default().to_string();
            let at = at_of(&v);
            offer(
                &account,
                Entry {
                    mark: v,
                    verified,
                    at,
                    mine: false,
                },
                &mut newest,
            );
        }
    }
    for m in &update.marks {
        let mut mark = newest
            .get(&m.account.to_lowercase())
            .map(|e| e.mark.clone())
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({}));
        mark["account"] = json!(m.account);
        mark["identityKey"] = json!(m.identity_key);
        mark["at"] = json!(m.at);
        offer(
            &m.account,
            Entry {
                mark,
                verified: m.verified,
                at: m.at,
                mine: true,
            },
            &mut newest,
        );
    }
    let mut verified = Vec::new();
    let mut unverified = Vec::new();
    for key in &order {
        let Some(e) = newest.get(key) else { continue };
        if e.verified {
            verified.push(e.mark.clone());
        } else if update.now.is_none_or(|now| now - e.at < RECORD_OFF_KEEP) {
            unverified.push(e.mark.clone());
        }
    }

    let mut conversations: Vec<Value> = list(server, "conversations")
        .into_iter()
        .filter(|c| c.get("conversationId").and_then(Value::as_str).is_some())
        .collect();
    for c in &update.conversations {
        let Some(id) = c.get("conversationId").and_then(Value::as_str) else {
            continue;
        };
        match conversations
            .iter_mut()
            .find(|o| o["conversationId"].as_str() == Some(id))
        {
            Some(old) if at_of(old) > at_of(c) => {}
            Some(old) => {
                if let (Some(o), Some(n)) = (old.as_object_mut(), c.as_object()) {
                    for (k, v) in n {
                        o.insert(k.clone(), v.clone());
                    }
                }
            }
            None => conversations.push(c.clone()),
        }
    }
    if let Some(now) = update.now {
        conversations.retain(|c| {
            c.get("on") != Some(&Value::Bool(false)) || now - at_of(c) < RECORD_OFF_KEEP
        });
    }

    let raw = list(server, "devices");
    let mut devices: Vec<Value> = raw
        .into_iter()
        .filter(|d| {
            serde_json::from_value::<RecordDevice>(d.clone()).is_ok_and(|d| is_hex32(&d.device_id))
        })
        .collect();
    for d in &update.devices {
        let new = serde_json::to_value(d).expect("a device entry serialises");
        match devices
            .iter_mut()
            .find(|o| o["deviceId"].as_str() == Some(d.device_id.as_str()))
        {
            Some(old) => {
                if let (Some(o), Some(n)) = (old.as_object_mut(), new.as_object()) {
                    for (k, v) in n {
                        o.insert(k.clone(), v.clone());
                    }
                }
            }
            None => devices.push(new),
        }
    }
    if let Some(current) = &update.current {
        let current: BTreeSet<String> = current.iter().map(|d| d.to_lowercase()).collect();
        devices.retain(|d| {
            d["deviceId"]
                .as_str()
                .is_some_and(|id| current.contains(id))
        });
    }

    let mut out = server.clone();
    out.insert("verified".into(), Value::Array(verified));
    out.insert("unverified".into(), Value::Array(unverified));
    out.insert("conversations".into(), Value::Array(conversations));
    out.insert("devices".into(), Value::Array(devices));
    out
}

/// What a device holding the identity key knows when it signs the account's
/// next device list.
#[derive(Clone, Debug, Default)]
pub struct ListInputs {
    /// The devices of the newest list this device checked, or `None` when
    /// the server shows none (or it did not check).
    pub checked: Option<Vec<String>>,
    /// The devices in the server's directory.
    pub directory: Vec<String>,
    /// This device.
    pub own: String,
    /// This device checked a list of its account before: a missing one is
    /// withheld, and nothing is signed.
    pub seen_list: bool,
    /// A list named this device before: one that no longer does signed it
    /// out.
    pub was_listed: bool,
    /// Devices this device approved with a code that no list names yet.
    pub approved: Vec<String>,
}

/// The devices to sign into the account's next device list
/// (`docs/wire.md` 3.3), or `None` when this device signs none.
///
/// The list follows the newest list this device checked, never the server's
/// directory alone: a signed-out device keeps a valid certificate, so a
/// server that lists it in the directory again must not get it back into
/// the signed list, which members trust to let devices into conversations
/// (7.4.5). From the checked list it drops what the directory no longer has
/// (a device signed out), and it adds only this device when no list named it
/// yet (a device that just added itself, 12.3) and devices this device
/// approved itself.
pub fn next_device_list(input: &ListInputs) -> Option<Vec<String>> {
    let fold = |ids: &[String]| ids.iter().map(|d| d.to_lowercase()).collect::<Vec<_>>();
    let directory: BTreeSet<String> = fold(&input.directory).into_iter().collect();
    let own = input.own.to_lowercase();
    if !directory.contains(&own) {
        return None;
    }
    let base: Vec<String> = match &input.checked {
        Some(checked) => {
            let checked = fold(checked);
            if !checked.contains(&own) && input.was_listed {
                return None;
            }
            checked.into_iter().chain([own.clone()]).collect()
        }
        None if input.seen_list => return None,
        None => directory.iter().cloned().collect(),
    };
    let next: BTreeSet<String> = base
        .into_iter()
        .chain(fold(&input.approved))
        .filter(|d| directory.contains(d))
        .collect();
    Some(next.into_iter().collect())
}

/// The counter of a signed device list or an account record as encoded:
/// after the version byte, the account (a length byte and its bytes) and the
/// 32-byte identity key, a big-endian uint64. Both upload routes take it.
pub fn encoded_counter(bytes: &[u8]) -> Option<i64> {
    let at = 2 + usize::from(*bytes.get(1)?) + 32;
    let raw: [u8; 8] = bytes.get(at..at + 8)?.try_into().ok()?;
    i64::try_from(u64::from_be_bytes(raw))
        .ok()
        .filter(|c| *c <= super::core::MAX_RECORD_COUNTER as i64)
}

/// One device of an account in a conversation.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Waiting {
    pub account: String,
    pub device: String,
}

/// The devices of `account` that its newest signed list names and a
/// conversation lacks (`docs/wire.md` 7.4.5). `own` is this device, which
/// never adds itself.
pub fn devices_to_let_in(
    members: &[(String, String)],
    account: &str,
    listed: &[String],
    own: &str,
) -> Vec<Waiting> {
    let present: BTreeSet<String> = members
        .iter()
        .filter(|(a, _)| a.eq_ignore_ascii_case(account))
        .map(|(_, d)| d.to_lowercase())
        .collect();
    let listed: BTreeSet<String> = listed.iter().map(|d| d.to_lowercase()).collect();
    listed
        .into_iter()
        .filter(|d| *d != own.to_lowercase() && !present.contains(d))
        .map(|device| Waiting {
            account: account.to_string(),
            device,
        })
        .collect()
}

/// What a member remembers about devices waiting to be let in, by
/// conversation and device.
#[derive(Debug, Default)]
pub struct LetIn {
    /// When each device was first seen waiting.
    since: HashMap<String, Instant>,
    /// Until when a device that could not be added is left alone.
    failed: HashMap<String, Instant>,
}

fn let_in_key(scope: &str, d: &Waiting) -> String {
    format!("{scope}:{}:{}", d.account.to_lowercase(), d.device)
}

impl LetIn {
    /// Which waiting devices this member adds now: the account's own devices
    /// at once; another account's member (a direct chat's other person, or a
    /// group admin) only after the device waited `grace`. A device this member
    /// failed to add waits [`LET_IN_BACKOFF`].
    pub fn due(
        &mut self,
        waiting: Vec<Waiting>,
        own: bool,
        scope: &str,
        now: Instant,
        grace: Duration,
    ) -> Vec<Waiting> {
        waiting
            .into_iter()
            .filter(|d| {
                let key = let_in_key(scope, d);
                if self.failed.get(&key).is_some_and(|until| *until > now) {
                    return false;
                }
                if own {
                    return true;
                }
                let first = *self.since.entry(key).or_insert(now);
                now.duration_since(first) >= grace
            })
            .collect()
    }

    /// Records the outcome of adding devices: done ones are forgotten,
    /// failed ones back off.
    pub fn done(&mut self, scope: &str, devices: &[Waiting], ok: bool, now: Instant) {
        for d in devices {
            let key = let_in_key(scope, d);
            if ok {
                self.since.remove(&key);
                self.failed.remove(&key);
            } else {
                self.failed.insert(key, now + LET_IN_BACKOFF);
            }
        }
    }
}

/// Hand-offs a browser page returned with a sign-in, by server origin, until
/// the engine of that server uses one or it expires.
static HELD: Mutex<Vec<(String, Instant, PasskeyUnlock)>> = Mutex::new(Vec::new());

/// Keep a hand-off the sign-in page returned for `origin`'s engine, which
/// starts once the sign-in is done. One per origin; a newer one replaces it.
pub fn hold(origin: &str, unlock: PasskeyUnlock) {
    let mut held = HELD.lock().unwrap();
    held.retain(|(o, at, _)| o != origin && at.elapsed() < HELD_FOR);
    held.push((origin.to_string(), Instant::now(), unlock));
}

/// The hand-off held for `origin`, taken: it is used once.
pub fn take(origin: &str) -> Option<PasskeyUnlock> {
    let mut held = HELD.lock().unwrap();
    held.retain(|(_, at, _)| at.elapsed() < HELD_FOR);
    let i = held.iter().position(|(o, _, _)| o == origin)?;
    Some(held.remove(i).2)
}

/// Whether a hand-off is held for `origin`.
pub fn held(origin: &str) -> bool {
    HELD.lock()
        .unwrap()
        .iter()
        .any(|(o, at, _)| o == origin && at.elapsed() < HELD_FOR)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_device_list_follows_the_checked_list_not_the_directory() {
        // The server lists a signed-out device ("old") in its directory
        // again: it stays out of the next list.
        let next = next_device_list(&ListInputs {
            checked: Some(ids(&["aa", "me"])),
            directory: ids(&["aa", "me", "old"]),
            own: "me".into(),
            seen_list: true,
            was_listed: true,
            approved: vec![],
        });
        assert_eq!(next, Some(ids(&["aa", "me"])));
        // A device this one approved with a code goes in, while it is in
        // the directory.
        let next = next_device_list(&ListInputs {
            checked: Some(ids(&["aa", "me"])),
            directory: ids(&["aa", "me", "new"]),
            own: "me".into(),
            seen_list: true,
            was_listed: true,
            approved: ids(&["new", "gone"]),
        });
        assert_eq!(next, Some(ids(&["aa", "me", "new"])));
        // A device the directory dropped (signed out) leaves the list.
        let next = next_device_list(&ListInputs {
            checked: Some(ids(&["aa", "me"])),
            directory: ids(&["me"]),
            own: "me".into(),
            seen_list: true,
            was_listed: true,
            approved: vec![],
        });
        assert_eq!(next, Some(ids(&["me"])));
    }

    #[test]
    fn a_withheld_list_or_a_signed_out_device_signs_nothing() {
        // This device saw a list before: none now is the server withholding it.
        let withheld = ListInputs {
            checked: None,
            directory: ids(&["aa", "me", "old"]),
            own: "me".into(),
            seen_list: true,
            ..Default::default()
        };
        assert_eq!(next_device_list(&withheld), None);
        // A list named this device, the newest does not: it was signed out.
        let out = ListInputs {
            checked: Some(ids(&["aa"])),
            directory: ids(&["aa", "me"]),
            own: "me".into(),
            seen_list: true,
            was_listed: true,
            ..Default::default()
        };
        assert_eq!(next_device_list(&out), None);
        // A device that just added itself with a passkey goes on the list.
        let added = ListInputs {
            checked: Some(ids(&["aa"])),
            directory: ids(&["aa", "me"]),
            own: "me".into(),
            seen_list: false,
            was_listed: false,
            ..Default::default()
        };
        assert_eq!(next_device_list(&added), Some(ids(&["aa", "me"])));
        // An account that never had a list starts one from the directory.
        let first = ListInputs {
            checked: None,
            directory: ids(&["me", "aa"]),
            own: "me".into(),
            ..Default::default()
        };
        assert_eq!(next_device_list(&first), Some(ids(&["aa", "me"])));
        // Not in the directory: nothing.
        let gone = ListInputs {
            directory: ids(&["aa"]),
            own: "me".into(),
            ..Default::default()
        };
        assert_eq!(next_device_list(&gone), None);
    }

    fn mark(account: &str, verified: bool, at: i64) -> MarkChange {
        MarkChange {
            account: account.into(),
            identity_key: format!("key-{account}"),
            verified,
            at,
        }
    }

    #[test]
    fn a_removed_mark_stays_removed_against_an_older_verified() {
        // Device A verified Bob at 10; device B removed the mark at 20.
        let a = merge_record(
            &Map::new(),
            &RecordUpdate {
                marks: vec![mark("bob", true, 10)],
                ..Default::default()
            },
        );
        let b = merge_record(
            &a,
            &RecordUpdate {
                marks: vec![mark("bob", false, 20)],
                ..Default::default()
            },
        );
        assert!(record_verified(&b).is_empty());
        // A writes again with its old change: the newer removal holds.
        let again = merge_record(
            &b,
            &RecordUpdate {
                marks: vec![mark("bob", true, 10)],
                ..Default::default()
            },
        );
        assert!(record_verified(&again).is_empty());
        // A device that changed no mark leaves the record's marks alone.
        let c = merge_record(&a, &RecordUpdate::default());
        assert_eq!(record_verified(&c).len(), 1);
    }

    #[test]
    fn the_record_keeps_unknown_fields_and_prunes_what_is_gone() {
        let server = parse_record(
            r#"{"future": 1,
                "conversations": [{"conversationId": "c1", "groupId": "g", "peer": "bob", "on": false, "at": 0},
                                  {"conversationId": "c2", "groupId": "h", "peer": "eve", "on": true, "at": 50}],
                "devices": [{"deviceId": "00000000000000000000000000000001", "added": "first", "at": 1},
                            {"deviceId": "00000000000000000000000000000002", "added": "code", "at": 2, "extra": true}]}"#,
        );
        let merged = merge_record(
            &server,
            &RecordUpdate {
                conversations: vec![
                    json!({"conversationId": "c2", "groupId": "old", "peer": "eve", "on": true, "at": 10}),
                    json!({"conversationId": "c3", "groupId": "i", "peer": "dan", "on": true, "at": 70}),
                ],
                devices: vec![RecordDevice {
                    device_id: "00000000000000000000000000000003".into(),
                    added: AddedWith::Passkey,
                    passkey: Some("YubiKey".into()),
                    at: 3,
                }],
                current: Some(ids(&[
                    "00000000000000000000000000000002",
                    "00000000000000000000000000000003",
                ])),
                now: Some(RECORD_OFF_KEEP + 1),
                ..Default::default()
            },
        );
        assert_eq!(merged["future"], json!(1));
        let conversations = merged["conversations"].as_array().unwrap();
        // c1 was turned off long ago; c2's server entry is newer; c3 is new.
        assert_eq!(conversations.len(), 2);
        assert_eq!(conversations[0]["groupId"], json!("h"));
        assert_eq!(conversations[1]["conversationId"], json!("c3"));
        let devices = record_devices(&merged);
        assert_eq!(devices.len(), 2);
        assert_eq!(devices[1].passkey.as_deref(), Some("YubiKey"));
        assert_eq!(merged["devices"][0]["extra"], json!(true));
    }

    #[test]
    fn counters_are_read_where_the_core_writes_them() {
        let mut bytes = vec![1, 5];
        bytes.extend_from_slice(b"alice");
        bytes.extend_from_slice(&[7u8; 32]);
        bytes.extend_from_slice(&42u64.to_be_bytes());
        bytes.push(0);
        assert_eq!(encoded_counter(&bytes), Some(42));
        assert_eq!(encoded_counter(&bytes[..20]), None);
    }

    #[test]
    fn own_devices_let_in_at_once_others_after_the_grace() {
        let members = vec![
            ("alice".to_string(), "a1".to_string()),
            ("bob".to_string(), "b1".to_string()),
        ];
        let waiting = devices_to_let_in(&members, "alice", &ids(&["a1", "a2", "me"]), "me");
        assert_eq!(
            waiting,
            vec![Waiting {
                account: "alice".into(),
                device: "a2".into()
            }]
        );
        let mut state = LetIn::default();
        let t0 = Instant::now();
        let grace = Duration::from_secs(60);
        assert_eq!(state.due(waiting.clone(), true, "g", t0, grace).len(), 1);
        assert!(state.due(waiting.clone(), false, "g", t0, grace).is_empty());
        assert_eq!(
            state
                .due(waiting.clone(), false, "g", t0 + grace, grace)
                .len(),
            1
        );
        state.done("g", &waiting, false, t0 + grace);
        assert!(
            state
                .due(waiting.clone(), true, "g", t0 + grace, grace)
                .is_empty(),
            "a failed add backs off"
        );
    }
}
