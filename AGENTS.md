# Project agent memory

IRCord's native desktop client in Rust and GPUI (through `gpui-kit`). It talks
to the IRCord Go backend over the same HTTP and WebSocket contract as the web
client; it never speaks IRC itself. Layout and commands are in
[README.md](README.md).

## Sharp edges

- This machine has no C toolchain or GPUI system libraries. Every compile,
  clippy and test run goes through the build container:
  `cargo xtask shell -- cargo test -p ircord-client`. Only `cargo fmt` and
  `cargo xtask contract` run on the host. macOS cannot be built here at all:
  `cargo xtask build macos` and `package macos` run on a Mac, and CI's
  `macos-arm64` job (`.github/workflows/build-installers.yaml`) is the only
  Mac build anyone sees on a pull request.
- To look at the app without a screen, `cargo xtask capture` runs the Linux
  build against a disposable backend and leaves screenshots in
  `target/capture/`. Your own Xvfb must run with `-extension COMPOSITE`, or
  every capture is black (see `xtask/src/capture.rs`, whose header lists the
  `CAPTURE_ONLY` scenes: `fade`, `news`, `attract`, `theme`, `appimage`, `ircoid`, `web-player`, `e2ee`, `e2ee-group`, `christmas`, `admin`, `admin-locked`, `passkeys`, `bots`, `tags`, `owner-tags`, `gallery`, `news-view`).
- A theme's background picture is `theme::backdrop` (read with the session, decoded once, floors from `store::appearance::theme_backdrop`); a surface it shows through takes its colour from `backdrop::shell`/`get`, never `theme.sidebar` directly. `CAPTURE_ONLY=theme` and `CAPTURE_THEME=<dir with theme.json and picture.*>` narrow `cargo xtask capture` to that scene. `CAPTURE_ONLY=fade` captures a theme change fading (a few frames, light to dark).
- A theme change fades in over 200 ms (`theme::fade`): `theme::get` holds in-between colours meanwhile, so a UI test that reads colours after an edit, or after the account's look arrives, waits for `!theme::fade::active(cx)`; `theme::set` snaps. Anything costly per colour set (diagrams, the ambient light) reads `theme::settled`, the final colours.
- On 25 December, by the local date, `theme::christmas` lays a look of its own over the account's for the day (rules: `ircord_client::christmas`). It is never written to the appearance document and is named nowhere in the interface, on purpose. Only the running app follows the calendar (`follow_calendar`); a UI test has no day until it picks one with `theme::christmas::use_clock`. A setting that chooses colours saves through `theme::appearance::edit`, which puts the look away for the day; any other through `edit_other`.
- `crates/client` must not depend on GPUI: everything except drawing is
  tested there, without a window.
- Anything that calls the operating system for sound, video, the camera or
  notifications lives in `crates/platform` (no GPUI). The ladder clippies it
  for macOS and Windows too, the only compile gate for code nobody here can
  run. Linux video is the `ircord-video` helper (`crates/video-gst`), so the
  app itself never links GStreamer. In the AppImage, the launcher points
  `LD_LIBRARY_PATH`, GStreamer's plugin path and more into the image;
  `main` gives the process the system's back
  (`appimage::restore_system_env`) before anything starts a program. A UI test that needs sound calls
  `media::sound::use_null`; the fixture opens no device. One that needs the
  camera installs `features::encryption::scan::Opener` with a fake that
  shows `camera::qr_picture`.
