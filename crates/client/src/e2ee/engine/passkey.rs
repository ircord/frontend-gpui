//! Adding a device with a passkey (ircord/issues#236, `docs/wire.md`
//! section 12), the account's device list now that every approved device
//! holds the identity key (3.3), and letting listed devices into
//! conversations (7.4.5). The rules themselves are pure, in
//! [`crate::e2ee::passkey`].
//!
//! A desktop app reaches a passkey only through a page in the system
//! browser, which seals the passkey's secret to a one-time key of this app
//! ([`crate::browser_sign_in`]); the core opens it and keeps the secret
//! inside. This app never seals a wrap: a passkey is turned on where the
//! browser prompts for it directly, in the web client.

use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use ircord_contract as c;
use serde_json::{Map, Value};

use super::super::core::{
    Conversation as CoreConversation, Device, DeviceId, DeviceList, Error as CoreError,
    GroupIdBytes, PasskeyUnlock,
};
use super::super::passkey::{
    self as rules, AddedWith, LetIn, ListInputs, MarkChange, RecordDevice, RecordUpdate, Waiting,
};
use super::super::vault::{Conversation, DeviceNotice, Notes, Record};
use super::{Engine, Inner, Result, api_err, key32, server_name};
use crate::api::ApiError;
use crate::api::e2ee::{bytes, encode};
use crate::store::Changes;
use crate::store::e2ee::{self as view, UnlockFailure, Unlocking, WrappedPasskey};

/// What the engine keeps in memory for this.
#[derive(Default)]
pub(super) struct Passkeys {
    /// The passkeys that can add devices, as last read.
    pub wraps: Option<c::E2EEWrappedPasskeys>,
    /// The account record as this device last opened it.
    pub record: Option<Map<String, Value>>,
    pub let_in: LetIn,
    /// Checked device lists by account (lower case), with when they were read.
    pub lists: HashMap<String, (Instant, Option<Vec<String>>)>,
    /// Devices noticed since this engine started.
    pub fresh: BTreeSet<String>,
    /// When the passkeys that can add devices were last read.
    pub wraps_read: Option<Instant>,
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn failure(e: CoreError) -> UnlockFailure {
    match e {
        CoreError::Passkey(_) => UnlockFailure::WrongAccount,
        e => UnlockFailure::Other(e.to_string()),
    }
}

impl Engine {
    /// The wait before another account's member lets a device in: a minute,
    /// or what a test set for this engine.
    fn grace(&self) -> Duration {
        match self.shared.grace_ms.load(Ordering::Relaxed) {
            u64::MAX => rules::LET_IN_GRACE,
            ms => Duration::from_millis(ms),
        }
    }

    /// How long this engine leaves a device it failed to add alone: ten
    /// minutes, or the grace a test set.
    fn backoff(&self) -> Duration {
        match self.shared.grace_ms.load(Ordering::Relaxed) {
            u64::MAX => rules::LET_IN_BACKOFF,
            ms => Duration::from_millis(ms),
        }
    }

    /// Let other accounts' devices in after `grace` instead of a minute (and
    /// try a failed add again after as long), so a test need not wait. This
    /// engine only.
    #[cfg(any(test, feature = "test-support"))]
    pub fn set_let_in_grace(&self, grace: Duration) {
        self.shared
            .grace_ms
            .store(grace.as_millis() as u64, Ordering::Relaxed);
    }

    // ---- What this device notes ----

    pub(super) fn notes(inner: &Inner) -> Notes {
        let (Some(vault), Some(device)) = (inner.vault.as_ref(), inner.device.as_ref()) else {
            return Notes::default();
        };
        let mut notes = vault.notes(&device.device_id().to_hex());
        notes.device = device.device_id().to_hex();
        notes
    }

    pub(super) fn save_notes(inner: &Inner, notes: &Notes) {
        if let Some(vault) = inner.vault.as_ref()
            && let Err(e) = vault.set_notes(notes)
        {
            log::warn!("e2ee: keep this device's notes: {e}");
        }
    }

    pub(super) fn with_notes(inner: &Inner, f: impl FnOnce(&mut Notes)) {
        let mut notes = Self::notes(inner);
        f(&mut notes);
        Self::save_notes(inner, &notes);
    }

    /// How this device was added, for its entry in the account record.
    pub(super) fn note_added(inner: &Inner, added: AddedWith, passkey: Option<String>) {
        let Some(id) = inner.device.as_ref().map(|d| d.device_id().to_hex()) else {
            return;
        };
        Self::with_notes(inner, |n| {
            n.added = Some(RecordDevice {
                device_id: id,
                added,
                passkey,
                at: now_ms(),
            });
        });
    }

    /// The person changed a verification mark: the record carries it.
    pub(super) fn note_mark(&self, inner: &Inner, account: &str) {
        let Some(pin) = inner
            .device
            .as_ref()
            .and_then(|d| d.trust().get(account).cloned())
        else {
            return;
        };
        let change = MarkChange {
            account: account.to_string(),
            identity_key: encode(&pin.identity_key),
            verified: pin.verified,
            at: now_ms(),
        };
        Self::with_notes(inner, |n| {
            n.marks.retain(|m| !m.account.eq_ignore_ascii_case(account));
            n.marks.push(change);
        });
        self.shared.record_dirty.store(true, Ordering::SeqCst);
    }

    // ---- Which passkeys can add devices ----

