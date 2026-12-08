//! The engine running real script: documents parsed with their scripts in
//! order, the DOM from script, events, timers, frames and the network.
//! Subresources come from a small HTTP server on localhost.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ircord_web::host::NetHandler;
use ircord_web::net::{EMBEDDER, Referrer, Request};
use ircord_web::protocol::FromEngine;
use ircord_web::{Config, Page};
use url::Url;

/// A page that may show any URL (the engine's own default is YouTube's
/// embed only).
fn page() -> Page {
    Page::new(Config {
        allow: Box::new(|_| true),
        ..Config::default()
    })
    .expect("a page")
}

/// Load `html` at `url`, run it until idle, and evaluate `probe`.
fn run(html: &str, probe: &str) -> String {
    let mut p = page();
    p.load_html(Url::parse("https://example.test/").unwrap(), html);
    p.run_until_idle(Duration::from_secs(5));
    p.eval(probe).unwrap_or_else(|e| panic!("{probe}: {e}"))
}

/// A request the server saw: its path and headers (lower-case names).
type Seen = (String, HashMap<String, String>);

/// What the server answers at a path.
struct Reply {
    path: String,
    status: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    delay: Duration,
}

impl Reply {
    fn ok(path: &str, ty: &str, body: impl Into<Vec<u8>>) -> Self {
        Self {
            path: path.into(),
            status: "200 OK".into(),
            headers: vec![("Content-Type".into(), ty.into())],
            body: body.into(),
            delay: Duration::ZERO,
        }
    }

    fn redirect(path: &str, to: &str) -> Self {
        Self {
            path: path.into(),
            status: "302 Found".into(),
            headers: vec![("Location".into(), to.into())],
            body: Vec::new(),
            delay: Duration::ZERO,
        }
    }

    fn after(mut self, delay: Duration) -> Self {
        self.delay = delay;
        self
    }
}

/// Serves replies by path, one thread per connection; records the
/// requests.
struct Server {
    base: Url,
    seen: Arc<Mutex<Vec<Seen>>>,
}

impl Server {
    fn url(&self, path: &str) -> Url {
        self.base.join(path).unwrap()
    }

    fn headers(&self, path: &str) -> HashMap<String, String> {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .find(|(p, _)| p == path)
            .map(|(_, h)| h.clone())
            .unwrap_or_else(|| panic!("no request for {path}"))
    }
}

fn serve(files: &[(&str, &str, &str)]) -> Server {
    serve_replies(
        files
            .iter()
            .map(|(p, ty, body)| Reply::ok(p, ty, *body))
            .collect(),
    )
}

fn serve_replies(replies: Vec<Reply>) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
    let replies = Arc::new(replies);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let replies = replies.clone();
            let log = log.clone();
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                if reader.read_line(&mut line).is_err() {
                    return;
                }
                let path = line.split_whitespace().nth(1).unwrap_or("/").to_string();
                let mut headers = HashMap::new();
                loop {
                    let mut h = String::new();
                    if reader.read_line(&mut h).is_err() || h.trim().is_empty() {
                        break;
                    }
                    if let Some((k, v)) = h.split_once(':') {
                        headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
                    }
                }
                log.lock().unwrap().push((path.clone(), headers));
                let mut out = Vec::new();
                match replies.iter().find(|r| r.path == path) {
                    Some(r) => {
                        std::thread::sleep(r.delay);
                        let _ = write!(out, "HTTP/1.1 {}\r\n", r.status);
                        for (k, v) in &r.headers {
                            let _ = write!(out, "{k}: {v}\r\n");
                        }
                        let _ = write!(
                            out,
                            "Content-Length: {}\r\nConnection: close\r\n\r\n",
                            r.body.len()
                        );
                        out.extend_from_slice(&r.body);
                    }
                    None => out.extend_from_slice(
                        b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    ),
                }
                let _ = stream.write_all(&out);
            });
        }
    });
    Server { base, seen }
}

