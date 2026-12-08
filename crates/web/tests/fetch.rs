//! `fetch`, `XMLHttpRequest`, `Headers`, `Blob`, `URL` and
//! `URLSearchParams` running in the engine against a server on localhost.
//! The cases follow the web platform tests for what YouTube's player uses
//! (`fetch/api/headers`, `fetch/api/response`, `xhr/`, `FileAPI/blob`,
//! `url/`), cut to their essentials.

mod support;

use std::time::Duration;

use support::{Reply, at, page, serve, settle};
use url::Url;

fn eval(p: &mut ircord_web::Page, s: &str) -> String {
    p.eval(s).unwrap_or_else(|e| panic!("{s}: {e}"))
}

#[test]
fn headers_combine_sort_and_guard() {
    let mut p = page();
    let out = eval(
        &mut p,
        "const h = new Headers({ 'X-B': ' 2 ', 'x-a': '1' });
         h.append('X-B', '3');
         h.append('Set-Cookie', 'a=1'); h.append('Set-Cookie', 'b=2');
         const names = [...h.keys()].join();
         let bad = 'no';
         try { h.append('bad name', 'x') } catch (e) { bad = e instanceof TypeError }
         const seen = []; h.forEach((v, k) => seen.push(k + '=' + v));
         [h.get('x-b'), h.has('X-A'), names, h.getSetCookie().join('|'), bad,
          JSON.stringify([...new Headers([['a', '1'], ['a', '2']])]), seen.length,
          typeof h[Symbol.iterator], Object.prototype.toString.call(h)].join(' ; ')",
    );
    assert_eq!(
        out,
        "2, 3 ; true ; set-cookie,set-cookie,x-a,x-b ; a=1|b=2 ; true ; [[\"a\",\"1, 2\"]] ; 4 ; function ; [object Headers]"
    );
}

