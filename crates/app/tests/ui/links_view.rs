//! Tests for package FD3: the links view and the channel gallery, against
//! the canned server.

use gpui_kit::test::{TestEventExt, TestWindowExt};
use gpui_kit::{AppContext, TestAppContext};
use ircord_app::features::{gallery, links};
use ircord_app::route::Route;
use ircord_client::testing::{CannedServer, Recorded, Reply};
use serde_json::{Value, json};

use crate::fixture::{Fixture, bootstrap, open_with, snapshot, wait};

fn source(message: &str, conversation: &str, url: &str, nsfw_known: bool) -> Value {
    json!({
        "conversationId": conversation, "networkId": "n1", "messageId": message,
        "senderId": "m-bob", "postedAt": "2026-11-21T10:00:00Z",
        "excerpt": format!("look at this: {url}"), "url": url,
        "nsfw": false, "nsfwKnown": nsfw_known
    })
}

fn card(identity: &str, kind: &str, url: &str, sources: Vec<Value>, count: i64) -> Value {
    json!({
        "identity": identity, "kind": kind, "host": "example.com", "url": url,
        "lastPostedAt": "2026-11-21T10:00:00Z", "count": count, "sources": sources
    })
}

/// The catalog: one page and one picture in `#general`, a second page of
/// one older link behind a cursor; images only when asked for.
fn serve(server: &CannedServer) {
    server.route_fn("GET", "/api/v1/links", |r| {
        let kinds = param(r, "kind");
        let pictures = vec![card(
            "pic",
            "image",
            "https://example.com/cat.png",
            vec![source(
                "2",
                "c-general",
                "https://example.com/cat.png",
                false,
            )],
            1,
        )];
        let page = if !param(r, "cursor").is_empty() {
            json!({"items": [card("old", "link", "https://example.com/old",
                vec![source("2", "c-general", "https://example.com/old", true)], 1)],
                "indexing": false})
        } else if kinds == ["image", "gif"] || kinds == ["image"] {
            json!({"items": pictures, "indexing": false})
        } else if param(r, "q") == ["nothing"] || param(r, "channelTag") == ["gallery"] {
            json!({"items": [], "indexing": false})
        } else {
            json!({
                "items": [
                    card("home", "link", "https://ircord.com",
                        vec![source("1", "c-general", "https://ircord.com", true),
                             source("2", "c-general", "https://ircord.com", true)], 3),
                    pictures[0].clone(),
                ],
                "nextCursor": "page-2", "indexing": true
            })
        };
        Reply::json(200, page)
    });
    server.route_fn(
        "POST",
        "/api/v1/conversations/*/messages/*/link-media",
        |r| {
            let url = r.json()["url"].as_str().unwrap_or("").to_string();
            let answer = if url.ends_with(".png") {
                json!({"kind": "media", "provider": "media", "url": url,
                       "assets": [{"kind": "image", "url": "https://media.invalid/cat.png",
                                   "width": 640, "height": 480, "contentType": "image/png"}]})
            } else {
                json!({"kind": "card", "provider": "page", "url": url, "assets": [],
                       "card": {"site": "IRCord", "title": "IRCord, the IRC client"}})
            };
            Reply::json(200, answer)
        },
    );
}

fn open(cx: &mut TestAppContext) -> Fixture {
    let f = open_with(cx, true, serve);
    bootstrap(&f, cx);
    f
}

fn frame(
    f: &Fixture,
    cx: &mut TestAppContext,
    run: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App),
) {
    cx.update_window(f.window, |_, window, cx| {
        window.render_frame(cx);
        run(window, cx);
    })
    .unwrap();
    cx.run_until_parked();
}

fn click(f: &Fixture, cx: &mut TestAppContext, id: &'static str) {
    frame(f, cx, |window, cx| window.click(id, cx));
}

/// Wait until the window shows `id`.
fn shows(f: &Fixture, cx: &mut TestAppContext, id: &'static str) {
    let window = f.window;
    wait(cx, id, move |cx| {
        window
            .update(cx, |_, window, cx| {
                window.render_frame(cx);
                window.try_find(id).is_some_and(|e| e.visible())
            })
            .unwrap_or(false)
    });
}

/// Wait until `id` reads `want`.
fn reads(f: &Fixture, cx: &mut TestAppContext, id: &'static str, want: &str) {
    let window = f.window;
    let want = want.to_string();
    wait(cx, &format!("{id} reading {want:?}"), move |cx| {
        window
            .update(cx, |_, window, cx| {
                window.render_frame(cx);
                window
                    .try_find(id)
                    .is_some_and(|e| e.label() == Some(want.as_str()))
            })
            .unwrap_or(false)
    });
}

/// Wait until `id`'s label starts with `want`.
fn starts(f: &Fixture, cx: &mut TestAppContext, id: &'static str, want: &str) {
    let window = f.window;
    let want = want.to_string();
    wait(cx, &format!("{id} starting {want:?}"), move |cx| {
        window
            .update(cx, |_, window, cx| {
                window.render_frame(cx);
                window
                    .try_find(id)
                    .and_then(|e| e.label().map(|l| l.starts_with(want.as_str())))
                    .unwrap_or(false)
            })
            .unwrap_or(false)
    });
}

/// How often the link-media service was asked about `url`.
fn link_media_asked(f: &Fixture, url: &str) -> usize {
    f.server
        .requests_to("POST", "/api/v1/conversations/*/messages/*/link-media")
        .iter()
        .filter(|r| r.json()["url"] == url)
        .count()
}

