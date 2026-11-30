# End-to-end encryption in the GPUI client (experimental)

The design was agreed in [ircord/issues#19](https://github.com/ircord/issues/issues/19).
The cryptography is the shared core, [ircord/e2ee](https://github.com/ircord/e2ee),
pinned by commit in `crates/client/Cargo.toml`; its
[wire specification](https://github.com/ircord/e2ee/blob/main/docs/wire.md) is
the reference for keys, certificates, MLS and the `+ircord/e2ee` tag.

Version 3 of that specification covers what earlier versions left to
clients: how a new device is approved with a code (3.2.1), how files are
encrypted (6.4), and how a passkey adds a device (section 12). This page
writes down how the GPUI client does each, and what the specification still
leaves to it, so the web client and this one approve each other's devices and
open each other's files.

Nothing here has had an outside review.

## Where things live

- `crates/client/src/e2ee/`: the engine, the device's sealed store, the
  approval handshake and file encryption. No GPUI.
- `crates/client/src/store/e2ee.rs`: what the views show.
- `crates/client/src/api/e2ee.rs`: the backend's `/api/v1/e2ee/` endpoints.
- `crates/app/src/features/encryption.rs` and `settings/encryption.rs`: the
  lock, the panel, banners, the composer, Settings → Encryption;
  `features/encryption/groups.rs`: starting a group, invitations and a
  group's details.

## Nothing in the clear

On a server that offers encryption, nothing is sent in the clear into a
direct conversation that this device, or the backend, says is encrypted, nor
into any direct conversation before this device has read its own list
(`store::e2ee::guarded`). The composer, the upload tray, the GIF picker,
`/slap`, `/msg` and `Client::send` all check it. The text of an encrypted
message is never shown as the server sent it: a message is shown only as this
device decrypted it, and only if its MLS group is the conversation's and its
MLS sender is the one the timeline names.

## Turning encryption on and off

A device reads a conversation's control events again from its vault on every
start, and a device that was offline reads them late, after it joined the
group from its Welcome. The rules in `crates/client/src/e2ee/state.rs` (the
web client's `shared/e2ee/state.ts` keeps the same ones) give the same state
in any reading order:

- Each "turn on" makes a new group, so a group is turned on once and off at
  most once. An "off" from the conversation's current group is final, however
  late it is read; a group that was turned off never comes back.
- Between different groups, the newer "on" wins by time.

The backend keeps one current group per pair of accounts, changed only by
naming the current one in `replaces`:

- Only starting encryption replaces a group. It names the group the server
  reports; when the server refuses with 409 (a client that missed an "off"
  made an older group current again), it tries the other groups this device
  shares with the person.
- A device that joined a group (a Welcome) or read its "on" binds its own
  side with `replaces` set to that same group, which the backend accepts
  only while that group is current: it never brings back a group that was
  turned off. While this device has the conversation turned off, a Welcome
  binds nothing: the group's "on" decides once it is read.
- A device that reads the other person's "off" ends that group's binding
  too, in case a late device of this account bound it again.
- Turning off accepts 404 (the other side already ended it). On 409, here
  and when reading the other person's "off", it ends the group the server
  names when it is one with this person. Turning off still shows this side
  as off, since the notice has gone out, and shows the error when the
  server's group cannot be ended.

Group IDs on the server are 32 lowercase hex digits, as the web client
writes them (see "Group IDs" below), so either client can bind or end a group
the other one made.

## The device's store

Each signed-in account has a folder under the app's settings folder,
`e2ee/<server>/<account ID>/`, with these files:

- `device.state`: the core's state blob (keys, groups, pinned identities),
  replaced atomically on every change;
- `vault.log`: an append-only log of every encrypted message this device read
  or sent, as plaintext records, and the encrypted conversations.
- `pending.sealed`, once this account invited someone without keys to a
  group: who, by group (see "People without keys").
- `notes.sealed`: what this device noted for passkeys and notices (see
  "Adding a device with a passkey"): how it was added, the devices it knows
  of, those it approved that the directory does not show yet, and the
  notices not dismissed, whether a passkey could add devices when it last
  looked, verification marks the account record does not carry yet,
  conversations it waits to be let into, and whether adding it with a
  passkey still has to be finished. Which devices are the account's (the
  lists it checked, the devices it certified or signed out) is in the
  core's state, not here. Notes of another device (from before starting
  fresh) are ignored.

Every frame of these files is XChaCha20-Poly1305 with a random nonce, under a
32-byte key kept in the operating system's credential store (entry
`e2ee-vault:<origin>:<account ID>`, beside the sign-in). The key is made on
first use and is not removed at sign-out, so signing in again opens the same
store. Without the key the files are unreadable; there is no other copy.
Logging out leaves the device on the server too (`POST /api/v1/auth/logout`
ends only the session). So, unlike the web client's, this app's Log out
prompt does not say the keys are deleted: it says when this is the account's
only device that can read its encrypted chats (the web's rule: set up, with
encrypted chats, and no other device listed) and when no other approved
device or passkey holds the identity key (`State::log_out_risk`), for a
person who will not come back to this computer.

MLS decrypts a message once, so the vault is the only way this device shows an
encrypted message again: history pages, restarts and search all read it.

## Approving a new device

The GPUI client speaks the web client's handshake
(`shared/e2ee/codec.ts` in ircord/frontend), so either can approve the
other. Everything passes through the backend's approval relay
(`POST /api/v1/e2ee/approvals`), so the server sees all of it except the
approval code: 20 uniformly random decimal digits that the new device shows,
in groups of five and as the QR code `ircord-e2ee-approve:2:<digits>`, and the
person carries to the approving device by scanning or typing.

1. The new device makes the core's certificate request `R` (wire 3.2) and
   posts `R ‖ HMAC-SHA256(k_req, R)` to the relay mailbox `pending`, from its
   own device ID. It posts it again every 8 minutes (the relay forgets after
   10) and keeps showing the same code.
2. The approving device lists `pending`, takes the code from the person and
   certifies only the request whose HMAC checks out under it
   (`certify_device(R)`). A server cannot make such a request without the
   code. It relays to the new device's ID (read from the certificate) a
   12-byte random IV followed by the AES-256-GCM ciphertext, under `k_hand`
   and without associated data, of the JSON

   ```json
   {"certificate": "<DeviceCertificate, base64>",
    "verified": [{"account": "bob", "identityKey": "<identity key, base64>"}],
    "conversations": [{"conversationId": "…", "groupId": "<group ID, 32 hex digits>",
                       "peer": "bob", "on": true, "by": "alice", "at": 1795841882000}]}
   ```

   and removes the request from `pending`. From version 3 the JSON also
   carries `"identity"`: the account's identity key, sealed with HPKE to the
   new device's own key (the core's `seal_identity_for`), so recording the
   exchange and guessing the code later yields nothing; and `"deviceList"`:
   the newest list of the account the approver checked (the core's
   `own_device_list`), so the new device starts from it (wire 3.3).
