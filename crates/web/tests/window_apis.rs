//! The window's own interfaces running real script: size, screen and media
//! queries, navigator, timing, storage, messages and structured clone,
//! crypto, text coding, the observers and idle callbacks. The assertions
//! follow the web platform tests for what the embedded player uses.

use std::time::{Duration, Instant};

use ircord_web::host::Wake;
use ircord_web::protocol::{FromEngine, ToEngine};
use ircord_web::{Config, Page};
use url::Url;

fn page() -> Page {
    let mut p = Page::new(Config {
        allow: Box::new(|_| true),
        ..Config::default()
    })
    .expect("a page");
    p.load_html(
        Url::parse("https://example.test/embed").unwrap(),
        "<!doctype html><html><head></head><body><div id=a><span id=b>text</span></div></body></html>",
    );
    p.run_until_idle(Duration::from_secs(5));
    p
}

/// Evaluate `src`; a thrown exception fails the test.
fn js(p: &mut Page, src: &str) -> String {
    p.eval(src).unwrap_or_else(|e| panic!("{src}: {e}"))
}

/// Turn the loop for a while: tasks, timers and a few frames.
fn settle(p: &mut Page) {
    p.run_until(Instant::now() + Duration::from_millis(120));
}

/// The name of what `src` throws.
fn throws(p: &mut Page, src: &str) -> String {
    js(
        p,
        &format!(
            "(() => {{ try {{ {src}; return 'no exception'; }} catch (e) {{ return e.name; }} }})()"
        ),
    )
}

#[test]
fn size_screen_and_media_queries() {
    let mut p = page();
    assert_eq!(js(&mut p, "innerWidth + 'x' + innerHeight"), "640x360");
    assert_eq!(js(&mut p, "devicePixelRatio"), "1");
    assert_eq!(
        js(
            &mut p,
            "screen.width + 'x' + screen.height + ' ' + screen.colorDepth"
        ),
        "640x360 24"
    );
    assert_eq!(js(&mut p, "screen.orientation.type"), "landscape-primary");
    assert_eq!(
        js(
            &mut p,
            "screen === window.screen && screen instanceof Screen"
        ),
        "true"
    );
    assert_eq!(js(&mut p, "scrollX + scrollY + pageYOffset"), "0");
    assert_eq!(
        js(&mut p, "scrollTo(0, 10); scrollTo({top: 5}); 'ok'"),
        "ok"
    );
    assert_eq!(
        js(&mut p, "matchMedia('(min-width: 600px)').matches"),
        "true"
    );
    assert_eq!(
        js(&mut p, "matchMedia('(prefers-color-scheme: dark)').matches"),
        "false"
    );
    assert_eq!(
        js(
            &mut p,
            "matchMedia('SCREEN  and (orientation:landscape)').media"
        ),
        "screen and (orientation:landscape)"
    );
    assert_eq!(
        js(
            &mut p,
            "matchMedia('(min-width: 600px)') instanceof EventTarget"
        ),
        "true"
    );

    js(
        &mut p,
        "window.seen = [];
         addEventListener('resize', () => seen.push('resize ' + innerWidth + 'x' + innerHeight + ' ' + devicePixelRatio));
         const wide = matchMedia('(min-width: 600px)');
         wide.addListener(e => seen.push('listener ' + e.matches + ' ' + e.media));
         wide.onchange = e => seen.push('onchange ' + (e instanceof MediaQueryListEvent));
         const narrow = matchMedia('(max-width: 400px)');
         narrow.addEventListener('change', e => seen.push('narrow ' + e.matches));
         window.portrait = matchMedia('(orientation: portrait)');",
    );
    p.waker()
        .send(Wake::Control(ToEngine::Viewport {
            width: 600,
            height: 800,
            scale: 2.0,
        }))
        .unwrap();
    settle(&mut p);
    assert_eq!(
        js(&mut p, "seen.join('|')"),
        "resize 300x400 2|listener false (min-width: 600px)|onchange true|narrow true"
    );
    assert_eq!(
        js(&mut p, "portrait.matches + ' ' + screen.orientation.type"),
        "true portrait-primary"
    );
    assert_eq!(
        js(
            &mut p,
            "new MediaQueryListEvent('change', {matches: true, media: 'x'}).matches"
        ),
        "true"
    );
}