#[test]
fn inline_scripts_see_the_document_as_far_as_parsed() {
    let out = run(
        "<!doctype html><body><p id=a>one</p>\
         <script>window.seen = [!!document.getElementById('a'), !!document.getElementById('b'), document.readyState].join()</script>\
         <p id=b>two</p>",
        "seen",
    );
    assert_eq!(out, "true,false,loading");
}

#[test]
fn ready_state_and_load_events_come_in_order() {
    let out = run(
        "<script>
           var log = [];
           document.addEventListener('DOMContentLoaded', function () { log.push('dcl:' + document.readyState) });
           window.addEventListener('load', function () { log.push('load:' + document.readyState) });
           setTimeout(function () { log.push('timeout') }, 0);
         </script>",
        "log.join()",
    );
    let at = |w: &str| {
        out.find(w)
            .unwrap_or_else(|| panic!("{w} missing from {out}"))
    };
    assert!(at("dcl:interactive") < at("load:complete"), "{out}");
    at("timeout");
}

#[test]
fn the_dom_from_script() {
    let out = run(
        "<div id=root></div>",
        "var root = document.getElementById('root');
         var p = document.createElement('P');
         p.setAttribute('Data-X', '1');
         p.appendChild(document.createTextNode('hi'));
         root.appendChild(p);
         var f = document.createDocumentFragment();
         f.appendChild(document.createElement('span'));
         f.appendChild(document.createElement('b'));
         root.insertBefore(f, p);
         [root.childNodes.length, root.firstChild.tagName, p.tagName, p.getAttribute('data-x'),
          root.textContent, p.parentNode === root, root.lastChild === p,
          p instanceof HTMLElement, p instanceof Node, p instanceof EventTarget,
          document.body.contains(p), Node.ELEMENT_NODE].join()",
    );
    assert_eq!(out, "3,SPAN,P,1,hi,true,true,true,true,true,true,1");
}

#[test]
fn wrappers_keep_their_identity_and_expandos() {
    let out = run(
        "<p id=a></p>",
        "var a = document.getElementById('a'); a.mine = 7;
         [document.getElementById('a') === a, document.body.firstChild.mine].join()",
    );
    assert_eq!(out, "true,7");
}

#[test]
fn dom_errors_are_dom_exceptions() {
    let out = run(
        "<p id=a><b id=b></b></p>",
        "var a = document.getElementById('a'), b = document.getElementById('b');
         try { b.appendChild(a); 'no error' } catch (e) {
           [e instanceof DOMException, e.name, e.code].join()
         }",
    );
    assert_eq!(out, "true,HierarchyRequestError,3");
}

#[test]
fn events_capture_target_and_bubble() {
    let out = run(
        "<div id=outer><span id=inner></span></div>",
        "var log = [];
         var outer = document.getElementById('outer'), inner = document.getElementById('inner');
         outer.addEventListener('x', function (e) { log.push('capture:' + e.eventPhase) }, true);
         outer.addEventListener('x', function (e) { log.push('bubble:' + e.eventPhase + ':' + (e.target === inner)) });
         inner.addEventListener('x', function (e) { log.push('target:' + e.eventPhase); });
         inner.addEventListener('x', { handleEvent: function () { log.push('object') } }, { once: true });
         var e = new Event('x', { bubbles: true, cancelable: true });
         inner.addEventListener('x', function (e) { e.preventDefault() });
         var r = inner.dispatchEvent(e);
         inner.dispatchEvent(new Event('x'));
         log.push(r, e.defaultPrevented, e.isTrusted);
         log.join()",
    );
    assert_eq!(
        out,
        "capture:1,target:2,object,bubble:3:true,capture:1,target:2,false,true,false"
    );
}