3. The new device opens only an answer sealed under its own code, installs
   the certificate only if it is signed by the identity key the directory
   publishes for the account, installs the identity key only if it opens
   with its own key and is the key that signed the certificate, pins the
   verified identities, keeps the encrypted conversations (so the server
   cannot make one look unencrypted on it), records the approver's device
   list as its anchor (`anchor_device_list`), and publishes itself in the
   directory. It signs a device list that adds itself, and the account's
   devices let it into each conversation (see "Letting devices in"); the
   core refuses external commits.

Both keys come from the code's ASCII digits:
`k = HKDF-SHA256(salt = 32 zero bytes, ikm = code, info)`, 32 bytes, with info
`"ircord-e2ee/1 approval request"` for `k_req` and
`"ircord-e2ee/1 approval handover"` for `k_hand`. Base64 here is the standard
alphabet with padding, as the backend's JSON carries bytes. The GPUI client
takes the code typed, or scanned with the camera from the QR code
`ircord-e2ee-approve:2:<digits>` (`approval::normalize` strips the prefix,
`features/encryption/scan.rs` reads it); a known-answer test
(`approval::tests::the_web_clients_messages_open`) pins it to bytes the web
client's own code produced.

Every approved device holds the identity key from version 3 of the core, so
any of them can approve another, sign the device list and let a passkey add
devices. A device approved by an older version does not hold it: it cannot
approve, and a passkey the sign-in page asked can give it the key (the core's
`unlock_with_handoff`). Any one compromised device can certify devices that
everyone accepts; signing a device out does not take the key back.

## Adding a device with a passkey