#[test]
fn navigator_tells_the_truth() {
    let mut p = page();
    assert_eq!(js(&mut p, "navigator.webdriver"), "false");
    assert_eq!(js(&mut p, "navigator.maxTouchPoints"), "0");
    assert_eq!(js(&mut p, "navigator.pdfViewerEnabled"), "false");
    assert_eq!(js(&mut p, "navigator.javaEnabled()"), "false");
    assert_eq!(
        js(
            &mut p,
            "navigator.plugins.length + ' ' + navigator.mimeTypes.length + ' ' + navigator.plugins.item(0)"
        ),
        "0 0 null"
    );
    assert_eq!(
        js(&mut p, "navigator.plugins === navigator.plugins"),
        "true"
    );
    assert!(js(&mut p, "navigator.userAgent").contains("IRCordWeb/"));
    assert_eq!(
        throws(&mut p, "navigator.sendBeacon('ftp://example.test/')"),
        "TypeError"
    );
    assert_eq!(
        js(
            &mut p,
            "navigator.sendBeacon('http://127.0.0.1:9/ping?x=1', 'data')"
        ),
        "true"
    );
    assert_eq!(
        js(
            &mut p,
            "navigator.sendBeacon('/relative', new Uint8Array(70000))"
        ),
        "false"
    );
    assert_eq!(
        js(
            &mut p,
            "navigator.sendBeacon('http://127.0.0.1:9/blob', new Blob(['{}'], {type: 'application/json'}))"
        ),
        "true"
    );
    let d = p.diagnostics();
    assert!(
        d.requests
            .iter()
            .any(|r| r.method == "POST" && r.url == "http://127.0.0.1:9/ping?x=1"),
        "{:?}",
        d.requests
    );
}