    /// Read which passkeys can add devices, and show them. `None` while the
    /// server does not answer (what was read before stays).
    pub(super) async fn refresh_wraps(&self, inner: &mut Inner) -> Option<c::E2EEWrappedPasskeys> {
        inner.passkeys.wraps_read = Some(Instant::now());
        let list = match self.api().e2ee_passkey_wraps().await {
            Ok(list) => list,
            // A backend from before passkey wraps.
            Err(ApiError::Http { status: 404, .. }) => c::E2EEWrappedPasskeys::default(),
            Err(e) => {
                log::debug!("e2ee: list passkey wraps: {e}");
                return inner.passkeys.wraps.clone();
            }
        };
        let mut vanished = false;
        if inner.device.is_some() {
            let had = Self::notes(inner).had_wraps;
            let has = !list.passkeys.is_empty();
            if has != had {
                Self::with_notes(inner, |n| n.had_wraps = has);
            }
            // A passkey was turned on elsewhere: the record follows this
            // device's marks and conversations from now on.
            if has && !had {
                self.shared.record_dirty.store(true, Ordering::SeqCst);
            }
            // The operator's password reset removes every passkey, and so
            // every wrap: said once, when no passkey is left at all.
            if had && !has {
                vanished = self
                    .api()
                    .passkeys()
                    .await
                    .is_ok_and(|p| p.passkeys.is_empty());
            }
        }
        let shown: Vec<WrappedPasskey> = list
            .passkeys
            .iter()
            .map(|p| WrappedPasskey {
                id: p.passkey_id.clone(),
                name: p.name.clone(),
            })
            .collect();
        inner.passkeys.wraps = Some(list.clone());
        let rp = list.rp_id.clone();
        self.change(|w| {
            if w.e2ee.passkeys.as_ref() == Some(&shown) && w.e2ee.passkey_rp == rp && !vanished {
                return Changes::default();
            }
            w.e2ee.passkeys = Some(shown);
            w.e2ee.passkey_rp = rp;
            w.e2ee.passkeys_vanished |= vanished;
            Changes::topic(view::TOPIC)
        });
        Some(list)
    }

    /// Stop a passkey adding devices. Devices it added keep their keys.
    pub fn turn_off_passkey(&self, passkey: &str) {
        let passkey = passkey.to_string();
        self.spawn(move |engine| async move {
            let mut inner = engine.shared.inner.lock().await;
            let last = inner
                .passkeys
                .wraps
                .as_ref()
                .is_some_and(|w| w.passkeys.iter().all(|p| p.passkey_id == passkey));
            if last {
                // Gone on purpose: no notice that the passkeys vanished.
                Self::with_notes(&inner, |n| n.had_wraps = false);
            }
            match engine.api().e2ee_delete_passkey_wrap(&passkey).await {
                Ok(()) | Err(ApiError::Http { status: 404, .. }) => {}
                Err(e) => engine.error("", Some(api_err(e))),
            }
            engine.refresh_wraps(&mut inner).await;
        });
    }

    /// The person read that the passkeys were removed, or that this device
    /// was added with a passkey.
    pub fn dismiss_passkey_notes(&self) {
        self.change(|w| {
            w.e2ee.passkeys_vanished = false;
            w.e2ee.added_with_passkey = false;
            Changes::topic(view::TOPIC)
        });
    }

    // ---- Adding this device with a passkey ----

    /// Add this device to the encrypted chats with what a browser page
    /// returned after a passkey prompt (`docs/wire.md` 12.5): it opens the
    /// wrap the server stores for that passkey, certifies this device, and
    /// finishes as an approved device does.
    pub fn add_with_handoff(&self, unlock: PasskeyUnlock) {
        self.change(|w| {
            w.e2ee.unlocking = Unlocking::Busy;
            Changes::topic(view::TOPIC)
        });
        self.spawn(move |engine| async move {
            let mut inner = engine.shared.inner.lock().await;
            let result = engine.unlock_now(&mut inner, &unlock).await;
            drop(unlock);
            engine.change(|w| {
                w.e2ee.unlocking = match &result {
                    Ok(()) => Unlocking::Idle,
                    Err(f) => Unlocking::Failed(f.clone()),
                };
                if result.is_ok() {
                    w.e2ee.added_with_passkey = true;
                }
                Changes::topic(view::TOPIC)
            });
            if let Err(f) = result {
                log::info!("e2ee: a passkey did not add this device: {f:?}");
            }
        });
    }

    /// The person opened the browser page and it did not come back with a
    /// secret: show why (or nothing, when they cancelled).
    pub fn unlock_failed(&self, failure: Option<UnlockFailure>) {
        self.change(|w| {
            w.e2ee.unlocking = failure.map_or(Unlocking::Idle, Unlocking::Failed);
            Changes::topic(view::TOPIC)
        });
    }

    /// The browser page for a passkey is open.
    pub fn unlock_started(&self) {
        self.change(|w| {
            w.e2ee.unlocking = Unlocking::Busy;
            Changes::topic(view::TOPIC)
        });
    }