- Voice calls are `crates/call` (LiveKit, whose prebuilt libwebrtc needs the
  image's clang 21); the ladder builds it for Linux and Windows, never for
  macOS: CI's Mac job is its only macOS build. Its sound is its own (cpal,
  WebRTC's audio processing, RNNoise; `crates/call/src/lib.rs` says why), not
  WebRTC's device module. `livekit`'s sub-crates are held with `=` in
  `crates/call/Cargo.toml`: their patch releases break livekit 0.12.1. The
  call's rules are `ircord_client::voice::Voice`; a UI test installs
  `testing::voice::FakeConnector` with `features::voice::use_connector`,
  never LiveKit.
- `crates/contract/src/generated.rs` is generated from every schema in the
  pinned contract; change it only through `xtask/src/contract.rs` and
  `cargo xtask contract`. The socket envelope in `crates/contract/src/event.rs`
  is hand-written on purpose so unknown events decode as `Unknown`; a backend
  bump that adds an event type fails `crates/contract/tests/events.rs`.
- A feature adds no method to `client.rs` and no field to `Workspace` or
  `Changes`: it fills its pre-created files under `crates/client/src/api/` and
  `store/`, runs requests with `Client::call`, and tests against
  `ircord_client::testing::CannedServer` (feature `test-support`). Gate features on the server's
  `features` and `capabilities`, never on a version number.
- In `crates/app` a feature edits no shared view: it fills its pre-created
  `features/<name>.rs` (or `settings/<name>.rs`) and adds menu items, slots,
  panes, panels and keys through `registry.rs`. A menu item's `.order(…)` comes from
  `menu_order.rs`, which keeps every menu in the web client's order; place a
  new entry there rather than picking a number. Every string a person reads
  goes through `t!("id")`, with the text in its own
  `crates/app/i18n/en/<area>.ftl` (IDs start with the file name; the `i18n`
  tests fail on a missing or unused ID). Colours come from `theme::get(cx)`.
  A person's picture and name colour come from `ui::avatar::person` and
  `ui::avatar::name_color`: pictures load only from the signed-in server
  (`people::picture_url`, the web's #278 privacy rule), so never `img()` an
  `avatar_url` directly. `img(url)` sends no session: a picture under
  `/api/v1/` (Discover's previews) is read through the `Api` and drawn from
  bytes, as `settings/emotes.rs` does.
  A control drawn from a `div` takes `.reachable(&theme)` (`ui/focus.rs`)
  after `.test_support()`, so Tab reaches it; `tests/ui/audit.rs` fails on
  any shown control without a role, a name or keyboard reach.
  UI tests share `tests/ui/fixture.rs`, which runs the app against the
  `CannedServer`; wait with `fixture::wait`, not one `run_until_parked`.
  `window.click` refuses an element scrolled out of view: scroll its
  container with `window.scroll` first.
  Composer slots and suggestion providers run while the composer is being
  updated: read its text and caret with `composer::typed`, never
  `ctx.composer.read`. The composer intercepts printable keys typed
  anywhere: a focused element that takes keys itself puts `Input` in its
  key context (`features/link_cards/view.rs`). A view a slash command opens (`/list`, `/server`,
  `/gif`…) is wired with `features::commands::on_view`. Never name the type
  `.test_support()` returns in a signature: it exists only in test builds, so
  the release (`.exe`) build fails; return `Stateful<Div>` or
  `impl IntoElement` and call `.test_support()` at the use.
  Enter in a dialog's field also fires the dialog's Confirm, which closes
  it: a form that submits on Enter gives the dialog `.on_ok(|_, _, _| false)`.
  Icons: the app embeds gpui-kit's default set (`ui::icon::IconName`) and
  the Lucide icons listed in `ui/icon.rs`'s `WorkspaceIcons`; any other
  Lucide-only `gpui_kit::assets::IconName` compiles but draws nothing, so
  add it there.
  GPUI timers never fire in the headless tests: a debounce sleeps on the
  session's tokio runtime (`Session::runtime`), as `features/links.rs` does.
  A full page is a `ui::page::Page` (description, count chip, close, key
  hints; its hints name only keys the page handles). Escape is bound app-wide
  to Mark read, whose action runs before any `on_key_down`: a page that
  leaves on Escape captures `shortcuts::MarkRead`, as `features/inbox.rs` does.
- A live case that needs a server owner calls `support::make_owner`; `cargo
  xtask integration` gives the backend an operator token for it.
- End-to-end encryption (experimental) is `crates/client/src/e2ee/` on the
  shared core, pinned by commit in `crates/client/Cargo.toml`; what the core's
  spec leaves to clients (device approval, files) is in `docs/e2ee.md`, which a
  change to either updates. Nothing may reach the server in the clear in an
  encrypted conversation: sends go through the engine (the composer filter in
  `features/encryption.rs`), and tests check `E2eeBackend::plaintext`. Two-
  account cases use `testing::E2eeBackend`; the real backend runs with
  encryption only under `IRCORD_IT_E2EE=1 cargo xtask integration` and
  `CAPTURE_ONLY=e2ee cargo xtask capture`.
- Your own messages carry your member ID as `senderId`, not `you`; use
  `Workspace::is_self`.
- `crates/web-render` (experimental, no GPUI, no script) lays out and paints
  a web page with Blitz, for `crates/web`'s `render::Renderer` (its `lib.rs`
  says how they meet), pinned exactly at a beta: bump all `blitz-*` crates
  together and run its ignored `tests/embed.rs` against a fresh capture of
  the embed page (its header says how to make one). What Blitz lacks is
  filled in in that crate, never by editing the page; its `lib.rs` lists
  what, and a bump checks each item is still needed.
- `vendor/gpui-pre-windows` is GPUI's Windows backend with
  `vendor/gpui-pre-windows.patch` applied, so the `.exe` cross-builds on Linux.
  Read [vendor/README.md](vendor/README.md) before bumping `gpui-kit`.
- `crates/web` is IRCord's own web engine for embedded players (V8,
  html5ever, its own DOM; no GPUI). The app runs it as a child,
  `ircord --web-engine`, only with the `web-engine` feature (off by default).
  Script bindings are generated from `crates/web/webidl/` by
  `crates/web-bindgen`; a member is implemented in
  `crates/web/src/bindings/<interface>.rs`, and every file there is taken for
  an interface. A binding keeps page-wide state in `Host::state::<T>()`, not
  in a new `Host` field; values the generator passes through (dictionaries,
  buffers, promises) are read with `js::values`.
  `cargo test -p ircord-web --test player_boot -- --ignored
  --nocapture` loads YouTube's embed live and lists what the page needed and
  lacked. The engine names itself in its User-Agent, sends the Referer
  `https://com.ircord.gpui/` on every redirect hop, shows only embed URLs
  (`Config::allow`, checked after redirects too), injects and filters
  nothing on purpose, and asks the app for the link card
  (`FromEngine::Fallback`) when it cannot play honestly. The protocol lives
  in `ircord_platform::web_engine` (no V8), which both sides use; the app
  shows the page in `features/link_cards.rs`, started by
  `ircord_web::child::launch`.
- `crates/web-media` (no GPUI, no V8) is the engine's `<video>` for the
  progressive file, on `ircord_platform::video`, with `compose` to put its
  picture under `crates/web-render`'s cut-out. A redirect is followed in
  `crates/web-media`, not by the player, so a cookie never reaches another
  host. Its live tests (the real helper over a local server) are
  `crates/video-gst/tests/web_media.rs`. `crates/web` draws with
  `crates/web-render` through `render/blitz.rs` (its header says how the
  two trees are kept in step) and, when `Config::video` is set (the child
  the app starts), plays media through `src/video.rs`; without it media run
  in the decode-nothing shell of `src/media/`. Tests: `crates/web/tests/render.rs`.
  Media Source Extensions' byte streams (fragmented MP4, WebM), track
  buffers and the feed to a decoder are `ircord_web_media::mse` (its
  `testdata` builds both formats for tests, feature `test-support`);
  `crates/web` offers `MediaSource` only in `MediaMode::Adaptive` and only
  what `Config::decoders` decodes: never claim a codec nothing decodes. The
  app's child takes that path with `--adaptive` (Settings → Experimental →
  Higher quality), on `media::system_decoders`, the engine's own
  (`media::decode`, below). `IRCORD_WEB_MSE=1` runs `player_boot` on it,
  decoding nothing; `IRCORD_WEB_MSE=decode` with the real decoders.
