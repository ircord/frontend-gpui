//! `cargo xtask capture`: run the Linux binary against a disposable backend
//! on a virtual display and save screenshots, so a change can be looked at
//! (and checked) without a screen.
//!
//! In the build container it starts a session bus with GNOME Keyring, signs
//! up an account (with an IRC network and a channel) over HTTP, signs in
//! through the app's own form, captures the workspace, checks the sign-in is
//! in the keyring, types a server emoji into the message box, plays a test
//! video sent to the channel (printing the app's resident memory 2 s and
//! 32 s after it starts), sends `/attract` and captures the comet five
//! times while it plays (the last two around its landing) and once after it
//! ends, then restarts the app to show it signs in from there, and opens Settings → Emotes → Discover (emoji.gg's emoji, read by
//! the backend over the internet).
//! `CAPTURE_ONLY=attract` captures `/attract` on a first line, a later line, a message with a reaction and a reply.
//! `CAPTURE_ONLY=fade` captures a change of colours fading, nothing else.
//! `CAPTURE_ONLY=christmas` turns the Christmas look on by hand (the word typed on About) and captures it in light
//! and dark: About, a busy conversation with the first flakes, a menu, a dialog and Settings → Appearance.
//! On 25 December the look is already on and the word takes it off: run that scene on any other day.
//! `CAPTURE_ONLY=e2ee` captures end-to-end encryption against a backend with
//! it on (`capture-e2ee.sh`): set-up, starting a chat, the lock, the panel
//! with the trust caveat and the security code, and approving a second device.
//! `CAPTURE_ONLY=e2ee-group` captures an encrypted group with a member on a
//! second IRCord server (`capture-e2ee-group.sh`): the invitation, joining,
//! its messages and its panel, then New encrypted group with people chosen,
//! started, and opened among the channels.
//! `CAPTURE_ONLY=admin` makes the account a server owner and captures
//! Administration → Encryption, Off then Experimental, and the person menu's
//! Start encrypted chat on someone in the channel; `CAPTURE_ONLY=admin-locked`
//! runs the backend with `IRCORD_E2EE` set and captures the section read-only.
//! `CAPTURE_ONLY=passkeys` captures Settings → Account → Passkeys.
//! `CAPTURE_ONLY=tags` tags `#capture` as News and captures its settings (the
//! tag picker, Server-wide views and what they mean), the server-wide Links
//! view with a `channel-tag:` filter, a tag no channel has, and the view
//! following the channel's operators excluding it.
//! `CAPTURE_ONLY=owner-tags` makes the account a server owner, adds an
//! owner tag over HTTP and tags `#capture` with it and News, then captures
//! the tag picker, Links narrowed by the owner tag's name and
//! Administration → Channel tags with the tag renamed.
//! `CAPTURE_ONLY=gallery` tags two channels Gallery (one NSFW), posts picture links and captures the Gallery page, with Include NSFW and with no tagged channel.
//! `CAPTURE_ONLY=news-view` tags `#capture` as News, shares three links in
//! it and captures News: the server-wide feed, the channel's own News from
//! its pill, its stories hidden once the channel is marked NSFW, and the
//! feed after the tag is taken off again.
//! `CAPTURE_ONLY=bots` adds a bot to the account over HTTP and captures Settings → Bots
//! (the backend needs a home network, so it runs as for `e2ee`).
//! `CAPTURE_ONLY=web-player` builds the app with its own web engine
//! (`--features ircord-app/web-engine`, into `dist/` but not packaged) and
//! captures a YouTube link's inline player: Settings → Experimental, the
//! link's card, then what the engine draws in the card's place: the
//! player before play, playing, paused, seeked half way by its progress
//! bar, and playing on from there (the YouTube
//! page comes from the internet). It fails unless the engine is running
//! after the card's play mark is pressed; whether the system's video
//! helper runs is logged.
//! `CAPTURE_ONLY=ircoid` captures the game behind About's logo: ready, moving, paused, its
//! high score table and its credits (point `IRCORD_BACKEND` at a backend with the table).
//! `CAPTURE_ONLY=appimage` runs `dist/IRCord-GPUI-Linux-x64.AppImage` (from
//! `cargo xtask package linux`) instead of `dist/ircord`, unpacked as the
//! container has no FUSE: first with GStreamer's good and libav plugins
//! hidden (the GStreamer banner and the menu entry offer show), then with
//! them.
//! `CAPTURE_ONLY=news` instead sends a conversation taller than the window, a new message, a
//! reaction and a mention, with a burst of screenshots after each, to look at
//! the glide-in, the reaction sparks and the glint.
//! A personal theme's background picture is captured last, behind the window
//! and behind the conversation, in dark and light.
//! Screenshots and the app's logs land in `target/capture/`; look at them.
//!
//! Xvfb runs without its COMPOSITE extension. With it, GPUI picks a 32-bit
//! ARGB visual for its transparent-capable window and, with no compositor
//! running, the software Vulkan driver presents it black. That was the
//! "black screenshot" of the first plan. A real desktop has a compositor.

use anyhow::{Context, Result};
use std::path::Path;

use crate::integration::Backend;

const SCRIPT: &str = r##"
set -eu
OUT=/work/target/capture
rm -rf "$OUT"; mkdir -p "$OUT"
export XDG_RUNTIME_DIR=/tmp/xdg XDG_CONFIG_HOME=/tmp/config XDG_DATA_HOME=/tmp/data
mkdir -p -m 700 "$XDG_RUNTIME_DIR"
SERVER=http://127.0.0.1:8080
USER_NAME="capture$(date +%s)"
PASSWORD="capture-$(od -An -N8 -tx8 /dev/urandom | tr -d ' ')"

i=0
until curl -fsS -o /dev/null -H "Origin: $SERVER" "$SERVER/api/v1/auth/session"; do
  i=$((i + 1)); [ "$i" -lt 120 ] || { echo "the backend never answered"; exit 1; }
  sleep 0.5
done
COOKIE=$(curl -fsS -D - -o /dev/null -H "Origin: $SERVER" -H 'Content-Type: application/json' \
  -d "{\"username\":\"$USER_NAME\",\"password\":\"$PASSWORD\"}" "$SERVER/api/v1/auth/signup" \
  | sed -n 's/^[Ss]et-[Cc]ookie: \(ircord_session=[^;]*\).*/\1/p')
[ -n "$COOKIE" ] || { echo "signup set no session"; exit 1; }
# With encryption on, the account has the home network already.
NETWORK=yes
case "${CAPTURE_ONLY:-}" in e2ee|e2ee-group|admin-locked|bots) NETWORK= ;; esac
[ -z "$NETWORK" ] || curl -fsS -o /dev/null -H "Origin: $SERVER" -H "Cookie: $COOKIE" -H 'Content-Type: application/json' \
  -d "{\"name\":\"Test\",\"host\":\"$IRC_HOST\",\"port\":6667,\"tls\":false,\"nick\":\"$USER_NAME\",\"autoJoin\":[\"#capture\"]}" \
  "$SERVER/api/v1/networks"

# A server emote, a 64x64 orange disc, for the message box to draw.
python3 -c '
import struct, sys, zlib
def chunk(kind, data):
    return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
rows = b"".join(b"\0" + b"".join(
    bytes((240, 140, 40, 255) if (x - 31.5) ** 2 + (y - 31.5) ** 2 < 900 else (0, 0, 0, 0))
    for x in range(64)) for y in range(64))
sys.stdout.buffer.write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", 64, 64, 8, 6, 0, 0, 0))
    + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))
' >/tmp/capture.png
curl -fsS -o /dev/null -H "Origin: $SERVER" -H "Cookie: $COOKIE" \
  -F name=Capture -F shortcode=capture -F "file=@/tmp/capture.png;type=image/png" "$SERVER/api/v1/emotes"

# An unlocked login keyring, as a desktop session has after signing in.
printf capture | gnome-keyring-daemon --unlock --components=secrets >/dev/null
gnome-keyring-daemon --start --components=secrets >/dev/null
printf probe | secret-tool store --label=probe capture probe
secret-tool lookup capture probe >/dev/null || { echo "the keyring does not work"; exit 1; }
secret-tool clear capture probe

