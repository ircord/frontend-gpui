//! News: the links of channels tagged news, read as a feed, against the
//! canned server.

use gpui_kit::test::{TestEventExt, TestQueryExt, TestWindowExt};
use gpui_kit::{AppContext, MouseButton, TestAppContext};
use ircord_app::features::news;
use ircord_app::route::Route;
use ircord_client::contract::{ChannelSettings, Snapshot};
use ircord_client::testing::{CannedServer, Recorded, Reply};
use serde_json::{Value, json};

use crate::fixture::{Fixture, bootstrap, menu_rows, open_with, snapshot, wait};

fn source(message: &str, conversation: &str, url: &str) -> Value {
    json!({
        "conversationId": conversation, "networkId": "n1", "messageId": message,
        "senderId": "m-bob", "postedAt": "2026-11-21T10:00:00Z",
        "excerpt": format!("big if true {url}"), "url": url,
        "nsfw": false, "nsfwKnown": true
    })
}

fn story(identity: &str, url: &str, sources: Vec<Value>, count: i64) -> Value {
    json!({
        "identity": identity, "kind": "link", "host": "news.example", "url": url,
        "lastPostedAt": "2026-11-21T10:00:00Z", "count": count, "sources": sources
    })
}

/// Every value of `key` in the request's query, decoded.
fn param(r: &Recorded, key: &str) -> Vec<String> {
    url::form_urlencoded::parse(r.query.as_deref().unwrap_or_default().as_bytes())
        .filter(|(k, _)| k == key)
        .map(|(_, v)| v.into_owned())
        .collect()
}

/// The workspace with `#general` tagged news.
fn tagged() -> Snapshot {
    let mut s = snapshot();
    s.conversations[0].channel_settings = Some(ChannelSettings {
        tags: vec!["news".into()],
        ..Default::default()
    });
    s
}