A passkey the person turned on (Settings → Encryption, here or in the web
client) can add a device with no other device at hand: the server keeps the
identity key's seed sealed under that passkey's WebAuthn PRF output (a
passkey wrap, wire section 12.2), which it cannot open. Settings →
Encryption here, on a device that holds the identity key, lists every
passkey of the account (`GET /api/v1/auth/passkeys`) with a switch: on when
it has a wrap (`GET /api/v1/e2ee/passkey-wraps`); turning it off removes the
wrap (`DELETE /api/v1/e2ee/passkey-wraps/{id}`).
Removing the passkey itself (Settings → Account, here or in the web
client) removes its wrap with it on the server. The app tells the engine
first, as turning it off does (`Engine::turn_off_passkey`): from that call
until the engine has read the wraps again, the wraps going is never taken for
the passkeys vanishing, even by a sync that already held the engine.

### Turning a passkey on here

This app reaches a passkey only through a page in the system browser, and a
secret a page hands back is not authenticated as to its sender (12.5):
anyone who read the page address could seal one, and a wrap sealed under it
would give them the identity key. So the app turns a passkey on only from a
hand-off that carries a secret from the server (12.5.1; the web client's
`docs/desktop-sign-in.md`, "Turning a passkey on from the app"):

1. The switch asks first, with the web client's trade-off and **Turn on**.
2. `POST /api/v1/e2ee/passkey-handoffs` with the passkey's ID returns the
   hand-off's ID, a 32-byte secret and the passkey's credential ID; the app
   keeps the last two (`browser_sign_in::BrowserTurnOn`).
3. It opens `/desktop/unlock?port=&unlock=&handoff=&passkey=`, never with
   the secret. The page, signed in to the account, prompts for that passkey
   alone; the server gives it the secret only for a valid assertion of it,
   once; the page seals the passkey's output, its credential ID and the
   secret to the app's one-time key, as a version 2 hand-off.
4. The core opens it with the secret and the credential ID
   (`HandoffKey::open_with_secret`): one without the secret, with another,
   or of another passkey is refused ("did not come from the page IRCord
   opened").
5. The engine (`Engine::turn_on_passkey`) checks that this device holds the
   account's current identity key, seals the wrap (`seal_passkey_wrap_from_handoff`), stores it
   for the current identity generation
   (`PUT /api/v1/e2ee/passkey-wraps/{id}`), and reads the wraps list back:
   when the server names another credential for that passkey, the wrap
   could never be opened by its prompt, so it is removed again ("could not
   tell which passkey you used"), as the web client does. Then it writes the
   account record, and again on a later sync when that write fails: a
   device that joins with the passkey learns the chats from it. A device
   whose identity is no longer the account's (someone started fresh
   elsewhere) seals nothing.

A passkey that gives no PRF output, or a browser signed in to another
account, stops on the page; the app waits until Cancel or 5 minutes. What
the secret proves and what it does not (it does not authenticate the PRF
output itself, nor anything against the server, which serves the page
anyway) is in 12.5.1.

### Adding a device

A new device gets the passkey's secret from the browser, sealed to a
one-time key of this app (the core's `HandoffKey`; the web client's
`docs/desktop-sign-in.md`):

- **Signing in.** Sign in with your browser sends `unlock`, the key's public
  half, with the challenge. When one of the account's passkeys can add
  devices the page offers to add the app too, and returns the sealed secret
  beside the code. The app opens it once (`crate::browser_sign_in`) and holds
  it in memory for at most 5 minutes (`e2ee::passkey::hold`), until the
  engine starts and finds this device without the identity key.
- **Signed in already.** A device waiting for approval shows **Use a
  passkey** beside the code. It opens `/desktop/unlock?port=&unlock=` (and
  `rp=` when the passkeys' relying-party ID is not the server's host), which
  needs no session and returns only the sealed secret.

The engine then (`engine/passkey.rs`):

1. finds the credential the secret names among the passkeys that have a
   wrap, and reads that passkey's wrap; a secret of another credential, a
   forged one, or a wrap that does not open is refused with "That passkey
   does not belong to this account's encryption keys" and installs nothing;
2. opens the wrap with the core (`create_from_handoff`, or
   `unlock_with_handoff` on the device waiting for a code), which checks the
   wrap's account and that its key is the one the device pinned or, without
   a pin, the one the directory publishes, and certifies the device;
3. takes back its request for a code from the relay, then reads the
   account record (`GET /api/v1/e2ee/record`), whose device list the core
   records as this device's anchor (wire 3.3), publishes the device, signs a
   device list that adds it, pins and marks the verified identities in the
   record and keeps its encrypted conversations, each waiting for a member
   to let this device in, and notes in the record that a passkey added it. The device notes that this is pending before anything else can
   fail, and finishes it on its next sync, also after a restart; a record
   that could not be read (the server did not answer) is read again then,
   so the device does not end up without its encrypted chats.

Settings then says: "This device was added. Your encrypted chats will open
here as your other devices, or the people you chat with, come online." A
conversation it waits for shows "Waiting to be let in"; sending there does
not start a new group for a week, and after ten minutes a direct chat offers
**Start a new encrypted chat** instead (the other person's client may predate
the rule).

### The account record

What a code approval hands over, for a device that has no approver (wire
12.4): sealed under a key from the identity seed, so only devices holding the
identity key read or write it, with a counter the core keeps and never
lowers. A device that holds the identity key writes it once a passkey can add
devices, whenever its verification marks or encrypted conversations changed
(on the next sync) and when it approves a device. It merges its changes into
the server's record and keeps fields it does not know; a 409 means another
device wrote first, and it reads, merges and writes again. The merge is the
web client's (`shared/e2ee/passkey.ts` there; `e2ee::passkey::merge_record`
here):