    /// A hand-off the sign-in page returned, waiting for this engine: used
    /// once this device needs one.
    pub(super) async fn use_held_handoff(&self, inner: &mut Inner) {
        let origin = self.api().server().origin();
        if !super::super::passkey::held(&origin) {
            return;
        }
        let Some(unlock) = super::super::passkey::take(&origin) else {
            return;
        };
        // Not needed here: the secret goes at once instead of waiting in memory.
        if inner.device.as_ref().is_some_and(|d| d.holds_identity()) {
            drop(unlock);
            return;
        }
        self.change(|w| {
            w.e2ee.unlocking = Unlocking::Busy;
            Changes::topic(view::TOPIC)
        });
        let result = self.unlock_now(inner, &unlock).await;
        drop(unlock);
        self.change(|w| {
            w.e2ee.unlocking = match &result {
                Ok(()) => Unlocking::Idle,
                Err(f) => Unlocking::Failed(f.clone()),
            };
            w.e2ee.added_with_passkey |= result.is_ok();
            Changes::topic(view::TOPIC)
        });
    }

    async fn unlock_now(
        &self,
        inner: &mut Inner,
        unlock: &PasskeyUnlock,
    ) -> Result<(), UnlockFailure> {
        let other = |e: String| UnlockFailure::Other(e);
        let list = self
            .refresh_wraps(inner)
            .await
            .ok_or_else(|| other("the server did not say which passkeys can add devices".into()))?;
        // Without a relying-party ID the server has passkeys turned off, and
        // its wraps cannot be used.
        if list.passkeys.is_empty() || list.rp_id.is_none() {
            return Err(UnlockFailure::NoneOn);
        }
        // A forged hand-off opens nothing: only a wrap the server stores for
        // that credential is tried.
        let entry = list
            .passkeys
            .iter()
            .find(|p| bytes(&p.credential_id).is_ok_and(|id| id == unlock.credential_id))
            .cloned()
            .ok_or(UnlockFailure::WrongAccount)?;
        let wrap = self
            .api()
            .e2ee_passkey_wrap(&entry.passkey_id)
            .await
            .map_err(|e| other(api_err(e)))?;
        let wrap = bytes(&wrap.wrap).map_err(|e| other(api_err(e)))?;
        let directory = self
            .api()
            .e2ee_directory()
            .await
            .map_err(|e| other(api_err(e)))?;
        let identity = directory
            .identity
            .as_ref()
            .ok_or(UnlockFailure::WrongAccount)?;
        let key = key32(&identity.identity_key).map_err(other)?;
        // A device approved by an older version only takes the identity key;
        // one waiting for a code, or none yet, is added by the passkey.
        let added = inner
            .device
            .as_ref()
            .is_none_or(|d| d.certificate().is_none());
        match inner.device.as_mut() {
            // A passkey already gave it the key; what failed after is done now.
            Some(d) if d.holds_identity() => {
                return if Self::notes(inner).unlock_pending {
                    self.finish_unlock(inner).await.map_err(other)
                } else {
                    Ok(())
                };
            }
            Some(d) if d.account() != inner.account => {
                return Err(UnlockFailure::WrongAccount);
            }
            Some(d) => d.unlock_with_handoff(&wrap, unlock, key).map_err(failure)?,
            None => {
                let vault = inner
                    .vault
                    .as_ref()
                    .ok_or_else(|| other("no vault".into()))?;
                let device = Device::create_from_handoff(
                    vault.device_storage(),
                    &inner.account,
                    &wrap,
                    unlock,
                    key,
                )
                .map_err(failure)?;
                inner.device = Some(device);
            }
        }
        // The request for a code goes, so no device counts it as waiting.
        if let Some(id) = inner.waiting.take().and_then(|w| w.posted_id)
            && let Err(e) = self.api().e2ee_delete_approval(id).await
        {
            log::debug!("e2ee: take the approval request back: {e}");
        }
        inner.generation = identity.generation;
        inner.started = true;
        if added {
            Self::note_added(inner, AddedWith::Passkey, Some(entry.name.clone()));
        }
        // Devices this one finds from here on are noticed; those there now
        // are the account's. Until the rest is done, it is finished on every
        // sync.
        Self::with_notes(inner, |n| {
            n.known = Some(
                directory
                    .devices
                    .iter()
                    .map(|d| d.device_id.clone())
                    .collect(),
            );
            n.unlock_pending = true;
        });
        self.finish_unlock(inner).await.map_err(other)
    }

    /// Finish adding this device after a passkey gave it the identity key:
    /// publish it and a device list that adds it, take the account record,
    /// and note in the record how it was added. Safe to run again after a
    /// failure part way.
    async fn finish_unlock(&self, inner: &mut Inner) -> Result<()> {
        self.publish_device(inner).await?;
        self.publish_device_list(inner).await;
        if let Some(record) = self.read_record(inner).await {
            self.apply_record(inner, &record, true);
        }
        self.ready(inner).await;
        let records: Vec<Conversation> = inner
            .vault
            .as_ref()
            .map(|v| v.conversations().cloned().collect())
            .unwrap_or_default();
        for r in &records {
            self.publish_conversation(inner, r);
        }
        self.write_record(inner, Vec::new()).await;
        Self::with_notes(inner, |n| n.unlock_pending = false);
        Ok(())
    }

    /// A passkey unlock that failed part way (the server did not answer, the
    /// app quit) is finished on the next sync.
    pub(super) async fn finish_pending_unlock(&self, inner: &mut Inner) {
        let holds = inner
            .device
            .as_ref()
            .is_some_and(|d| d.holds_identity() && d.certificate().is_some());
        if !holds || !Self::notes(inner).unlock_pending {
            return;
        }
        match self.finish_unlock(inner).await {
            Ok(()) => self.change(|w| {
                w.e2ee.added_with_passkey = true;
                w.e2ee.unlocking = Unlocking::Idle;
                Changes::topic(view::TOPIC)
            }),
            Err(e) => log::info!("e2ee: finish adding this device: {e}"),
        }
    }