#[test]
fn stop_propagation_and_handler_attributes() {
    let out = run(
        "<div id=outer><span id=inner></span></div>",
        "var log = [];
         var outer = document.getElementById('outer'), inner = document.getElementById('inner');
         outer.onclick = function () { log.push('outer') };
         inner.addEventListener('click', function (e) { log.push('inner'); e.stopPropagation() });
         inner.click();
         inner.onclick = function () { return false };
         var e = new Event('click', { cancelable: true, bubbles: true });
         inner.dispatchEvent(e);
         log.push(e.defaultPrevented, typeof outer.onclick, inner.onclick !== null);
         outer.onclick = null;
         log.push(outer.onclick);
         log.join()",
    );
    assert_eq!(out, "inner,inner,true,function,true,");
}

#[test]
fn timers_microtasks_and_frames() {
    let mut p = page();
    p.load_html(
        Url::parse("https://example.test/").unwrap(),
        "<script>
           var log = [];
           setTimeout(function (a, b) { log.push('timeout:' + a + b) }, 5, 'x', 'y');
           var n = 0, iv = setInterval(function () { if (++n == 3) { clearInterval(iv); log.push('interval') } }, 1);
           var dead = setTimeout(function () { log.push('cleared') }, 1); clearTimeout(dead);
           Promise.resolve().then(function () { log.push('promise') });
           queueMicrotask(function () { log.push('microtask') });
           requestAnimationFrame(function (t) { log.push('frame:' + (typeof t)) });
           log.push('sync');
         </script>",
    );
    p.run_until(std::time::Instant::now() + Duration::from_millis(300));
    let out = p.eval("log.join()").unwrap();
    assert!(out.starts_with("sync,promise,microtask"), "{out}");
    for want in ["timeout:xy", "interval", "frame:number"] {
        assert!(out.contains(want), "{want} missing from {out}");
    }
    assert!(!out.contains("cleared"), "{out}");
}

#[test]
fn errors_are_reported_and_the_page_goes_on() {
    let mut p = page();
    p.load_html(
        Url::parse("https://example.test/").unwrap(),
        "<script>throw new Error('boom')</script>
         <script>Promise.reject(new Error('nobody listens'))</script>
         <script>window.after = 1; console.log('hello', {a: 1})</script>",
    );
    p.run_until_idle(Duration::from_secs(5));
    assert_eq!(p.eval("after").unwrap(), "1");
    let d = p.diagnostics();
    assert!(
        d.errors.iter().any(|e| e.contains("boom")),
        "{:?}",
        d.errors
    );
    assert!(
        d.rejections.iter().any(|e| e.contains("nobody listens")),
        "{:?}",
        d.rejections
    );
    assert!(
        d.console.iter().any(|c| c.contains("hello {\"a\":1}")),
        "{:?}",
        d.console
    );
    assert_eq!((d.scripts_run, d.scripts_failed), (2, 1));
}

#[test]
fn unimplemented_members_are_counted_and_throw() {
    let mut p = page();
    p.load_html(Url::parse("https://example.test/").unwrap(), "");
    p.run_until_idle(Duration::from_secs(5));
    let out = p
        .eval("try { location.assign('/next'); 'ran' } catch (e) { e instanceof TypeError }")
        .unwrap();
    assert_eq!(out, "true");
    assert_eq!(
        p.diagnostics().unimplemented.get("Location.assign"),
        Some(&1)
    );
}

#[test]
fn interfaces_behave_like_a_browsers() {
    let out = run(
        "",
        "[typeof Node, Object.prototype.toString.call(document), window === self, window.window === window,
          document.defaultView === window, (function () { try { new Node(); return 'made' } catch (e) { return e instanceof TypeError } })(),
          Object.keys(window).indexOf('Node'), HTMLDivElement.prototype instanceof HTMLElement,
          document.createElement('div') instanceof HTMLDivElement,
          document.createElement('x-y').constructor === HTMLElement,
          document.createElement('nope').constructor === HTMLUnknownElement].join()",
    );
    assert_eq!(
        out,
        "function,[object Document],true,true,true,true,-1,true,true,true,true"
    );
}