fn gone(f: &Fixture, cx: &mut TestAppContext, id: &'static str) -> bool {
    let mut gone = false;
    frame(f, cx, |window, _| gone = window.try_find(id).is_none());
    gone
}

/// Every value of `key` in the request's query, decoded.
fn param(r: &Recorded, key: &str) -> Vec<String> {
    url::form_urlencoded::parse(r.query.as_deref().unwrap_or_default().as_bytes())
        .filter(|(k, _)| k == key)
        .map(|(_, v)| v.into_owned())
        .collect()
}

/// Wait for a catalog request that `matches`.
fn listed(f: &Fixture, cx: &mut TestAppContext, what: &str, matches: impl Fn(&Recorded) -> bool) {
    wait(cx, what, |_| {
        f.server
            .requests_to("GET", "/api/v1/links")
            .iter()
            .any(&matches)
    });
}

fn route(f: &Fixture, cx: &mut TestAppContext) -> Option<Route> {
    cx.update(|cx| f.session.read(cx).route())
}

#[gpui_kit::test]
fn the_links_view_lists_cards_with_previews_and_jumps_to_a_post(cx: &mut TestAppContext) {
    let f = open(cx);
    click(&f, cx, "sidebar-links");
    assert_eq!(route(&f, cx), Some(Route::Links(None)));
    listed(&f, cx, "the whole catalog", |r| {
        param(r, "conversation").is_empty() && param(r, "limit") == ["30"]
    });
    // The page card takes its title from the server's preview.
    reads(&f, cx, "links-card-0", "IRCord, the IRC client");
    reads(&f, cx, "links-card-0-posts", "Posted 3 times");
    // Without a picture the page draws its artwork, which carries the
    // title, so the body leaves the title out.
    reads(&f, cx, "links-card-0-art", "IRCord, the IRC client");
    assert!(gone(&f, cx, "links-card-0-title"));
    reads(
        &f,
        cx,
        "links-card-0-source",
        "Jump to the message: bob in #general",
    );
    reads(&f, cx, "links-meta", "2+ links");
    shows(&f, cx, "links-indexing");
    // The picture's channel settings are unknown, so the whole card hides
    // behind its notice, and its preview is not asked for until shown.
    reads(&f, cx, "links-card-1", "Channel settings unavailable");
    assert!(gone(&f, cx, "links-card-1-preview"));
    assert_eq!(link_media_asked(&f, "https://example.com/cat.png"), 0);
    click(&f, cx, "links-card-1-show");
    shows(&f, cx, "links-card-1-preview");
    wait(cx, "the picture's preview asked for once shown", |_| {
        link_media_asked(&f, "https://example.com/cat.png") > 0
    });
    assert!(
        gone(&f, cx, "links-card-1-art"),
        "a picture needs no artwork"
    );

    // Older links load behind the cursor.
    click(&f, cx, "links-load-more");
    listed(&f, cx, "the second page", |r| {
        param(r, "cursor") == ["page-2"]
    });
    shows(&f, cx, "links-card-2");

    // "Posted 3 times" lists the posts; one jumps to its message.
    click(&f, cx, "links-card-0-posts");
    shows(&f, cx, "links-post-1");
    click(&f, cx, "links-post-1");
    wait(cx, "the conversation", |cx| {
        f.session.read(cx).route() == Some(Route::Conversation("c-general".into()))
    });
}

#[gpui_kit::test]
fn typed_filters_and_type_pills_narrow_the_list(cx: &mut TestAppContext) {
    let f = open(cx);
    let session = f.session.clone();
    cx.update(|cx| links::open(&session, None, cx));
    reads(&f, cx, "links-card-0", "IRCord, the IRC client");

    // A pill asks for one kind.
    click(&f, cx, "links-kind-image");
    listed(&f, cx, "images only", |r| param(r, "kind") == ["image"]);
    reads(&f, cx, "links-chip-0", "Remove the filter Type: Images");
    click(&f, cx, "links-chip-0");
    assert!(gone(&f, cx, "links-chip-0"));

    // Finished tokens become chips.
    click(&f, cx, "links-filter");
    frame(&f, cx, |window, cx| {
        window.input("in:#general host:Example.COM ", cx)
    });
    listed(&f, cx, "the typed filters", |r| {
        param(r, "conversation") == ["c-general"] && param(r, "host") == ["example.com"]
    });
    reads(
        &f,
        cx,
        "links-chip-0",
        "Remove the filter Channel: #general",
    );
    reads(
        &f,
        cx,
        "links-chip-1",
        "Remove the filter Site: Example.COM",
    );

    // A site that is not one is explained, and not asked for; Backspace in
    // the empty box removes it again.
    click(&f, cx, "links-chip-1");
    click(&f, cx, "links-filter");
    frame(&f, cx, |window, cx| window.input("host:exa_mple..com ", cx));
    reads(&f, cx, "links-problem", "Enter a host such as example.com.");
    assert!(
        f.server
            .requests_to("GET", "/api/v1/links")
            .iter()
            .all(|r| !param(r, "host").iter().any(|h| h.contains("exa_mple")))
    );
    frame(&f, cx, |window, cx| window.press("backspace", cx));
    assert!(gone(&f, cx, "links-problem"));

    // The text is searched for; nothing matching offers to clear the filters.
    frame(&f, cx, |window, cx| window.input("nothing", cx));
    listed(&f, cx, "the typed text", |r| param(r, "q") == ["nothing"]);
    reads(&f, cx, "links-empty", "No links match these filters.");
    click(&f, cx, "links-clear");
    listed(&f, cx, "the list without text", |r| {
        param(r, "q").is_empty() && param(r, "conversation") == ["c-general"]
    });
}

