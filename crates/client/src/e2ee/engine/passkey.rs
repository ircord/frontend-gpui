//! Adding a device with a passkey (ircord/issues#236, `docs/wire.md`
//! section 12), the account's device list now that every approved device
//! holds the identity key (3.3), and letting listed devices into
//! conversations and signed-out ones out (7.4.5). Which devices those are
//! is the core's decision (admission), from the server's answers as they
//! arrived; this side fetches, sends and shows. The record's rules are
//! pure, in [`crate::e2ee::passkey`].
//!
//! A desktop app reaches a passkey only through a page in the system
//! browser, which seals the passkey's secret to a one-time key of this app
//! ([`crate::browser_sign_in`]); the core opens it and keeps the secret
//! inside. Such a result only opens a wrap the server stores, except one
//! that carries the hand-off secret this app got from its server for
//! turning that passkey on (`docs/wire.md` 12.5.1): only that one seals a
//! wrap ([`Engine::turn_on_passkey`]).

use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::Ordering;
use std::time::Instant;

use ircord_contract as c;
use serde_json::{Map, Value};

use super::super::core::{
    Admission, Commit, Conversation as CoreConversation, Device, Error as CoreError, GroupIdBytes,
    ListRefused, ListState, ListStep, PasskeyUnlock, REMOVE_GRACE_MS,
};
use super::super::passkey::{self as rules, AddedWith, MarkChange, RecordDevice, RecordUpdate};
use super::super::vault::{Conversation, DeviceNotice, Notes, Record};
use super::{Engine, Inner, Result, api_err, key32, server_name};
use crate::api::ApiError;
use crate::api::e2ee::{bytes, encode};
use crate::browser_sign_in::TurnOnResult;
use crate::store::Changes;
use crate::store::e2ee::{
    self as view, AccountPasskey, TurnOnFailure, TurningOn, UnlockFailure, Unlocking,
    WrappedPasskey,
};

/// What the engine keeps in memory for this.
#[derive(Default)]
pub(super) struct Passkeys {
    /// The passkeys that can add devices, as last read.
    pub wraps: Option<c::E2EEWrappedPasskeys>,
    /// The account record as this device last opened it.
    pub record: Option<Map<String, Value>>,
    /// When another account's directory was last read for letting its
    /// devices in.
    pub read: HashMap<String, Instant>,
    /// Adds and removals that failed, by (group, account, removal), with
    /// when: they wait before the next try.
    pub failed: HashMap<(String, String, bool), Instant>,
    /// Devices noticed since this engine started.
    pub fresh: BTreeSet<String>,
    /// When the passkeys that can add devices were last read.
    pub wraps_read: Option<Instant>,
    /// When all the account's passkeys were last read.
    pub all_read: Option<Instant>,
}

/// How often a device holding the identity key reads all the account's
/// passkeys while Settings does not ask for them.
const ALL_PASSKEYS_EVERY: std::time::Duration = std::time::Duration::from_secs(10 * 60);

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// The account record as read for a device that needs it.
enum RecordRead {
    /// Opened, or none stored yet (an empty record).
    Opened(Map<String, Value>),
    /// Stored but not for this device: an older one than it opened, or
    /// another identity's.
    Refused,
    /// The server did not answer.
    Failed,
}

fn failure(e: CoreError) -> UnlockFailure {
    match e {
        CoreError::Passkey(_) => UnlockFailure::WrongAccount,
        e => UnlockFailure::Other(e.to_string()),
    }
}

impl Engine {
    /// The time the core is told, in milliseconds: the clock, moved on
    /// by a test engine ([`Engine::hurry_let_in`]).
    pub(super) fn clock(&self) -> u64 {
        now_ms() as u64 + self.shared.skew_ms.load(Ordering::Relaxed)
    }