# Administration scenes: the account is a server owner, through the
# backend's operator token.
case "${CAPTURE_ONLY:-}" in admin|admin-locked|owner-tags)
  curl -fsS -o /dev/null -X PUT -H "Origin: $SERVER" -H "Authorization: Bearer $CAPTURE_ADMIN_TOKEN" \
    "$SERVER/api/v1/admin/owners/$USER_NAME" ;;
esac

Xvfb :99 -screen 0 1280x800x24 -extension COMPOSITE >/tmp/xvfb.log 2>&1 &
export DISPLAY=:99
i=0; until xdpyinfo >/dev/null 2>&1; do i=$((i + 1)); [ "$i" -lt 50 ] || exit 1; sleep 0.1; done

APP_BIN=dist/ircord
if [ "${CAPTURE_ONLY:-}" = appimage ]; then
  APP_BIN=dist/IRCord-GPUI-Linux-x64.AppImage
  [ -x "$APP_BIN" ] || { echo "run cargo xtask package linux first"; exit 1; }
  export APPIMAGE_EXTRACT_AND_RUN=1
  # GStreamer loads only its base plugins (the AppImage's launcher replaces
  # the plugin path, not this), in a registry of their own: the video helper
  # finds the good and libav plugins missing.
  export GST_PLUGIN_LOADING_WHITELIST=gstreamer:gst-plugins-base
  export GST_REGISTRY_1_0=/tmp/gst-registry-base-only.bin
fi

start_app() {
  IRCORD_SERVER=$SERVER RUST_LOG=${RUST_LOG:-info} "$APP_BIN" >>"$OUT/stderr.log" 2>&1 &
  APP=$!
  i=0; until xdotool search --name '^IRCord$' >/dev/null 2>&1; do
    i=$((i + 1)); [ "$i" -lt 100 ] || { echo "no window"; exit 1; }; sleep 0.2
  done
  WIN=$(xdotool search --name '^IRCord$' | head -1)
  sleep 3
}
shot() { import -window root "$OUT/$1.png"; echo "captured target/capture/$1.png"; }
# The app logs to its settings folder, a fresh file each start.
stop_app() {
  kill "$APP"; wait "$APP" 2>/dev/null || true
  # The AppImage runtime starts the app as a child of its own.
  if [ "$APP_BIN" != dist/ircord ]; then
    pkill -x ircord 2>/dev/null || true
    i=0; while pgrep -x ircord >/dev/null; do i=$((i + 1)); [ "$i" -lt 50 ] || break; sleep 0.1; done
  fi
  cp "$XDG_CONFIG_HOME/com.ircord.gpui/ircord.log" "$OUT/ircord-$1.log"
}

start_app
shot 1-sign-in
# No window manager runs, so give the window the keyboard focus directly.
# The window is 1200x800 at the screen's centre; the form is centred in it.
# A server with passkeys on adds Sign in with your browser, which moves the
# fields up; Tab goes on to the password either way.
USER_Y=435
if curl -fsS -H "Origin: $SERVER" "$SERVER/api/v1/auth/registration" | grep -q '"passkeys": *true'; then
  USER_Y=368
fi
xdotool windowfocus --sync "$WIN"
xdotool mousemove --window "$WIN" 600 $USER_Y click 1
sleep 0.5
xdotool type --delay 30 "$USER_NAME"
xdotool key Tab
sleep 0.5
xdotool type --delay 30 "$PASSWORD"
shot 2-typed
xdotool key Return
sleep 10
shot 3-workspace
# The sign-in is in the keyring (attributes only; the secret is not shown).
secret-tool search --all service com.ircord.gpui 2>&1 | grep -v '^secret' >"$OUT/keyring.txt" || true
grep -q 'attribute.service = com.ircord.gpui' "$OUT/keyring.txt" \
  || { echo "the sign-in was not saved in the keyring"; exit 1; }
echo "the sign-in is in GNOME Keyring (target/capture/keyring.txt)"

# `CAPTURE_ONLY=e2ee`: end-to-end encryption (experimental) against a
# backend with it on. A headless peer (`crates/client/examples/e2ee-peer.rs`)
# signs up and writes first; the app's own Settings → Encryption shows the
# device set up; the lock opens the panel, which starts the encrypted chat;
# the panel shows the trust caveat, the security code and its QR code; a
# message goes each way. Then a second copy of the app signs in as the same
# account (as `localhost`, so its sign-in is kept apart): it shows its
# approval code and QR code. A headless third device
# (`crates/client/examples/e2ee-device.rs`) waits too; the first counts both
# and approves that one with the code it shows, typed in.
if [ "${CAPTURE_ONLY:-}" = e2ee ]; then
  . /work/xtask/src/capture-e2ee.sh
  exit 0
fi

# `CAPTURE_ONLY=e2ee-group`: an encrypted group (experimental) with a
# member on this server and one on a second IRCord server of the same IRC
# network: the invitation, joining, the group listed by its title, its
# messages, and its panel with the trust caveat, people and devices.
if [ "${CAPTURE_ONLY:-}" = e2ee-group ]; then
  . /work/xtask/src/capture-e2ee-group.sh
  exit 0
fi

# `CAPTURE_ONLY=appimage`: the AppImage's banners, then the same start with
# GStreamer's plugins back, where only the menu entry offer is left.
if [ "${CAPTURE_ONLY:-}" = appimage ]; then
  shot appimage-1-no-plugins
  stop_app appimage-no-plugins
  unset GST_PLUGIN_LOADING_WHITELIST GST_REGISTRY_1_0
  start_app
  sleep 7
  shot appimage-2-plugins
  stop_app appimage-plugins
  [ ! -e "$XDG_DATA_HOME/applications/com.ircord.gpui.desktop" ] \
    || { echo "a menu entry was written without asking"; exit 1; }
  exit 0
fi

# `CAPTURE_ONLY=fade`: a change of colours fades. The account's appearance is
# switched to dark while the app shows the workspace in light, and the screen
# is captured as fast as it goes (software drawing, so a few frames per
# second) until it has settled.
if [ "${CAPTURE_ONLY:-}" = fade ]; then
  sleep 2
  shot fade-0-before
  curl -fsS -o /dev/null -X PUT -H "Origin: $SERVER" -H "Cookie: $COOKIE" -H 'Content-Type: application/json' \
    -d '{"settings":{"mode":"dark"}}' "$SERVER/api/v1/app/appearance"
  for n in 1 2 3 4 5 6; do shot fade-$n-$(date +%s%3N); done
  sleep 2
  shot fade-9-after
  # Fail when nothing changed (the account was not in light to begin with).
  ! cmp -s "$OUT/fade-0-before.png" "$OUT/fade-9-after.png" || { echo "the colours did not change"; exit 1; }
  stop_app fade
  exit 0
fi
# `CAPTURE_ONLY=admin` / `admin-locked`: Administration → Encryption. The
# profile set-up is skipped, Administration opened from the shield beside Settings, and
# its last section chosen. Unlocked, Experimental is chosen; then someone
# (a plain IRC client, not an IRCord account) joins the channel and the
# person menu shows Start encrypted chat with why it can't start.
case "${CAPTURE_ONLY:-}" in admin|admin-locked)
  xdotool windowfocus --sync "$WIN"
  xdotool mousemove --window "$WIN" 670 620 click 1
  sleep 1
  # The shield beside Settings.
  xdotool mousemove --window "$WIN" 870 19 click 1
  sleep 2
  shot admin-1-page
  xdotool mousemove --window "$WIN" 261 373 click 1
  sleep 2
  if [ "$CAPTURE_ONLY" = admin-locked ]; then
    shot admin-encryption-locked
    stop_app admin-locked
    exit 0
  fi
  shot admin-encryption-off
  xdotool mousemove --window "$WIN" 1114 245 click 1
  sleep 2
  shot admin-encryption-experimental
  # Someone else in #capture: a bare IRC client that stays a minute.
  python3 -c '
import socket, sys, time
s = socket.create_connection((sys.argv[1], 6667))
s.sendall(b"NICK bob\r\nUSER bob 0 * :bob\r\n")
end = time.time() + 90
joined = False
while time.time() < end:
    data = s.recv(4096)
    if not data:
        break
    for line in data.split(b"\r\n"):
        if line.startswith(b"PING"):
            s.sendall(b"PONG" + line[4:] + b"\r\n")
        if b" 001 " in line and not joined:
            s.sendall(b"JOIN #capture\r\n")
            joined = True