#[test]
fn fetch_reads_a_same_origin_answer() {
    let server = serve(vec![
        Reply::ok("/data.json", "application/json", r#"{"a":[1,2]}"#).header("X-Own", "yes"),
    ]);
    let mut p = at(server.url("page"));
    let out = settle(
        &mut p,
        "window.out = null;
         fetch('/data.json').then(r => r.json().then(j => {
           window.out = [r.status, r.ok, r.type, r.url.endsWith('/data.json'), r.headers.get('x-own'),
                         r.headers.get('content-type'), r.bodyUsed, j.a[1]].join();
         }), e => window.out = 'rejected ' + e);",
        "window.out !== null",
        "window.out",
    );
    assert_eq!(out, "200,true,basic,true,yes,application/json,true,2");
    let seen = server.request("/data.json");
    let ua = &seen.headers["user-agent"];
    assert!(ua.contains("IRCordWeb/") && !ua.contains("Chrome"), "{ua}");
    assert_eq!(seen.headers["referer"], server.url("page").as_str());
    assert_eq!(seen.headers["accept"], "*/*");
    // A same-origin GET names no origin.
    assert!(!seen.headers.contains_key("origin"));
}

#[test]
fn fetch_sends_a_body_and_keeps_the_engines_own_headers() {
    let server = serve(vec![Reply::ok("/echo", "text/plain", "")]);
    let mut p = at(server.url("page"));
    let out = settle(
        &mut p,
        "window.out = null;
         fetch('/echo', { method: 'post', body: 'héllo', headers: { 'User-Agent': 'Chrome/1', 'Referer': 'https://x.test/', 'X-Mine': 'm' } })
           .then(r => r.text()).then(t => window.out = t);",
        "window.out !== null",
        "window.out",
    );
    assert_eq!(out, "héllo");
    let seen = server.request("/echo");
    assert_eq!(seen.method, "POST");
    assert_eq!(seen.headers["content-type"], "text/plain;charset=UTF-8");
    assert_eq!(seen.headers["x-mine"], "m");
    assert!(seen.headers["user-agent"].contains("IRCordWeb/"));
    assert_eq!(seen.headers["referer"], server.url("page").as_str());
    // Any request other than GET or HEAD names its origin.
    assert_eq!(seen.headers["origin"], server.origin());
}

#[test]
fn cross_origin_answers_need_cors() {
    let other = serve(vec![
        Reply::ok("/closed", "text/plain", "secret"),
        Reply::ok("/open", "text/plain", "shared")
            .header("Access-Control-Allow-Origin", "*")
            .header("X-Hidden", "h"),
    ]);
    let home = serve(vec![]);
    let mut p = at(home.url("page"));
    let script = format!(
        "window.out = null;
         const show = r => r.status === 'rejected' ? 'rejected ' + r.reason.name : r.value;
         Promise.allSettled([
           fetch('{closed}'),
           fetch('{open}').then(r => r.text().then(t => [r.type, t, r.headers.get('x-hidden'), r.headers.get('content-type')].join())),
           fetch('{closed}', {{ mode: 'no-cors' }}).then(r => [r.type, r.status].join()),
           fetch('{closed}', {{ mode: 'bogus' }}),
           fetch('{closed}', {{ mode: 'same-origin' }}),
         ]).then(all => window.out = all.map(show).join(' | '));",
        closed = other.url("closed"),
        open = other.url("open"),
    );
    let out = settle(&mut p, &script, "window.out !== null", "window.out");
    assert_eq!(
        out,
        "rejected TypeError | cors,shared,,text/plain | opaque,0 | rejected TypeError | rejected TypeError"
    );
    // A CORS request names its origin, a GET included.
    assert_eq!(other.request("/open").headers["origin"], home.origin());
    // The bad mode and same-origin never left: two requests, the CORS one
    // and the no-cors one.
    assert_eq!(other.requests("/closed").len(), 2);
}

#[test]
fn a_request_refused_by_cors_is_let_go() {
    // The head comes at once, the body later: the request is refused while
    // its answer is still arriving, from inside its own handler.
    let other = serve(vec![
        Reply::ok("/late", "text/plain", "0123456789").split(2, Duration::from_millis(700)),
    ]);
    let home = serve(vec![]);
    let mut p = at(home.url("page"));
    let script = format!(
        "window.out = []; window.done = 0;
         fetch('{late}').then(() => out.push('read'), e => out.push('fetch ' + e.name)).finally(() => done++);
         const x = new XMLHttpRequest();
         x.onerror = () => out.push('xhr error');
         x.onloadend = () => done++;
         x.open('GET', '{late}'); x.send();",
        late = other.url("late"),
    );
    let out = settle(&mut p, &script, "window.done === 2", "out.sort().join()");
    assert_eq!(out, "fetch TypeError,xhr error");
    p.run_until(std::time::Instant::now() + Duration::from_millis(1200));
    assert!(
        p.host().requests.borrow().is_empty(),
        "a refused request is still registered"
    );
}

#[test]
fn a_clone_reads_a_body_still_arriving() {
    let server = serve(vec![
        Reply::ok("/stream", "text/plain", "abcdef").split(3, Duration::from_millis(300)),
    ]);
    let mut p = at(server.url("page"));
    let out = settle(
        &mut p,
        "window.out = null;
         fetch('/stream').then(r => { const c = r.clone(); return Promise.all([r.text(), c.text()]) })
           .then(([a, b]) => window.out = a + ',' + b);",
        "window.out !== null",
        "window.out",
    );
    assert_eq!(out, "abcdef,abcdef");
}

#[test]
fn responses_requests_and_clones() {
    let mut p = page();
    let out = settle(
        &mut p,
        "window.out = null;
         const r = new Response('{\"x\":1}', { status: 201, headers: { 'Content-Type': 'application/json' } });
         const c = r.clone();
         const q = new Request('https://example.test/a', { method: 'POST', body: 'b', headers: { 'X-Q': '1' } });
         let range = 'no';
         try { new Response('', { status: 99 }) } catch (e) { range = e instanceof RangeError }
         Promise.all([r.json(), c.text(), q.text(), Response.json({ y: 2 }).json()]).then(([j, t, b, y]) =>
           window.out = [j.x, t, b, y.y, r.bodyUsed, r.status, q.method, q.headers.get('x-q'), range, Response.error().type].join());",
        "window.out !== null",
        "window.out",
    );
    assert_eq!(out, "1,{\"x\":1},b,2,true,201,POST,1,true,error");
}

#[test]
fn blobs_and_object_urls() {
    let server = serve(vec![]);
    let mut p = at(server.url("page"));
    let out = settle(
        &mut p,
        "window.out = null;
         const b = new Blob(['ab', new Uint8Array([99, 100]), new Blob(['e'])], { type: 'Text/Plain' });
         const u = URL.createObjectURL(b);
         Promise.all([b.text(), b.slice(-3, -1).text(), b.arrayBuffer(), fetch(u).then(r => r.text())]).then(([t, s, ab, f]) => {
           URL.revokeObjectURL(u);
           return fetch(u).then(() => 'still', () => 'revoked').then(after =>
             window.out = [t, s, ab.byteLength, b.size, b.type, f, u.startsWith('blob:' + location.origin + '/'), after].join());
         });",
        "window.out !== null",
        "window.out",
    );
    assert_eq!(out, "abcde,cd,5,5,text/plain,abcde,true,revoked");
}

#[test]
fn urls_and_their_search_params() {
    let mut p = page();
    let out = eval(
        &mut p,
        "const u = new URL('/p/q?b=2&a=1#h', 'https://Example.test:443/x');
         u.searchParams.append('c', 'd e');
         const s = new URLSearchParams('?z=1&a=2&z=0');
         s.sort();
         const pairs = [...s].map(([k, v]) => k + v).join('');
         let bad = 'no';
         try { new URL('nope') } catch (e) { bad = e instanceof TypeError }
         u.search = '?k=v';
         [u.href.length > 0, u.origin, u.pathname, u.searchParams.get('k'), u.searchParams.has('a'), s.toString(),
          pairs, bad, URL.canParse('a:b'), String(new URL('https://a.test/x')), JSON.stringify({ u: new URL('https://a.test/') }),
          new URLSearchParams({ q: 'x y' }).toString()].join(' ; ')",
    );
    assert_eq!(
        out,
        "true ; https://example.test ; /p/q ; v ; false ; a=2&z=1&z=0 ; a2z1z0 ; true ; true ; https://a.test/x ; {\"u\":\"https://a.test/\"} ; q=x+y"
    );
    let href = eval(
        &mut p,
        "const v = new URL('https://e.test/?b=2&a=1'); v.searchParams.append('c', 'd e'); v.href",
    );
    assert_eq!(href, "https://e.test/?b=2&a=1&c=d+e");
}

#[test]
fn xhr_reads_an_array_buffer_with_its_events_in_order() {
    let body: Vec<u8> = (0..=255u8).cycle().take(300_000).collect();
    let server = serve(vec![
        Reply::ok("/bin", "application/octet-stream", body).header("X-A", "1"),
    ]);
    let mut p = at(server.url("page"));
    let out = settle(
        &mut p,
        "window.out = null; window.log = [];
         (function () {
           const x = new XMLHttpRequest();
           x.responseType = 'arraybuffer';
           x.onreadystatechange = () => { if (log[log.length - 1] !== 'rs' + x.readyState) log.push('rs' + x.readyState) };
           for (const t of ['loadstart', 'load', 'loadend']) x.addEventListener(t, e => log.push(t + (e instanceof ProgressEvent ? '' : '!')));
           x.onload = () => {
             window.out = [x.status, x.response.byteLength, new Uint8Array(x.response)[257], x.response === x.response,
                           x.getResponseHeader('x-a'), /content-type: application\\/octet-stream\\r\\n/.test(x.getAllResponseHeaders()),
                           x.responseURL.endsWith('/bin')].join();
           };
           x.open('GET', '/bin');
           x.send();
         })();",
        "window.out !== null && log.includes('loadend')",
        "window.out + ' | ' + log.join(' ')",
    );
    assert_eq!(
        out,
        "200,300000,1,true,1,true,true | rs1 loadstart rs2 rs3 rs4 load loadend"
    );
}

#[test]
fn xhr_posts_text_and_parses_json() {
    let server = serve(vec![Reply::ok("/echo-json", "application/json", "")]);
    let mut p = at(server.url("page"));
    let out = settle(
        &mut p,
        "window.out = null;
         const x = new XMLHttpRequest();
         x.open('POST', '/echo-json');
         x.setRequestHeader('X-A', '1'); x.setRequestHeader('x-a', '2');
         x.responseType = 'json';
         x.onload = () => window.out = x.response.k + '/' + x.response.n;
         x.send(JSON.stringify({ k: 'v', n: 3 }));",
        "window.out !== null",
        "window.out",
    );
    assert_eq!(out, "v/3");
    let seen = server.request("/echo-json");
    assert_eq!(seen.headers["x-a"], "1, 2");
    assert_eq!(seen.headers["content-type"], "text/plain;charset=UTF-8");
}

#[test]
fn xhr_abort_timeout_and_network_errors() {
    let server = serve(vec![
        Reply::ok("/slow", "text/plain", "late").after(Duration::from_millis(800)),
    ]);
    let dead = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let u = Url::parse(&format!("http://{}/x", l.local_addr().unwrap())).unwrap();
        drop(l);
        u
    };
    let mut p = at(server.url("page"));
    let script = format!(
        "window.log = [];
         const a = new XMLHttpRequest();
         a.onabort = () => log.push('abort' + a.readyState);
         a.onloadend = () => log.push('a-end');
         a.open('GET', '/slow'); a.send(); a.abort();
         log.push('after-abort' + a.readyState);
         const t = new XMLHttpRequest();
         t.timeout = 100;
         t.ontimeout = e => log.push('timeout' + t.readyState + t.status);
         t.open('GET', '/slow'); t.send();
         const n = new XMLHttpRequest();
         n.onerror = () => log.push('error' + n.status);
         n.open('GET', '{dead}'); n.send();
         let sync = 'allowed';
         try {{ new XMLHttpRequest().open('GET', '/slow', false) }} catch (e) {{ sync = e.name }}
         log.push(sync);",
    );
    let out = settle(
        &mut p,
        &script,
        "log.some(l => l.startsWith('timeout')) && log.some(l => l.startsWith('error'))",
        "log.slice().sort().join(' ')",
    );
    assert_eq!(
        out,
        "NotSupportedError a-end abort4 after-abort0 error0 timeout40"
    );
}