#[gpui_kit::test]
fn a_channel_opens_its_own_links_and_its_gallery(cx: &mut TestAppContext) {
    let f = open(cx);
    let session = f.session.clone();
    cx.update(|cx| links::open(&session, Some("c-general"), cx));
    assert_eq!(route(&f, cx), Some(Route::Links(Some("c-general".into()))));
    listed(&f, cx, "#general's links", |r| {
        param(r, "conversation") == ["c-general"]
    });
    reads(
        &f,
        cx,
        "links-chip-0",
        "Remove the filter Channel: #general",
    );

    // The gallery beside the channel lists its pictures and opens the viewer.
    cx.update(|cx| session.update(cx, |s, cx| s.select_conversation("c-general", cx)));
    click(&f, cx, "conversation-menu");
    frame(&f, cx, |window, cx| {
        let at = window
            .within("popup-menu")
            .find_by_label("Gallery")
            .bounds()
            .center();
        window.pointer_down(at, gpui_kit::MouseButton::Left, cx);
        window.pointer_up(at, gpui_kit::MouseButton::Left, cx);
    });
    listed(&f, cx, "#general's pictures", |r| {
        param(r, "conversation") == ["c-general"] && param(r, "kind") == ["image", "gif"]
    });
    reads(&f, cx, "gallery-meta", "1 picture");
    shows(&f, cx, "gallery-item-0-cover");
    click(&f, cx, "gallery-item-0-show");
    starts(
        &f,
        cx,
        "gallery-item-0",
        "Open picture 1 of 1, posted by bob ",
    );
    click(&f, cx, "gallery-item-0");
    shows(&f, cx, "viewer-position");

    // Closing the gallery leaves the channel.
    cx.update(|cx| gallery::toggle(&session, false, cx));
    assert!(gone(&f, cx, "gallery-panel"));
}

/// The server's channel tags: News on #general, Gallery on none of yours.
fn serve_tags(server: &CannedServer) {
    serve(server);
    server.route(
        "GET",
        "/api/v1/channel-tags",
        200,
        json!({"tags": [
            {"id": "news", "builtIn": true, "conversationIds": ["c-general"]},
            {"id": "gallery", "builtIn": true, "conversationIds": []}
        ]}),
    );
    server.route(
        "GET",
        "/api/v1/app/preferences",
        200,
        json!({"preferences": {}}),
    );
    server.route_fn("PUT", "/api/v1/app/preferences", |r| {
        Reply::json(200, json!({"preferences": r.json()["preferences"]}))
    });
}

/// Wait until the preferences saved `links`' filters as `want`.
fn stored(f: &Fixture, cx: &mut TestAppContext, want: Value) {
    wait(cx, &format!("links' filters stored as {want}"), |_| {
        f.server
            .requests_to("PUT", "/api/v1/app/preferences")
            .last()
            .is_some_and(|r| r.json()["preferences"]["contentViews"]["links"] == want)
    });
}

#[gpui_kit::test]
fn the_server_wide_view_filters_by_tag_and_nsfw_and_keeps_both(cx: &mut TestAppContext) {
    let f = open_with(cx, true, serve_tags);
    bootstrap(&f, cx);
    click(&f, cx, "sidebar-links");
    listed(&f, cx, "the server-wide view without NSFW", |r| {
        param(r, "scope") == ["server"]
            && param(r, "sensitive") == ["exclude"]
            && param(r, "conversation").is_empty()
    });

    // Include NSFW asks again and is stored.
    click(&f, cx, "links-include-nsfw");
    listed(&f, cx, "the server-wide view with NSFW", |r| {
        param(r, "sensitive") == ["include"]
    });
    stored(&f, cx, json!({"channelTags": [], "includeNsfw": true}));

    // A channel tag, by its name, narrows the list and is stored too.
    shows(&f, cx, "links-start-channel-tag");
    click(&f, cx, "links-filter");
    // Typed key by key: the key before its colon is not searched for.
    frame(&f, cx, |window, cx| window.input("channel-tag", cx));
    frame(&f, cx, |window, cx| window.input(":News ", cx));
    listed(&f, cx, "the news channels", |r| {
        param(r, "channelTag") == ["news"] && param(r, "sensitive") == ["include"]
    });
    reads(
        &f,
        cx,
        "links-chip-0",
        "Remove the filter Channel tag: News",
    );
    stored(
        &f,
        cx,
        json!({"channelTags": ["news"], "includeNsfw": true}),
    );
    reads(&f, cx, "links-card-0", "IRCord, the IRC client");
    std::thread::sleep(std::time::Duration::from_millis(400));
    cx.run_until_parked();
    assert!(
        f.server
            .requests_to("GET", "/api/v1/links")
            .iter()
            .all(|r| param(r, "q").is_empty()),
        "a filter's key is never searched for"
    );

    // A tag none of your channels has says so.
    click(&f, cx, "links-chip-0");
    click(&f, cx, "links-filter");
    frame(&f, cx, |window, cx| {
        window.input("channel-tag:gallery ", cx)
    });
    reads(&f, cx, "links-empty", "No channel you’re in has this tag.");

    // A channel's own view lists everything you hold there, without the
    // stored tags or server scope.
    let session = f.session.clone();
    cx.update(|cx| links::open(&session, Some("c-general"), cx));
    listed(&f, cx, "#general's own links", |r| {
        param(r, "conversation") == ["c-general"]
            && param(r, "scope").is_empty()
            && param(r, "sensitive").is_empty()
            && param(r, "channelTag").is_empty()
    });
    // Back to the server-wide view: its stored tag applies again (a read
    // made after the click: the one for `channel-tag:gallery` matches too).
    let before = f.server.requests_to("GET", "/api/v1/links").len();
    click(&f, cx, "links-chip-0");
    wait(
        cx,
        "the server-wide view read again with its stored tag",
        |_| {
            let requests = f.server.requests_to("GET", "/api/v1/links");
            requests.len() > before
                && requests[before..].iter().any(|r| {
                    param(r, "scope") == ["server"] && param(r, "channelTag") == ["gallery"]
                })
        },
    );
}