#[test]
fn frames_are_same_origin_blank_realms() {
    let out = run(
        "<iframe id=f></iframe>",
        "var f = document.getElementById('f');
         var w = f.contentWindow;
         w.document.body.appendChild(w.document.createElement('p'));
         [w !== window, w.parent === window, w.top === window, w.frameElement === f, window.length,
          w.document.body.childNodes.length, w.Node !== Node, w.document.URL,
          f.contentDocument === w.document, document.body.childNodes === document.body.childNodes,
          document.body.children[0] === f, document.body.childNodes.item(0) === f].join()",
    );
    assert_eq!(
        out,
        "true,true,true,true,1,1,true,about:blank,true,true,true,true"
    );
}

#[test]
fn script_made_frames_get_a_realm_when_inserted() {
    let out = run(
        "",
        "var f = document.createElement('iframe');
         var before = f.contentWindow;
         document.body.appendChild(f);
         var w = f.contentWindow;
         w.eval('var x = 2');
         [before, typeof w.document, w.x].join()",
    );
    assert_eq!(out, ",object,2");
}

#[test]
fn external_scripts_run_in_order_with_honest_headers() {
    let server = serve(&[
        ("/a.js", "text/javascript", "log.push('a')"),
        ("/b.js", "text/javascript", "log.push('b')"),
        (
            "/d.js",
            "text/javascript",
            "log.push('defer:' + document.readyState)",
        ),
        ("/dyn.js", "text/javascript", "log.push('dynamic')"),
    ]);
    let mut p = page();
    p.load_html(
        server.base.join("page.html").unwrap(),
        "<script>var log = []</script>
         <script defer src=d.js></script>
         <script src=a.js></script>
         <script>log.push('inline')</script>
         <script src=b.js></script>
         <script>
           var s = document.createElement('script');
           s.src = 'dyn.js';
           s.onload = function () { log.push('onload') };
           document.head.appendChild(s);
           var bad = document.createElement('script');
           bad.src = 'missing.js';
           bad.onerror = function () { log.push('onerror') };
           document.head.appendChild(bad);
         </script>",
    );
    p.run_until_idle(Duration::from_secs(10));
    let out = p.eval("log.join()").unwrap();
    assert!(out.starts_with("a,inline,b,"), "{out}");
    for want in ["defer:interactive", "dynamic", "onload", "onerror"] {
        assert!(out.contains(want), "{want} missing from {out}");
    }
    let seen = server.seen.lock().unwrap();
    let (_, headers) = seen.iter().find(|(p, _)| p == "/a.js").unwrap();
    let ua = &headers["user-agent"];
    assert!(ua.contains("IRCordWeb/"), "{ua}");
    for browser in ["Chrome", "Safari", "Firefox", "Gecko", "AppleWebKit"] {
        assert!(!ua.contains(browser), "{ua}");
    }
    // Same origin: the full page URL is the referrer.
    assert_eq!(
        headers["referer"],
        server.base.join("page.html").unwrap().as_str()
    );
}

#[test]
fn a_page_load_says_where_it_is_embedded() {
    let server = serve(&[(
        "/embed",
        "text/html",
        "<script>window.ok = document.referrer</script>",
    )]);
    let mut p = page();
    p.load(server.base.join("embed").unwrap());
    p.run_until_idle(Duration::from_secs(10));
    assert_eq!(p.eval("ok").unwrap(), "https://com.ircord.gpui/");
    let seen = server.seen.lock().unwrap();
    assert_eq!(seen[0].1["referer"], "https://com.ircord.gpui/");
}

#[test]
fn a_failed_page_load_falls_back() {
    let server = serve(&[]);
    let mut p = page();
    p.load(server.base.join("gone").unwrap());
    p.run_until_idle(Duration::from_secs(10));
    let out = p.take_outbox();
    assert!(
        out.iter().any(|m| matches!(m, FromEngine::Fallback(_))),
        "{out:?}"
    );
}