#[test]
fn a_request_nobody_holds_still_finishes() {
    let server = serve(vec![
        Reply::ok("/late", "text/plain", "ok").after(Duration::from_millis(300)),
    ]);
    let mut p = at(server.url("page"));
    p.eval(
        "window.done = null;
         (function () { const x = new XMLHttpRequest(); x.onload = function () { window.done = this.responseText }; x.open('GET', '/late'); x.send(); })();
         fetch('/late').then(r => r.text()).then(t => window.fetched = t);",
    )
    .unwrap();
    p.collect_garbage();
    let out = settle(
        &mut p,
        "",
        "window.done !== null && window.fetched !== undefined",
        "window.done + window.fetched",
    );
    assert_eq!(out, "okok");
}

#[test]
fn xhr_uploads_keeps_the_engines_headers_and_answers_a_blob() {
    let server = serve(vec![Reply::ok("/echo-blob", "text/plain", "")]);
    let mut p = at(server.url("page"));
    let out = settle(
        &mut p,
        "window.out = null; window.log = [];
         const x = new XMLHttpRequest();
         for (const t of ['loadstart', 'progress', 'load', 'loadend']) x.upload.addEventListener(t, e => log.push('up-' + t));
         x.open('POST', '/echo-blob');
         x.setRequestHeader('User-Agent', 'Chrome/1');
         x.setRequestHeader('Referer', 'https://x.test/');
         x.responseType = 'blob';
         x.onload = () => x.response.text().then(t =>
           window.out = [x.response instanceof Blob, x.response.size, x.response.type, t].join());
         x.send('abc');",
        "window.out !== null",
        "window.out + ' | ' + log.join(' ')",
    );
    assert_eq!(
        out,
        "true,3,text/plain,abc | up-loadstart up-progress up-load up-loadend"
    );
    let seen = server.request("/echo-blob");
    assert!(
        seen.headers["user-agent"].contains("IRCordWeb/"),
        "{:?}",
        seen.headers
    );
    assert_eq!(seen.headers["referer"], server.url("page").as_str());
}