/// The chips' labels, in order.
fn chip_labels(f: &Fixture, cx: &mut TestAppContext) -> Vec<String> {
    let mut out = Vec::new();
    frame(f, cx, |window, _| {
        for i in 0..8 {
            match window.try_find(gpui_kit::ElementId::Name(format!("links-chip-{i}").into())) {
                Some(e) => out.push(e.label().unwrap_or_default().to_string()),
                None => break,
            }
        }
    });
    out
}

#[gpui_kit::test]
fn the_network_filter_chip_stays_beside_a_tag_chip(cx: &mut TestAppContext) {
    let f = open_with(cx, true, |server| {
        serve_tags(server);
        let mut s = snapshot();
        let mut away = s.networks[0].clone();
        away.id = "n2".into();
        away.name = "Away".into();
        s.networks.push(away);
        server.snapshot(&s);
    });
    bootstrap(&f, cx);
    let session = f.session.clone();
    cx.update(|cx| links::open(&session, None, cx));
    reads(&f, cx, "links-card-0", "IRCord, the IRC client");
    click(&f, cx, "links-filter");
    frame(&f, cx, |window, cx| window.input("network:Away ", cx));
    listed(&f, cx, "narrowed to a network", |r| {
        param(r, "network") == ["n2"]
    });
    reads(&f, cx, "links-chip-0", "Remove the filter Network: Away");
    click(&f, cx, "links-filter");
    frame(&f, cx, |window, cx| window.input("channel-tag:News ", cx));
    listed(&f, cx, "narrowed to a network and a tag", |r| {
        param(r, "network") == ["n2"] && param(r, "channelTag") == ["news"]
    });
    // The network filter still applies, so its chip stays beside the tag's.
    let chips = chip_labels(&f, cx);
    assert!(
        chips.contains(&"Remove the filter Network: Away".to_string()),
        "{chips:?}"
    );
    assert!(
        chips.contains(&"Remove the filter Channel tag: News".to_string()),
        "{chips:?}"
    );
}

#[gpui_kit::test]
fn two_windows_keep_their_own_tag_list(cx: &mut TestAppContext) {
    let a = open_with(cx, true, serve_tags);
    let b = open_with(cx, true, serve_tags);
    bootstrap(&a, cx);
    bootstrap(&b, cx);
    click(&a, cx, "sidebar-links");
    wait(cx, "A's tag list", |_| {
        !a.server
            .requests_to("GET", "/api/v1/channel-tags")
            .is_empty()
    });
    reads(&a, cx, "links-card-0", "IRCord, the IRC client");
    b.session.update(cx, |s, cx| s.navigate(Route::Search, cx));
    wait(cx, "B's tag list", |_| {
        !b.server
            .requests_to("GET", "/api/v1/channel-tags")
            .is_empty()
    });
    std::thread::sleep(std::time::Duration::from_millis(300));
    cx.run_until_parked();
    let reads = |f: &Fixture| f.server.requests_to("GET", "/api/v1/channel-tags").len();
    let before = (reads(&a), reads(&b));
    // An unread count in A is not classification: no tag list is stale.
    a.server.push(ircord_client::testing::frame(
        4,
        "conversation.counts",
        &json!({"id": "c-general", "unreadCount": 4, "mentionCount": 1}),
    ));
    std::thread::sleep(std::time::Duration::from_millis(500));
    cx.run_until_parked();
    assert_eq!(
        (reads(&a), reads(&b)),
        before,
        "one window reading its own tag list made the other read its again"
    );
}

#[gpui_kit::test]
fn a_tag_list_that_could_not_be_read_is_read_again_later(cx: &mut TestAppContext) {
    let f = open_with(cx, true, |server| {
        serve_tags(server);
        let calls = std::sync::atomic::AtomicUsize::new(0);
        server.route_fn("GET", "/api/v1/channel-tags", move |_| {
            if calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                return Reply::json(503, json!({"error": "try again"}));
            }
            Reply::json(
                200,
                json!({"tags": [
                    {"id": "news", "builtIn": true, "conversationIds": ["c-general"]}
                ]}),
            )
        });
    });
    bootstrap(&f, cx);
    click(&f, cx, "sidebar-links");
    reads(&f, cx, "links-card-0", "IRCord, the IRC client");
    wait(cx, "the failed read", |_| {
        !f.server
            .requests_to("GET", "/api/v1/channel-tags")
            .is_empty()
    });
    assert!(gone(&f, cx, "links-start-channel-tag"));
    // Past the pause, a later workspace change reads it again.
    std::thread::sleep(ircord_app::features::channel_tags::RETRY);
    let mut general = snapshot()
        .conversations
        .into_iter()
        .find(|c| c.id == "c-general")
        .unwrap();
    general.unread_count = 3;
    f.server.push(ircord_client::testing::frame(
        4,
        "conversation.updated",
        &general,
    ));
    shows(&f, cx, "links-start-channel-tag");
}