- `verified` per account takes the newest of the record's mark, the
  record's removal and this device's change; a removed mark stays as a dated
  removal in `unverified`, which older readers ignore, so another device's
  older "verified" does not bring it back. Only the marks this device
  changed count, kept in `notes.sealed` until a write carries them.
- `conversations` are the code handover's entries, merged by `at`; one
  turned off more than 30 days ago is dropped.
- `devices` notes how each device of the account was added (`first`, `code`
  or `passkey`, with the passkey's name), only for devices the directory
  still has. Settings → Encryption shows it beside each device, on the
  account's own devices only: the method is in no certificate, and other
  people see only that a device was added.

The core puts the newest list of the account it checked into every record
it seals (`deviceList`), and says when a record it opens carries an older
one or none (`list_stale`): the record is then written again on the next
sync, as it is after this device publishes a new list. A record from before
this field gives a device a passkey adds no anchor: it then waits for a
device holding the identity key to write the record again (wire 3.3).

When the record no longer fits the core's 65,536 bytes, Settings says so.

### The device list

Several devices sign the account's device list now (wire 3.3), and what a
list names is the core's decision: `Device::next_device_list` takes the
server's directory as it arrived (its list and the device certificates it
shows) and says whether to publish a list, and which. It starts from the
newest list the core checked, adds this device when no list named it yet and
the devices this one certified with a code in the last day, and drops the
devices the person signed out here and those the directory no longer shows:
the directory only ever shrinks the list, so a server that shows a
signed-out device again does not get it signed back in. It signs nothing
while the core refuses the server's list, for any of its reasons
(`ListRefused`), and when a list named this device and the newest does not
(it was signed out). A device that was added starts from the list
its approver handed over, or the one the account record carries: the
anchor. Without one it takes only a list that names it. The engine
(`engine::passkey::publish_device_list`) uploads what the core signs and,
after the upload or a 409 from another device signing first, reads the
directory again and asks again: signing records nothing, and the core
records a list only from what the server kept.

### Letting devices in

Which devices of an account may be in a conversation is the core's decision
too (admission, wire 7.4.5). The client hands it what the server returned
about the account as it arrived, the claim or directory answer with its
identity key, device list and key packages (`engine::claim_answer`,
`peer_answer`, `own_answer`), and never picks devices out of it: the
server's label for a key package is not passed, and each package is the
device its own certificate names. Every call that adds devices takes such
answers: starting a direct chat (`start_dm`, on this server or over IRC),
creating a group, adding people and letting devices in (`add_devices`). A
person none of whose devices the core lets in is not added, and the person
is told why, from the core's reasons (`engine::not_admitted`, which lists
the codes). None of an account's devices is added while none of them ever
published a list: the key directory alone is never enough, and the error
says their app may need an update. When some of the people added to a group
go in and the core leaves another out, those added are in (and no longer
pending invitees), the error names the one left out, and invitees without
keys are still recorded. Removing someone from a group drops them from its
pending invitees, so no later pass adds them back.