    /// Take what the account record carries, as a code approval's handover:
    /// the verified identities and the encrypted conversations. With
    /// `let_in`, after a passkey added this device: each conversation
    /// waits for a member to let this device in.
    fn apply_record(&self, inner: &mut Inner, record: &Map<String, Value>, let_in: bool) {
        let account = inner.account.clone();
        if let Some(device) = inner.device.as_mut() {
            for v in rules::record_verified(record) {
                if v.account == account {
                    continue;
                }
                let Ok(key) = key32(&v.identity_key) else {
                    continue;
                };
                // A pin that does not match stays as this device found it.
                if device.pin_identity(&v.account, key).is_ok() {
                    let _ = device.set_verified(&v.account, true);
                }
            }
        }
        let list = record
            .get("conversations")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let now = now_ms();
        let mut waiting = Vec::new();
        if let Some(vault) = inner.vault.as_mut() {
            for r in list {
                let Ok(r) = serde_json::from_value::<super::super::approval::ConversationRecord>(r)
                else {
                    continue;
                };
                let Some(c) = super::conversation_from_web(r) else {
                    continue;
                };
                if vault.conversation(&c.conversation).is_none() {
                    if let_in && c.on {
                        waiting.push(c.conversation.clone());
                    }
                    let _ = vault.put(Record::Conversation(c));
                }
            }
        }
        if !waiting.is_empty() {
            Self::with_notes(inner, |n| {
                for c in &waiting {
                    n.let_in.insert(c.clone(), now);
                }
            });
            self.publish_let_in(inner);
        }
    }

    /// Show which conversations this device waits to be let into, and stop
    /// waiting where it joined the group or waited too long.
    pub(super) fn publish_let_in(&self, inner: &Inner) {
        let mut notes = Self::notes(inner);
        let now = now_ms();
        let before = notes.let_in.len();
        notes.let_in.retain(|conversation, since| {
            if now - *since >= rules::LET_IN_WAIT {
                return false;
            }
            let joined = inner
                .vault
                .as_ref()
                .and_then(|v| v.conversation(conversation))
                .and_then(|c| c.group.as_deref())
                .and_then(|g| super::group_of(g).ok())
                .is_some_and(|g| inner.device.as_ref().is_some_and(|d| d.epoch(&g).is_ok()));
            !joined
        });
        if notes.let_in.len() != before {
            Self::save_notes(inner, &notes);
        }
        let shown: HashMap<String, i64> = notes.let_in.into_iter().collect();
        self.change(|w| {
            if w.e2ee.let_in == shown {
                return Changes::default();
            }
            w.e2ee.let_in = shown;
            Changes::topic(view::TOPIC)
        });
    }

    /// Whether this device waits to be let into `conversation`.
    pub(super) fn waiting_to_be_let_in(inner: &Inner, conversation: &str) -> bool {
        Self::notes(inner)
            .let_in
            .get(conversation)
            .is_some_and(|since| now_ms() - since < rules::LET_IN_WAIT)
    }

    /// Stop waiting to be let into a direct chat, and start a new encrypted
    /// chat there instead (after [`rules::LET_IN_OFFER`]).
    pub fn start_over(&self, conversation: &str) {
        let conversation = conversation.to_string();
        self.spawn(move |engine| async move {
            {
                let inner = engine.shared.inner.lock().await;
                Self::with_notes(&inner, |n| {
                    n.let_in.remove(&conversation);
                });
                engine.publish_let_in(&inner);
            }
            engine.start_chat(&conversation);
        });
    }

    // ---- The account record ----

    /// Open the account record the server keeps. `Some` of an empty map when
    /// there is none yet; `None` when it cannot be read or opened, so that
    /// nothing is written over it.
    pub(super) async fn read_record(&self, inner: &mut Inner) -> Option<Map<String, Value>> {
        if !inner.device.as_ref().is_some_and(|d| d.holds_identity()) {
            return None;
        }
        let stored = match self.api().e2ee_record().await {
            Ok(r) => r,
            Err(ApiError::Http { status: 404, .. }) => {
                return Some(inner.passkeys.record.clone().unwrap_or_default());
            }
            Err(e) => {
                log::debug!("e2ee: read the account record: {e}");
                return None;
            }
        };
        let blob = bytes(&stored.record).ok()?;
        match inner.device.as_mut()?.open_account_record(&blob) {
            Ok(opened) => {
                let record = rules::parse_record(&opened.json);
                inner.passkeys.record = Some(record.clone());
                Some(record)
            }
            // An older record than one this device opened, or another
            // identity's: not written over.
            Err(e) => {
                log::info!("e2ee: the account record does not open: {e}");
                None
            }
        }
    }