#[gpui_kit::test]
fn only_classification_changes_read_the_list_again(cx: &mut TestAppContext) {
    let f = open_with(cx, true, serve_tags);
    bootstrap(&f, cx);
    click(&f, cx, "sidebar-links");
    reads(&f, cx, "links-card-0", "IRCord, the IRC client");
    wait(cx, "the tag list", |_| {
        !f.server
            .requests_to("GET", "/api/v1/channel-tags")
            .is_empty()
    });
    let lists = |f: &Fixture| f.server.requests_to("GET", "/api/v1/links").len();
    let tag_lists = |f: &Fixture| f.server.requests_to("GET", "/api/v1/channel-tags").len();
    let before = (lists(&f), tag_lists(&f));
    let mut general = snapshot()
        .conversations
        .into_iter()
        .find(|c| c.id == "c-general")
        .unwrap();
    // An unread count is not classification: nothing is read again.
    general.unread_count = 7;
    f.server.push(ircord_client::testing::frame(
        4,
        "conversation.updated",
        &general,
    ));
    // Its channel tags change: the list and the tags are read again.
    general.channel_settings = Some(ircord_client::contract::ChannelSettings {
        tags: vec!["news".into()],
        ..Default::default()
    });
    f.server.push(ircord_client::testing::frame(
        5,
        "conversation.updated",
        &general,
    ));
    wait(cx, "the list read again", |_| {
        lists(&f) > before.0 && tag_lists(&f) > before.1
    });
    std::thread::sleep(std::time::Duration::from_millis(100));
    cx.run_until_parked();
    assert_eq!(
        (lists(&f), tag_lists(&f)),
        (before.0 + 1, before.1 + 1),
        "one change, one reload"
    );
}

/// The catalog and the server's channel tags, with Gallery on `#general`
/// when `tagged`; pictures only from a channel or a tag that has some.
fn serve_gallery(server: &CannedServer, tagged: bool) {
    serve_tags(server);
    let channels: Vec<&str> = if tagged { vec!["c-general"] } else { vec![] };
    server.route(
        "GET",
        "/api/v1/channel-tags",
        200,
        json!({"tags": [
            {"id": "news", "builtIn": true, "conversationIds": []},
            {"id": "gallery", "builtIn": true, "conversationIds": channels}
        ]}),
    );
    server.route_fn("GET", "/api/v1/links", move |r| {
        let picture = card(
            "pic",
            "image",
            "https://example.com/cat.png",
            vec![source(
                "2",
                "c-general",
                "https://example.com/cat.png",
                false,
            )],
            1,
        );
        let some = tagged || !param(r, "conversation").is_empty();
        let items = if some { vec![picture] } else { vec![] };
        Reply::json(200, json!({"items": items, "indexing": false}))
    });
}

/// Wait until the preferences saved the gallery's filters as `want`.
fn stored_gallery(f: &Fixture, cx: &mut TestAppContext, want: Value) {
    wait(
        cx,
        &format!("the gallery's filters stored as {want}"),
        |_| {
            f.server
                .requests_to("PUT", "/api/v1/app/preferences")
                .last()
                .is_some_and(|r| r.json()["preferences"]["contentViews"]["gallery"] == want)
        },
    );
}

/// Wait for a catalog request after the first `before` that `matches`.
fn listed_after(
    f: &Fixture,
    cx: &mut TestAppContext,
    before: usize,
    what: &str,
    matches: impl Fn(&Recorded) -> bool,
) {
    wait(cx, what, |_| {
        f.server.requests_to("GET", "/api/v1/links")[before..]
            .iter()
            .any(&matches)
    });
}

fn requests(f: &Fixture) -> usize {
    f.server.requests_to("GET", "/api/v1/links").len()
}

#[gpui_kit::test]
fn the_gallery_page_shows_pictures_of_gallery_channels(cx: &mut TestAppContext) {
    let f = open_with(cx, true, |s| serve_gallery(s, true));
    bootstrap(&f, cx);
    click(&f, cx, "sidebar-gallery");
    assert_eq!(route(&f, cx), Some(Route::Page(gallery::PAGE.into())));
    listed(&f, cx, "the server-wide gallery without NSFW", |r| {
        param(r, "scope") == ["server"]
            && param(r, "channelTag") == ["gallery"]
            && param(r, "kind") == ["image", "gif"]
            && param(r, "sensitive") == ["exclude"]
            && param(r, "conversation").is_empty()
    });
    reads(&f, cx, "gallery-page-meta", "1 picture");

    // The picture's channel settings are unknown, so it is covered until
    // shown; then it opens the viewer.
    shows(&f, cx, "gallery-page-item-0-cover");
    starts(&f, cx, "gallery-page-item-0", "Picture posted by bob");
    click(&f, cx, "gallery-page-item-0-show");
    assert!(gone(&f, cx, "gallery-page-item-0-cover"));
    starts(
        &f,
        cx,
        "gallery-page-item-0",
        "Open picture 1 of 1, posted by bob in #general ",
    );
    reads(
        &f,
        cx,
        "gallery-page-item-0-source",
        "Jump to the message: bob in #general",
    );

    // Include NSFW asks again and is kept with the account.
    let before = requests(&f);
    click(&f, cx, "gallery-include-nsfw");
    listed_after(&f, cx, before, "the gallery with NSFW", |r| {
        param(r, "scope") == ["server"] && param(r, "sensitive") == ["include"]
    });
    stored_gallery(&f, cx, json!({"channelTags": [], "includeNsfw": true}));

    // A gallery channel chosen above the wall is its own view: everything
    // you hold there, without server scope or the switch.
    reads(&f, cx, "gallery-page-channel-0", "#general");
    click(&f, cx, "gallery-page-channel-0");
    listed(&f, cx, "#general's pictures", |r| {
        param(r, "conversation") == ["c-general"]
            && param(r, "kind") == ["image", "gif"]
            && param(r, "scope").is_empty()
            && param(r, "channelTag").is_empty()
    });
    assert!(gone(&f, cx, "gallery-include-nsfw"));
    let before = requests(&f);
    click(&f, cx, "gallery-page-all");
    listed_after(&f, cx, before, "the server-wide gallery again", |r| {
        param(r, "scope") == ["server"] && param(r, "sensitive") == ["include"]
    });

    // The line under a picture jumps to its post.
    click(&f, cx, "gallery-page-item-0-source");
    wait(cx, "the conversation", |cx| {
        f.session.read(cx).route() == Some(Route::Conversation("c-general".into()))
    });
}