#[test]
fn cookies_set_by_script() {
    let out = run(
        "",
        "document.cookie = 'a=1; path=/'; document.cookie = 'b=2';
         document.cookie.split('; ').sort().join()",
    );
    assert_eq!(out, "a=1,b=2");
}

#[test]
fn navigator_and_location() {
    let mut p = page();
    p.load_html(
        Url::parse("https://www.example.test:8443/embed/x?a=1#t").unwrap(),
        "",
    );
    p.run_until_idle(Duration::from_secs(5));
    let out = p
        .eval(
            "[navigator === window.navigator, navigator.userAgent.indexOf('IRCordWeb/') > 0,
              location.href, location.origin, location.host, location.pathname, location.search,
              location.hash, String(location), document.location === location, Object.isFrozen(navigator.languages),
              history.length].join('|')",
        )
        .unwrap();
    assert_eq!(
        out,
        "true|true|https://www.example.test:8443/embed/x?a=1#t|https://www.example.test:8443|www.example.test:8443|/embed/x|?a=1|#t|https://www.example.test:8443/embed/x?a=1#t|true|true|1"
    );
}

#[test]
fn a_redirected_page_load_still_says_where_it_is_embedded() {
    let other = serve(&[("/final", "text/html", "<p>here</p>")]);
    let first = serve_replies(vec![Reply::redirect("/embed", other.url("final").as_str())]);
    let mut p = page();
    p.load(first.url("embed"));
    p.run_until_idle(Duration::from_secs(10));
    assert_eq!(first.headers("/embed")["referer"], EMBEDDER);
    // reqwest's own redirects would name `/embed` here.
    assert_eq!(other.headers("/final")["referer"], EMBEDDER);
    assert_eq!(p.eval("document.URL").unwrap(), other.url("final").as_str());
}

#[test]
fn a_subresource_redirected_to_another_origin_gets_only_the_origin() {
    let target = serve(&[("/x.js", "text/javascript", "window.ran = 1")]);
    let source = serve_replies(vec![Reply::redirect(
        "/jump.js",
        target.url("x.js").as_str(),
    )]);
    let mut p = page();
    p.load_html(
        source.url("deep/page.html?secret=1"),
        "<script src=/jump.js></script>",
    );
    p.run_until_idle(Duration::from_secs(10));
    assert_eq!(p.eval("ran").unwrap(), "1");
    assert_eq!(
        source.headers("/jump.js")["referer"],
        source.url("deep/page.html?secret=1").as_str()
    );
    assert_eq!(target.headers("/x.js")["referer"], source.base.as_str());
}

#[test]
fn a_load_redirected_off_the_allowed_pages_falls_back() {
    let elsewhere = serve(&[("/consent", "text/html", "<script>window.ran = 1</script>")]);
    let embed = serve_replies(vec![Reply::redirect(
        "/embed/x",
        elsewhere.url("consent").as_str(),
    )]);
    let mut p = Page::new(Config {
        allow: Box::new(|u| u.path().starts_with("/embed/")),
        ..Config::default()
    })
    .unwrap();
    p.load(embed.url("embed/x"));
    p.run_until_idle(Duration::from_secs(10));
    let out = p.take_outbox();
    assert!(
        out.iter()
            .any(|m| matches!(m, FromEngine::Fallback(r) if r.contains("redirected"))),
        "{out:?}"
    );
    assert_eq!(p.eval("typeof ran").unwrap(), "undefined");
    // A URL it may not show is refused before anything is fetched.
    p.load(elsewhere.url("consent"));
    assert!(matches!(p.take_outbox()[..], [FromEngine::Fallback(_)]));
}