#[test]
fn performance_clock_marks_and_measures() {
    let mut p = page();
    assert_eq!(
        js(
            &mut p,
            "const a = performance.now(), b = performance.now(); a >= 0 && b >= a"
        ),
        "true"
    );
    assert_eq!(
        js(
            &mut p,
            "Math.abs(performance.timeOrigin + performance.now() - Date.now()) < 50"
        ),
        "true"
    );
    assert_eq!(
        js(
            &mut p,
            "performance === window.performance && performance instanceof EventTarget"
        ),
        "true"
    );
    js(
        &mut p,
        "performance.mark('start');
         performance.mark('end', {startTime: performance.now() + 5, detail: {n: 1}});
         window.m = performance.measure('span', 'start', 'end');",
    );
    assert_eq!(
        js(
            &mut p,
            "m.entryType + ' ' + m.name + ' ' + (m.duration > 4.99) + ' ' + (m instanceof PerformanceEntry)"
        ),
        "measure span true true"
    );
    assert_eq!(
        js(&mut p, "performance.getEntriesByName('end')[0].detail.n"),
        "1"
    );
    assert_eq!(
        js(
            &mut p,
            "performance.getEntriesByType('mark').map(e => e.name).join()"
        ),
        "start,end"
    );
    assert_eq!(js(&mut p, "performance.getEntries().length"), "3");
    assert_eq!(
        js(
            &mut p,
            "performance.measure('o', {start: 10, duration: 5}).duration"
        ),
        "5"
    );
    assert_eq!(
        js(
            &mut p,
            "performance.measure('o2', {start: 'start', end: 'end'}).duration > 4.99"
        ),
        "true"
    );
    assert_eq!(js(&mut p, "performance.measure('all').startTime"), "0");
    assert_eq!(
        throws(&mut p, "performance.measure('x', 'no such mark')"),
        "SyntaxError"
    );
    assert_eq!(
        throws(&mut p, "performance.measure('x', {start: 1}, 'end')"),
        "TypeError"
    );
    assert_eq!(
        throws(&mut p, "performance.mark('navigationStart')"),
        "SyntaxError"
    );
    assert_eq!(
        throws(&mut p, "performance.mark('x', {startTime: -1})"),
        "TypeError"
    );
    js(&mut p, "performance.clearMarks('start')");
    assert_eq!(
        js(
            &mut p,
            "performance.getEntriesByType('mark').map(e => e.name).join()"
        ),
        "end"
    );
    js(&mut p, "performance.clearMeasures()");
    assert_eq!(
        js(&mut p, "performance.getEntriesByType('measure').length"),
        "0"
    );
    assert_eq!(
        js(
            &mut p,
            "new PerformanceMark('free', {detail: [1, 2]}).detail.length"
        ),
        "2"
    );
    assert_eq!(
        js(&mut p, "performance.getEntriesByName('free').length"),
        "0"
    );
    assert_eq!(
        js(&mut p, "performance.getEntriesByType('resource').length"),
        "0"
    );
    assert_eq!(
        js(
            &mut p,
            "performance.timing.navigationStart === Math.floor(performance.timeOrigin)"
        ),
        "true"
    );
    assert_eq!(
        js(
            &mut p,
            "performance.timing.loadEventEnd > 0 && performance.timing.redirectStart === 0"
        ),
        "true"
    );
    assert_eq!(
        js(
            &mut p,
            "performance.navigation.type + ' ' + PerformanceNavigation.TYPE_RELOAD"
        ),
        "0 1"
    );
    assert_eq!(
        js(
            &mut p,
            "typeof JSON.parse(JSON.stringify(performance)).timeOrigin"
        ),
        "number"
    );
    assert_eq!(
        js(
            &mut p,
            "JSON.stringify(performance.mark('j').toJSON()).includes('\"entryType\":\"mark\"')"
        ),
        "true"
    );
}

#[test]
fn storage_by_origin() {
    let mut p = page();
    js(&mut p, "localStorage.clear(); sessionStorage.clear()");
    assert_eq!(
        js(
            &mut p,
            "localStorage instanceof Storage && localStorage !== sessionStorage"
        ),
        "true"
    );
    assert_eq!(js(&mut p, "localStorage === window.localStorage"), "true");
    js(
        &mut p,
        "localStorage.setItem('volume', 42); localStorage.setItem('a', 'x'); sessionStorage.setItem('s', '1')",
    );
    assert_eq!(
        js(&mut p, "localStorage.getItem('volume') === '42'"),
        "true"
    );
    assert_eq!(
        js(
            &mut p,
            "localStorage.length + ' ' + localStorage.key(0) + ' ' + localStorage.key(5)"
        ),
        "2 a null"
    );
    assert_eq!(js(&mut p, "localStorage.getItem('missing')"), "null");
    // Keys are properties too, as the getter, setter and deleter declare.
    assert_eq!(
        js(
            &mut p,
            "localStorage.n = 7; const seen = [localStorage.volume, 'n' in localStorage, \
             Object.keys(localStorage).join(), localStorage.getItem('n'), localStorage.missing]; \
             delete localStorage.n; seen.join('|') + '|' + localStorage.getItem('n')"
        ),
        "42|true|a,n,volume|7||null"
    );
    js(&mut p, "localStorage.removeItem('a')");
    assert_eq!(js(&mut p, "localStorage.length"), "1");
    assert_eq!(
        throws(
            &mut p,
            "localStorage.setItem('big', 'x'.repeat(6 * 1024 * 1024))"
        ),
        "QuotaExceededError"
    );

    // Local storage outlives the page; session storage does not.
    drop(p);
    let mut q = page();
    assert_eq!(
        js(
            &mut q,
            "localStorage.getItem('volume') + ' ' + sessionStorage.getItem('s')"
        ),
        "42 null"
    );
    js(&mut q, "localStorage.clear()");
}