    /// Have each pass of letting devices in come after every wait the core
    /// keeps (a minute before another account's member adds a device, ten
    /// before it removes one), and try a failed add again at once, so a test
    /// need not wait. This engine only. The clock moves for every call to
    /// the core, so it also ages what the core times by it: after 144
    /// passes, a device this engine certified drops out of the lists it
    /// signs (a day, `CERTIFIED_KEEP_MS`).
    #[cfg(any(test, feature = "test-support"))]
    pub fn hurry_let_in(&self) {
        self.shared.hurry.store(true, Ordering::Relaxed);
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
        // A device holding the identity key can turn any of the account's
        // passkeys on, so it reads them all: when Settings shows them, when
        // the passkeys that can add devices changed, and now and then.
        let holds = inner.device.as_ref().is_some_and(|d| d.holds_identity());
        let ids = |l: &c::E2EEWrappedPasskeys| -> Vec<String> {
            l.passkeys.iter().map(|p| p.passkey_id.clone()).collect()
        };
        let changed = inner.passkeys.wraps.as_ref().map(ids) != Some(ids(&list));
        let since = inner.passkeys.all_read.map(|at| at.elapsed());
        // Settings asks on every frame it draws: once in a few seconds is
        // enough.
        let wanted = self.shared.passkeys_wanted.swap(false, Ordering::SeqCst)
            && since.is_none_or(|s| s >= std::time::Duration::from_secs(2));
        let due = since.is_none_or(|s| s >= ALL_PASSKEYS_EVERY);
        let all = if holds && (wanted || changed || due) {
            inner.passkeys.all_read = Some(Instant::now());
            match self.api().passkeys().await {
                Ok(p) => Some(p.passkeys),
                Err(e) => {
                    log::debug!("e2ee: list passkeys: {e}");
                    // Tried again on the next sync.
                    inner.passkeys.all_read = None;
                    None
                }
            }
        } else {
            None
        };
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
            // every wrap: said once, when no passkey is left at all. Not
            // while a passkey is turned off or removed here on purpose.
            let leaving = self.shared.passkeys_leaving.load(Ordering::SeqCst) > 0;
            if had && !has && !leaving {
                vanished = match &all {
                    Some(all) => all.is_empty(),
                    None => self
                        .api()
                        .passkeys()
                        .await
                        .is_ok_and(|p| p.passkeys.is_empty()),
                };
            }
        }
        let all: Option<Vec<AccountPasskey>> = all.map(|all| {
            all.into_iter()
                .map(|p| AccountPasskey {
                    id: p.id,
                    name: p.name,
                })
                .collect()
        });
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
            // What could not be read stays as it was; a device without the
            // identity key shows none.
            let all = match all {
                Some(all) => Some(all),
                None if holds => w.e2ee.account_passkeys.clone(),
                None => None,
            };
            if w.e2ee.passkeys.as_ref() == Some(&shown)
                && w.e2ee.passkey_rp == rp
                && w.e2ee.account_passkeys == all
                && !vanished
            {
                return Changes::default();
            }
            w.e2ee.passkeys = Some(shown);
            w.e2ee.passkey_rp = rp;
            w.e2ee.account_passkeys = all;
            w.e2ee.passkeys_vanished |= vanished;
            Changes::topic(view::TOPIC)
        });
        Some(list)
    }

    /// Stop a passkey adding devices. Devices it added keep their keys.
    /// Also called before the passkey itself is removed, whose wrap goes
    /// with it: from this call until the task has read the wraps again, the
    /// wraps going is never taken for the passkeys vanishing, even by a sync
    /// that holds the engine now.
    pub fn turn_off_passkey(&self, passkey: &str) {
        let passkey = passkey.to_string();
        self.shared.passkeys_leaving.fetch_add(1, Ordering::SeqCst);
        self.spawn(move |engine| async move {
            // Counted out however the task ends.
            let _left = Leaving(engine.clone());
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

    // ---- Turning a passkey on from this device ----

    /// Settings is showing the account's passkeys: read them again on the
    /// next sync, which this asks for.
    pub fn want_passkeys(&self) {
        self.shared.passkeys_wanted.store(true, Ordering::SeqCst);
        self.poke();
    }

    /// The browser page for turning `passkey` on is open.
    pub fn turn_on_started(&self, passkey: &str) {
        let passkey = passkey.to_string();
        self.change(|w| {
            w.e2ee.turning_on = TurningOn::Busy { passkey };
            Changes::topic(view::TOPIC)
        });
    }

    /// Turning `passkey` on ended before a wrap could be sealed: show why,
    /// or nothing when the person cancelled.
    pub fn turn_on_failed(&self, passkey: &str, failure: Option<TurnOnFailure>) {
        let passkey = passkey.to_string();
        self.change(|w| {
            w.e2ee.turning_on = match failure {
                Some(failure) => TurningOn::Failed { passkey, failure },
                None => TurningOn::Idle,
            };
            Changes::topic(view::TOPIC)
        });
    }

    /// Let a passkey add devices, with what the browser page returned for
    /// it (`docs/wire.md` 12.5.1): seal the identity key under the passkey's
    /// output, store it for that passkey, check that the server names that
    /// passkey's credential for it (removing the wrap again when it does
    /// not, as the web client does), then write the account record.
    pub fn turn_on_passkey(&self, result: TurnOnResult) {
        let passkey = result.passkey.clone();
        {
            let passkey = passkey.clone();
            self.change(|w| {
                w.e2ee.turning_on = TurningOn::Storing { passkey };
                Changes::topic(view::TOPIC)
            });
        }
        self.spawn(move |engine| async move {
            let mut inner = engine.shared.inner.lock().await;
            let outcome = engine.turn_on_now(&mut inner, &result).await;
            drop(result);
            if let Err(f) = &outcome {
                log::info!("e2ee: a passkey was not turned on: {f:?}");
            }
            engine.change(|w| {
                w.e2ee.turning_on = match outcome {
                    Ok(()) => TurningOn::Done { passkey },
                    Err(failure) => TurningOn::Failed { passkey, failure },
                };
                Changes::topic(view::TOPIC)
            });
        });
    }

    async fn turn_on_now(
        &self,
        inner: &mut Inner,
        result: &TurnOnResult,
    ) -> Result<(), TurnOnFailure> {
        let other = |e: String| TurnOnFailure::Other(e);
        let Some((device, key)) = inner
            .device
            .as_ref()
            .filter(|d| d.holds_identity())
            .and_then(|d| Some((d, d.identity_key()?)))
        else {
            return Err(TurnOnFailure::NeedsKey);
        };
        // The identity this device holds must be the account's current one:
        // after a fresh start elsewhere, a wrap of the old one would open for
        // no new device.
        let generation = self
            .api()
            .e2ee_directory()
            .await
            .map_err(|e| other(api_err(e)))?
            .identity
            .filter(|i| key32(&i.identity_key).is_ok_and(|k| k == key))
            .map(|i| i.generation)
            .ok_or(TurnOnFailure::NeedsKey)?;
        let wrap = device
            .seal_passkey_wrap_from_handoff(&result.unlock)
            .map_err(|e| other(e.to_string()))?;
        self.api()
            .e2ee_put_passkey_wrap(&result.passkey, generation, &wrap)
            .await
            .map_err(|e| other(api_err(e)))?;
        // The server stores the wrap without reading it: a wrap stored under
        // another passkey than its credential's could never be opened, and
        // removing the passkey that made it would not remove it.
        let list = match self.api().e2ee_passkey_wraps().await {
            Ok(list) => list,
            Err(e) => {
                log::debug!("e2ee: check the stored wrap: {e}");
                self.refresh_wraps(inner).await;
                return Err(TurnOnFailure::CheckFailed);
            }
        };
        let stored = list
            .passkeys
            .iter()
            .find(|p| p.passkey_id == result.passkey);
        if !stored.is_some_and(|p| {
            bytes(&p.credential_id).is_ok_and(|id| id == result.unlock.credential_id)
        }) {
            if let Err(e) = self.api().e2ee_delete_passkey_wrap(&result.passkey).await {
                log::warn!("e2ee: remove a wrap of another passkey: {e}");
            }
            self.refresh_wraps(inner).await;
            return Err(TurnOnFailure::WhichPasskey);
        }
        self.refresh_wraps(inner).await;
        // A device that joins with this passkey learns the chats from the
        // record: one that could not be written now is tried on a later sync.
        if !self.write_record(inner, Vec::new()).await {
            self.shared.record_dirty.store(true, Ordering::SeqCst);
        }
        Ok(())
    }

    /// The person read that a passkey was turned on, or why not.
    pub fn dismiss_turn_on(&self) {
        self.change(|w| {
            w.e2ee.turning_on = TurningOn::Idle;
            Changes::topic(view::TOPIC)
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
        // Noted before anything else can fail: until the rest is done, it is
        // finished on every sync, also after a restart. Devices this one
        // finds from here on are noticed; those there now are the account's.
        if added {
            Self::note_added(inner, AddedWith::Passkey, Some(entry.name.clone()));
        }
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
        inner.generation = identity.generation;
        inner.started = true;
        // The requests for a code go, so no device counts one as waiting.
        for id in inner
            .waiting
            .take()
            .map(|w| w.posted_ids)
            .unwrap_or_default()
        {
            if let Err(e) = self.api().e2ee_delete_approval(id).await {
                log::debug!("e2ee: take the approval request back: {e}");
            }
        }
        self.finish_unlock(inner).await.map_err(other)
    }

    /// Finish adding this device after a passkey gave it the identity key:
    /// publish it and a device list that adds it, take the account record,
    /// and note in the record how it was added. Safe to run again after a
    /// failure part way.
    async fn finish_unlock(&self, inner: &mut Inner) -> Result<()> {
        // The record first: opening it anchors the device list it carries
        // (`docs/wire.md` 3.3), which this device then signs on top of.
        let record = match self.fetch_record(inner).await {
            RecordRead::Opened(record) => Some(record),
            // Tried again on the next sync: without the record this device
            // would not know which chats are encrypted.
            RecordRead::Failed => return Err("the account record could not be read".into()),
            // One that does not open stays unread; another device rewrites it.
            RecordRead::Refused => None,
        };
        self.publish_device(inner).await?;
        self.publish_device_list(inner, None).await;
        if let Some(record) = record {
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
        if !self.write_record(inner, Vec::new()).await {
            self.shared.record_dirty.store(true, Ordering::SeqCst);
        }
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
        match self.fetch_record(inner).await {
            RecordRead::Opened(record) => Some(record),
            RecordRead::Refused | RecordRead::Failed => None,
        }
    }

    /// Read and open the account record, saying why when there is none.
    async fn fetch_record(&self, inner: &mut Inner) -> RecordRead {
        if !inner.device.as_ref().is_some_and(|d| d.holds_identity()) {
            return RecordRead::Refused;
        }
        let stored = match self.api().e2ee_record().await {
            Ok(r) => r,
            Err(ApiError::Http { status: 404, .. }) => {
                return RecordRead::Opened(inner.passkeys.record.clone().unwrap_or_default());
            }
            Err(e) => {
                log::debug!("e2ee: read the account record: {e}");
                return RecordRead::Failed;
            }
        };
        let (Ok(blob), Some(device)) = (bytes(&stored.record), inner.device.as_mut()) else {
            return RecordRead::Refused;
        };
        match device.open_account_record(&blob) {
            Ok(opened) => {
                // Its device list is older than the newest this device
                // checked, or missing: write it again (`docs/wire.md` 12.4).
                if opened.list_stale {
                    self.shared.record_dirty.store(true, Ordering::SeqCst);
                }
                let record = rules::parse_record(&opened.json);
                inner.passkeys.record = Some(record.clone());
                RecordRead::Opened(record)
            }
            // An older record than one this device opened, or another
            // identity's: not written over.
            Err(e) => {
                log::info!("e2ee: the account record does not open: {e}");
                RecordRead::Refused
            }
        }
    }

    /// Write the account record (`docs/wire.md` 12.4) when a passkey can add
    /// devices: merge this device's changes into the server's record and
    /// write it with the next counter; when another device wrote first, read,
    /// merge and write again. `devices` are entries to add.
    ///
    /// Returns `false` when the write failed in a way a later try can fix
    /// (the server did not answer, or others kept writing first), so the
    /// caller tries again on a later sync; `true` when the record is written,
    /// unchanged, or not this device's to write.
    pub(super) async fn write_record(&self, inner: &mut Inner, devices: Vec<RecordDevice>) -> bool {
        let Some(key) = inner
            .device
            .as_ref()
            .filter(|d| d.holds_identity())
            .and_then(|d| d.identity_key())
        else {
            return true;
        };
        let has_wraps = inner
            .passkeys
            .wraps
            .as_ref()
            .is_some_and(|w| !w.passkeys.is_empty());
        if !has_wraps {
            return true;
        }
        let Ok(directory) = self.api().e2ee_directory().await else {
            return false;
        };
        // Someone started fresh elsewhere: this device's identity is not the
        // account's any more, and a record it sealed would open for nobody.
        let Some(generation) = directory
            .identity
            .as_ref()
            .filter(|i| key32(&i.identity_key).is_ok_and(|k| k == key))
            .map(|i| i.generation)
        else {
            return true;
        };
        let current: Vec<String> = directory
            .devices
            .iter()
            .map(|d| d.device_id.clone())
            .collect();
        let notes = Self::notes(inner);
        let marks = notes.marks.clone();
        for _ in 0..3 {
            let server = match self.fetch_record(inner).await {
                RecordRead::Opened(record) => record,
                // One that does not open stays; another device rewrites it.
                RecordRead::Refused => return true,
                RecordRead::Failed => return false,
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
                return true;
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
                return true;
            }
            let Some(device) = inner.device.as_ref() else {
                return true;
            };
            let sealed = match device.seal_account_record(&json) {
                Ok(s) => s,
                Err(e) => {
                    log::warn!("e2ee: seal the account record: {e}");
                    return true;
                }
            };
            let Some(counter) = rules::encoded_counter(&sealed) else {
                return true;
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
                    return true;
                }
                Err(ApiError::Http { status: 409, .. }) => continue,
                Err(e) => {
                    log::info!("e2ee: write the account record: {e}");
                    return false;
                }
            }
        }
        false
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
        if has_wraps
            && self.shared.record_dirty.swap(false, Ordering::SeqCst)
            && !self.write_record(inner, Vec::new()).await
        {
            // Tried again on the next sync.
            self.shared.record_dirty.store(true, Ordering::SeqCst);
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
        // An approval is remembered until the directory shows the device,
        // for a day at most.
        let now = now_ms();
        let approvals = notes.approved.len();
        notes
            .approved
            .retain(|(d, at)| !ids.contains(d) && now - at < rules::APPROVED_KEEP);
        // The devices there now, and those this device approved that have
        // not published themselves yet; a device signed out is forgotten.
        let mut now_known: BTreeSet<String> = ids.into_iter().collect();
        now_known.extend(
            known
                .iter()
                .filter(|k| notes.approved.iter().any(|(d, _)| d == *k))
                .cloned(),
        );
        let unchanged = known.iter().cloned().collect::<BTreeSet<_>>() == now_known
            && notes.approved.len() == approvals;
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

    /// Signs the account's next device list when it changed (`docs/wire.md`
    /// 3.3). The core decides what it names, from the newest list it checked
    /// and what the server's directory shows, which only ever removes a
    /// device ([`Device::next_device_list`]). Several devices hold the
    /// identity key, so signing records nothing: the core records a list
    /// only from what the server kept, so after each upload, and after the
    /// server refused a counter another device signed first, this reads the
    /// directory again and asks again. `directory` is one just read.
    pub(super) async fn publish_device_list(
        &self,
        inner: &mut Inner,
        mut directory: Option<c::E2EEOwnDirectory>,
    ) {
        if !inner
            .device
            .as_ref()
            .is_some_and(|d| d.certificate().is_some())
        {
            return;
        }
        for _ in 0..4 {
            let read = match directory.take() {
                Some(d) => d,
                None => match self.api().e2ee_directory().await {
                    Ok(d) => d,
                    Err(e) => {
                        log::info!("e2ee: read this account's devices: {e}");
                        return;
                    }
                },
            };
            let now = self.clock();
            let account = inner.account.clone();
            let Some(device) = inner.device.as_mut() else {
                return;
            };
            let step = device.next_device_list(&Some(super::own_answer(&read)), now);
            // The devices this one approved wait for a faster sync until the
            // list it checked names them.
            let listed: Vec<String> = device
                .trust()
                .device_list(&account)
                .map(|l| l.devices.iter().map(|d| d.to_hex()).collect())
                .unwrap_or_default();
            inner.to_add.retain(|d| !listed.contains(d));
            let step = match step {
                Ok(step) => step,
                Err(e) => {
                    log::warn!("e2ee: the next device list: {e}");
                    return;
                }
            };
            match step {
                ListStep::Publish { list, counter } => {
                    self.note_list(&account, None);
                    match self.api().e2ee_put_device_list(&list, counter as i64).await {
                        // The account record carries the newest list for a
                        // device a passkey adds: written again on the next
                        // sync.
                        Ok(()) => {
                            self.shared.record_dirty.store(true, Ordering::SeqCst);
                            continue;
                        }
                        // Read what the server kept, and go on from it.
                        Err(ApiError::Http { status: 409, .. }) => continue,
                        Err(e) => {
                            log::info!("e2ee: publish the device list: {e}");
                            return;
                        }
                    }
                }
                ListStep::Held(why) => {
                    log::info!(
                        "e2ee: this account's device list is on hold: {}",
                        why.as_str()
                    );
                    self.note_list(&account, Some(why));
                    return;
                }
                ListStep::SignedOut => {
                    log::info!("e2ee: the account's newest device list leaves this device out");
                    return;
                }
                ListStep::Current | ListStep::NotYet => {
                    self.note_list(&account, None);
                    return;
                }
            }
        }
    }

    // ---- Letting devices in and out ----

    /// Notes which accounts' device lists the core refused in `admissions`:
    /// their new devices are on hold, and their conversations say so.
    pub(super) fn note_held(&self, admissions: &[Admission]) {
        for a in admissions {
            let why = match a.list {
                ListState::Refused(r) => Some(r),
                ListState::Checked { .. } | ListState::NeverPublished => None,
            };
            self.note_list(&a.account, why);
        }
    }

    /// Notes `account`'s list as refused for `why`, or not. A server that did
    /// not answer is asked again on the next pass, and an identity that
    /// changed has its own banner: neither is shown as a hold.
    pub(super) fn note_list(&self, account: &str, why: Option<ListRefused>) {
        let hold = match why {
            None => None,
            Some(ListRefused::Unanswered) => return,
            Some(ListRefused::IdentityChanged) => None,
            Some(ListRefused::Withheld) => Some(view::ListHold::Withheld),
            Some(ListRefused::Older) => Some(view::ListHold::Older),
            Some(ListRefused::Conflicting) => Some(view::ListHold::Conflicting),
            Some(ListRefused::OtherAccount) => Some(view::ListHold::OtherAccount),
            Some(ListRefused::Invalid) => Some(view::ListHold::Invalid),
            Some(ListRefused::Unanchored) => Some(view::ListHold::Unanchored),
        };
        let key = account.to_lowercase();
        self.change(|w| {
            let before = w.e2ee.held_back.get(&key).copied();
            if before == hold {
                return Changes::default();
            }
            match hold {
                Some(h) => w.e2ee.held_back.insert(key.clone(), h),
                None => w.e2ee.held_back.remove(&key),
            };
            Changes::topic(view::TOPIC)
        });
    }

    /// Letting devices into conversations and out of them (`docs/wire.md`
    /// 7.4.5). For this account and each account it shares a conversation
    /// with, the core takes the server's answer as it arrived and says, per
    /// conversation, which devices the account's checked list names that
    /// the conversation lacks, which members the list dropped, and whether
    /// this device acts now: at once for its own account; for the other
    /// person in a direct chat, or a group admin, a minute after the gap was
    /// first seen for an add and ten minutes for a removal. This device only
    /// claims key packages and sends the commits the core builds.
    pub(super) async fn let_in_listed(&self, inner: &mut Inner) {
        let Some(device) = inner.device.as_ref() else {
            return;
        };
        if device.certificate().is_none() {
            return;
        }
        let hurried = self.shared.hurry.load(Ordering::Relaxed);
        if hurried {
            // A test engine: each pass is past every wait.
            self.shared
                .skew_ms
                .fetch_add(REMOVE_GRACE_MS + 1, Ordering::Relaxed);
        }
        let account = inner.account.clone();
        let mut accounts: BTreeSet<String> = BTreeSet::from([account.clone()]);
        for c in device.conversations().unwrap_or_default() {
            match c {
                CoreConversation::Dm { peer, .. } => {
                    accounts.insert(peer);
                }
                CoreConversation::Group { group_id, .. } => {
                    let members = device.members(&group_id).unwrap_or_default();
                    accounts.extend(members.into_iter().map(|m| m.account));
                }
            }
        }
        for person in accounts {
            let own = person == account;
            // Another account's list (which may come over IRC from its
            // server) is read once a minute: a device it names waits that
            // long for its own account's devices anyway.
            if !own
                && !hurried
                && inner
                    .passkeys
                    .read
                    .get(&person)
                    .is_some_and(|at| at.elapsed() < rules::LET_IN_GRACE)
            {
                continue;
            }
            let answer = if own {
                self.api()
                    .e2ee_directory()
                    .await
                    .ok()
                    .map(|d| super::own_answer(&d))
            } else {
                self.api()
                    .e2ee_account(&person)
                    .await
                    .ok()
                    .map(|d| super::peer_answer(&d))
            };
            if !own {
                inner.passkeys.read.insert(person.clone(), Instant::now());
            }
            let now = self.clock();
            let Some(device) = inner.device.as_mut() else {
                return;
            };
            let admission = match device.admit(&person, &answer, now) {
                Ok(a) => a,
                Err(e) => {
                    log::info!("e2ee: the devices of {person}: {e}");
                    continue;
                }
            };
            self.note_held(std::slice::from_ref(&admission));
            for work in admission.work {
                // A chat carried over IRC that this account has not joined is
                // not its to change.
                if let Some(chat) = Self::chat(inner, &work.group_id)
                    && chat.state != c::E2EEChatState::Joined
                {
                    continue;
                }
                let scope = (super::group_hex(&work.group_id), person.clone());
                if work.add_due && !work.add.is_empty() && self.may_try(inner, &scope, false) {
                    let ok = self.add_listed(inner, &work.group_id, &person).await;
                    self.tried(inner, scope.clone(), false, ok);
                }
                if work.remove_due && !work.remove.is_empty() && self.may_try(inner, &scope, true) {
                    let ok = self.remove_listed(inner, &work.group_id, &person).await;
                    self.tried(inner, scope, true, ok);
                }
            }
        }
    }

    /// Whether to try adding to (or removing from) a conversation now: an
    /// attempt that failed waits [`rules::LET_IN_BACKOFF`], so a failing add
    /// does not claim key packages on every sync.
    fn may_try(&self, inner: &Inner, scope: &(String, String), removal: bool) -> bool {
        let key = (scope.0.clone(), scope.1.clone(), removal);
        inner.passkeys.failed.get(&key).is_none_or(|at| {
            self.shared.hurry.load(Ordering::Relaxed) || at.elapsed() >= rules::LET_IN_BACKOFF
        })
    }

    fn tried(&self, inner: &mut Inner, scope: (String, String), removal: bool, ok: bool) {
        let key = (scope.0, scope.1, removal);
        if ok {
            inner.passkeys.failed.remove(&key);
        } else {
            inner.passkeys.failed.insert(key, Instant::now());
        }
    }

    /// Add to `group` the devices of `account` the core lets in, from key
    /// packages claimed now. Returns whether the commit went in.
    async fn add_listed(&self, inner: &mut Inner, group: &GroupIdBytes, account: &str) -> bool {
        let claim = match self.api().e2ee_claim(account).await {
            Ok(c) => c,
            Err(e) => {
                log::info!("e2ee: claim the devices of {account}: {e}");
                return false;
            }
        };
        let answers = [(account.to_string(), Some(super::claim_answer(&claim)))];
        let chat = Self::chat(inner, group).is_some();
        if chat {
            if self.settle(inner, group).await.is_err() {
                return false;
            }
        } else {
            // A direct chat on this server: through its group log.
            self.sync_group(inner, group).await;
        }
        let now = self.clock();
        let Some(device) = inner.device.as_mut() else {
            return false;
        };
        let added = match device.add_devices(group, &answers, now) {
            Ok(a) => a,
            Err(CoreError::NotAdmitted(admissions)) => {
                self.note_held(&admissions);
                return false;
            }
            Err(e) => {
                log::info!("e2ee: let a device in: {e}");
                return false;
            }
        };
        self.note_held(&added.admissions);
        if chat {
            let body = c::E2EEChatCommitInputBody {
                added: Some(vec![account.to_string()]),
                ..Default::default()
            };
            return self
                .send_commit(inner, group, added.commit, body)
                .await
                .unwrap_or(false);
        }
        let commit = added.commit;
        // The Welcome goes to the devices the commit adds, as their own
        // certificates name them.
        let welcomes = commit.welcome.as_deref().map(|w| {
            added
                .added
                .iter()
                .map(|d| c::E2EEWelcomeInput {
                    account: d.account.clone(),
                    device_id: d.device_id.to_hex(),
                    welcome: encode(w),
                })
                .collect()
        });
        self.send_logged(inner, group, commit, welcomes).await
    }

    /// Remove from `group` the members of `account` that the newest list
    /// the core checked no longer names: devices signed out. Returns whether
    /// the commit went in.
    async fn remove_listed(&self, inner: &mut Inner, group: &GroupIdBytes, account: &str) -> bool {
        let chat = Self::chat(inner, group).is_some();
        if chat {
            if self.settle(inner, group).await.is_err() {
                return false;
            }
        } else {
            self.sync_group(inner, group).await;
        }
        let Some(device) = inner.device.as_mut() else {
            return false;
        };
        let commit = match device.remove_unlisted(group, account) {
            Ok(c) => c,
            Err(e) => {
                log::info!("e2ee: remove a signed-out device: {e}");
                return false;
            }
        };
        if chat {
            return self
                .send_commit(inner, group, commit, Default::default())
                .await
                .unwrap_or(false);
        }
        self.send_logged(inner, group, commit, None).await
    }

    /// Post a commit of a direct chat on this server to its group log, and
    /// merge or drop it as the log took it.
    async fn send_logged(
        &self,
        inner: &mut Inner,
        group: &GroupIdBytes,
        commit: Commit,
        welcomes: Option<Vec<c::E2EEWelcomeInput>>,
    ) -> bool {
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

    /// A device this one approved with a code: no notice when it appears,
    /// and the record notes how it was added.
    pub(super) fn note_known(inner: &Inner, device: &str) {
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

    /// A device the person removed is no longer one this device approved:
    /// shown again by a server, it raises a notice.
    pub(super) fn forget_approval(inner: &Inner, device: &str) {
        Self::with_notes(inner, |n| {
            n.approved.retain(|(d, _)| d != device);
            if let Some(known) = n.known.as_mut() {
                known.retain(|k| k != device);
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
}

/// A passkey on its way out ([`Engine::turn_off_passkey`]), counted out when
/// dropped.
struct Leaving(Engine);

impl Drop for Leaving {
    fn drop(&mut self) {
        self.0
            .shared
            .passkeys_leaving
            .fetch_sub(1, Ordering::SeqCst);
    }
}