- `crates/web-decode` (no GPUI, no V8; its decoders compile no C) decodes
  what Media Source Extensions append, on the processor. `crates/web`'s
  `media::decode` puts its `Player` behind `ircord_web_media::mse`'s
  `Decoders` seam, answering `isTypeSupported` with `support`'s codec
  forms and limits. A codec or a larger picture is promised there only
  after its ignored `bench` test shows it decodes in time.
- The sign-in lives in the OS credential store; there is deliberately no file
  fallback. A Linux session without a keyring service shows the error.

## Delivery

Changes are delivered by pull request on `ircord/frontend-gpui`. Pass this
ladder locally before pushing, push the branch once, and open the pull request
as a draft. The ladder is the gate: a draft runs no CI. Marking it ready runs
`check.yaml` (steps 1 to 3), and `build-installers.yaml` as well when it
touches a path under `pull_request: paths:` in that workflow, the one list
(`cargo xtask ladder` reads it too). Keep the pull request a draft until the maintainer
marks it ready for review. `cargo xtask ladder` runs steps 1 to 4,
`cargo xtask check` steps 1 to 3.

1. `cargo fmt --check` and `cargo clippy --workspace --all-targets -- -D warnings`.
2. `cargo xtask contract --check`: the committed contract matches the backend
   checkout it names (`IRCORD_BACKEND`, default `../ircord-backend`).
3. `cargo test --workspace`: contract, client and headless UI tests.
4. `cargo check -p ircord-app --bin ircord` (also with `--features
   web-engine`) and the same with `cargo xwin check` for Windows: the app
   compiles without test features and for Windows. When the change against `main` touches a path that makes CI build
   the installers (the `pull_request` paths in `build-installers.yaml`),
   `cargo xtask package windows` and `cargo xtask package linux` as well: the
   setup `.exe`, the `.deb` and the AppImage exist in `dist/`. `cargo xtask
   ladder` decides.
5. For changes to the client's networking, `cargo xtask integration`: the
   client against a real backend and IRC server in disposable containers.
6. For a change a user can see: run it against a disposable local backend
   (`cargo xtask capture` on Linux) and say in the change note what was
   checked by eye and on which platform. A change nobody has run on Windows
   says so.
7. One line under `## Unreleased` in `CHANGELOG.md` for user-visible changes,
   in the style the other IRCord repositories use.
8. Push the branch once, with the ladder green on that exact commit, and open
   a draft pull request against `main`. Do not push further commits to a branch
   under review without a reason; each new commit restarts review.
9. Bumping `gpui-kit` is its own change: re-apply the Windows patch, run the
   whole ladder, and have the result run once on Windows before it lands.

A release is `publish.yaml`, started by hand (README.md, "Publishing a
release"); it is the only job that sees the update signing key.

## Maintaining this file

Keep this file for knowledge useful to almost every future agent session in this project.
Do not repeat what the codebase already shows; point to the authoritative file or command instead.
Prefer rewriting or pruning existing entries over appending new ones.
When updating this file, preserve this bar for all agents and keep entries concise.