    /// Write the account record (`docs/wire.md` 12.4) when a passkey can add
    /// devices: merge this device's changes into the server's record and
    /// write it with the next counter; when another device wrote first, read,
    /// merge and write again. `devices` are entries to add.
    pub(super) async fn write_record(&self, inner: &mut Inner, devices: Vec<RecordDevice>) {
        if !inner.device.as_ref().is_some_and(|d| d.holds_identity()) {
            return;
        }
        let has_wraps = inner
            .passkeys
            .wraps
            .as_ref()
            .is_some_and(|w| !w.passkeys.is_empty());
        if !has_wraps {
            return;
        }
        let Ok(directory) = self.api().e2ee_directory().await else {
            return;
        };
        let Some(generation) = directory.identity.as_ref().map(|i| i.generation) else {
            return;
        };
        let current: Vec<String> = directory
            .devices
            .iter()
            .map(|d| d.device_id.clone())
            .collect();
        let notes = Self::notes(inner);
        let marks = notes.marks.clone();
        for _ in 0..3 {
            let Some(server) = self.read_record(inner).await else {
                return;
            };
            let fresh = server.is_empty();
            let mut extra = devices.clone();
            if let Some(own) = &notes.added
                && !rules::record_devices(&server)
                    .iter()
                    .any(|d| d.device_id == own.device_id)
            {
                extra.push(own.clone());
            }
            let mut all_marks = if fresh {
                self.all_marks(inner)
            } else {
                Vec::new()
            };
            all_marks.extend(marks.iter().cloned());
            let conversations: Vec<Value> = inner
                .vault
                .as_ref()
                .map(|v| {
                    v.conversations()
                        .map(|c| {
                            serde_json::to_value(super::conversation_for_web(c)).unwrap_or_default()
                        })
                        .collect()
                })
                .unwrap_or_default();
            let merged = rules::merge_record(
                &server,
                &RecordUpdate {
                    marks: all_marks,
                    conversations,
                    devices: extra,
                    current: Some(current.clone()),
                    now: Some(now_ms()),
                },
            );
            if !fresh && merged == server {
                self.clear_marks(inner, &marks);
                return;
            }
            let json = Value::Object(merged).to_string();
            let too_large = json.len() > rules::RECORD_MAX_BYTES;
            self.change(|w| {
                if w.e2ee.record_too_large == too_large {
                    return Changes::default();
                }
                w.e2ee.record_too_large = too_large;
                Changes::topic(view::TOPIC)
            });
            if too_large {
                log::warn!("e2ee: the account record is too large to write");
                return;
            }
            let Some(device) = inner.device.as_ref() else {
                return;
            };
            let sealed = match device.seal_account_record(&json) {
                Ok(s) => s,
                Err(e) => {
                    log::warn!("e2ee: seal the account record: {e}");
                    return;
                }
            };
            let Some(counter) = rules::encoded_counter(&sealed) else {
                return;
            };
            match self
                .api()
                .e2ee_put_record(generation, counter, &sealed)
                .await
            {
                Ok(stored) => {
                    // The counter is remembered only from a record opened as
                    // the server's.
                    if let (Ok(blob), Some(device)) = (bytes(&stored.record), inner.device.as_mut())
                        && let Ok(opened) = device.open_account_record(&blob)
                    {
                        inner.passkeys.record = Some(rules::parse_record(&opened.json));
                    }
                    self.clear_marks(inner, &marks);
                    self.publish_added(inner);
                    return;
                }
                Err(ApiError::Http { status: 409, .. }) => continue,
                Err(e) => {
                    log::info!("e2ee: write the account record: {e}");
                    return;
                }
            }
        }
    }

    /// All of this device's verification marks, for a record that does not
    /// exist yet.
    fn all_marks(&self, inner: &Inner) -> Vec<MarkChange> {
        let Some(device) = inner.device.as_ref() else {
            return Vec::new();
        };
        device
            .trust()
            .accounts()
            .filter(|(a, p)| *a != inner.account && p.verified)
            .map(|(a, p)| MarkChange {
                account: a.to_string(),
                identity_key: encode(&p.identity_key),
                verified: true,
                at: 0,
            })
            .collect()
    }

    /// Forget the mark changes a write carried; newer ones made meanwhile stay.
    fn clear_marks(&self, inner: &Inner, written: &[MarkChange]) {
        if written.is_empty() {
            return;
        }
        Self::with_notes(inner, |n| {
            n.marks.retain(|m| {
                !written
                    .iter()
                    .any(|w| w.account.eq_ignore_ascii_case(&m.account) && w.at == m.at)
            });
        });
    }

    /// Show how each of the account's devices was added, as the record says.
    pub(super) fn publish_added(&self, inner: &Inner) {
        let entries = inner
            .passkeys
            .record
            .as_ref()
            .map(rules::record_devices)
            .unwrap_or_default();
        let find = |id: &str| entries.iter().find(|d| d.device_id == id).cloned();
        self.change(|w| {
            let mut changed = false;
            for d in &mut w.e2ee.devices {
                let entry = find(&d.id);
                let (added, passkey) = (
                    entry.as_ref().map(|e| e.added),
                    entry.and_then(|e| e.passkey),
                );
                if d.added != added || d.passkey != passkey {
                    d.added = added;
                    d.passkey = passkey;
                    changed = true;
                }
            }
            for n in &mut w.e2ee.notices {
                let entry = find(&n.device);
                let (added, passkey) = (
                    entry.as_ref().map(|e| e.added),
                    entry.and_then(|e| e.passkey),
                );
                if n.added != added || n.passkey != passkey {
                    n.added = added;
                    n.passkey = passkey;
                    changed = true;
                }
            }
            if changed {
                Changes::topic(view::TOPIC)
            } else {
                Changes::default()
            }
        });
    }