On every sync the engine asks the core, for this account and each account
it shares a conversation with, what each conversation lacks or has too many
of (`Device::admit` and its `work`): devices the account's checked list
names that a conversation lacks, and members its list no longer names. The
account's own devices act at once; the other person in a direct chat, or an
admin in a group, adds a device a minute after the gap was first seen and
removes one after ten, so that the account's own devices go first. The
engine claims key packages and sends the commits the core builds
(`add_devices`, `remove_unlisted`); a commit that failed is tried again
after ten minutes, so a failing add does not claim key packages on every
sync. Another account's directory is read again at most once a minute. This
also adds devices approved with a code to chats carried over IRC, which
earlier versions left out, and removes a signed-out device from a
conversation when its own account's devices did not, which earlier versions
never did. Removing one of this account's devices in Settings signs it out
in the core (`sign_out`), deletes it on the server, publishes the next list
and takes it out of each conversation the same way.

When the core refuses an account's list for a reason a server controls,
that account's new devices are on hold: each conversation with the account
says so, with the core's reason in words (`ListHold`, shown through
`State::held_back_in`), until a list checks again. A server that does not
answer is asked again on the next pass and shows nothing, and an identity
that changed has its own banner. An account that never published a list
shows no note in a chat: without a list nothing says which of its devices
the chat lacks.

### Devices this one did not add

A device that finds a device of its account it did not add (after its first
look, which only learns the devices there are) shows a notice on every page
and in Settings → Encryption until dismissed, and raises one system
notification: "A new device was added to your encrypted chats with the
passkey “YubiKey”: …, …. Not you? Remove the device and the passkey, then
start fresh." The passkey's name and the method come from the account record;
the notice itself does not need it.

When every wrap is gone and the account has no passkey left (the operator's
password reset removes them all), Settings says once that the passkeys were
removed, and to start fresh if someone else may have used them. Starting
fresh removes the wraps and the record with the old identity on the server.

## Files

A file in an encrypted conversation is encrypted before upload as the core's
wire specification (section 6.4) says, the same way the web client does: a
fresh random 32-byte key, AES-256-GCM with a random 12-byte nonce and no
associated data, uploaded as nonce, ciphertext and tag (the core's
`seal_file` and `open_file`). It goes up as `application/octet-stream` named
`encrypted`; the core's `Attachment` in the message carries the URL, the key
(base64url, no padding), the lowercase hex SHA-256 of the uploaded bytes, the
real name, type and size. A receiver checks the hash before decrypting.
Files sent by 0.9.0 and earlier used ChaCha20-Poly1305 with a zero nonce and
the associated data `"ircord-e2ee/1 file"`; they still open here, and the web
client cannot read them.

## Group IDs

A group's ID is written as 32 lowercase hex digits wherever it is text (the
specification's section 7.6): the backend's group and commit paths, the
conversation binding, and the approval handover. Groups made by 0.9.0 and
earlier are named in base64url on the backend, which keys by the string; the
conversation record keeps that name and the engine goes on using it for the
group's log (`server_name` in `engine.rs`). Only groups made since then work
with the web client. Pictures are drawn from
the decrypted bytes; other files are written to the downloads folder when
opened.

## Chats carried over IRC: other servers and groups

Phase 2 of the design (the backend's `docs/e2ee-handshake.md`, the core's
wire specification sections 7.4, 7.5 and 11) carries handshakes over IRC, so
a chat can reach someone whose keys are on another IRCord server of the same
IRC network, and groups of up to 32 accounts. The engine's side of it is
`crates/client/src/e2ee/engine/chats.rs`, over `/api/v1/e2ee/chats`.

- **Which path a direct chat takes.** When the person's keys come from this
  server (`source: server` in the claim), a new direct chat uses the phase 1
  group log, as before, so it still works with a web client that has not
  learnt phase 2. When they come over IRC (`source: network`), it is a chat
  carried over IRC. Both sides join a direct Welcome at once, as in phase 1.
- **Settling commits.** In a chat carried over IRC this device never takes
  the backend's word for which commit won. For each epoch it tries the
  candidates the backend lists, in the IRC server's order, and applies the
  first one its core accepts (`apply_candidates`), its own pending commit
  among them. It drops its own commit only when the backend refused it
  before it went out. `e2ee.changed` on the event socket makes it settle at
  once instead of at the next half-minute sync.