#[gpui_kit::test]
fn the_gallery_page_says_when_no_channel_is_tagged_gallery(cx: &mut TestAppContext) {
    let f = open_with(cx, true, |s| serve_gallery(s, false));
    bootstrap(&f, cx);
    let session = f.session.clone();
    cx.update(|cx| gallery::open(&session, cx));
    reads(
        &f,
        cx,
        "gallery-page-empty",
        "None of your channels is tagged Gallery yet.",
    );
    assert!(gone(&f, cx, "gallery-page-all"), "no channel to choose");

    // Once #general is tagged Gallery, the page says it has no pictures yet
    // and why some channels may be missing.
    f.server.route_fn("GET", "/api/v1/links", |_| {
        Reply::json(200, json!({"items": [], "indexing": false}))
    });
    f.server.route(
        "GET",
        "/api/v1/channel-tags",
        200,
        json!({"tags": [{"id": "gallery", "builtIn": true, "conversationIds": ["c-general"]}]}),
    );
    let mut general = snapshot()
        .conversations
        .into_iter()
        .find(|c| c.id == "c-general")
        .unwrap();
    general.channel_settings = Some(ircord_client::contract::ChannelSettings {
        tags: vec!["gallery".into()],
        ..Default::default()
    });
    f.server.push(ircord_client::testing::frame(
        4,
        "conversation.updated",
        &general,
    ));
    starts(
        &f,
        cx,
        "gallery-page-empty",
        "No pictures have been posted in your gallery channels yet.",
    );
}

#[gpui_kit::test]
fn the_channel_gallery_opens_the_gallery_page_and_escape_leaves_it(cx: &mut TestAppContext) {
    let f = open_with(cx, true, |s| serve_gallery(s, true));
    bootstrap(&f, cx);
    let session = f.session.clone();
    cx.update(|cx| session.update(cx, |s, cx| s.select_conversation("c-general", cx)));
    cx.update(|cx| gallery::toggle(&session, true, cx));
    reads(&f, cx, "gallery-meta", "1 picture");
    click(&f, cx, "gallery-open-page");
    assert_eq!(route(&f, cx), Some(Route::Page(gallery::PAGE.into())));
    reads(&f, cx, "gallery-page-meta", "1 picture");
    frame(&f, cx, |window, cx| window.press("escape", cx));
    wait(cx, "back in the conversation", |cx| {
        f.session.read(cx).route() == Some(Route::Conversation("c-general".into()))
    });
}