    /// The record is written on the next sync when marks or encrypted
    /// conversations changed, once a passkey can add devices.
    pub(super) async fn write_record_if_changed(&self, inner: &mut Inner) {
        let has_wraps = inner
            .passkeys
            .wraps
            .as_ref()
            .is_some_and(|w| !w.passkeys.is_empty());
        if has_wraps && self.shared.record_dirty.swap(false, Ordering::SeqCst) {
            self.write_record(inner, Vec::new()).await;
        }
    }

    // ---- Devices this device did not add ----

    /// Notice a device of this account that this device did not add
    /// (`docs/wire.md` 12.4): it shows until dismissed and raises a system
    /// notification. The first look only learns the devices there are.
    pub(super) fn note_new_devices(&self, inner: &mut Inner, devices: &[c::E2EEDevice]) {
        let Some(me) = inner.device.as_ref().map(|d| d.device_id().to_hex()) else {
            return;
        };
        let mut notes = Self::notes(inner);
        let ids: Vec<String> = devices.iter().map(|d| d.device_id.clone()).collect();
        let Some(known) = notes.known.clone() else {
            notes.known = Some(ids);
            Self::save_notes(inner, &notes);
            return;
        };
        let fresh: Vec<DeviceNotice> = devices
            .iter()
            .filter(|d| d.device_id != me && !known.contains(&d.device_id))
            .map(|d| DeviceNotice {
                device: d.device_id.clone(),
                label: d
                    .label
                    .clone()
                    .filter(|l| !l.is_empty())
                    .unwrap_or_else(|| d.device_id.chars().take(8).collect()),
                at: Some(crate::store::parse_time(&d.created_at))
                    .filter(|t| *t > 0)
                    .unwrap_or_else(now_ms),
            })
            .collect();
        // The devices there now, and those this device approved that have
        // not published themselves yet; a device signed out is forgotten.
        let mut now_known: BTreeSet<String> = ids.into_iter().collect();
        now_known.extend(
            known
                .iter()
                .filter(|k| notes.approved.iter().any(|(d, _)| d == *k))
                .cloned(),
        );
        let unchanged = known.iter().cloned().collect::<BTreeSet<_>>() == now_known;
        if fresh.is_empty() && unchanged {
            self.show_notices(inner, &notes.notices);
            return;
        }
        notes.known = Some(now_known.into_iter().collect());
        notes
            .notices
            .retain(|n| !fresh.iter().any(|f| f.device == n.device));
        notes.notices.extend(fresh.iter().cloned());
        Self::save_notes(inner, &notes);
        inner
            .passkeys
            .fresh
            .extend(fresh.iter().map(|f| f.device.clone()));
        self.show_notices(inner, &notes.notices);
    }

    fn show_notices(&self, inner: &mut Inner, notices: &[DeviceNotice]) {
        let entries = inner
            .passkeys
            .record
            .as_ref()
            .map(rules::record_devices)
            .unwrap_or_default();
        let shown: Vec<view::DeviceNotice> = notices
            .iter()
            .map(|n| {
                let entry = entries.iter().find(|d| d.device_id == n.device);
                view::DeviceNotice {
                    device: n.device.clone(),
                    label: n.label.clone(),
                    at: n.at,
                    added: entry.map(|e| e.added),
                    passkey: entry.and_then(|e| e.passkey.clone()),
                    fresh: inner.passkeys.fresh.contains(&n.device),
                }
            })
            .collect();
        self.change(|w| {
            if w.e2ee.notices == shown {
                return Changes::default();
            }
            w.e2ee.notices = shown;
            Changes::topic(view::TOPIC)
        });
    }

    /// The person dismissed the notice of a device.
    pub fn dismiss_notice(&self, device: &str) {
        let device = device.to_string();
        self.spawn(move |engine| async move {
            let mut inner = engine.shared.inner.lock().await;
            let mut notes = Self::notes(&inner);
            notes.notices.retain(|n| n.device != device);
            Self::save_notes(&inner, &notes);
            engine.show_notices(&mut inner, &notes.notices);
        });
    }

    // ---- The account's device list ----