#[test]
fn the_default_shows_only_the_embedded_player() {
    let mut p = Page::new(Config::default()).unwrap();
    p.load_html(Url::parse("https://example.test/").unwrap(), "");
    assert!(matches!(p.take_outbox()[..], [FromEngine::Fallback(_)]));
}

#[test]
fn navigating_away_leaves_nothing_of_the_old_page_running() {
    let server = serve_replies(vec![
        Reply::ok(
            "/slow.js",
            "text/javascript",
            "console.log('old async script')",
        )
        .after(Duration::from_millis(300)),
    ]);
    let mut p = page();
    p.load_html(
        server.url("a.html"),
        "<script async src=slow.js></script>
         <script>setInterval(function () { console.log('old interval') }, 20);
                 requestAnimationFrame(function () { console.log('old frame') })</script>",
    );
    p.run_until(Instant::now() + Duration::from_millis(50));
    p.load_html(
        server.url("b.html"),
        "<script>window.loaded = 0; onload = function () { loaded++ }</script>",
    );
    p.run_until(Instant::now() + Duration::from_millis(800));
    let d = p.diagnostics();
    let after: Vec<_> = d.console.iter().filter(|c| c.contains("old")).collect();
    // Some old output may predate the navigation; none may follow it.
    assert!(
        !after.iter().any(|c| c.contains("async script")),
        "the first page kept running: {after:?}"
    );
    let intervals = after.iter().filter(|c| c.contains("interval")).count();
    assert!(intervals <= 3, "the old interval kept firing: {intervals}");
    assert_eq!(p.eval("loaded").unwrap(), "1");
}

#[test]
fn replace_child_validates_before_removing() {
    let out = run(
        "<div id=a><p id=old></p></div>",
        "var a = document.getElementById('a'), old = document.getElementById('old');
         var threw = false; try { a.replaceChild(a, old) } catch (e) { threw = e.name }
         [threw, old.parentNode === a].join()",
    );
    assert_eq!(out, "HierarchyRequestError,true");
}

#[test]
fn script_made_events_are_not_trusted() {
    let out = run(
        "<div id=a></div>",
        "var t = []; var a = document.getElementById('a');
         a.addEventListener('click', function (e) { t.push(e.isTrusted) });
         window.addEventListener('focus', function (e) { t.push(e.isTrusted) });
         a.click(); window.focus(); t.join()",
    );
    assert_eq!(out, "false,false");
}

#[test]
fn nested_zero_delay_timers_are_clamped() {
    let mut p = page();
    p.load_html(
        Url::parse("https://example.test/").unwrap(),
        "<script>var n = 0; (function f() { n++; setTimeout(f, 0) })()</script>",
    );
    p.run_until(Instant::now() + Duration::from_millis(200));
    let n: u64 = p.eval("n").unwrap().parse().unwrap();
    // Five free levels, then one run per 4 ms at most: about 55.
    assert!(n < 100, "a zero-delay chain ran {n} times in 200 ms");
    assert!(n > 5, "{n}");
}

#[test]
fn events_nobody_listens_to_leave_nothing_behind() {
    let mut p = page();
    p.load_html(
        Url::parse("https://example.test/").unwrap(),
        "<div id=a></div>",
    );
    p.run_until_idle(Duration::from_secs(5));
    let before = p.host().objects.borrow().len();
    p.eval("var a = document.getElementById('a'); for (var i = 0; i < 10000; i++) a.click();")
        .unwrap();
    let after = p.host().objects.borrow().len();
    assert!(after - before < 10, "{} objects kept", after - before);
}