#[test]
fn message_channels() {
    let mut p = page();
    js(
        &mut p,
        "window.got = [];
         const c = new MessageChannel();
         c.port1.onmessage = e => got.push(e.data.list.join() + ' ' + (e instanceof MessageEvent) + ' ' + (e.target === c.port1));
         const sent = {list: [1, 2], when: new Date(0)};
         c.port2.postMessage(sent);
         sent.list.push(3);
         got.push('sync');
         window.c2 = new MessageChannel();
         c2.port1.addEventListener('message', e => got.push('not started'));
         c2.port2.postMessage('waits');",
    );
    settle(&mut p);
    assert_eq!(js(&mut p, "got.join('|')"), "sync|1,2 true true");
    js(&mut p, "c2.port1.start()");
    settle(&mut p);
    assert_eq!(js(&mut p, "got[got.length - 1]"), "not started");

    // A port sent through a port, and an ArrayBuffer moved.
    js(
        &mut p,
        "window.got = [];
         const outer = new MessageChannel(), inner = new MessageChannel();
         outer.port1.onmessage = e => {
           got.push(e.ports.length + ' ' + e.data.buf.byteLength);
           e.ports[0].postMessage('through');
         };
         inner.port1.onmessage = e => got.push(e.data);
         const buf = new ArrayBuffer(8);
         outer.port2.postMessage({buf}, [inner.port2, buf]);
         got.push('sender ' + buf.byteLength);",
    );
    settle(&mut p);
    assert_eq!(js(&mut p, "got.join('|')"), "sender 0|1 8|through");

    assert_eq!(
        throws(&mut p, "new MessageChannel().port1.postMessage(() => 1)"),
        "DataCloneError"
    );
    assert_eq!(
        throws(
            &mut p,
            "const k = new MessageChannel(); k.port1.postMessage(1, [k.port1])"
        ),
        "DataCloneError"
    );
    js(
        &mut p,
        "window.got = [];
         const d = new MessageChannel();
         d.port1.onmessage = () => got.push('after close');
         d.port1.close();
         d.port2.postMessage(1);",
    );
    settle(&mut p);
    assert_eq!(js(&mut p, "got.length"), "0");
    assert_eq!(
        js(
            &mut p,
            "const e = new MessageEvent('message', {data: 5, origin: 'o'}); e.data + e.origin + e.ports.length + e.source"
        ),
        "5o0null"
    );
}

#[test]
fn window_messages_and_structured_clone() {
    let mut p = page();
    js(
        &mut p,
        "window.got = [];
         onmessage = e => got.push(e.data.k + ' ' + e.origin + ' ' + (e.source === window));
         postMessage({k: 'v'}, '*');
         postMessage({k: 'slash'}, '/');
         postMessage({k: 'options'}, {targetOrigin: 'https://example.test'});
         postMessage({k: 'elsewhere'}, 'https://other.test');",
    );
    settle(&mut p);
    assert_eq!(
        js(&mut p, "got.join('|')"),
        "v https://example.test true|slash https://example.test true|options https://example.test true"
    );
    assert_eq!(throws(&mut p, "postMessage(1, 'not a url')"), "SyntaxError");
    assert_eq!(
        throws(&mut p, "postMessage(Symbol(), '*')"),
        "DataCloneError"
    );
    assert_eq!(
        js(
            &mut p,
            "const o = {m: new Map([[1, {d: new Date(5)}]])}; o.self = o; const c = structuredClone(o); c !== o && c.self === c && c.m.get(1).d.getTime()"
        ),
        "5"
    );
    assert_eq!(
        throws(&mut p, "structuredClone(document.body)"),
        "DataCloneError"
    );
    assert_eq!(
        js(
            &mut p,
            "origin + ' ' + isSecureContext + ' ' + crossOriginIsolated"
        ),
        "https://example.test true false"
    );
    assert_eq!(js(&mut p, "name = 'player'; name"), "player");
}