    /// A device that holds the identity key signs the account's current
    /// devices (`docs/wire.md` 3.3), following the newest list it checked,
    /// never the server's directory ([`rules::next_device_list`]). Several
    /// devices hold the key, so signing records nothing: this device records
    /// a list only by checking the one the server kept, and when the server
    /// refuses its list it reads the newest one and signs again on top.
    pub(super) async fn publish_device_list(&self, inner: &mut Inner) {
        if !inner
            .device
            .as_ref()
            .is_some_and(|d| d.holds_identity() && d.certificate().is_some())
        {
            return;
        }
        for _ in 0..3 {
            let Ok(directory) = self.api().e2ee_directory().await else {
                return;
            };
            // What this device knew before reading the server's list now.
            let notes = Self::notes(inner);
            let Some(device) = inner.device.as_ref() else {
                return;
            };
            let own = device.device_id().to_hex();
            let others = directory.devices.iter().any(|d| d.device_id != own);
            // A device from before these notes counts as having seen a list
            // when its core recorded one, and as named in it when it is not
            // alone (the first device signed every approved device in).
            let core_saw = !notes.saw_list && device.trust().device_list(&inner.account).is_some();
            let checked = self.check_own_list(inner, directory.device_list.as_ref());
            let Some(device) = inner.device.as_ref() else {
                return;
            };
            let now = now_ms();
            let approved: Vec<String> = notes
                .approved
                .iter()
                .filter(|(_, at)| now - at < rules::APPROVED_KEEP)
                .map(|(d, _)| d.clone())
                .collect();
            let inputs = ListInputs {
                checked: checked.clone(),
                directory: directory
                    .devices
                    .iter()
                    .map(|d| d.device_id.clone())
                    .collect(),
                own: own.clone(),
                seen_list: notes.saw_list || core_saw,
                was_listed: notes.was_listed || (core_saw && others),
                approved,
            };
            let Some(ids) = rules::next_device_list(&inputs) else {
                return;
            };
            if checked.as_ref().is_some_and(|c| {
                let mut c: Vec<String> = c.iter().map(|d| d.to_lowercase()).collect();
                c.sort();
                c == ids
            }) {
                return;
            }
            let devices: Vec<DeviceId> = ids
                .iter()
                .filter_map(|d| DeviceId::from_hex(d).ok())
                .collect();
            let list = match device.sign_device_list(&devices) {
                Ok(list) => list,
                Err(e) => {
                    log::warn!("e2ee: sign the device list: {e}");
                    return;
                }
            };
            let counter = DeviceList::from_bytes(&list).map_or(1, |l| l.counter as i64);
            match self.api().e2ee_put_device_list(&list, counter).await {
                Ok(()) => {
                    // Recorded only by checking what the server kept.
                    if let Ok(d) = self.api().e2ee_directory().await {
                        self.check_own_list(inner, d.device_list.as_ref());
                    }
                    return;
                }
                // Another device signed the same counter first.
                Err(ApiError::Http { status: 409, .. }) => continue,
                Err(e) => {
                    log::info!("e2ee: publish the device list: {e}");
                    return;
                }
            }
        }
    }

    /// Check the account's own list as the server shows it, and note what it
    /// says. `None` when there is none, or it does not check (an older one
    /// than this device saw).
    fn check_own_list(
        &self,
        inner: &mut Inner,
        list: Option<&c::E2EEDeviceList>,
    ) -> Option<Vec<String>> {
        let blob = bytes(&list?.list).ok()?;
        let device = inner.device.as_mut()?;
        let checked = device.check_device_list(&blob).ok()?;
        let ids: Vec<String> = checked.devices.iter().map(|d| d.to_hex()).collect();
        let own = device.device_id().to_hex();
        let named: BTreeSet<&String> = ids.iter().collect();
        let mut notes = Self::notes(inner);
        let before = notes.clone();
        notes.saw_list = true;
        notes.was_listed |= named.contains(&own);
        notes.approved.retain(|(d, _)| !named.contains(d));
        if notes != before {
            Self::save_notes(inner, &notes);
        }
        inner.to_add.retain(|d| !named.contains(d));
        let key = inner.account.to_lowercase();
        inner
            .passkeys
            .lists
            .insert(key, (Instant::now(), Some(ids.clone())));
        Some(ids)
    }

    // ---- Letting listed devices in ----

    /// The devices an account's newest signed list names, checked. The
    /// account's own list is read once per pass; another account's (which may
    /// come over IRC from its server) once per grace: a device it names waits
    /// that long for its own account's devices anyway.
    async fn listed_devices(
        &self,
        inner: &mut Inner,
        account: &str,
        fresh: bool,
    ) -> Option<Vec<String>> {
        let key = account.to_lowercase();
        let own = account.eq_ignore_ascii_case(&inner.account);
        if !fresh
            && let Some((at, devices)) = inner.passkeys.lists.get(&key)
            && at.elapsed() < self.grace()
        {
            return devices.clone();
        }
        if own {
            let list = self.api().e2ee_directory().await.ok()?.device_list;
            return self.check_own_list(inner, list.as_ref());
        }
        let dir = self.api().e2ee_account(account).await.ok();
        let devices = dir
            .and_then(|d| d.device_list)
            .and_then(|l| bytes(&l.list).ok())
            .and_then(|blob| inner.device.as_mut()?.check_device_list(&blob).ok())
            .map(|l| l.devices.iter().map(|d| d.to_hex()).collect::<Vec<_>>());
        inner
            .passkeys
            .lists
            .insert(key, (Instant::now(), devices.clone()));
        devices
    }