' "$IRC_HOST" &
  sleep 4
  xdotool key Escape
  xdotool mousemove --window "$WIN" 65 341 click 1
  sleep 2
  shot admin-2-channel
  xdotool mousemove --window "$WIN" 1056 231 click 3
  sleep 1
  shot admin-person-menu
  stop_app admin
  exit 0
esac
# `CAPTURE_ONLY=passkeys`: Settings → Account → Passkeys, reached through
# the settings search, on a backend whose public URL is loopback (so
# passkeys are on, bound to localhost). The account has none yet.
if [ "${CAPTURE_ONLY:-}" = passkeys ]; then
  curl -fsS -H "Origin: $SERVER" "$SERVER/api/v1/auth/registration" | grep -q '"passkeys": *true' \
    || echo "note: this backend has passkeys turned off"
  xdotool windowfocus --sync "$WIN"
  xdotool key ctrl+comma
  sleep 1
  xdotool key Tab
  xdotool type --delay 30 "passkeys"
  xdotool key Return
  sleep 3
  shot passkeys-1-account
  stop_app passkeys
  exit 0
fi

# `CAPTURE_ONLY=bots`: Settings → Bots, reached through the settings search,
# with one bot (a second account, shown by its password) already managed.
if [ "${CAPTURE_ONLY:-}" = bots ]; then
  BOT_NAME="capturebot$(date +%s)"
  curl -fsS -o /dev/null -H "Origin: $SERVER" -H 'Content-Type: application/json' \
    -d "{\"username\":\"$BOT_NAME\",\"password\":\"$PASSWORD\"}" "$SERVER/api/v1/auth/signup"
  curl -fsS -o /dev/null -H "Origin: $SERVER" -H "Cookie: $COOKIE" -H 'Content-Type: application/json' \
    -d "{\"username\":\"$BOT_NAME\",\"password\":\"$PASSWORD\"}" "$SERVER/api/v1/bots" \
    || echo "note: this backend refused to link a bot"
  xdotool windowfocus --sync "$WIN"
  # Skip the profile set-up that a new account on the home network is offered.
  xdotool mousemove --window "$WIN" 670 620 click 1
  sleep 1
  xdotool key ctrl+comma
  sleep 1
  xdotool key Tab
  xdotool type --delay 30 "bots"
  xdotool key Return
  sleep 3
  shot bots-1-settings
  stop_app bots
  exit 0
fi