- **Groups.** A group is an invite-only channel `#e2ee-<hex ID>`; its title,
  creator and admins live inside MLS (the core's group settings), so the
  sidebar and header show the title only to members. Creating one claims a
  key package for each device of each person, checked against their signed
  device list. An invitation is a Welcome this device opens at once, to show
  the title and inviter; Join enters the channel, Decline forgets it and the
  inviter's client removes the person. The creator and the admins it
  appoints add and remove people; everyone can leave (a signed `left`, then
  the first admin by account removes them; a creator hands the group to an
  admin, or else the first member, before leaving). Every joined group's
  channel is guarded: nothing goes into it in the clear, and a plaintext line
  someone else sent is drawn in red.
- **Group IDs on the backend.** A group's chat is named by its ID in
  base64url, because the backend derives the channel from that form
  (`groupChannel`); a direct chat carried over IRC uses the specification's
  hex form. Every device uses the name the creator chose, as it arrives in
  the Welcome. This differs from the specification's section 7.6, which says
  hex everywhere; the backend and the specification need to agree.
- **One account, two servers.** When this server has no keys for the
  account and the directory says `elsewhere`, the device sets nothing up and
  Settings → Encryption says that encryption is set up on another IRCord
  server.
- **Device list.** A device holding the identity key signs the list of the
  account's devices (`PUT /api/v1/e2ee/device-list`) whenever it changes
  (see "The device list" above); the core adds only key packages whose own
  certificate names a device its account's newest checked list names,
  whatever the server labelled them.
- **This account's other devices.** Starting a direct chat or a group
  carried over IRC claims key packages for this account's other devices
  too, and the core adds those its newest checked list names; the backend
  hands them the new chat's Welcome itself (its
  copy of a direct chat's Welcome is filed under the other person, with this
  account as sender, which a device accepts only for the person this
  account's chat lists). The device that started the
  chat gets one as well and drops it, since it is in the group already.
- **Not yet.** Rejoining after losing step, letting someone who started
  fresh back into a group, and the group's history lines in the timeline
  (they are in the group's panel) are not done yet.

## People without keys: pending invitees

New encrypted group (the lock beside the sidebar's Direct messages heading)
and Add people take anyone with an account; bots and people without an
account are refused with the reason. At creation the engine asks the
directory for each chosen account (`GET /e2ee/accounts/{account}`): those
with a device are added to the group, those the directory answers 404 for
(or lists no device) are invited instead
(`Engine::create_group_inviting`, `Engine::add_people_inviting`). The core
starts a group only with another account in it, so a group where nobody
chosen has keys does not start (`group-nobody-ready`), and nobody is told.

Each invitee gets one ordinary, unencrypted message on the home network, to
their nick (a typed account: the account): the `encryption-group-invited-notice`
text, which says only that they were invited and to set up encryption. It
never names the group or its people. The invitees are kept per group, by the
group's backend name, in `pending.sealed` beside the vault log (sealed with
the vault key; a file of its own so an older version still opens the log),
and shown in the group's panel under "Waiting for encryption" with Cancel.
Only the inviting account's devices know them.

The engine looks for their keys when the group is opened (at most every 15
seconds while it stays open) and every two minutes on its tick; once an
invitee has a device they are added as Add people does, dropped from the
list, and the inviter sends `encryption-group-pending-joined` in the group.
The web client keeps the same behaviour and wording.

## Testing

- `cargo test -p ircord-client e2ee`: two and three devices against the
  fake backend in `crates/client/src/testing/e2ee.rs`, including a second
  device added with a passkey while the first one is stopped, a passkey
  turned on from this app (refusing a forged answer, one with another
  secret, a server that names another credential, and a device without the
  identity key) that then adds a device on its own, and a hostile
  server: one that relabels a signed-out device's or another account's key
  package, serves another account's device list or withholds one, and shows
  a signed-out device again. The other person removes a device the list
  dropped when the account's own device could not. The record rules of
  `e2ee::passkey` are tested on their own.
- `cargo test -p ircord-app --test ui encryption`: the views, with a peer.
- `IRCORD_IT_E2EE=1 cargo xtask integration`: two accounts against the real
  backend with encryption on and Ergo as its associated server, and two
  IRCord servers on that Ergo with two people each and a plain IRC user:
  direct chats across the servers from either side, a group with members on
  both, a member removed, and no plaintext on either server; and one
  account on two devices, whose second device reads and sends in a direct
  chat across the servers and a group that the first one started; and a
  passkey (registered with a software authenticator) that adds a device
  while the account's first device is stopped, which the other person on the
  other server lets in; and the same with a passkey this app turned on
  itself, the software authenticator's assertion releasing the hand-off's
  secret, with no browser in the chats.
- `CAPTURE_ONLY=e2ee cargo xtask capture`: screenshots of set-up, starting,
  the lock and panel, and approving a second device.