#[test]
fn objects_script_lets_go_of_are_freed() {
    let mut p = page();
    p.load_html(
        Url::parse("https://example.test/").unwrap(),
        "<div id=a></div>",
    );
    p.run_until_idle(Duration::from_secs(5));
    p.eval(
        "var a = document.getElementById('a'), kept;
         a.addEventListener('click', function (e) { if (!kept) kept = e });
         for (var i = 0; i < 5000; i++) a.click();
         kept.type",
    )
    .unwrap();
    p.collect_garbage();
    let live = p
        .host()
        .objects
        .borrow()
        .iter()
        .filter(|o| o.is_some())
        .count();
    assert!(live < 100, "{live} objects still live");
    // What script still holds stays.
    assert_eq!(p.eval("kept.type").unwrap(), "click");
}

#[test]
fn composed_path_is_the_whole_path_while_dispatching() {
    let out = run(
        "<div id=outer><span id=inner></span></div>",
        "var inner = document.getElementById('inner'), seen, ev;
         document.body.addEventListener('x', function (e) {
           ev = e;
           seen = e.composedPath().map(function (t) { return t === window ? 'window' : t.nodeName }).join();
         });
         inner.dispatchEvent(new Event('x', { bubbles: true }));
         [seen, ev.composedPath().length].join('|')",
    );
    assert_eq!(out, "SPAN,DIV,BODY,HTML,#document,window|0");
}

/// A UMP part: type, one-byte size, payload.
fn ump_part(ty: u8, payload: &[u8]) -> Vec<u8> {
    let mut v = vec![ty, payload.len() as u8];
    v.extend_from_slice(payload);
    v
}

fn fetch_ignoring(p: &mut Page, url: Url) {
    let ignore: NetHandler = Box::new(|_, _| {});
    p.host()
        .fetch(p.top_realm(), Request::get(url, Referrer::None), ignore);
}

#[test]
fn media_answers_report_their_protection_status() {
    let mut body = ump_part(20, &[0xAA; 40]);
    body.extend(ump_part(58, &[0x08, 0x02]));
    let server = serve_replies(vec![
        Reply::ok("/videoplayback", "application/vnd.yt-ump", body.clone()),
        // The progressive stream: plain MP4 at a media URL, never read as
        // UMP however its bytes look.
        Reply::ok("/videoplayback?itag=18", "video/mp4", body),
    ]);
    let mut p = page();
    fetch_ignoring(&mut p, server.url("videoplayback"));
    fetch_ignoring(&mut p, server.url("videoplayback?itag=18"));
    p.run_until_idle(Duration::from_secs(10));
    let out = p.take_outbox();
    let statuses: Vec<u32> = out
        .iter()
        .filter_map(|m| match m {
            FromEngine::Protection(s) => Some(*s),
            _ => None,
        })
        .collect();
    assert_eq!(statuses, [2], "{out:?}");
    assert_eq!(p.diagnostics().protection, [2]);
    // Which the child turns into the card.
    assert!(ircord_web::child::fallback_for(&FromEngine::Protection(2)).is_some());
}

/// Queue a task that notes "task" and queues the next, `left` times: a
/// stream of tasks like a large script arriving in many pieces.
fn chain(host: std::rc::Rc<ircord_web::host::Host>, realm: ircord_web::host::RealmId, left: u32) {
    if left == 0 {
        return;
    }
    let me = host.clone();
    host.queue_task(
        realm,
        Box::new(move |_| {
            me.diagnostics.borrow_mut().console("task".into());
            chain(me.clone(), realm, left - 1);
        }),
    );
}

#[test]
fn a_due_timer_is_not_held_back_by_a_stream_of_tasks() {
    let mut p = page();
    p.load_html(Url::parse("https://example.test/").unwrap(), "<p>");
    p.run_until_idle(Duration::from_secs(1));
    p.eval("setTimeout(() => console.log('timer'), 0)").unwrap();
    std::thread::sleep(Duration::from_millis(5));
    chain(p.host().clone(), p.top_realm(), 50);
    p.run_until_idle(Duration::from_secs(5));
    let console = &p.diagnostics().console;
    let timer = console.iter().position(|c| c.contains("timer"));
    assert_eq!(timer, Some(0), "{console:?}");
}