/// The catalog with two stories in `#general` (one shared twice) behind a
/// cursor, a tag list naming `news_channels`, and preferences to keep the
/// Include NSFW switch.
fn serve_with(server: &CannedServer, news_channels: Value) {
    server.snapshot(&tagged());
    server.route_fn("GET", "/api/v1/links", |r| {
        let page = if !param(r, "cursor").is_empty() {
            json!({"items": [story("old", "https://news.example/old",
                vec![source("2", "c-general", "https://news.example/old")], 1)],
                "indexing": false})
        } else if param(r, "conversation") == ["c-random"] {
            json!({"items": [], "indexing": false})
        } else {
            json!({
                "items": [
                    story("moon", "https://news.example/moon",
                        vec![source("1", "c-general", "https://news.example/moon"),
                             source("2", "c-general", "https://news.example/moon")], 2),
                    story("rain", "https://news.example/rain",
                        vec![source("2", "c-general", "https://news.example/rain")], 1),
                ],
                "nextCursor": "page-2", "indexing": false
            })
        };
        Reply::json(200, page)
    });
    server.route_fn(
        "POST",
        "/api/v1/conversations/*/messages/*/link-media",
        |r| {
            let url = r.json()["url"].as_str().unwrap_or("").to_string();
            let title = if url.ends_with("moon") {
                "A second moon is found"
            } else {
                "Rain all week"
            };
            Reply::json(
                200,
                json!({"kind": "card", "provider": "page", "url": url, "assets": [],
                       "card": {"site": "The Example Times", "title": title,
                                "description": "What the story says, in a line."}}),
            )
        },
    );
    server.route(
        "GET",
        "/api/v1/channel-tags",
        200,
        json!({"tags": [
            {"id": "news", "builtIn": true, "conversationIds": news_channels},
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

/// What News asks for: no pictures or GIFs, which belong to the gallery.
const NEWS_KINDS: [&str; 4] = ["link", "video", "audio", "youtube"];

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

fn serve(server: &CannedServer) {
    serve_with(server, json!(["c-general"]));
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

fn selected(f: &Fixture, cx: &mut TestAppContext, id: &'static str) -> bool {
    let mut on = false;
    frame(f, cx, |window, _| {
        on = window.try_find(id).and_then(|e| e.selected()) == Some(true)
    });
    on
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

/// Wait until the preferences saved News' filters as `want`.
fn stored(f: &Fixture, cx: &mut TestAppContext, want: Value) {
    wait(cx, &format!("News' filters stored as {want}"), |_| {
        f.server
            .requests_to("PUT", "/api/v1/app/preferences")
            .last()
            .is_some_and(|r| r.json()["preferences"]["contentViews"]["news"] == want)
    });
}

fn no_catalog_read(f: &Fixture, cx: &mut TestAppContext) {
    std::thread::sleep(std::time::Duration::from_millis(100));
    cx.run_until_parked();
    assert!(
        f.server.requests_to("GET", "/api/v1/links").is_empty(),
        "nothing is listed without news channels"
    );
}

#[gpui_kit::test]
fn news_reads_server_wide_news_channels_as_a_feed(cx: &mut TestAppContext) {
    let f = open_with(cx, true, serve);
    bootstrap(&f, cx);
    click(&f, cx, "sidebar-news");
    assert_eq!(route(&f, cx), Some(Route::News(None)));
    assert!(selected(&f, cx, "sidebar-news"));
    listed(&f, cx, "server-wide news without NSFW", |r| {
        param(r, "scope") == ["server"]
            && param(r, "sensitive") == ["exclude"]
            && param(r, "channelTag") == ["news"]
            && param(r, "kind") == NEWS_KINDS
            && param(r, "conversation").is_empty()
    });

    // Each story: its headline, site and summary from the server's
    // preview, who shared it where, and how often.
    reads(&f, cx, "news-item-0", "A second moon is found");
    reads(&f, cx, "news-item-0-headline", "A second moon is found");
    reads(&f, cx, "news-item-0-site", "The Example Times");
    reads(
        &f,
        cx,
        "news-item-0-source",
        "Jump to the message: bob in #general",
    );
    reads(&f, cx, "news-item-0-posts", "Shared 2 times");
    reads(&f, cx, "news-item-1", "Rain all week");
    reads(&f, cx, "news-meta", "2+ stories");
    reads(&f, cx, "news-channel-0", "#general");

    // The keys choose a story; the first is chosen at the start.
    assert!(selected(&f, cx, "news-item-0"));
    frame(&f, cx, |window, cx| window.press("down", cx));
    assert!(selected(&f, cx, "news-item-1"));

    // Older stories load on request.
    click(&f, cx, "news-load-more");
    listed(&f, cx, "the next page", |r| {
        param(r, "cursor") == ["page-2"]
    });
    reads(&f, cx, "news-item-2-headline", "Rain all week");

    // Include NSFW asks again and is kept with the account.
    click(&f, cx, "news-include-nsfw");
    listed(&f, cx, "server-wide news with NSFW", |r| {
        param(r, "sensitive") == ["include"] && param(r, "channelTag") == ["news"]
    });
    stored(&f, cx, json!({"channelTags": [], "includeNsfw": true}));

    // Shared twice lists both posts, each jumping to its message.
    click(&f, cx, "news-item-0-posts");
    reads(
        &f,
        cx,
        "links-post-1",
        "Jump to the message: bob in #general",
    );
    click(&f, cx, "links-post-1");
    wait(cx, "the conversation", |cx| {
        f.session.read(cx).route() == Some(Route::Conversation("c-general".into()))
    });
}

#[gpui_kit::test]
fn a_news_channel_menu_opens_its_own_news(cx: &mut TestAppContext) {
    let f = open_with(cx, true, serve);
    bootstrap(&f, cx);
    // Only a channel tagged news offers it.
    let rows = |f: &Fixture, cx: &mut TestAppContext, id: &'static str| {
        frame(f, cx, |window, cx| {
            window.hover(id, cx);
            window.right_click(id, cx);
        });
        let mut rows = Vec::new();
        frame(f, cx, |window, _| rows = menu_rows(window, false));
        frame(f, cx, |window, cx| window.press("escape", cx));
        rows
    };
    let general = rows(&f, cx, "conversation-c-general");
    let at = general.iter().position(|r| r == "Gallery").unwrap();
    assert_eq!(general[at + 1], "News in this channel");
    assert!(
        !rows(&f, cx, "conversation-c-random")
            .iter()
            .any(|r| r == "News in this channel")
    );

    open_from_menu(&f, cx);
    assert_eq!(route(&f, cx), Some(Route::News(Some("c-general".into()))));
    // A channel's own News: every link you hold there, while it is tagged
    // news; no server scope and no NSFW switch.
    listed(&f, cx, "#general's news", |r| {
        param(r, "conversation") == ["c-general"]
            && param(r, "channelTag") == ["news"]
            && param(r, "kind") == NEWS_KINDS
            && param(r, "scope").is_empty()
            && param(r, "sensitive").is_empty()
    });
    reads(&f, cx, "news-item-0", "A second moon is found");
    frame(&f, cx, |window, _| {
        assert!(window.try_find("news-include-nsfw").is_none())
    });

    // All news channels goes back to the server-wide News.
    click(&f, cx, "news-channel-all");
    listed(&f, cx, "server-wide news again", |r| {
        param(r, "scope") == ["server"] && param(r, "channelTag") == ["news"]
    });

    // Escape returns to the conversation.
    reads(&f, cx, "news-item-0", "A second moon is found");
    frame(&f, cx, |window, cx| window.press("escape", cx));
    assert_eq!(route(&f, cx), Some(Route::Conversation("c-general".into())));

    // Opened from the channel's menu again, it is the channel's own News
    // again, not the server-wide feed left behind.
    let before = f.server.requests_to("GET", "/api/v1/links").len();
    open_from_menu(&f, cx);
    wait(cx, "#general's news read again", |_| {
        f.server.requests_to("GET", "/api/v1/links")[before..]
            .iter()
            .any(|r| param(r, "conversation") == ["c-general"])
    });
    reads(&f, cx, "news-item-0", "A second moon is found");
    frame(&f, cx, |window, _| {
        assert!(
            window.try_find("news-include-nsfw").is_none(),
            "not the server-wide feed"
        )
    });
}

/// Choose News in this channel from #general's menu.
fn open_from_menu(f: &Fixture, cx: &mut TestAppContext) {
    frame(f, cx, |window, cx| {
        window.hover("conversation-c-general", cx);
        window.right_click("conversation-c-general", cx);
    });
    frame(f, cx, |window, cx| {
        let at = window
            .find_by_label("News in this channel")
            .bounds()
            .center();
        window.pointer_down(at, MouseButton::Left, cx);
        window.pointer_up(at, MouseButton::Left, cx);
    });
}

#[gpui_kit::test]
fn a_channel_not_tagged_news_says_so(cx: &mut TestAppContext) {
    let f = open_with(cx, true, serve);
    bootstrap(&f, cx);
    let session = f.session.clone();
    cx.update(|cx| news::open(&session, Some("c-random"), cx));
    listed(&f, cx, "#random's news", |r| {
        param(r, "conversation") == ["c-random"]
    });
    reads(&f, cx, "news-empty", "#random isn’t tagged News.");
}

#[gpui_kit::test]
fn without_a_news_channel_news_explains_how_to_tag_one(cx: &mut TestAppContext) {
    let f = open_with(cx, true, |server| serve_with(server, json!([])));
    bootstrap(&f, cx);
    click(&f, cx, "sidebar-news");
    reads(
        &f,
        cx,
        "news-empty",
        "None of your channels is tagged News yet.",
    );
    no_catalog_read(&f, cx);
    frame(&f, cx, |window, _| {
        assert!(
            window.try_find("news-include-nsfw").is_none(),
            "nothing to include"
        )
    });
}

#[gpui_kit::test]
fn a_server_without_channel_tags_lists_nothing(cx: &mut TestAppContext) {
    let f = open_with(cx, true, |server| {
        serve(server);
        server.route_reply("GET", "/api/v1/channel-tags", Reply::json(404, json!({})));
    });
    bootstrap(&f, cx);
    click(&f, cx, "sidebar-news");
    reads(&f, cx, "news-empty", "News isn’t available");
    no_catalog_read(&f, cx);
    // Asking again reads the tag list again.
    let before = f.server.requests_to("GET", "/api/v1/channel-tags").len();
    click(&f, cx, "news-retry");
    wait(cx, "the tag list read again", |_| {
        f.server.requests_to("GET", "/api/v1/channel-tags").len() > before
    });
}

#[gpui_kit::test]
fn a_server_without_the_news_tag_says_so(cx: &mut TestAppContext) {
    let f = open_with(cx, true, |server| {
        serve(server);
        server.route(
            "GET",
            "/api/v1/channel-tags",
            200,
            json!({"tags": [{"id": "gallery", "builtIn": true, "conversationIds": []}]}),
        );
    });
    bootstrap(&f, cx);
    click(&f, cx, "sidebar-news");
    reads(
        &f,
        cx,
        "news-empty",
        "This server doesn’t offer the News channel tag.",
    );
    no_catalog_read(&f, cx);
}

#[gpui_kit::test]
fn nothing_shared_yet_explains_what_server_wide_leaves_out(cx: &mut TestAppContext) {
    let f = open_with(cx, true, |server| {
        serve(server);
        server.route(
            "GET",
            "/api/v1/links",
            200,
            json!({"items": [], "indexing": false}),
        );
    });
    bootstrap(&f, cx);
    click(&f, cx, "sidebar-news");
    reads(
        &f,
        cx,
        "news-empty",
        "No stories have been shared in your server-wide news channels yet.",
    );
    frame(&f, cx, |window, _| {
        assert!(
            window.try_find("news-meta").is_none(),
            "no count without stories"
        )
    });
}

#[gpui_kit::test]
fn news_reads_again_when_a_channel_leaves_news(cx: &mut TestAppContext) {
    let f = open_with(cx, true, serve);
    bootstrap(&f, cx);
    click(&f, cx, "sidebar-news");
    reads(&f, cx, "news-item-0", "A second moon is found");
    let before = f.server.requests_to("GET", "/api/v1/links").len();
    // An operator takes the news tag off #general.
    let general = snapshot()
        .conversations
        .into_iter()
        .find(|c| c.id == "c-general")
        .unwrap();
    f.server.push(ircord_client::testing::frame(
        4,
        "conversation.updated",
        &general,
    ));
    wait(cx, "News read again", |_| {
        f.server.requests_to("GET", "/api/v1/links").len() > before
    });
}

#[gpui_kit::test]
fn enter_jumps_to_the_chosen_storys_post(cx: &mut TestAppContext) {
    let f = open_with(cx, true, serve);
    bootstrap(&f, cx);
    click(&f, cx, "sidebar-news");
    reads(&f, cx, "news-item-1", "Rain all week");
    frame(&f, cx, |window, cx| window.press("down", cx));
    assert!(selected(&f, cx, "news-item-1"));
    frame(&f, cx, |window, cx| window.press("enter", cx));
    wait(cx, "the post's conversation", |cx| {
        f.session.read(cx).route() == Some(Route::Conversation("c-general".into()))
    });
}

#[gpui_kit::test]
fn a_story_shared_in_an_nsfw_channel_hides_until_shown(cx: &mut TestAppContext) {
    let f = open_with(cx, true, |server| {
        serve(server);
        // Shared in #general, then in #random, marked NSFW.
        let mut nsfw = source("3", "c-random", "https://news.example/moon");
        nsfw["nsfw"] = json!(true);
        server.route(
            "GET",
            "/api/v1/links",
            200,
            json!({"items": [
                story("moon", "https://news.example/moon",
                    vec![source("1", "c-general", "https://news.example/moon"), nsfw], 2),
                story("rain", "https://news.example/rain",
                    vec![source("2", "c-general", "https://news.example/rain")], 1),
            ], "indexing": false}),
        );
    });
    bootstrap(&f, cx);
    click(&f, cx, "sidebar-news");
    reads(&f, cx, "news-item-1", "Rain all week");
    // The hidden story shows nothing of itself, nor who shared it, and its
    // preview is not asked for.
    reads(&f, cx, "news-item-0", "NSFW link");
    reads(&f, cx, "news-item-0-show", "NSFW link: show the story");
    for id in [
        "news-item-0-headline",
        "news-item-0-site",
        "news-item-0-source",
        "news-item-0-picture",
    ] {
        assert!(gone(&f, cx, id), "{id} hidden");
    }
    assert_eq!(link_media_asked(&f, "https://news.example/moon"), 0);
    click(&f, cx, "news-item-0-show");
    reads(&f, cx, "news-item-0-headline", "A second moon is found");
    assert!(link_media_asked(&f, "https://news.example/moon") > 0);
}

#[gpui_kit::test]
fn the_sidebar_offers_news_once_a_channel_is_tagged(cx: &mut TestAppContext) {
    let f = open_with(cx, true, |server| {
        serve(server);
        server.snapshot(&snapshot());
    });
    bootstrap(&f, cx);
    assert!(gone(&f, cx, "sidebar-news"));
    let general = tagged()
        .conversations
        .into_iter()
        .find(|c| c.id == "c-general")
        .unwrap();
    f.server.push(ircord_client::testing::frame(
        4,
        "conversation.updated",
        &general,
    ));
    let window = f.window;
    wait(cx, "the News row", move |cx| {
        window
            .update(cx, |_, window, cx| {
                window.render_frame(cx);
                window.try_find("sidebar-news").is_some()
            })
            .unwrap_or(false)
    });
}

#[gpui_kit::test]
fn include_nsfw_keeps_what_else_news_stores(cx: &mut TestAppContext) {
    let f = open_with(cx, true, |server| {
        serve(server);
        server.route(
            "GET",
            "/api/v1/app/preferences",
            200,
            json!({"preferences": {"contentViews": {
                "news": {"channelTags": ["gallery"], "includeNsfw": false}
            }}}),
        );
    });
    bootstrap(&f, cx);
    click(&f, cx, "sidebar-news");
    reads(&f, cx, "news-item-0", "A second moon is found");
    click(&f, cx, "news-include-nsfw");
    stored(
        &f,
        cx,
        json!({"channelTags": ["gallery"], "includeNsfw": true}),
    );
}

#[gpui_kit::test]
fn two_windows_keep_their_own_news(cx: &mut TestAppContext) {
    let a = open_with(cx, true, serve);
    let b = open_with(cx, true, serve);
    bootstrap(&a, cx);
    bootstrap(&b, cx);
    let (sa, sb) = (a.session.clone(), b.session.clone());
    cx.update(|cx| news::open(&sa, None, cx));
    cx.update(|cx| news::open(&sb, None, cx));
    reads(&a, cx, "news-item-0", "A second moon is found");
    reads(&b, cx, "news-item-0", "A second moon is found");
    // A narrows to #general; then each window draws in turn.
    click(&a, cx, "news-channel-0");
    listed(&a, cx, "A's #general", |r| {
        param(r, "conversation") == ["c-general"]
    });
    reads(&b, cx, "news-item-0", "A second moon is found");
    reads(&a, cx, "news-item-0", "A second moon is found");
    frame(&a, cx, |window, _| {
        assert!(
            window.try_find("news-include-nsfw").is_none(),
            "B drawing its News rebuilt A's"
        )
    });
}