#[gpui_kit::test]
fn the_gallery_page_with_pictures_passes_the_audit(cx: &mut TestAppContext) {
    let f = open_with(cx, true, |s| serve_gallery(s, true));
    bootstrap(&f, cx);
    let session = f.session.clone();
    cx.update(|cx| gallery::open(&session, cx));
    // The pills, a covered tile's Show and its line all draw first.
    shows(&f, cx, "gallery-page-channel-0");
    shows(&f, cx, "gallery-page-item-0-show");
    shows(&f, cx, "gallery-page-item-0-source");
    let problems = cx
        .update_window(f.window, |_, window, cx| {
            crate::audit::audit("gallery", window, cx)
        })
        .unwrap();
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[gpui_kit::test]
fn the_gallery_page_follows_include_nsfw_from_another_device(cx: &mut TestAppContext) {
    let f = open_with(cx, true, |s| serve_gallery(s, true));
    bootstrap(&f, cx);
    let session = f.session.clone();
    cx.update(|cx| gallery::open(&session, cx));
    listed(&f, cx, "the gallery without NSFW", |r| {
        param(r, "sensitive") == ["exclude"]
    });
    // Another device turns Include NSFW on: the page reads its pictures
    // again with NSFW channels, and the switch shows it.
    let before = requests(&f);
    f.server.route(
        "GET",
        "/api/v1/app/preferences",
        200,
        json!({"preferences": {"contentViews": {"gallery": {"channelTags": [], "includeNsfw": true}}}}),
    );
    f.server.push(ircord_client::testing::frame(
        4,
        "client-preferences.updated",
        &json!({"revision": "r2"}),
    ));
    listed_after(&f, cx, before, "the gallery with NSFW", |r| {
        param(r, "scope") == ["server"] && param(r, "sensitive") == ["include"]
    });
    let window = f.window;
    wait(cx, "the switch on", move |cx| {
        window
            .update(cx, |_, window, cx| {
                window.render_frame(cx);
                window
                    .try_find("gallery-include-nsfw")
                    .is_some_and(|e| e.checked() == Some(true))
            })
            .unwrap_or(false)
    });
}

#[gpui_kit::test]
fn a_card_with_any_nsfw_source_hides_whole_until_shown(cx: &mut TestAppContext) {
    let f = open_with(cx, true, |server| {
        serve(server);
        // Shared in a safe channel first, then in one marked NSFW.
        let mut nsfw = source("2", "c-random", "https://example.com/spicy", true);
        nsfw["nsfw"] = json!(true);
        server.route(
            "GET",
            "/api/v1/links",
            200,
            json!({"items": [card("home", "link", "https://example.com/spicy",
                vec![source("1", "c-general", "https://example.com/spicy", true), nsfw], 2)],
                "indexing": false}),
        );
    });
    bootstrap(&f, cx);
    click(&f, cx, "sidebar-links");
    reads(&f, cx, "links-card-0", "NSFW link");
    assert!(
        gone(&f, cx, "links-card-0-source"),
        "not even who shared it"
    );
    assert_eq!(link_media_asked(&f, "https://example.com/spicy"), 0);
    reads(&f, cx, "links-card-0-show", "NSFW link: show it");
    click(&f, cx, "links-card-0-show");
    reads(&f, cx, "links-card-0", "IRCord, the IRC client");
}

#[gpui_kit::test]
fn a_channels_links_start_from_it_on_every_visit(cx: &mut TestAppContext) {
    let f = open(cx);
    let session = f.session.clone();
    cx.update(|cx| links::open(&session, Some("c-general"), cx));
    reads(
        &f,
        cx,
        "links-chip-0",
        "Remove the filter Channel: #general",
    );
    click(&f, cx, "links-chip-0");
    assert!(gone(&f, cx, "links-chip-0"));
    cx.update(|cx| session.update(cx, |s, cx| s.select_conversation("c-general", cx)));
    assert_eq!(route(&f, cx), Some(Route::Conversation("c-general".into())));
    // Opened for #general again: #general again, not what was left.
    cx.update(|cx| links::open(&session, Some("c-general"), cx));
    reads(
        &f,
        cx,
        "links-chip-0",
        "Remove the filter Channel: #general",
    );
}

#[gpui_kit::test]
fn two_windows_keep_their_own_links_view(cx: &mut TestAppContext) {
    let a = open(cx);
    let b = open(cx);
    let (sa, sb) = (a.session.clone(), b.session.clone());
    cx.update(|cx| links::open(&sa, Some("c-general"), cx));
    cx.update(|cx| links::open(&sb, None, cx));
    reads(
        &a,
        cx,
        "links-chip-0",
        "Remove the filter Channel: #general",
    );
    // A's view leaves its channel; then each window draws in turn.
    click(&a, cx, "links-chip-0");
    assert!(gone(&a, cx, "links-chip-0"));
    reads(&b, cx, "links-card-0", "IRCord, the IRC client");
    reads(&a, cx, "links-card-0", "IRCord, the IRC client");
    assert!(
        gone(&a, cx, "links-chip-0"),
        "B drawing its view rebuilt A's from the route"
    );
}

#[gpui_kit::test]
fn the_gallery_page_reads_again_after_leaving_through_a_conversation(cx: &mut TestAppContext) {
    let f = open_with(cx, true, |s| serve_gallery(s, true));
    bootstrap(&f, cx);
    let session = f.session.clone();
    cx.update(|cx| gallery::open(&session, cx));
    reads(&f, cx, "gallery-page-meta", "1 picture");
    cx.update(|cx| session.update(cx, |s, cx| s.select_conversation("c-general", cx)));
    let before = requests(&f);
    cx.update(|cx| gallery::open(&session, cx));
    listed_after(&f, cx, before, "the gallery read again", |r| {
        param(r, "scope") == ["server"]
    });
}

#[gpui_kit::test]
fn two_windows_keep_their_own_gallery_page(cx: &mut TestAppContext) {
    let a = open_with(cx, true, |s| serve_gallery(s, true));
    let b = open_with(cx, true, |s| serve_gallery(s, true));
    bootstrap(&a, cx);
    bootstrap(&b, cx);
    let (sa, sb) = (a.session.clone(), b.session.clone());
    cx.update(|cx| gallery::open(&sa, cx));
    cx.update(|cx| gallery::open(&sb, cx));
    reads(&b, cx, "gallery-page-channel-0", "#general");
    reads(&a, cx, "gallery-page-channel-0", "#general");
    // A chooses #general; then each window draws in turn.
    click(&a, cx, "gallery-page-channel-0");
    assert!(gone(&a, cx, "gallery-include-nsfw"));
    reads(&b, cx, "gallery-page-meta", "1 picture");
    reads(&a, cx, "gallery-page-meta", "1 picture");
    assert!(
        gone(&a, cx, "gallery-include-nsfw"),
        "B drawing its page rebuilt A's"
    );
}

/// The text on the clipboard.
fn clipboard(cx: &mut TestAppContext) -> Option<String> {
    cx.read_from_clipboard().and_then(|c| c.text())
}

/// Press `keys` in the window, as the person would.
fn press(f: &Fixture, cx: &mut TestAppContext, keys: &'static str) {
    frame(f, cx, |window, cx| window.press(keys, cx));
}

/// Wait until card `index` is the chosen one.
fn chosen(f: &Fixture, cx: &mut TestAppContext, index: usize) {
    let window = f.window;
    let id = format!("links-card-{index}");
    wait(cx, &format!("{id} chosen"), move |cx| {
        window
            .update(cx, |_, window, cx| {
                window.render_frame(cx);
                window
                    .try_find(gpui_kit::ElementId::Name(id.clone().into()))
                    .and_then(|e| e.selected())
                    == Some(true)
            })
            .unwrap_or(false)
    });
}

const COPY: &str = if cfg!(target_os = "macos") {
    "cmd-shift-c"
} else {
    "ctrl-shift-c"
};

#[gpui_kit::test]
fn a_card_copies_its_link_by_button_and_key(cx: &mut TestAppContext) {
    let f = open(cx);
    click(&f, cx, "sidebar-links");
    reads(&f, cx, "links-card-0", "IRCord, the IRC client");

    // The button copies the card's link as it was posted.
    reads(&f, cx, "links-card-0-copy", "Copy link");
    click(&f, cx, "links-card-0-copy");
    assert_eq!(clipboard(cx).as_deref(), Some("https://ircord.com"));
    assert_eq!(route(&f, cx), Some(Route::Links(None)), "copying stays");

    // The key copies the chosen card's, but not a hidden card's, which
    // shows nothing of its link until shown.
    // The hint along the bottom names the key Copy link is bound to.
    let key = ircord_app::features::shortcuts::chord_label(COPY, cfg!(target_os = "macos"));
    reads(
        &f,
        cx,
        "links-keyboard",
        &format!(
            "↑ ↓ to choose · Enter to jump to the post · {key} to copy its link · Esc to return"
        ),
    );

    // The keys work in the filter box, where the view puts the focus.
    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("before".into()));
    click(&f, cx, "links-filter");
    press(&f, cx, "down");
    chosen(&f, cx, 1);
    reads(&f, cx, "links-card-1", "Channel settings unavailable");
    assert!(gone(&f, cx, "links-card-1-copy"));
    press(&f, cx, COPY);
    assert_eq!(clipboard(cx).as_deref(), Some("before"));
    click(&f, cx, "links-card-1-show");
    // Show puts the focus back in the filter box: the key works at once.
    shows(&f, cx, "links-card-1-copy");
    press(&f, cx, COPY);
    assert_eq!(
        clipboard(cx).as_deref(),
        Some("https://example.com/cat.png")
    );
    press(&f, cx, "up");
    chosen(&f, cx, 0);
    press(&f, cx, COPY);
    assert_eq!(clipboard(cx).as_deref(), Some("https://ircord.com"));
}