    /// The rule for letting a device into conversations (`docs/wire.md`
    /// 7.4.5): when an account's newest signed device list names a device
    /// that a conversation lacks, the account's own devices add it at once;
    /// the other person in a direct chat, or an admin in a group, after a
    /// minute. Only a device the checked list names is added, and the core
    /// checks its key package under the pinned identity key.
    pub(super) async fn let_in_listed(&self, inner: &mut Inner) {
        let Some(device) = inner.device.as_ref() else {
            return;
        };
        if device.certificate().is_none() {
            return;
        }
        let own = device.device_id().to_hex();
        let account = inner.account.clone();
        let conversations = device.conversations().unwrap_or_default();
        let mut targets: Vec<(GroupIdBytes, Vec<String>)> = Vec::new();
        for c in conversations {
            match c {
                CoreConversation::Dm { group_id, peer } => {
                    targets.push((group_id, vec![account.clone(), peer]));
                }
                CoreConversation::Group { group_id, .. } => {
                    let mut accounts = vec![account.clone()];
                    if Self::is_admin(inner, &group_id) {
                        let members = inner
                            .device
                            .as_ref()
                            .and_then(|d| d.members(&group_id).ok())
                            .unwrap_or_default();
                        let others: BTreeSet<String> = members
                            .into_iter()
                            .map(|m| m.account)
                            .filter(|a| !a.eq_ignore_ascii_case(&account))
                            .collect();
                        accounts.extend(others);
                    }
                    targets.push((group_id, accounts));
                }
            }
        }
        let mut own_read = false;
        for (group, accounts) in targets {
            // A chat carried over IRC that this account has not joined, or one
            // whose group this device is not in, is not its to change.
            if let Some(chat) = Self::chat(inner, &group)
                && chat.state != c::E2EEChatState::Joined
            {
                continue;
            }
            let Some(members) = inner.device.as_ref().and_then(|d| d.members(&group).ok()) else {
                continue;
            };
            let members: Vec<(String, String)> = members
                .into_iter()
                .map(|m| (m.account, m.device_id.to_hex()))
                .collect();
            let scope = super::group_hex(&group);
            for person in accounts {
                let mine = person.eq_ignore_ascii_case(&account);
                let fresh = mine && !own_read;
                own_read |= mine;
                let Some(listed) = self.listed_devices(inner, &person, fresh).await else {
                    continue;
                };
                let waiting = rules::devices_to_let_in(&members, &person, &listed, &own);
                let due =
                    inner
                        .passkeys
                        .let_in
                        .due(waiting, mine, &scope, Instant::now(), self.grace());
                if due.is_empty() {
                    continue;
                }
                let ok = self.add_listed(inner, &group, &person, &due).await;
                let backoff = self.backoff();
                inner
                    .passkeys
                    .let_in
                    .done(&scope, &due, ok, Instant::now(), backoff);
            }
        }
    }

    /// Add `due` devices of `account` to `group`, with key packages claimed
    /// now. Returns whether the commit went in.
    async fn add_listed(
        &self,
        inner: &mut Inner,
        group: &GroupIdBytes,
        account: &str,
        due: &[Waiting],
    ) -> bool {
        let Ok(claim) = self.api().e2ee_claim(account).await else {
            return false;
        };
        // Each package's own certificate says which device it is: only the
        // due devices of this account that its checked list names go in,
        // whatever the server labelled them (`docs/wire.md` 7.4.5).
        let wanted: BTreeSet<String> = due.iter().map(|d| d.device.clone()).collect();
        let Some(device) = inner.device.as_mut() else {
            return false;
        };
        let vetted = super::vet_claim(device, account, &claim, None, Some(&wanted));
        if vetted.is_empty() {
            return false;
        }
        let devices: Vec<String> = vetted.iter().map(|v| v.device.device_id.to_hex()).collect();
        let (packages, expected) = super::split(vetted);
        if Self::chat(inner, group).is_some() {
            if self.settle(inner, group).await.is_err() {
                return false;
            }
            let Some(device) = inner.device.as_mut() else {
                return false;
            };
            let commit = match device.add_devices(group, &packages, &expected) {
                Ok(c) => c,
                Err(e) => {
                    log::info!("e2ee: let a device in: {e}");
                    return false;
                }
            };
            let body = c::E2EEChatCommitInputBody {
                added: Some(vec![account.to_string()]),
                ..Default::default()
            };
            return self
                .send_commit(inner, group, commit, body)
                .await
                .unwrap_or(false);
        }
        // A direct chat on this server: through its group log.
        self.sync_group(inner, group).await;
        let Some(device) = inner.device.as_mut() else {
            return false;
        };
        let commit = match device.add_devices(group, &packages, &expected) {
            Ok(c) => c,
            Err(e) => {
                log::info!("e2ee: let a device in: {e}");
                return false;
            }
        };
        let welcomes = commit.welcome.as_deref().map(|w| {
            devices
                .iter()
                .map(|id| c::E2EEWelcomeInput {
                    account: account.to_string(),
                    device_id: id.clone(),
                    welcome: encode(w),
                })
                .collect()
        });
        let body = c::E2EECommitInputBody {
            epoch: commit.epoch as i64,
            commit: encode(&commit.commit),
            group_info: commit.group_info.as_deref().map(encode),
            welcomes,
        };
        let name = server_name(inner.vault.as_ref(), group);
        let ok = self.api().e2ee_commit(&name, &body).await.is_ok();
        if let Some(device) = inner.device.as_mut() {
            if ok {
                let _ = device.confirm_commit(group);
            } else {
                let _ = device.discard_commit(group);
            }
        }
        ok
    }

    /// A device this one approved with a code: the next list it signs names
    /// it, for a day at most, and the record notes how it was added.
    pub(super) fn note_approved(inner: &Inner, device: &str) {
        let now = now_ms();
        Self::with_notes(inner, |n| {
            n.approved.retain(|(d, _)| d != device);
            n.approved.push((device.to_string(), now));
            if let Some(known) = n.known.as_mut()
                && !known.iter().any(|k| k == device)
            {
                known.push(device.to_string());
            }
        });
    }

    /// The record entry of a device approved with a code.
    pub(super) fn code_entry(device: &str) -> RecordDevice {
        RecordDevice {
            device_id: device.to_string(),
            added: AddedWith::Code,
            passkey: None,
            at: now_ms(),
        }
    }

    /// A removed device is no longer vouched for.
    pub(super) fn forget_approval(inner: &Inner, device: &str) {
        Self::with_notes(inner, |n| n.approved.retain(|(d, _)| d != device));
    }
}