# `CAPTURE_ONLY=tags`: channel tags and server-wide views. The account opened
# #capture, so it is its operator: the channel gets the News tag and a link
# over HTTP. /settings shows the tag picker, Server-wide views and the line
# saying what they mean; Links (the sidebar row) shows the server-wide view,
# then narrowed with `channel-tag:`, then by a tag none of your channels has;
# last the channel is excluded over HTTP and the open view follows.
if [ "${CAPTURE_ONLY:-}" = tags ]; then
  CONVERSATION=$(curl -fsS -H "Origin: $SERVER" -H "Cookie: $COOKIE" "$SERVER/api/v1/bootstrap" | python3 -c '
import json, sys
s = json.load(sys.stdin)
print([c for c in s["conversations"] if c["name"].lstrip("#").lower() == "capture"][0]["id"])')
  settings() {
    curl -fsS -o /dev/null -X PUT -H "Origin: $SERVER" -H "Cookie: $COOKIE" -H 'Content-Type: application/json' \
      -d "$1" "$SERVER/api/v1/conversations/$CONVERSATION/channel-settings" \
      || echo "note: the backend refused the channel settings $1"
  }
  settings '{"tags":["news"]}'
  curl -fsS -o /dev/null -H "Origin: $SERVER" -H "Cookie: $COOKIE" -H 'Content-Type: application/json' \
    -d '{"clientId":"capture-tags-1","text":"Release notes: https://ircord.com"}' \
    "$SERVER/api/v1/conversations/$CONVERSATION/messages"
  sleep 3
  xdotool windowfocus --sync "$WIN"
  # A command typed out in full takes Enter twice: the first takes it.
  xdotool type --delay 30 "/settings"
  xdotool key Return
  sleep 0.5
  xdotool key Return
  sleep 2
  shot tags-1-settings
  xdotool mousemove --window "$WIN" 600 450
  for n in 1 2 3 4 5 6 7 8 9 10; do xdotool click 5; sleep 0.1; done
  sleep 1
  shot tags-2-settings-tags
  xdotool key Escape
  sleep 1
  xdotool mousemove --window "$WIN" ${LINKS_X:-57} ${LINKS_Y:-200} click 1
  sleep 3
  shot tags-3-links-server-wide
  xdotool type --delay 30 "channel-tag:news "
  sleep 3
  shot tags-4-links-news
  xdotool key BackSpace
  sleep 1
  xdotool type --delay 30 "channel-tag:gallery "
  sleep 3
  shot tags-5-links-no-tagged-channel
  xdotool key BackSpace
  sleep 2
  settings '{"serverViews":"exclude"}'
  sleep 3
  shot tags-6-links-excluded
  stop_app tags
  exit 0
fi

# `CAPTURE_ONLY=owner-tags`: a server owner's own tag. The account is an
# owner (above) and #capture's operator: an owner tag `food` named Food is
# added over HTTP and #capture tagged News and Food. /settings shows the
# picker with Food; Links narrowed with `channel-tag:food` names it; the
# tag is renamed Cooking over HTTP and Administration → Channel tags shows
# the list with it, the built-in tags read-only.
if [ "${CAPTURE_ONLY:-}" = owner-tags ]; then
  CONVERSATION=$(curl -fsS -H "Origin: $SERVER" -H "Cookie: $COOKIE" "$SERVER/api/v1/bootstrap" | python3 -c '
import json, sys
s = json.load(sys.stdin)
print([c for c in s["conversations"] if c["name"].lstrip("#").lower() == "capture"][0]["id"])')
  curl -fsS -o /dev/null -H "Origin: $SERVER" -H "Cookie: $COOKIE" -H 'Content-Type: application/json' \
    -d '{"id":"food","name":"Food"}' "$SERVER/api/v1/administration/channel-tags" \
    || echo "note: this backend refused to add an owner tag"
  curl -fsS -o /dev/null -X PUT -H "Origin: $SERVER" -H "Cookie: $COOKIE" -H 'Content-Type: application/json' \
    -d '{"tags":["news","food"]}' "$SERVER/api/v1/conversations/$CONVERSATION/channel-settings" \
    || echo "note: the backend refused the owner tag on #capture"
  curl -fsS -o /dev/null -H "Origin: $SERVER" -H "Cookie: $COOKIE" -H 'Content-Type: application/json' \
    -d '{"clientId":"capture-owner-tags-1","text":"Recipes: https://ircord.com"}' \
    "$SERVER/api/v1/conversations/$CONVERSATION/messages"
  sleep 3
  xdotool windowfocus --sync "$WIN"
  xdotool mousemove --window "$WIN" 670 620 click 1
  sleep 1
  xdotool type --delay 30 "/settings"
  xdotool key Return
  sleep 0.5
  xdotool key Return
  sleep 2
  xdotool mousemove --window "$WIN" 600 450
  for n in 1 2 3 4 5 6 7 8 9 10; do xdotool click 5; sleep 0.1; done
  sleep 1
  shot owner-tags-1-settings
  xdotool key Escape
  sleep 1
  xdotool mousemove --window "$WIN" ${LINKS_X:-57} ${LINKS_Y:-200} click 1
  sleep 3
  xdotool type --delay 30 "channel-tag:food "
  sleep 3
  shot owner-tags-2-links
  curl -fsS -o /dev/null -X PATCH -H "Origin: $SERVER" -H "Cookie: $COOKIE" -H 'Content-Type: application/json' \
    -d '{"name":"Cooking"}' "$SERVER/api/v1/administration/channel-tags/food" \
    || echo "note: this backend refused to rename the owner tag"
  # The shield beside Settings, then Channel tags.
  xdotool mousemove --window "$WIN" 870 19 click 1
  sleep 2
  xdotool mousemove --window "$WIN" ${TAGS_TAB_X:-261} ${TAGS_TAB_Y:-307} click 1
  sleep 2
  shot owner-tags-3-admin
  stop_app owner-tags
  exit 0
fi

# `CAPTURE_ONLY=gallery`: the Gallery page. #capture is tagged Gallery and
# gets three picture links over HTTP; #capture-nsfw (joined with /join) is
# tagged Gallery and marked NSFW and gets one. The page (the sidebar row
# under Links) shows #capture's pictures; Include NSFW, turned on in the
# account's preferences over HTTP as another device would, adds the NSFW
# channel's picture under its cover, which Show then uncovers; with both
# channels untagged the page says no channel is tagged Gallery. The
# pictures are public images the backend reads over the internet.
if [ "${CAPTURE_ONLY:-}" = gallery ]; then
  channel_id() {
    curl -fsS -H "Origin: $SERVER" -H "Cookie: $COOKIE" "$SERVER/api/v1/bootstrap" | python3 -c '
import json, sys
s = json.load(sys.stdin)
print([c for c in s["conversations"] if c["name"].lstrip("#").lower() == sys.argv[1]][0]["id"])' "$1"
  }
  settings() {
    curl -fsS -o /dev/null -X PUT -H "Origin: $SERVER" -H "Cookie: $COOKIE" -H 'Content-Type: application/json' \
      -d "$2" "$SERVER/api/v1/conversations/$1/channel-settings" \
      || echo "note: the backend refused the channel settings $2"
  }
  post() {
    curl -fsS -o /dev/null -H "Origin: $SERVER" -H "Cookie: $COOKIE" -H 'Content-Type: application/json' \
      -d "{\"clientId\":\"capture-gallery-$3\",\"text\":\"$2\"}" "$SERVER/api/v1/conversations/$1/messages"
  }
  RAW=https://raw.githubusercontent.com/github/explore/main/topics
  CAPTURE_ID=$(channel_id capture)
  settings "$CAPTURE_ID" '{"tags":["gallery"]}'
  post "$CAPTURE_ID" "Rust $RAW/rust/rust.png" 1
  post "$CAPTURE_ID" "Python $RAW/python/python.png" 2
  post "$CAPTURE_ID" "Go $RAW/go/go.png" 3
  xdotool windowfocus --sync "$WIN"
  # A command typed out in full takes Enter twice: the first takes it.
  xdotool type --delay 30 "/join #capture-nsfw"
  xdotool key Return
  sleep 0.5
  xdotool key Return
  sleep 4
  NSFW_ID=$(channel_id capture-nsfw)
  settings "$NSFW_ID" '{"tags":["gallery"],"nsfw":true}'
  post "$NSFW_ID" "Ruby $RAW/ruby/ruby.png" 4
  sleep 3
  xdotool mousemove --window "$WIN" ${GALLERY_X:-57} ${GALLERY_Y:-228} click 1
  sleep 6
  shot gallery-1-server-wide
  # What the link-media service made of the first picture, if it shows none.
  curl -sS -H "Origin: $SERVER" -H "Cookie: $COOKIE" "$SERVER/api/v1/links?conversation=$CAPTURE_ID&kind=image" \
    >"$OUT/gallery-links.json" || true
  python3 -c '
import json, sys
s = json.load(open(sys.argv[1]))["items"][0]["sources"][0]
print(s["conversationId"], s["messageId"], s["url"])' "$OUT/gallery-links.json" | {
    read -r conv msg url
    curl -sS -H "Origin: $SERVER" -H "Cookie: $COOKIE" -H 'Content-Type: application/json' \
      -d "{\"url\":\"$url\"}" "$SERVER/api/v1/conversations/$conv/messages/$msg/link-media" \
      >"$OUT/gallery-link-media.json" || true
  }
  curl -fsS -o /dev/null -X PUT -H "Origin: $SERVER" -H "Cookie: $COOKIE" -H 'Content-Type: application/json' \
    -d '{"preferences":{"contentViews":{"gallery":{"channelTags":[],"includeNsfw":true}}}}' \
    "$SERVER/api/v1/app/preferences" || echo "note: the backend refused the preferences"
  sleep 5
  shot gallery-2-include-nsfw
  # The NSFW channel's picture is the newest, the first tile: its Show.
  xdotool mousemove --window "$WIN" ${SHOW_X:-314} ${SHOW_Y:-310} click 1
  sleep 3
  shot gallery-3-shown
  settings "$CAPTURE_ID" '{"tags":[]}'
  settings "$NSFW_ID" '{"tags":[]}'
  sleep 4
  shot gallery-4-no-channels
  stop_app gallery
  exit 0
fi

# `CAPTURE_ONLY=news-view`: News. The account opened #capture, so it is its
# operator: the channel gets the News tag and three links over HTTP. News
# (the sidebar row under Links) shows the server-wide feed, then the
# channel's own News from its pill, then its stories hidden behind their
# notice once the channel is marked NSFW over HTTP; last the tag comes off
# and the open view follows to its empty state.
if [ "${CAPTURE_ONLY:-}" = news-view ]; then
  CONVERSATION=$(curl -fsS -H "Origin: $SERVER" -H "Cookie: $COOKIE" "$SERVER/api/v1/bootstrap" | python3 -c '
import json, sys
s = json.load(sys.stdin)
print([c for c in s["conversations"] if c["name"].lstrip("#").lower() == "capture"][0]["id"])')
  settings() {
    curl -fsS -o /dev/null -X PUT -H "Origin: $SERVER" -H "Cookie: $COOKIE" -H 'Content-Type: application/json' \
      -d "$1" "$SERVER/api/v1/conversations/$CONVERSATION/channel-settings" \
      || echo "note: the backend refused the channel settings $1"
  }
  say() {
    curl -fsS -o /dev/null -H "Origin: $SERVER" -H "Cookie: $COOKIE" -H 'Content-Type: application/json' \
      -d "{\"clientId\":\"capture-news-$1\",\"text\":\"$2\"}" \
      "$SERVER/api/v1/conversations/$CONVERSATION/messages"
  }
  settings '{"tags":["news"]}'
  say 1 "Release notes: https://ircord.com"
  say 2 "the spec, for reference https://www.rfc-editor.org/rfc/rfc1459"
  say 3 "worth a read https://github.com/ircord"
  say 4 "again: https://ircord.com"
  sleep 3
  xdotool windowfocus --sync "$WIN"
  xdotool mousemove --window "$WIN" ${NEWS_X:-57} ${NEWS_Y:-228} click 1
  sleep 4
  shot news-view-1-server-wide
  xdotool mousemove --window "$WIN" ${PILL_X:-470} ${PILL_Y:-150} click 1
  sleep 3
  shot news-view-2-channel
  settings '{"nsfw":true}'
  sleep 3
  shot news-view-3-nsfw-hidden
  xdotool mousemove --window "$WIN" ${ALL_X:-380} ${ALL_Y:-150} click 1
  sleep 2
  settings '{"tags":[],"nsfw":false}'
  sleep 3
  shot news-view-4-untagged
  stop_app news-view
  exit 0
fi

# `CAPTURE_ONLY=web-player`: a YouTube link played inside the message by
# the app's own web engine (experimental). Settings → Experimental shows
# "Play YouTube here", off; it is turned on in the state file while the app
# is closed, and the app signs in again from the keyring. A YouTube link is
# sent to #capture over HTTP; its card's play mark (`PLAYER_X`, `PLAYER_Y`)
# starts the engine, whose page is drawn in the card's place: YouTube's
# player, captured before play, playing, paused by a click, seeked half way by
# a click on its progress bar (`SEEK_Y`), and playing on from there. The scene fails unless an
# `ircord --web-engine` process runs after the first press: a missed play
# mark, or a fallback to the card, is not a capture of the engine. Whether
# the system's video helper runs is logged. The app's stderr is kept
# (`web-player-stderr.log`).
if [ "${CAPTURE_ONLY:-}" = web-player ]; then
  xdotool windowfocus --sync "$WIN"
  xdotool key ctrl+comma
  sleep 1
  xdotool key Tab
  xdotool type --delay 30 "youtube"
  xdotool key Return
  sleep 3
  shot web-player-1-setting
  stop_app web-player-setting
  python3 - "$XDG_CONFIG_HOME/com.ircord.gpui/state.json" <<'PY'
import json, os, sys
path = sys.argv[1]
state = json.load(open(path)) if os.path.exists(path) else {}
state.setdefault("features", {})["inlinePlayer"] = {"on": True}
json.dump(state, open(path, "w"), indent=2)
PY
  start_app
  sleep 5
  set -- $(curl -fsS -H "Origin: $SERVER" -H "Cookie: $COOKIE" "$SERVER/api/v1/bootstrap" | python3 -c '
import json, sys
s = json.load(sys.stdin)
c = [c for c in s["conversations"] if c["name"].lstrip("#").lower() == "capture"][0]
print(c["id"])')
  curl -fsS -o /dev/null -H "Origin: $SERVER" -H "Cookie: $COOKIE" -H 'Content-Type: application/json' \
    -d '{"clientId":"capture-web-player","text":"https://www.youtube.com/watch?v=M7lc1UVf-VE"}' \
    "$SERVER/api/v1/conversations/$1/messages"
  sleep 10
  shot web-player-2-card
  # The card's play mark: the middle of the newest message's box. The
  # engine's page takes the card's place, the same box.
  X=${PLAYER_X:-520}
  Y=${PLAYER_Y:-555}
  xdotool mousemove --window "$WIN" "$X" "$Y" click 1
  sleep 10
  shot web-player-3-player
  if ! pgrep -f -- '--web-engine' >/dev/null; then
    cp "$OUT/stderr.log" "$OUT/web-player-stderr.log" 2>/dev/null || true
    echo "web-player: no engine runs after the card's play mark was pressed" >&2
    exit 1
  fi
  # YouTube's own play button, in the middle of its player.
  xdotool mousemove --window "$WIN" "$X" "$Y" click 1
  sleep 12
  shot web-player-4-playing
  helper=no
  pgrep -x ircord-video >/dev/null && helper=yes
  echo "web-player: the system's video helper runs: $helper" >&2
  # A click on the video pauses it.
  xdotool mousemove --window "$WIN" "$X" "$Y" click 1
  sleep 3
  shot web-player-5-paused
  # The middle of YouTube's progress bar, shown while paused: half way.
  xdotool mousemove --window "$WIN" "$X" "${SEEK_Y:-590}" click 1
  sleep 3
  shot web-player-6-seeked
  # Play again from there.
  xdotool mousemove --window "$WIN" "$X" "$Y" click 1
  sleep 8
  shot web-player-7-playing-on
  if pgrep -f -- '--web-engine' >/dev/null; then
    echo "web-player: the engine still runs" >&2
  else
    echo "web-player: the engine stopped (the card came back)" >&2
  fi
  cp "$OUT/stderr.log" "$OUT/web-player-stderr.log" 2>/dev/null || true
  stop_app web-player
  exit 0
fi

# `CAPTURE_ONLY=ircoid`: the game behind About's logo. Settings → About,
# five presses on the logo, the ready screen, a game moving (four frames
# while Right is held), paused, and About again after Escape.
if [ "${CAPTURE_ONLY:-}" = ircoid ]; then
  xdotool windowfocus --sync "$WIN"
  xdotool key ctrl+comma
  sleep 1
  # About, the last row of Settings' list.
  xdotool mousemove --window "$WIN" 280 620 click 1
  sleep 2
  shot ircoid-0-about
  for n in 1 2 3 4 5; do
    xdotool mousemove --window "$WIN" ${LOGO_X:-496} ${LOGO_Y:-241} click 1
    sleep 0.2
  done
  sleep 1
  shot ircoid-1-ready
  xdotool key space
  sleep 0.6
  xdotool keydown Right
  for n in 1 2 3 4; do shot ircoid-2-playing-$n; done
  xdotool keyup Right
  xdotool key p
  sleep 0.5
  shot ircoid-3-paused
  sleep 0.5
  shot ircoid-3-paused-later
  cmp -s "$OUT/ircoid-3-paused.png" "$OUT/ircoid-3-paused-later.png" \
    || echo "note: the paused game changed between two shots"
  # The table, from the High scores button; then the credits under it.
  xdotool mousemove --window "$WIN" ${SCORES_X:-771} ${SCORES_Y:-746} click 1
  sleep 2
  shot ircoid-4-table
  xdotool mousemove --window "$WIN" ${CREDITS_X:-601} ${CREDITS_Y:-426} click 1
  sleep 1
  for n in 1 2 3; do shot ircoid-5-credits-$n; sleep 0.4; done
  xdotool key Escape
  sleep 1
  shot ircoid-6-table-again
  xdotool key Escape
  sleep 1
  shot ircoid-7-about-again
  stop_app ircoid
  exit 0
fi
# `CAPTURE_ONLY=christmas`: the look of the first day of Christmas, turned on
# by hand. A friend on IRC and the account fill #capture with a busy
# conversation (a mention, links, code); then Settings → About, the word
# typed there, and stills of About while the colours fade and the first
# flakes fall, the conversation with its member list, a dialog, Settings →
# Appearance (the account's own scheme still chosen) and the member's menu.
# All of it in light, then again in dark after the account's mode is
# changed over HTTP as another device would (which is no pick: the look
# stays). The word again takes it off: the last still is the account's own.
# On 25 December the app starts with the look on, so the first word takes it
# off and every still is the other way round: run this on any other day.
if [ "${CAPTURE_ONLY:-}" = christmas ]; then
  CONVERSATION=$(curl -fsS -H "Origin: $SERVER" -H "Cookie: $COOKIE" "$SERVER/api/v1/bootstrap" | python3 -c '
import json, sys
s = json.load(sys.stdin)
print([c for c in s["conversations"] if c["name"].lstrip("#").lower() == "capture"][0]["id"])')
  mode() {
    curl -fsS -o /dev/null -X PUT -H "Origin: $SERVER" -H "Cookie: $COOKIE" -H 'Content-Type: application/json' \
      -d "{\"settings\":{\"mode\":\"$1\"}}" "$SERVER/api/v1/app/appearance"
  }
  mode light
  SERVER=$SERVER COOKIE=$COOKIE CONVERSATION=$CONVERSATION python3 - "$IRC_HOST" "$USER_NAME" <<'PY'
import json, os, socket, sys, time, urllib.request
host, me = sys.argv[1], sys.argv[2]
def irc(nick):
    s = socket.create_connection((host, 6667))
    send = lambda line: s.sendall((line + "\r\n").encode())
    send("NICK " + nick); send("USER %s 0 * :%s" % (nick, nick))
    time.sleep(2); send("JOIN #capture"); time.sleep(1)
    return lambda text: send("PRIVMSG #capture :" + text)
holly, rudolph = irc("holly"), irc("rudolph")
count = [0]
def mine(text):
    count[0] += 1
    request = urllib.request.Request(
        "%s/api/v1/conversations/%s/messages" % (os.environ["SERVER"], os.environ["CONVERSATION"]),
        data=json.dumps({"clientId": "capture-christmas-%d" % count[0], "text": text}).encode(),
        headers={"Origin": os.environ["SERVER"], "Cookie": os.environ["COOKIE"], "Content-Type": "application/json"})
    urllib.request.urlopen(request).read()
lines = [
    (holly, "morning all, the release branch is cut"),
    (holly, "changelog is here: https://ircord.com/changelog and the build went green on the second try"),
    (rudolph, "nice. did the reconnect fix make it in?"),
    (mine, "yes, it backs off now instead of hammering the server"),
    (mine, "the gist of it is `delay = min(base * 2 ** attempt, cap)` with a little jitter on top"),
    (mine, "```\nfn delay(attempt: u32) -> Duration {\n    let base = Duration::from_millis(500);\n    base.saturating_mul(1 << attempt.min(6))\n}\n```"),
    (rudolph, "\x02lovely\x02, that reads much better than the old loop"),
    (holly, "hey @%s, could you tag it before lunch?" % me),
    (mine, "will do, right after the smoke test"),
    (rudolph, "I'll watch the dashboards: https://status.ircord.com"),
    (holly, "and then nobody touches anything until January :)"),
    (mine, "deal"),
]
for say, text in lines:
    say(text)
    time.sleep(0.7)
time.sleep(3)
PY
  sleep 3
  xdotool windowfocus --sync "$WIN"
  about() {
    xdotool key ctrl+comma
    sleep 1
    # About, the last row of Settings' list.
    xdotool mousemove --window "$WIN" 280 728 click 1
    sleep 2
  }
  scenes() {
    # scenes NAME: the stills of one mode, with the look on and About open.
    xdotool key Escape
    sleep 0.6
    for n in 1 2 3; do shot "christmas-$1-conversation-snow-$n"; sleep 1.2; done
    sleep 30
    shot "christmas-$1-conversation"
    # The member's menu, from the first name in the member list.
    xdotool mousemove 1130 154 click 3
    sleep 1
    shot "christmas-$1-menu"
    xdotool key Escape
    sleep 0.5
    # A dialog: the + beside Channels.
    xdotool mousemove 219 342 click 1
    sleep 1.5
    shot "christmas-$1-dialog"
    xdotool key Escape
    sleep 0.5
    # Settings → Appearance, through the settings search.
    xdotool key ctrl+comma
    sleep 1
    xdotool key Tab
    xdotool type --delay 30 "scheme"
    xdotool key Return
    sleep 2
    shot "christmas-$1-settings"
    xdotool key Escape
    sleep 0.5
  }
  about
  shot christmas-0-about-before
  xdotool type --delay 60 hohoho
  for n in 1 2 3 4; do shot "christmas-light-about-$n"; done
  sleep 2
  shot christmas-light-about
  scenes light
  # Dark arrives from the account; the look stays on and turns to its night.
  mode dark
  sleep 3
  about
  shot christmas-dark-about
  # Off and on again, for the first flakes over the dark conversation.
  xdotool type --delay 60 hohoho
  sleep 1
  xdotool type --delay 60 hohoho
  sleep 0.5
  scenes dark
  about
  xdotool type --delay 60 hohoho
  sleep 2
  xdotool key Escape
  sleep 1
  shot christmas-9-off-again
  # Nothing typed on About reached the message box or the account.
  curl -fsS -H "Origin: $SERVER" -H "Cookie: $COOKIE" "$SERVER/api/v1/app/appearance" >"$OUT/christmas-appearance.json"
  ! grep -qi christmas "$OUT/christmas-appearance.json" || { echo "the look was written to the account"; exit 1; }
  stop_app christmas
  exit 0
fi
if [ "${CAPTURE_ONLY:-}" = news ]; then
# News that moves: a message that arrives glides in, a reaction sends sparks
# from its chip, a message that mentions you gets one glint across its row.
# A burst of screenshots is taken right after each event; the app draws in
# software here at about 10 frames a second, so a motion of 150 to 600 ms
# shows in a few stills. `news-glide-sheet.png` and `news-lights-sheet.png` lay them side by side.
set -- $(curl -fsS -H "Origin: $SERVER" -H "Cookie: $COOKIE" "$SERVER/api/v1/bootstrap" | python3 -c '
import json, sys
s = json.load(sys.stdin)
c = [c for c in s["conversations"] if c["name"].lstrip("#").lower() == "capture"][0]
print(c["id"], c["networkId"])')
CONVERSATION=$1
post() {
  curl -fsS -H "Origin: $SERVER" -H "Cookie: $COOKIE" -H 'Content-Type: application/json'     -d "{\"clientId\":\"capture-news-$1\",\"text\":\"$2\"}" \
    "$SERVER/api/v1/conversations/$CONVERSATION/messages"
}
# Enough lines to be taller than the window, so a new row has somewhere to
# glide from; the backend lists them slowly and out of order, so wait until
# every one is listed before the first still.
LINES=60
for n in $(seq 1 $LINES); do post "h$n" "history line number $n, a little text to fill the row"; done >/dev/null
tries=0
until [ "$(curl -fsS -H "Origin: $SERVER" -H "Cookie: $COOKIE" "$SERVER/api/v1/conversations/$CONVERSATION/messages?limit=100" | python3 -c '
import json, sys
print(len([m for m in json.load(sys.stdin)["items"] if m["text"].startswith("history line")]))')" -ge "$LINES" ]; do
  tries=$((tries + 1)); [ "$tries" -le 60 ] || { echo "the history was not listed"; exit 1; }
  sleep 1
done
sleep 4
burst() {
  # burst NAME COUNT: COUNT screenshots one after another, as fast as they go.
  b=1; while [ "$b" -le "$2" ]; do shot "13-news-$1-$b" >/dev/null; b=$((b + 1)); done
}
shot 13-news-0-before
# 1. A message arrives while the newest one is in view.
post glide "a new message arrives while you read the newest one, long enough to be two lines of text so that its height is plain to see in the stills" >/dev/null
burst glide 8
sleep 1.5
# 2. A reaction is added to it (yours: the chip is the same).
MESSAGE=$(curl -fsS -H "Origin: $SERVER" -H "Cookie: $COOKIE" \
  "$SERVER/api/v1/conversations/$CONVERSATION/messages?limit=1" | python3 -c '
import json, sys
print(json.load(sys.stdin)["items"][-1]["id"])')
curl -fsS -o /dev/null -H "Origin: $SERVER" -H "Cookie: $COOKIE" -H 'Content-Type: application/json' \
  -d "{\"emoji\":\"🎉\",\"messageId\":\"$MESSAGE\"}" "$SERVER/api/v1/conversations/$CONVERSATION/reactions" >/dev/null
burst sparks 6
sleep 1.5
# 3. Someone else mentions you.
rm -f /tmp/mention-go
python3 - "$IRC_HOST" "$USER_NAME" <<'PY' &
import os, socket, sys, time
s = socket.create_connection((sys.argv[1], 6667))
send = lambda line: s.sendall((line + "\r\n").encode())
send("NICK friend"); send("USER friend 0 * :friend")
time.sleep(2); send("JOIN #capture")
deadline = time.time() + 60
while not os.path.exists("/tmp/mention-go") and time.time() < deadline:
    time.sleep(0.02)
send("PRIVMSG #capture :hey @%s, are you around for a minute?" % sys.argv[2])
time.sleep(2)
PY
sleep 6
touch /tmp/mention-go
burst glint 7
sleep 2
if command -v montage >/dev/null 2>&1; then
  montage "$OUT"/13-news-glide-*.png -tile 4x -geometry 640x400+2+2 "$OUT/news-glide-sheet.png"
  montage "$OUT"/13-news-sparks-*.png "$OUT"/13-news-glint-*.png -tile 4x -geometry 640x400+2+2 "$OUT/news-lights-sheet.png"
fi
stop_app news
exit 0
fi

if [ "${CAPTURE_ONLY:-}" = attract ]; then
# `/attract` on the rows that have an avatar: a plain first line, a later
# line of a group, one with a reaction and a reply with its quoted line. Someone else speaks between them, so each of yours starts a group
# and shows its avatar. Two stills of each, with the comet at its outline.
set -- $(curl -fsS -H "Origin: $SERVER" -H "Cookie: $COOKIE" "$SERVER/api/v1/bootstrap" | python3 -c '
import json, sys
s = json.load(sys.stdin)
c = [c for c in s["conversations"] if c["name"].lstrip("#").lower() == "capture"][0]
print(c["id"], c["networkId"])')
CONVERSATION=$1
post() {
  curl -fsS -H "Origin: $SERVER" -H "Cookie: $COOKIE" -H 'Content-Type: application/json' \
    -d "{\"clientId\":\"capture-attract-$1\",\"text\":\"$2\"${3:+,\"replyToId\":\"$3\"}}" \
    "$SERVER/api/v1/conversations/$CONVERSATION/messages"
}
newest() {
  curl -fsS -H "Origin: $SERVER" -H "Cookie: $COOKIE" \
    "$SERVER/api/v1/conversations/$CONVERSATION/messages?limit=1" | python3 -c '
import json, sys
print(json.load(sys.stdin)["items"][-1]["id"])'
}
rm -f /tmp/say-*
python3 - "$IRC_HOST" <<'PY' &
import os, socket, sys, time
s = socket.create_connection((sys.argv[1], 6667))
send = lambda line: s.sendall((line + "\r\n").encode())
send("NICK friend"); send("USER friend 0 * :friend")
time.sleep(2); send("JOIN #capture")
deadline = time.time() + 120
done = set()
while time.time() < deadline:
    for n in "123":
        f = "/tmp/say-" + n
        if os.path.exists(f) and n not in done:
            done.add(n); send("PRIVMSG #capture :someone else says something, number " + n)
    time.sleep(0.05)
PY
sleep 6
# The bot must be on IRC, or the rows would all join one group.
kill -0 $! 2>/dev/null || { echo "the friend bot is gone"; exit 1; }
FIRST=1
attract() {
  # The server lets a channel attract once in 30 s.
  [ "$FIRST" = 1 ] || sleep 31
  FIRST=0
  xdotool windowfocus --sync "$WIN"
  xdotool type --delay 30 "/attract"
  sleep 1
  xdotool key Return
  sleep 0.5
  xdotool key Return
  sleep 0.3
  shot "14-attract-$1-a"
  sleep 0.8
  shot "14-attract-$1-b"
}
say() { touch /tmp/say-$1; sleep 3; }
# 1. The first line of a group, nothing under it.
post plain "a plain message, a single line with nothing under it" >/dev/null
sleep 3
attract plain
# 2. A later line of a group: the comet laps the avatar and the line.
say 1
post first "the first line of a group" >/dev/null
sleep 1
post later "a later line of the same group, which the comet laps" >/dev/null
sleep 3
attract later
# 3. A message with a reaction under it.
say 2
post reacted "a message with a reaction under it" >/dev/null
sleep 3
REACTED=$(newest)
curl -fsS -o /dev/null -H "Origin: $SERVER" -H "Cookie: $COOKIE" -H 'Content-Type: application/json' \
  -d "{\"emoji\":\"🎉\",\"messageId\":\"$REACTED\"}" "$SERVER/api/v1/conversations/$CONVERSATION/reactions"
sleep 2
attract reaction
# 4. A reply with its quoted line.
say 3
post reply "a reply to the message with a reaction" "$REACTED" >/dev/null
sleep 3
attract reply
stop_app attract
exit 0
fi

if [ -z "${CAPTURE_ONLY:-}" ]; then
# A server emoji typed into the message box draws as its picture. Typing
# with nothing focused goes into the box.
xdotool type --delay 30 "hello :capture: there"
sleep 2
shot 5-emoji-in-box
xdotool key ctrl+a BackSpace

# A video in a message plays in place (through the ircord-video helper
# beside the app): a 6 s test video (colour bars and a tone), uploaded and
# sent to #capture over HTTP, then played by clicking its play button.
gst-launch-1.0 -q videotestsrc num-buffers=180 ! video/x-raw,width=1280,height=720,framerate=30/1 \
  ! vp8enc deadline=1 ! webmmux name=m ! filesink location=/tmp/capture.webm \
  audiotestsrc num-buffers=260 ! audioconvert ! vorbisenc ! m.
set -- $(curl -fsS -H "Origin: $SERVER" -H "Cookie: $COOKIE" "$SERVER/api/v1/bootstrap" | python3 -c '
import json, sys
s = json.load(sys.stdin)
c = [c for c in s["conversations"] if c["name"].lstrip("#").lower() == "capture"][0]
print(c["id"], c["networkId"])')
CONVERSATION=$1 NETWORK=$2
set -- $(curl -fsS -H "Origin: $SERVER" -H "Cookie: $COOKIE" \
  -F "file=@/tmp/capture.webm;type=video/webm" "$SERVER/api/v1/uploads?networkId=$NETWORK" \
  | python3 -c 'import json, sys; u = json.load(sys.stdin); print(u["id"], u["url"])')
UPLOAD=$1 VIDEO_URL=$2
curl -fsS -o /dev/null -H "Origin: $SERVER" -H "Cookie: $COOKIE" -H 'Content-Type: application/json' \
  -d "{\"clientId\":\"capture-video\",\"text\":\"$VIDEO_URL\",\"attachments\":[\"$UPLOAD\"]}" \
  "$SERVER/api/v1/conversations/$CONVERSATION/messages"
sleep 3
shot 6-video-idle
# The play button: the middle of the newest message's 400x225 box, in
# the window (which starts 40 px right of the screen's left edge).
xdotool mousemove --window "$WIN" ${VIDEO_X:-520} ${VIDEO_Y:-555} click 1
sleep 2
shot 7-video-playing
rss() { ps -o rss= -p "$1" 2>/dev/null | tr -d ' '; }
HELPER=$(ps -eo pid=,args= | awk '$2 ~ /ircord-video$/ {print $1}' | tail -1)
ps -eo pid,rss,args | grep -v grep | grep -E "dist/ircord" | cut -c1-200 >"$OUT/video-ps.txt" || true
echo "resident memory at 2 s: app $(rss "$APP") kB, helper $(rss "$HELPER") kB" | tee "$OUT/video-memory.txt"
sleep 30
echo "resident memory at 32 s: app $(rss "$APP") kB, helper $(rss "$HELPER") kB" | tee -a "$OUT/video-memory.txt"
shot 8-video-ended

# /attract: a comet laps the newest of your messages twice, shedding sparks
# over the rows below, and lands on its group's avatar; after three seconds
# it is gone. The first Return takes the suggested command, the second
# sends it.
for n in 1 2; do
  curl -fsS -o /dev/null -H "Origin: $SERVER" -H "Cookie: $COOKIE" -H 'Content-Type: application/json' \
    -d "{\"clientId\":\"capture-attract-$n\",\"text\":\"attract test $n\"}" \
    "$SERVER/api/v1/conversations/$CONVERSATION/messages"
done
sleep 3
xdotool windowfocus --sync "$WIN"
xdotool type --delay 30 "/attract"
sleep 1
xdotool key Return
sleep 0.5
xdotool key Return
sleep 0.5
shot 10-attract-comet-1
sleep 0.6
shot 10-attract-comet-2
sleep 0.9
shot 10-attract-comet-3
# The landing: the burst and the landing ring live from 2.6 to 3 s.
sleep 0.15
shot 10-attract-comet-4
sleep 0.1
shot 10-attract-comet-5
sleep 4
shot 10-attract-over

# A fresh start signs in from the keyring alone.
stop_app 1
start_app
sleep 7
shot 4-restarted

# Settings → Emotes → Discover, reached through the settings search: a page
# of emoji.gg's emoji with their pictures. The backend reads emoji.gg
# itself (this scene needs the internet), and a cold first read can fail,
# so ask until a page comes back first.
i=0
until curl -fsS -H "Origin: $SERVER" -H "Cookie: $COOKIE" "$SERVER/api/v1/emotes/discover?limit=30" \
  | grep -q '"providerId"'; do
  i=$((i + 1)); [ "$i" -lt 10 ] || { echo "Discover listed nothing (is emoji.gg reachable?)"; break; }
  sleep 10
done
xdotool windowfocus --sync "$WIN"
xdotool key ctrl+comma
sleep 1
xdotool key Tab
xdotool type --delay 30 "discover"
xdotool key Return
sleep 10
shot 9-emotes-discover
stop_app 2
else
stop_app 1
fi

# A personal theme whose CSS sets the accent and the rail, switched on for
# the account, then a fresh start: the app draws the theme's CSS.
THEME='{"format":1,"id":"t-capture-css","name":"Capture CSS","updatedAt":"c1","base":{"dark":"ircord-dark","light":"ircord-light"},"colors":{},"css":":root { --accent: #e0457b; --rail: #2a1f3d } .x { color: red }"}'
api() { curl -fsS -o /dev/null -X "$1" -H "Origin: $SERVER" -H "Cookie: $COOKIE" -H 'Content-Type: application/json' -d "$2" "$SERVER$3"; }
api PUT "{\"theme\":$THEME}" /api/v1/app/themes/t-capture-css
api PATCH '{"customCss":true}' /api/v1/app/themes
api PUT '{"settings":{"mode":"dark","theme":"t-capture-css"}}' /api/v1/app/appearance
start_app
sleep 7
shot 6-css-theme
stop_app 3

# A personal theme with a background picture (the web's "Personal theme
# background"): the picture is uploaded, the theme names it, and the app
# draws it behind the whole window (`app`) or behind the conversation
# (`conversation`), in dark and in light. `CAPTURE_THEME=<dir>` swaps in a
# theme file (`theme.json`, an exported `.ircord-theme.json`) and its
# picture (`picture.*`) for the generated ones.
set -- $(curl -fsS -H "Origin: $SERVER" -H "Cookie: $COOKIE" "$SERVER/api/v1/bootstrap" | python3 -c '
import json, sys
s = json.load(sys.stdin)
c = [c for c in s["conversations"] if c["name"].lstrip("#").lower() == "capture"][0]
print(c["id"], c["networkId"])')
CONVERSATION=$1 NETWORK=$2
for n in 1 2 3; do
  curl -fsS -o /dev/null -H "Origin: $SERVER" -H "Cookie: $COOKIE" -H 'Content-Type: application/json' \
    -d "{\"clientId\":\"capture-backdrop-$n\",\"text\":\"a message to read over the picture, number $n\"}" \
    "$SERVER/api/v1/conversations/$CONVERSATION/messages"
done
if [ -n "${CAPTURE_THEME:-}" ]; then
  PICTURE=$(ls /theme/picture.* | head -1)
else
  PICTURE=/tmp/backdrop.png
  python3 -c '
import struct, sys, zlib
w, h = 640, 360
def chunk(kind, data):
    return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
rows = b"".join(b"\0" + b"".join(
    bytes((40 + 150 * x // w, 60 + 100 * y // h, 200 - 120 * x // w)) for x in range(w)) for y in range(h))
sys.stdout.buffer.write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0))
    + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))
' >"$PICTURE"
fi
TYPE=$(python3 -c 'import sys; print({"png":"image/png","webp":"image/webp","jpg":"image/jpeg","jpeg":"image/jpeg"}[sys.argv[1].rsplit(".",1)[1]])' "$PICTURE")
PICTURE_URL=$(curl -fsS -H "Origin: $SERVER" -H "Cookie: $COOKIE" \
  -F "file=@$PICTURE;type=$TYPE" "$SERVER/api/v1/uploads?networkId=$NETWORK" \
  | python3 -c 'import json, sys; print(json.load(sys.stdin)["url"])')
theme() {
  python3 - "$1" "$PICTURE_URL" <<'PY' >/tmp/backdrop-theme.json
import json, os, sys
placement, url = sys.argv[1], sys.argv[2]
if os.environ.get("CAPTURE_THEME"):
    file = json.load(open("/theme/theme.json"))
    theme = {"format": 1, "id": "t-capture-bg-" + placement, "name": file["name"], "updatedAt": "c1",
             "base": file["base"], "colors": file["colors"], "css": file.get("css", ""),
             "background": dict(file.get("background") or {}, url=url)}
else:
    seeds = lambda c, s, o, i, m, a: {"canvas": c, "surface": s, "overlay": o, "ink": i, "muted": m, "accent": a,
        "palette": {k: v for k, v in zip(["red", "orange", "yellow", "green", "cyan", "blue", "purple", "pink"],
            ["#f87171", "#fb923c", "#fbbf24", "#22c55e", "#5fc4dc", "#86b6ef", "#b3a2ea", "#ee9fc4"])}}
    theme = {"format": 1, "id": "t-capture-bg-" + placement, "name": "Capture backdrop", "updatedAt": "c1",
             "base": {"dark": "ircord-dark", "light": "ircord-light"},
             "colors": {"dark": seeds("#07090d", "#161a22", "#2a3140", "#e8ebf1", "#9aa3b2", "#7ea6ff"),
                        "light": seeds("#e4e8ef", "#ffffff", "#d3d9e4", "#141821", "#5a6473", "#2b59c3")},
             "css": "",
             "background": {"url": url, "placement": placement, "fit": "cover", "position": "center",
                            "dim": 55, "blur": 0, "panelOpacity": 85}}
json.dump({"theme": theme}, sys.stdout)
PY
  curl -fsS -o /dev/null -X PUT -H "Origin: $SERVER" -H "Cookie: $COOKIE" -H 'Content-Type: application/json' \
    -d @/tmp/backdrop-theme.json "$SERVER/api/v1/app/themes/t-capture-bg-$1"
}
appearance() { api PUT "{\"settings\":{\"mode\":\"$1\",\"theme\":\"t-capture-bg-$2\"}}" /api/v1/app/appearance; }
theme app
for mode in dark light; do
  appearance $mode app
  start_app
  sleep 8
  shot 11-backdrop-app-$mode
  stop_app backdrop-app-$mode
done
if [ -z "${CAPTURE_THEME:-}" ]; then
  theme conversation
  appearance dark conversation
  start_app
  sleep 8
  shot 11-backdrop-conversation-dark
  stop_app backdrop-conversation
fi

# The theme editor's Background part: Settings → Appearance → Your themes →
# Edit, on the theme that has the picture.
appearance dark app
start_app
sleep 8
xdotool windowfocus --sync "$WIN"
xdotool key ctrl+comma
sleep 1
xdotool key Tab
xdotool type --delay 30 "your themes"
xdotool key Return
sleep 2
shot 12-theme-editor-0
# Edit on the second theme's row.
xdotool mousemove 939 506 click 1
sleep 2
xdotool mousemove 850 450
for n in 1 2 3; do
  xdotool click --repeat 5 --delay 100 5
  sleep 1
  shot 12-theme-editor-$n
done
stop_app theme-editor
"##;

pub fn run(root: &Path) -> Result<()> {
    let only = std::env::var("CAPTURE_ONLY").unwrap_or_default();
    // The app's own web engine is built only where it is asked for.
    if only == "web-player" {
        crate::container::build_linux_with(root, &["ircord-app/web-engine"])?;
    } else {
        crate::container::build_linux(root)?;
    }
    // The session bus refuses to start for a user ID with no name, and the
    // container runs as the host's user, which the image does not know.
    let passwd = root.join("target/capture-passwd");
    let (uid, gid) = (id("-u")?, id("-g")?);
    std::fs::write(
        &passwd,
        format!("root:x:0:0::/root:/bin/sh\nircord:x:{uid}:{gid}::/tmp:/bin/sh\n"),
    )?;
    let e2ee = std::env::var("CAPTURE_ONLY")
        .is_ok_and(|o| o == "e2ee" || o == "e2ee-group" || o == "admin-locked" || o == "bots");
    // The gallery needs pictures in its link previews.
    let media = only == "gallery" || only == "web-player";
    let backend = Backend::start_with_media(root, e2ee, media)?;
    let mut extra = backend.network_args();
    extra.extend([
        "-v".into(),
        format!("{}:/etc/passwd:ro", passwd.display()),
        "-e".into(),
        format!("IRC_HOST={}", backend.ergo),
        "-e".into(),
        format!("CAPTURE_ADMIN_TOKEN={}", backend.admin_token),
        "--shm-size".into(),
        "256m".into(),
    ]);
    // `CAPTURE_ONLY=theme` skips the long scenes; `CAPTURE_THEME=<dir>` holds
    // a `theme.json` and a `picture.*` for the background scene.
    if let Ok(only) = std::env::var("CAPTURE_ONLY") {
        extra.extend(["-e".into(), format!("CAPTURE_ONLY={only}")]);
    }
    if let Ok(dir) = std::env::var("CAPTURE_THEME") {
        let dir = std::fs::canonicalize(&dir).with_context(|| format!("CAPTURE_THEME {dir}"))?;
        extra.extend([
            "-v".into(),
            format!("{}:/theme:ro", dir.display()),
            "-e".into(),
            "CAPTURE_THEME=1".into(),
        ]);
    }
    let result = crate::container::run_with(
        root,
        &extra,
        &["dbus-run-session", "--", "sh", "-c", SCRIPT, "capture"],
    );
    if result.is_err() {
        backend.print_logs();
    }
    drop(backend);
    result.context("the capture run failed")?;
    println!("screenshots and the app's logs are in target/capture/");
    Ok(())
}

fn id(flag: &str) -> Result<String> {
    let out = std::process::Command::new("id").arg(flag).output()?;
    Ok(String::from_utf8(out.stdout)?.trim().to_string())
}