#[gpui_kit::test]
fn up_down_enter_and_escape_move_through_the_links(cx: &mut TestAppContext) {
    let f = open(cx);
    click(&f, cx, "sidebar-links");
    reads(&f, cx, "links-card-0", "IRCord, the IRC client");
    chosen(&f, cx, 0);

    // Down and Up move the choice, and wrap at either end.
    press(&f, cx, "down");
    chosen(&f, cx, 1);
    press(&f, cx, "down");
    chosen(&f, cx, 0);
    press(&f, cx, "up");
    chosen(&f, cx, 1);
    press(&f, cx, "up");
    chosen(&f, cx, 0);

    // Escape returns to the conversation the view was opened from.
    press(&f, cx, "escape");
    wait(cx, "the conversation after Escape", |cx| {
        f.session.read(cx).route() == Some(Route::Conversation("c-general".into()))
    });

    // Enter jumps to the chosen card's newest post.
    cx.update(|cx| {
        f.session
            .update(cx, |s, cx| s.select_conversation("c-random", cx))
    });
    click(&f, cx, "sidebar-links");
    reads(&f, cx, "links-card-0", "IRCord, the IRC client");
    press(&f, cx, "enter");
    wait(cx, "the post's conversation after Enter", |cx| {
        f.session.read(cx).route() == Some(Route::Conversation("c-general".into()))
    });
}

/// Type `text` into the composer of the open conversation.
fn draft(f: &Fixture, cx: &mut TestAppContext, text: &'static str) {
    frame(f, cx, |window, cx| {
        window.click("composer-input", cx);
        window.input(text, cx);
    });
}

fn stored_draft(f: &Fixture, cx: &mut TestAppContext, conversation: &str) -> String {
    cx.update(|cx| {
        let s = f.session.read(cx);
        s.client()
            .unwrap()
            .read()
            .drafts
            .text(conversation)
            .to_string()
    })
}

#[gpui_kit::test]
fn a_jump_to_the_source_keeps_the_drafts(cx: &mut TestAppContext) {
    let f = open(cx);
    // A draft in the post's channel, and one in the channel you jump from.
    draft(&f, cx, "half a thought");
    cx.update(|cx| {
        f.session
            .update(cx, |s, cx| s.select_conversation("c-random", cx))
    });
    draft(&f, cx, "other");
    assert_eq!(stored_draft(&f, cx, "c-random"), "other");

    click(&f, cx, "sidebar-links");
    reads(
        &f,
        cx,
        "links-card-0-source",
        "Jump to the message: bob in #general",
    );
    click(&f, cx, "links-card-0-source");
    wait(cx, "the post's conversation", |cx| {
        f.session.read(cx).route() == Some(Route::Conversation("c-general".into()))
    });
    frame(&f, cx, |_, _| {});
    cx.update(|cx| {
        assert_eq!(
            ircord_app::features::message_actions::box_text(cx),
            "half a thought",
            "the post's channel shows its draft"
        )
    });
    assert_eq!(stored_draft(&f, cx, "c-general"), "half a thought");
    assert_eq!(stored_draft(&f, cx, "c-random"), "other");

    // Back in the channel jumped from, its draft is in the box again.
    cx.update(|cx| {
        f.session
            .update(cx, |s, cx| s.select_conversation("c-random", cx))
    });
    frame(&f, cx, |_, _| {});
    cx.update(|cx| assert_eq!(ircord_app::features::message_actions::box_text(cx), "other"));
}