#[test]
fn crypto() {
    let mut p = page();
    assert_eq!(
        js(
            &mut p,
            "const a = new Uint8Array(64); crypto.getRandomValues(a) === a && a.some(x => x !== 0)"
        ),
        "true"
    );
    assert_eq!(
        js(
            &mut p,
            "crypto.getRandomValues(new BigUint64Array(2)).length"
        ),
        "2"
    );
    assert_eq!(
        throws(&mut p, "crypto.getRandomValues(new Float32Array(4))"),
        "TypeMismatchError"
    );
    assert_eq!(
        throws(&mut p, "crypto.getRandomValues(new Uint8Array(65537))"),
        "QuotaExceededError"
    );
    assert_eq!(throws(&mut p, "crypto.getRandomValues({})"), "TypeError");
    assert_eq!(
        js(
            &mut p,
            "/^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/.test(crypto.randomUUID())"
        ),
        "true"
    );
    assert_eq!(
        js(&mut p, "crypto.randomUUID() !== crypto.randomUUID()"),
        "true"
    );
    js(
        &mut p,
        "window.out = [];
         crypto.subtle.digest('SHA-256', new TextEncoder().encode('abc'))
           .then(b => out.push([...new Uint8Array(b)].map(x => x.toString(16).padStart(2, '0')).join('')));
         crypto.subtle.digest({name: 'sha-1'}, new Uint8Array([]).buffer).then(b => out.push(b.byteLength));
         crypto.subtle.digest('MD5', new Uint8Array(1)).catch(e => out.push(e.name));",
    );
    settle(&mut p);
    assert_eq!(
        js(&mut p, "out.join('|')"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad|20|NotSupportedError"
    );
}

#[test]
fn text_coding_and_base64() {
    let mut p = page();
    assert_eq!(
        js(&mut p, "[...new TextEncoder().encode('a€')].join()"),
        "97,226,130,172"
    );
    assert_eq!(js(&mut p, "new TextEncoder().encoding"), "utf-8");
    assert_eq!(
        js(
            &mut p,
            "const d = new Uint8Array(4); const r = new TextEncoder().encodeInto('a€b', d); r.read + ' ' + r.written + ' ' + [...d].join()"
        ),
        "2 4 97,226,130,172"
    );
    assert_eq!(
        js(
            &mut p,
            "new TextDecoder().decode(new Uint8Array([0xEF, 0xBB, 0xBF, 104, 105]))"
        ),
        "hi"
    );
    assert_eq!(
        js(
            &mut p,
            "new TextDecoder('utf-8', {ignoreBOM: true}).decode(new Uint8Array([0xEF, 0xBB, 0xBF, 104])).length"
        ),
        "2"
    );
    assert_eq!(
        js(&mut p, "new TextDecoder().decode(new Uint8Array([0xff]))"),
        "\u{fffd}"
    );
    assert_eq!(
        throws(
            &mut p,
            "new TextDecoder('utf-8', {fatal: true}).decode(new Uint8Array([0xff]))"
        ),
        "TypeError"
    );
    assert_eq!(
        js(
            &mut p,
            "const t = new TextDecoder(); t.decode(new Uint8Array([226, 130]), {stream: true}) + t.decode(new Uint8Array([172]))"
        ),
        "€"
    );
    assert_eq!(
        js(
            &mut p,
            "new TextDecoder('utf-16le').decode(new Uint8Array([104, 0, 105, 0]))"
        ),
        "hi"
    );
    assert_eq!(
        js(&mut p, "new TextDecoder('latin1').encoding"),
        "windows-1252"
    );
    assert_eq!(js(&mut p, "new TextDecoder().decode()"), "");
    assert_eq!(
        js(
            &mut p,
            "new TextDecoder().decode(new Uint8Array([104, 105]).buffer)"
        ),
        "hi"
    );
    assert_eq!(
        throws(&mut p, "new TextDecoder('no-such-encoding')"),
        "RangeError"
    );
    assert_eq!(
        js(
            &mut p,
            "btoa('hello') + ' ' + atob('aGVsbG8=') + ' ' + atob(' aGk ')"
        ),
        "aGVsbG8= hello hi"
    );
    assert_eq!(throws(&mut p, "btoa('€')"), "InvalidCharacterError");
    assert_eq!(throws(&mut p, "atob('a')"), "InvalidCharacterError");
}

#[test]
fn mutation_observers() {
    let mut p = page();
    js(
        &mut p,
        "window.log = [];
         const a = document.getElementById('a');
         window.mo = new MutationObserver((records, observer) => {
           log.push(observer === mo);
           for (const r of records) {
             log.push([r.type, r.target.id || r.target.nodeName, r.addedNodes.length, r.removedNodes.length,
                       r.previousSibling && r.previousSibling.id, r.attributeName, r.oldValue].join(' '));
           }
         });
         mo.observe(a, {childList: true, subtree: true, attributeOldValue: true, characterDataOldValue: true});
         a.setAttribute('class', 'one');
         a.setAttribute('class', 'two');
         const x = document.createElement('i'); x.id = 'x';
         a.appendChild(x);
         a.removeChild(x);
         document.getElementById('b').firstChild.data = 'changed';
         document.body.setAttribute('class', 'outside');
         log.push('sync ' + log.length);
         setTimeout(() => log.push('timeout'));",
    );
    settle(&mut p);
    assert_eq!(
        js(&mut p, "log.join('|')"),
        "sync 0|true|attributes a 0 0  class |attributes a 0 0  class one|childList a 1 0 b  |childList a 0 1 b  |characterData #text 0 0   text|timeout"
    );
    // A filter, takeRecords and disconnect.
    js(
        &mut p,
        "window.log = [];
         const b = document.getElementById('b');
         const f = new MutationObserver(r => log.push('delivered ' + r.length));
         f.observe(b, {attributeFilter: ['title']});
         b.setAttribute('lang', 'en');
         b.setAttribute('title', 't');
         log.push('taken ' + f.takeRecords().map(r => r.attributeName).join());
         b.setAttribute('title', 'u');
         f.disconnect();
         mo.disconnect();",
    );
    settle(&mut p);
    assert_eq!(js(&mut p, "log.join('|')"), "taken title");
    assert_eq!(
        throws(
            &mut p,
            "new MutationObserver(() => {}).observe(document.body, {})"
        ),
        "TypeError"
    );
    assert_eq!(
        throws(
            &mut p,
            "new MutationObserver(() => {}).observe(document.body, {attributes: false, attributeOldValue: true})"
        ),
        "TypeError"
    );
}

#[test]
fn intersection_and_resize_observers() {
    let mut p = page();
    js(
        &mut p,
        "window.log = [];
         const a = document.getElementById('a');
         a.setAttribute('style', 'height: 20px');
         const io = new IntersectionObserver((entries, o) => {
           for (const e of entries) {
             log.push(['io', e.target.id, e.isIntersecting, e.intersectionRatio, e.rootBounds.width, e.boundingClientRect.width,
                       e.boundingClientRect instanceof DOMRectReadOnly, o === io].join(' '));
           }
         }, {threshold: [1, 0, 0.5], rootMargin: '10px'});
         io.observe(a);
         const ro = new ResizeObserver(entries => {
           for (const e of entries) {
             log.push(['ro', e.target.id, e.contentRect.width, e.contentBoxSize[0].inlineSize, e.borderBoxSize[0].blockSize].join(' '));
           }
         });
         ro.observe(a);
         window.io = io;",
    );
    settle(&mut p);
    assert_eq!(
        js(&mut p, "log.sort().join('|')"),
        // Blitz's layout: the body's 8px margins in a 640px viewport.
        "io a true 1 660 624 true true|ro a 624 624 20"
    );
    assert_eq!(
        js(
            &mut p,
            "io.thresholds.join() + ' ' + io.rootMargin + ' ' + io.root"
        ),
        "0,0.5,1 10px 10px 10px 10px null"
    );
    // Nothing changed: nothing more is reported.
    js(&mut p, "log = []");
    settle(&mut p);
    assert_eq!(js(&mut p, "log.length"), "0");
    // Taken out of the document, it no longer intersects, and its box is
    // gone: resize observations come first in a frame, as in browsers.
    js(&mut p, "document.getElementById('a').remove()");
    settle(&mut p);
    assert_eq!(
        js(&mut p, "log.join('|')"),
        "ro a 0 0 0|io a false 0 660 0 true true"
    );
    assert_eq!(
        throws(&mut p, "new IntersectionObserver(() => {}, {threshold: 2})"),
        "RangeError"
    );
    assert_eq!(
        throws(
            &mut p,
            "new IntersectionObserver(() => {}, {rootMargin: '1em'})"
        ),
        "SyntaxError"
    );
    js(&mut p, "io.disconnect(); log = []");
    settle(&mut p);
    assert_eq!(js(&mut p, "log.length"), "0");
}

#[test]
fn idle_callbacks_and_links() {
    let mut p = page();
    // The engine counts the 50 ms from the request, which it makes due 1 ms
    // later. On a slow machine they can be over before the callback runs:
    // none left is right then, and only then.
    js(
        &mut p,
        "window.log = [];
         const asked = performance.now();
         requestIdleCallback(d => {
           const left = d.timeRemaining();
           const waited = performance.now() - asked;
           log.push(left <= 51 && (left > 0 || (left === 0 && waited >= 50)) && !d.didTimeout);
         });
         cancelIdleCallback(requestIdleCallback(() => log.push('canceled')));
         open('https://www.youtube.com/watch?v=x');
         open('javascript:alert(1)');",
    );
    settle(&mut p);
    assert_eq!(js(&mut p, "log.join()"), "true");
    let opened: Vec<String> = p
        .take_outbox()
        .into_iter()
        .filter_map(|m| match m {
            FromEngine::Open(u) => Some(u),
            _ => None,
        })
        .collect();
    assert_eq!(opened, ["https://www.youtube.com/watch?v=x"]);
    assert_eq!(js(&mut p, "confirm('sure?')"), "false");
}

#[test]
fn listening_ports_and_observers_outlive_their_last_reference() {
    let mut p = page();
    js(
        &mut p,
        "window.log = [];
         (() => {
           const c = new MessageChannel();
           c.port1.onmessage = e => log.push('port ' + e.data);
           setTimeout(() => c.port2.postMessage('late'), 30);
           new MutationObserver(() => log.push('mutation')).observe(document.body, {attributes: true});
           new ResizeObserver(() => log.push('resize')).observe(document.body);
         })();",
    );
    p.collect_garbage();
    js(&mut p, "document.body.setAttribute('x', '1')");
    settle(&mut p);
    p.collect_garbage();
    settle(&mut p);
    assert_eq!(js(&mut p, "log.join()"), "mutation,resize,port late");
}

#[test]
fn marks_measures_and_channel_ports_outlive_their_wrappers() {
    let mut p = page();
    js(
        &mut p,
        "performance.mark('start');
         performance.mark('end', {startTime: performance.now() + 5});
         performance.measure('span', 'start', 'end');
         window.got = [];
         window.channel = new MessageChannel();
         channel.port1.onmessage = e => got.push(e.data);
         (() => { channel.port2; })();",
    );
    p.collect_garbage();
    assert_eq!(
        js(&mut p, "performance.getEntries().map(e => e.name).join()"),
        "start,span,end"
    );
    assert_eq!(
        js(
            &mut p,
            "performance.measure('again', 'start', 'end').duration > 4.99"
        ),
        "true"
    );
    js(&mut p, "channel.port2.postMessage('via port2')");
    settle(&mut p);
    assert_eq!(js(&mut p, "got.join()"), "via port2");
}

#[test]
fn what_a_document_left_behind_does_not_run_in_the_next() {
    let mut p = page();
    js(
        &mut p,
        "window.wide = matchMedia('(min-width: 600px)');
         wide.onchange = () => console.log('old list');
         new MutationObserver(() => console.log('old observer')).observe(document.body, {attributes: true});
         performance.mark('old');",
    );
    p.load_html(
        Url::parse("https://example.test/second").unwrap(),
        "<!doctype html><html><body></body></html>",
    );
    p.run_until_idle(Duration::from_secs(5));
    p.waker()
        .send(Wake::Control(ToEngine::Viewport {
            width: 300,
            height: 300,
            scale: 1.0,
        }))
        .unwrap();
    js(&mut p, "document.body.setAttribute('x', '1')");
    settle(&mut p);
    assert_eq!(
        js(&mut p, "performance.getEntriesByName('old').length"),
        "0"
    );
    let d = p.diagnostics();
    assert!(
        !d.console.iter().any(|l| l.contains("old ")),
        "{:?}",
        d.console
    );
}

#[test]
fn deviations_the_review_measured_against_a_browser() {
    let mut p = page();
    // Idle and timer handles are separate lists.
    js(
        &mut p,
        "window.log = [];
         const t = setTimeout(() => log.push('timeout'), 1);
         cancelIdleCallback(t);
         const i = requestIdleCallback(() => log.push('idle'));
         clearTimeout(i);",
    );
    settle(&mut p);
    assert_eq!(js(&mut p, "log.sort().join()"), "idle,timeout");

    // Every list is up to date before the first change listener runs.
    js(
        &mut p,
        "window.log = [];
         const a = matchMedia('(min-width: 500px)'), b = matchMedia('(max-width: 300px)');
         a.onchange = () => log.push('b ' + b.matches);",
    );
    p.waker()
        .send(Wake::Control(ToEngine::Viewport {
            width: 200,
            height: 200,
            scale: 1.0,
        }))
        .unwrap();
    settle(&mut p);
    assert_eq!(js(&mut p, "log.join()"), "b true");

    // An observer disconnected by another's callback is not called.
    js(
        &mut p,
        "window.log = [];
         const x = document.getElementById('a');
         const firstIo = new IntersectionObserver(() => { log.push('first'); secondIo.disconnect(); });
         const secondIo = new IntersectionObserver(() => log.push('second'));
         secondIo.observe(x);
         firstIo.observe(x);",
    );
    settle(&mut p);
    assert_eq!(js(&mut p, "log.join()"), "first");

    // Mutation observers are told in the order they were made, and
    // textContent is one record.
    js(
        &mut p,
        "window.log = [];
         const el = document.getElementById('a');
         const first = new MutationObserver(r => log.push('first ' + r.length));
         const second = new MutationObserver(r => log.push('second ' + r.length));
         second.observe(el, {childList: true});
         first.observe(el, {childList: true});
         el.textContent = 'plain';",
    );
    settle(&mut p);
    assert_eq!(js(&mut p, "log.join()"), "first 1,second 1");

    assert_eq!(
        js(
            &mut p,
            "[1, 2, 3, 4, 5].map(() => performance.now()).every(t => Math.abs(t * 10 - Math.round(t * 10)) < 1e-6)"
        ),
        "true"
    );
    assert_eq!(throws(&mut p, "performance.measure('x', 5)"), "SyntaxError");
    assert_eq!(
        throws(
            &mut p,
            "new IntersectionObserver(() => {}, {root: document.createTextNode('t')})"
        ),
        "TypeError"
    );
    assert_eq!(
        js(
            &mut p,
            "new IntersectionObserver(() => {}, {root: document}).root === document"
        ),
        "true"
    );
}
