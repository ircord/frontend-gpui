//! The DOM bindings from script, checked the way the web platform tests
//! check browsers, for what players use: selectors, the tree, attributes
//! and their nodes, token lists, `dataset`, inline styles, markup,
//! geometry, events and the person's input.

use std::time::Duration;

use ircord_web::protocol::{CONTROL, Key, Pointer, PointerKind, ToEngine, Wheel};
use ircord_web::{Config, Page};
use url::Url;

fn page(html: &str) -> Page {
    let mut p = Page::new(Config {
        allow: Box::new(|_| true),
        ..Config::default()
    })
    .expect("a page");
    p.load_html(
        Url::parse("https://www.example.test/watch?v=1#t").unwrap(),
        html,
    );
    p.run_until_idle(Duration::from_secs(5));
    p
}

fn eval(p: &mut Page, probe: &str) -> String {
    p.eval(probe).unwrap_or_else(|e| panic!("{probe}: {e}"))
}

/// Load `html`, then evaluate each probe; their answers joined by `|`.
fn run(html: &str, probes: &[&str]) -> String {
    let mut p = page(html);
    probes
        .iter()
        .map(|probe| eval(&mut p, probe))
        .collect::<Vec<_>>()
        .join("|")
}

/// What a probe that throws threw: its name.
const THROWN: &str =
    "function thrown(f) { try { f(); return 'none' } catch (e) { return e.name } }";

const TREE: &str = r#"<div id=a class="x y" data-video-id="abc"><span id=b class=y>one</span><p id=c lang=en>two</p></div>
<ul id=l><li id=l1 class=item>1</li><li id=l2 class="item on">2</li><li id=l3 class=item>3</li></ul>
<form id=f><input id=i name=q value=start><button id=go name=q>Go</button></form>
<svg id=s width=10><g id=g><rect id=r></rect></g></svg>"#;

#[test]
fn selectors_query_match_and_refuse_bad_syntax() {
    let out = run(
        TREE,
        &[
            THROWN,
            "document.querySelector('.item.on').id",
            "[...document.querySelectorAll('ul > li:not(.on), #a span')].map(e => e.id).join()",
            "document.querySelectorAll('li').length + ':' + (document.querySelectorAll('li') instanceof NodeList)",
            "document.getElementById('b').matches('div > .y') + ',' + document.getElementById('b').webkitMatchesSelector('p')",
            "document.getElementById('r').closest('svg').id + ',' + document.getElementById('b').closest('#nope')",
            "document.getElementById('a').querySelector(':scope > p').id",
            "thrown(() => document.querySelector('div:::x')) + ',' + thrown(() => document.body.matches('['))",
            "document.querySelector('[data-video-id=abc]').id + ',' + document.querySelector('li:nth-child(2n+1):last-child').id",
            "document.querySelector('input[name=q]').id + ',' + document.querySelector('svg rect').id",
        ],
    );
    assert_eq!(
        out,
        "undefined|l2|b,l1,l3|3:true|true,false|s,null|c|SyntaxError,SyntaxError|a,l3|i,r"
    );
}

#[test]
fn class_lists_are_live_token_sets() {
    let out = run(
        TREE,
        &[
            THROWN,
            "var e = document.getElementById('a'), c = e.classList; c.length + c.value + c[1] + c.item(5)",
            "c.add('z', 'x'); c.remove('y'); e.className",
            "[c.toggle('y'), c.toggle('y'), c.toggle('q', false), c.toggle('x', true)].join()",
            "[c.replace('z', 'w'), c.replace('nope', 'v'), c.contains('w'), e.className].join()",
            "thrown(() => c.add('')) + ',' + thrown(() => c.add('a b')) + ',' + thrown(() => c.supports('x'))",
            "e.classList = 'p q'; [e.className, e.classList === c, [...c].join('+'), Array.from(c).length].join()",
            "var a = document.createElement('a'); a.rel = 'noopener nofollow'; [a.relList.supports('noopener'), a.relList.supports('nofollow'), a.relList.length, a.relList !== a.classList].join()",
            "var n = document.createElement('div'); n.classList.remove('x'); n.hasAttribute('class')",
        ],
    );
    assert_eq!(
        out,
        "undefined|2x yynull|x z|true,false,false,true|true,false,true,x w|SyntaxError,InvalidCharacterError,TypeError|p q,true,p+q,2|true,false,2,true|false"
    );
}

#[test]
fn attributes_by_name_namespace_and_node() {
    let out = run(
        TREE,
        &[
            THROWN,
            "var e = document.getElementById('c'); e.setAttribute('Data-X', '1'); [e.getAttribute('data-x'), e.getAttribute('DATA-X'), e.getAttributeNames().join()].join()",
            "e.setAttributeNS('http://www.w3.org/1999/xlink', 'xlink:href', '#h'); [e.getAttributeNS('http://www.w3.org/1999/xlink', 'href'), e.getAttribute('xlink:href'), e.hasAttributeNS('http://www.w3.org/1999/xlink', 'href')].join()",
            "e.removeAttributeNS('http://www.w3.org/1999/xlink', 'href'); [e.hasAttribute('xlink:href'), e.toggleAttribute('hidden'), e.hidden, e.toggleAttribute('hidden', true), e.toggleAttribute('hidden')].join()",
            "var m = e.attributes; [m.length, m[0].name, m.item(0).value, m.lang.value, m.getNamedItem('data-x').ownerElement === e, m instanceof NamedNodeMap].join()",
            "var at = e.getAttributeNode('lang'); e.setAttribute('lang', 'de'); at.value + ',' + at.nodeType + ',' + at.specified",
            "at.value = 'fr'; e.lang",
            "var made = document.createAttribute('Title'); made.value = 't'; [made.name, made.ownerElement, e.setAttributeNode(made), e.title, made.ownerElement === e].join()",
            "var old = e.removeAttributeNode(made); [old === made, made.value, made.ownerElement, e.hasAttribute('title')].join()",
            "[thrown(() => e.setAttribute('a b', '')), thrown(() => e.setAttributeNS(null, 'x:y', '')), thrown(() => e.removeAttributeNode(made)), thrown(() => document.createElement('div').setAttributeNode(e.attributes[0]))].join()",
            "e.removeAttribute('DATA-X'); e.hasAttributes() + ',' + e.hasAttribute('data-x')",
        ],
    );
    assert_eq!(
        out,
        "undefined|1,1,id,lang,data-x|#h,#h,true|false,true,true,true,false|3,id,c,en,true,true|de,2,true|fr|title,,,t,true|true,t,,false|InvalidCharacterError,NamespaceError,NotFoundError,InUseAttributeError|true,false"
    );
}

#[test]
fn attrs_keep_their_identity_and_maps_enumerate_as_webidl_says() {
    let out = run(
        TREE,
        &[
            THROWN,
            "var e = document.getElementById('c'); var at = e.getAttributeNode('lang'); [at === e.getAttributeNode('lang'), at === e.attributes.lang, at === e.attributes.getNamedItemNS(null, 'lang')].join()",
            "e.removeAttribute('lang'); [at.ownerElement, at.value, document.createElement('p').setAttributeNode(at)].join()",
            "var d = document.createElement('div'); d.setAttribute('a', ''); d.setAttribute('b', ''); var m = d.attributes; [Object.keys(m).join(' '), Object.getOwnPropertyNames(m).join(' '), Object.getOwnPropertyDescriptor(m, '0').enumerable, Object.getOwnPropertyDescriptor(m, 'a').enumerable].join()",
            "d.setAttribute('a;b', '1'); d.dataset[';x'] = '2'; d.setAttribute('data--x', '3'); delete d.dataset['-x']; [d.getAttribute('a;b'), d.getAttribute('data-;x'), d.hasAttribute('data--x'), thrown(() => d.setAttribute('a=b', ''))].join()",
        ],
    );
    assert_eq!(
        out,
        "undefined|true,true,true|,en,|0 1,0 1 a b,true,false|1,2,true,InvalidCharacterError"
    );
}

#[test]
fn a_document_keeps_one_doctype_before_one_element() {
    let out = run(
        TREE,
        &[
            THROWN,
            "var doc = document.implementation.createHTMLDocument(''); [thrown(() => doc.appendChild(doc.createElement('x'))), thrown(() => doc.prepend(doc.implementation.createDocumentType('html', '', ''))), thrown(() => document.body.append(doc.doctype))].join()",
            "var f = doc.createDocumentFragment(); f.append(doc.createElement('a'), doc.createElement('b')); doc.removeChild(doc.documentElement); thrown(() => doc.append(f))",
            "doc.append(doc.createElement('html')); var dt = doc.doctype; doc.removeChild(dt); [thrown(() => doc.append(dt)), thrown(() => doc.prepend(dt))].join()",
            "doc.replaceChild(doc.createElement('root'), doc.documentElement).localName + ',' + doc.documentElement.localName",
        ],
    );
    assert_eq!(
        out,
        "undefined|HierarchyRequestError,HierarchyRequestError,HierarchyRequestError|HierarchyRequestError|HierarchyRequestError,none|html,root"
    );
}

#[test]
fn the_tree_from_script() {
    let out = run(
        TREE,
        &[
            "var a = document.getElementById('a'); a.append('x', document.createElement('i')); a.prepend('y'); a.childNodes.length + ':' + a.firstChild.data + ':' + a.lastChild.localName",
            "var b = document.getElementById('b'); b.before('[', document.createElement('em')); b.after(']'); b.previousSibling.localName + b.previousSibling.previousSibling.data + b.nextSibling.data",
            "b.replaceWith('gone'); [document.getElementById('b'), a.textContent].join()",
            "a.replaceChildren('only'); a.childNodes.length + a.textContent",
            "var t = a.firstChild; t.appendData('!'); t.insertData(0, '<'); t.replaceData(1, 4, 'ONLY'); t.data + ',' + t.substringData(1, 2) + ',' + t.length",
            "var tail = t.splitText(3); [t.data, tail.data, a.childNodes.length, tail.wholeText].join()",
            "a.normalize(); a.childNodes.length + a.firstChild.data",
            "var l = document.getElementById('l'), copy = l.cloneNode(true); [copy.children.length, copy.id, copy.isEqualNode(l), copy.isConnected, l.cloneNode().childNodes.length].join()",
            "var l1 = document.getElementById('l1'), l3 = document.getElementById('l3'); [l1.compareDocumentPosition(l3), l3.compareDocumentPosition(l1), l.compareDocumentPosition(l1), l1.compareDocumentPosition(l), l1.compareDocumentPosition(copy) & 1].join()",
            "[l1.getRootNode() === document, copy.firstChild.getRootNode() === copy, new Text('t').data, new Comment('c').nodeType].join()",
            "var d = document.createDocumentFragment(); d.append(document.createElement('b'), 'x'); [d.childElementCount, d.querySelector('b').localName, d.lastElementChild.localName].join()",
        ],
    );
    assert_eq!(
        out,
        "5:y:i|em[]|,y[gone]twox|1only|<ONLY!,ON,6|<ON,LY!,2,<ONLY!|1<ONLY!|3,l,true,false,0|4,2,20,10,1|true,true,t,8|1,b,b"
    );
}

#[test]
fn collections_are_live_and_named() {
    let out = run(
        TREE,
        &[
            "var lis = document.getElementsByTagName('LI'), items = document.getElementsByClassName('item'), ons = document.getElementsByClassName(' on  item ');",
            "[lis.length, items.length, ons.length, ons[0].id, lis instanceof HTMLCollection].join()",
            "document.getElementById('l').append(document.createElement('li')); [lis.length, items.length].join()",
            "[document.getElementsByName('q').length, document.getElementsByName('q') instanceof NodeList, document.getElementsByTagNameNS('http://www.w3.org/2000/svg', '*').length].join()",
            "var ch = document.getElementById('l').children; [ch.l2.id, ch.namedItem('l3').id, 'l1' in ch, Object.keys(ch).join(), [...ch].length].join()",
            "[document.forms.length, document.forms.f.id, document.forms === document.forms, document.images.length, document.scripts.length, document.links.length].join()",
        ],
    );
    assert_eq!(
        out,
        "undefined|3,3,1,l2,true|4,3|2,true,3|l2,l3,true,0,1,2,3,4|1,f,true,0,0,0"
    );
}

#[test]
fn markup_in_and_out() {
    let out = run(
        TREE,
        &[
            "var a = document.getElementById('a'); a.innerHTML = '<b class=k>bold</b><script>window.ran = 1</script>text &amp; more'; [a.childNodes.length, a.firstChild.className, window.ran].join()",
            "a.innerHTML",
            "a.querySelector('b').outerHTML = '<i>it</i><u>un</u>'; a.innerHTML",
            "a.insertAdjacentHTML('afterbegin', '<s>0</s>'); a.insertAdjacentHTML('beforeend', '<s>9</s>'); a.insertAdjacentText('beforebegin', 'pre'); a.previousSibling.data + ',' + a.firstChild.outerHTML + a.lastChild.outerHTML",
            "a.insertAdjacentElement('afterend', document.createElement('hr')); a.nextSibling.localName",
            "var t = document.createElement('template'); t.innerHTML = '<p>in</p>'; [t.childNodes.length, t.content.childNodes.length, t.content.firstChild.localName, t.innerHTML].join()",
            "var tr = document.createElement('table'); tr.innerHTML = '<tr><td>x</td></tr>'; tr.firstChild.localName",
            "var x = document.createElement('div'); x.innerText = 'a\\nb'; [x.innerHTML, x.innerText].join('|')",
            "(function () { try { document.body.insertAdjacentHTML('nowhere', ''); } catch (e) { return e.name } })()",
        ],
    );
    assert_eq!(
        out,
        "3,k,|<b class=\"k\">bold</b><script>window.ran = 1</script>text &amp; more|<i>it</i><u>un</u><script>window.ran = 1</script>text &amp; more|pre,<s>0</s><s>9</s>|hr|0,1,p,<p>in</p>|tbody|a<br>b|a\nb|SyntaxError"
    );
}

#[test]
fn dataset_and_inline_style() {
    let out = run(
        TREE,
        &[
            THROWN,
            "var a = document.getElementById('a'), d = a.dataset; [d.videoId, 'videoId' in d, d.nope, Object.keys(d).join(), d === a.dataset].join()",
            "d.fooBar = 'x'; delete d.videoId; [a.getAttribute('data-foo-bar'), a.hasAttribute('data-video-id'), JSON.stringify(d)].join()",
            "thrown(() => { d['a-b'] = 1 })",
            "var s = a.style; s.width = '10px'; s.backgroundColor = 'red'; s.setProperty('z-index', '3', 'important'); a.getAttribute('style')",
            "[s.width, s.getPropertyValue('BACKGROUND-color'), s.getPropertyPriority('z-index'), s.length, s[0], s.zIndex].join()",
            "s.width = ''; s.removeProperty('z-index'); s.cssText",
            "a.style = 'top: 1px; float: left'; [s.top, s.cssFloat, s.length, a.style === s].join()",
            "s.cssText = 'display:none;'; [a.getAttribute('style'), s.display, 'webkitTransform' in s, typeof s.webkitLineClamp].join()",
            "var g = document.getElementById('g'); g.style.opacity = '0.5'; [g instanceof SVGElement, g.getAttribute('style'), g.ownerSVGElement.id, document.getElementById('s') instanceof SVGSVGElement].join()",
        ],
    );
    assert_eq!(
        out,
        "undefined|abc,true,,videoId,true|x,false,{\"fooBar\":\"x\"}|SyntaxError|width: 10px; background-color: red; z-index: 3 !important;|10px,red,important,3,width,3|background-color: red;|1px,left,2,true|display: none;,none,true,string|true,opacity: 0.5;,s,true"
    );
}

#[test]
fn documents_and_their_elements() {
    let out = run(
        "<title>Old</title><body><a id=k href='/path/x?y=1#z'>link</a><img id=m src=pic.png width=7></body>",
        &[
            THROWN,
            "[document.domain, thrown(() => { document.domain = 'example.test' }), thrown(() => { document.domain = 'other.test' })].join()",
            "document.title = '  New   title '; [document.title, document.querySelector('title').text].join()",
            "var k = document.getElementById('k'); [k.href, k.pathname, k.search, k.hash, k.host, k.origin, k.protocol].join()",
            "k.search = '?w=2'; k.hash = ''; k.getAttribute('href')",
            "var img = new Image(3, 4); [img instanceof HTMLImageElement, img.width, img.height, img.outerHTML, Image.prototype === HTMLImageElement.prototype].join()",
            "var m = document.getElementById('m'); [m.src, m.width, m.complete, m.naturalWidth, m.crossOrigin].join()",
            "var s = document.createElementNS('http://www.w3.org/2000/svg', 'svg:svg'); [s.namespaceURI, s.prefix, s.localName, s.tagName, s instanceof SVGSVGElement].join()",
            "var h = document.implementation.createHTMLDocument('T'); [h.title, h.body.localName, h.doctype.name, document.implementation === document.implementation].join()",
            "[document.fullscreenEnabled, document.fullscreenElement, document.fullscreen, typeof document.exitFullscreen().catch].join()",
            "var why = 'pending'; document.body.requestFullscreen().catch(e => { why = e.name });",
            "why",
            "[document.dir, document.scrollingElement.localName, document.createEvent('MouseEvents') instanceof MouseEvent, thrown(() => document.createEvent('Nope'))].join()",
            "var b = document.createElement('body'); document.body = b; [document.body === b, b.parentNode.localName].join()",
            "/^\\d\\d\\/\\d\\d\\/\\d{4} \\d\\d:\\d\\d:\\d\\d$/.test(document.lastModified)",
            "var c = document.createElement('canvas'); [c.width, c.height, c.getContext('2d')].join()",
            "var adopted = document.implementation.createHTMLDocument().adoptNode(document.querySelector('title')); [adopted.ownerDocument !== document, adopted.isConnected].join()",
        ],
    );
    assert_eq!(
        out,
        "undefined|www.example.test,none,SecurityError|New title,  New   title |https://www.example.test/path/x?y=1#z,/path/x,?y=1,#z,www.example.test,https://www.example.test,https:|https://www.example.test/path/x?w=2|true,3,4,<img width=\"3\" height=\"4\">,true|https://www.example.test/pic.png,7,true,0,|http://www.w3.org/2000/svg,svg,svg,svg:svg,true|T,body,html,true|false,,false,function|[object Promise]|TypeError|,body,true,NotSupportedError|true,html|true|300,150,|true,false"
    );
}

#[test]
fn geometry_without_a_renderer_is_empty() {
    let out = run(
        TREE,
        &[
            "var r = document.getElementById('a').getBoundingClientRect(); [r instanceof DOMRect, r.x, r.width, r.bottom, document.getElementById('a').getClientRects().length].join()",
            "var d = new DOMRect(1, 2, -3, 4); [d.left, d.right, d.top, d.bottom, JSON.stringify(d.toJSON())].join()",
            "d.width = 5; [d.right, DOMRect.fromRect({x: 1, width: 2}).right, DOMRectReadOnly.fromRect().width, new DOMRectReadOnly(1) instanceof DOMRect].join()",
            "var a = document.getElementById('a'); [a.offsetWidth, a.clientHeight, a.scrollTop, a.offsetParent, a.checkVisibility()].join()",
        ],
    );
    assert_eq!(
        out,
        "true,0,0,0,0|-2,1,2,6,{\"x\":1,\"y\":2,\"width\":-3,\"height\":4,\"top\":2,\"right\":1,\"bottom\":6,\"left\":-2}|6,3,0,false|0,0,0,,false"
    );
}

#[test]
fn events_of_every_kind_from_script() {
    let out = run(
        TREE,
        &[
            "var m = new MouseEvent('click', {bubbles: true, clientX: 5, clientY: 6, button: 2, buttons: 2, ctrlKey: true, relatedTarget: document.body}); [m.type, m.bubbles, m.clientX, m.pageY, m.x, m.button, m.buttons, m.ctrlKey, m.getModifierState('Control'), m.relatedTarget === document.body, m.which, m instanceof UIEvent, m.view].join()",
            "var k = new KeyboardEvent('keydown', {key: 'k', code: 'KeyK', keyCode: 75, shiftKey: true, repeat: true}); [k.key, k.code, k.keyCode, k.which, k.shiftKey, k.repeat, k.location, KeyboardEvent.DOM_KEY_LOCATION_NUMPAD].join()",
            "var w = new WheelEvent('wheel', {deltaY: -3, deltaMode: WheelEvent.DOM_DELTA_LINE}); [w.deltaY, w.deltaMode, w.deltaX, w instanceof MouseEvent].join()",
            "var p = new PointerEvent('pointerdown', {pointerId: 7, pointerType: 'pen', isPrimary: true, pressure: 0.5}); [p.pointerId, p.pointerType, p.isPrimary, p.pressure, p.width, p.getCoalescedEvents().length].join()",
            "var c = new CustomEvent('ping', {detail: {n: 1}}); var got; document.addEventListener('ping', e => { got = e.detail.n }); document.dispatchEvent(c); [got, c.isTrusted, new CustomEvent('x').detail].join()",
            "var old = document.createEvent('MouseEvent'); old.initMouseEvent('mousedown', true, true, window, 1, 0, 0, 9, 8, false, false, true, false, 1, null); [old.type, old.bubbles, old.clientX, old.shiftKey, old.button, old.view === window, old.detail].join()",
            "var f = new FocusEvent('focus', {relatedTarget: document.body}); var ui = new UIEvent('x', {detail: 3, view: window}); [f.relatedTarget === document.body, ui.detail, ui.view === window, new InputEvent('input', {data: 'a', inputType: 'insertText'}).data, new TransitionEvent('transitionend', {propertyName: 'opacity'}).propertyName, new AnimationEvent('animationend', {animationName: 'spin'}).animationName, new CompositionEvent('compositionend').data].join()",
            "(function () { try { new MouseEvent('x', 5) } catch (e) { return e.name } })()",
            "var q = new PointerEvent('pointermove', {coalescedEvents: [p]}); [q.getCoalescedEvents()[0] === p, q.getPredictedEvents().length].join()",
            "function thrown(f) { try { f(); return 'none' } catch (e) { return e.name } } [thrown(() => new MouseEvent('x', {clientX: NaN})), thrown(() => new PointerEvent('x', {width: Infinity})), new MouseEvent('x', {buttons: 65537}).buttons, new KeyboardEvent('k', {key: null}).key, new InputEvent('i', {data: null}).data, DOMRect.fromRect({x: NaN}).x].join()",
            "var heard = 0; var s = document.createEvent('MouseEvents'); s.stopPropagation(); s.initMouseEvent('poke', true, true, window, 0, 0, 0, 0, 0, false, false, false, false, 0, null); document.addEventListener('poke', () => heard++); document.dispatchEvent(s); var u = document.createEvent('UIEvents'); u.stopImmediatePropagation(); u.initUIEvent('poke', true, true, window, 1); document.dispatchEvent(u); var ce = document.createEvent('CustomEvent'); ce.stopPropagation(); ce.initCustomEvent('poke', true, true, 1); document.dispatchEvent(ce); heard",
        ],
    );
    assert_eq!(
        out,
        "click,true,5,6,5,2,2,true,true,true,3,true,|k,KeyK,75,75,true,true,0,3|-3,1,0,true|7,pen,true,0.5,1,0|1,false,|mousedown,true,9,true,1,true,1|true,3,true,a,opacity,spin,|TypeError|true,0|TypeError,TypeError,1,null,,NaN|3"
    );
}

#[test]
fn abort_signals_remove_listeners() {
    let out = run(
        "",
        &[
            "var ctl = new AbortController(), n = 0, aborted = 0; ctl.signal.onabort = () => aborted++; document.addEventListener('x', () => n++, {signal: ctl.signal}); document.dispatchEvent(new Event('x'));",
            "ctl.abort(); ctl.abort(); document.dispatchEvent(new Event('x')); [n, aborted, ctl.signal.aborted, ctl.signal.reason.name, ctl.signal === ctl.signal].join()",
            "var s = AbortSignal.abort('why'); var m = 0; document.addEventListener('y', () => m++, {signal: s}); document.dispatchEvent(new Event('y')); [m, s.reason, (function () { try { s.throwIfAborted() } catch (e) { return e } })()].join()",
        ],
    );
    assert_eq!(out, "true|1,1,true,AbortError,true|0,why,why");
}

/// Everything a probe recorded with `log`, after the person's input.
fn after_input(html: &str, setup: &str, input: Vec<ToEngine>) -> String {
    let mut p = page(html);
    eval(
        &mut p,
        &format!(
            "window.seen = []; function log(e) {{ seen.push(e.type + ':' + (e.currentTarget.id || e.currentTarget.nodeName)) }} {setup}"
        ),
    );
    let realm = p.top_realm();
    for msg in input {
        ircord_web::input::queue(p.host(), realm, msg);
    }
    p.run_until_idle(Duration::from_secs(5));
    eval(&mut p, "seen.join(' ')")
}

fn pointer(kind: PointerKind, buttons: u8) -> ToEngine {
    ToEngine::Pointer(Pointer {
        kind,
        x: 12.0,
        y: 34.0,
        button: 0,
        buttons,
        modifiers: CONTROL,
    })
}

#[test]
fn a_press_and_release_fire_pointer_mouse_and_click_events() {
    // A focusable body, so the press moves the focus there: its place
    // between `mousedown` and `pointerup` is checked too.
    let out = after_input(
        "<body tabindex=-1><button id=b>play</button></body>",
        "for (const t of ['pointerover', 'pointerenter', 'mouseover', 'pointerdown', 'mousedown', 'focus', 'pointerup', 'mouseup', 'click']) document.body.addEventListener(t, e => seen.push(e.type + ':' + e.target.nodeName + (e.type == 'focus' ? '=' + document.activeElement.nodeName : '')), true);
         document.body.addEventListener('click', e => seen.push([e.constructor.name, e.isTrusted, e.clientX, e.clientY, e.ctrlKey, e.button, e.detail].join()));",
        vec![pointer(PointerKind::Down, 1), pointer(PointerKind::Up, 0)],
    );
    // Without a renderer everything is "under" the body.
    assert_eq!(
        out,
        "pointerover:BODY pointerenter:BODY mouseover:BODY pointerdown:BODY mousedown:BODY focus:BODY=BODY pointerup:BODY mouseup:BODY click:BODY PointerEvent,true,12,34,true,0,1"
    );
}

#[test]
fn canceling_pointerdown_holds_back_the_mouse_events_until_release() {
    let out = after_input(
        "",
        "document.addEventListener('pointerdown', e => { log(e); e.preventDefault() });
         for (const t of ['mousedown', 'mousemove', 'pointermove', 'pointerup', 'mouseup', 'click']) document.addEventListener(t, log);",
        vec![
            pointer(PointerKind::Down, 1),
            pointer(PointerKind::Move, 1),
            pointer(PointerKind::Up, 0),
            pointer(PointerKind::Move, 0),
        ],
    );
    // The click still comes; after the release the mouse events are back.
    assert_eq!(
        out,
        "pointerdown:#document pointermove:#document pointerup:#document click:#document pointermove:#document mousemove:#document"
    );
}

#[test]
fn canceling_other_pointer_events_holds_nothing_back() {
    let out = after_input(
        "",
        "for (const t of ['pointermove', 'pointerup']) document.addEventListener(t, e => { log(e); e.preventDefault() });
         for (const t of ['mousemove', 'mouseup']) document.addEventListener(t, log);",
        vec![
            pointer(PointerKind::Down, 1),
            pointer(PointerKind::Move, 1),
            pointer(PointerKind::Up, 0),
        ],
    );
    assert_eq!(
        out,
        "pointermove:#document mousemove:#document pointerup:#document mouseup:#document"
    );
}

/// A renderer that finds `#left` left of x = 100 and `#right` past it.
struct Halves;

impl ircord_web::render::Renderer for Halves {
    fn set_viewport(&mut self, _viewport: ircord_web::render::Viewport) {}
    fn update(
        &mut self,
        _dom: &ircord_web::dom::Dom,
        _document: ircord_web::dom::NodeId,
        _mutations: &[ircord_web::dom::Mutation],
    ) {
    }
    fn paint(&mut self, _dom: &ircord_web::dom::Dom) -> Option<ircord_web::render::Picture> {
        None
    }
    fn hit_test(
        &self,
        dom: &ircord_web::dom::Dom,
        x: f32,
        _y: f32,
    ) -> Option<ircord_web::dom::NodeId> {
        let doc = (0..)
            .map(ircord_web::dom::NodeId)
            .take(dom.len())
            .find(|n| dom.get_element_by_id(*n, "left").is_some())?;
        dom.get_element_by_id(doc, if x < 100.0 { "left" } else { "right" })
    }
    fn border_box(
        &self,
        _dom: &ircord_web::dom::Dom,
        _node: ircord_web::dom::NodeId,
    ) -> Option<ircord_web::render::Rect> {
        None
    }
}

fn press(kind: PointerKind, x: f32, button: u8, buttons: u8) -> ToEngine {
    ToEngine::Pointer(Pointer {
        kind,
        x,
        y: 5.0,
        button,
        buttons,
        modifiers: 0,
    })
}

/// Like [`after_input`], with [`Halves`] as the renderer; also what the
/// engine asked of the app.
fn after_input_on_halves(html: &str, setup: &str, input: Vec<ToEngine>) -> (String, Vec<String>) {
    let mut p = Page::new(Config {
        allow: Box::new(|_| true),
        renderer: Box::new(Halves),
        ..Config::default()
    })
    .expect("a page");
    p.load_html(
        Url::parse("https://www.example.test/embed/x").unwrap(),
        html,
    );
    p.run_until_idle(Duration::from_secs(5));
    eval(
        &mut p,
        &format!(
            "window.seen = []; function log(e) {{ seen.push(e.type + ':' + (e.currentTarget.id || e.currentTarget.nodeName) + ':' + (e.target.id || e.target.nodeName)) }} {setup}"
        ),
    );
    let realm = p.top_realm();
    for msg in input {
        ircord_web::input::queue(p.host(), realm, msg);
    }
    p.run_until_idle(Duration::from_secs(5));
    let opened = p
        .take_outbox()
        .into_iter()
        .filter_map(|m| match m {
            ircord_web::protocol::FromEngine::Open(u) => Some(u),
            _ => None,
        })
        .collect();
    (eval(&mut p, "seen.join(' ')"), opened)
}

#[test]
fn a_click_needs_a_press_and_lands_where_press_and_release_meet() {
    let html = "<body><div id=row><span id=left>a</span><span id=right>b</span></div></body>";
    let setup = "document.addEventListener('click', log); document.addEventListener('auxclick', log); document.addEventListener('dblclick', log);";
    // Pressed on the left, released on the right: the row is clicked.
    let (out, _) = after_input_on_halves(
        html,
        setup,
        vec![
            press(PointerKind::Down, 10.0, 0, 1),
            press(PointerKind::Up, 150.0, 0, 0),
        ],
    );
    assert_eq!(out, "click:#document:row");
    // A release with no press of that button (a drag in from outside)
    // clicks nothing.
    let (out, _) = after_input_on_halves(html, setup, vec![press(PointerKind::Up, 10.0, 0, 0)]);
    assert_eq!(out, "");
    // Two quick presses in one place: two clicks, then a double click;
    // the middle button makes an auxclick.
    let (out, _) = after_input_on_halves(
        html,
        &format!("{setup} document.addEventListener('click', e => seen.push(e.detail));"),
        vec![
            press(PointerKind::Down, 10.0, 0, 1),
            press(PointerKind::Up, 10.0, 0, 0),
            press(PointerKind::Down, 10.0, 0, 1),
            press(PointerKind::Up, 10.0, 0, 0),
            press(PointerKind::Down, 150.0, 1, 4),
            press(PointerKind::Up, 150.0, 1, 0),
        ],
    );
    assert_eq!(
        out,
        "click:#document:left 1 click:#document:left 2 dblclick:#document:left auxclick:#document:right"
    );
}

#[test]
fn the_persons_click_on_a_link_opens_it_and_scripts_cannot() {
    let html = "<body><a id=left href='/watch?v=abc'><b>title</b></a><a id=right href='javascript:void 0'>x</a><a id=other href='https://elsewhere.test/'>o</a></body>";
    let (_, opened) = after_input_on_halves(
        html,
        "document.getElementById('other').click();",
        vec![
            press(PointerKind::Down, 10.0, 0, 1),
            press(PointerKind::Up, 10.0, 0, 0),
            press(PointerKind::Down, 150.0, 0, 1),
            press(PointerKind::Up, 150.0, 0, 0),
        ],
    );
    assert_eq!(opened, ["https://www.example.test/watch?v=abc"]);
    // A listener that cancels the click keeps the link closed.
    let (_, opened) = after_input_on_halves(
        html,
        "document.addEventListener('click', e => e.preventDefault());",
        vec![
            press(PointerKind::Down, 10.0, 0, 1),
            press(PointerKind::Up, 10.0, 0, 0),
        ],
    );
    assert!(opened.is_empty());
}

#[test]
fn enter_and_space_click_the_focused_control() {
    let key = |down: bool, key: &str, code: &str| {
        ToEngine::Key(Key {
            down,
            modifiers: 0,
            repeat: false,
            key: key.into(),
            code: code.into(),
        })
    };
    let (out, opened) = after_input_on_halves(
        "<body><button id=left>b</button><a id=right href='/x'>a</a></body>",
        "document.addEventListener('click', e => seen.push('click:' + e.target.id + ':' + e.isTrusted + ':' + e.detail)); document.getElementById('left').focus();
         document.addEventListener('keydown', e => { if (e.key == 'Tab') { e.preventDefault(); document.getElementById('right').focus() } });",
        vec![
            key(true, "Enter", "Enter"),
            key(false, "Enter", "Enter"),
            key(true, " ", "Space"),
            key(false, " ", "Space"),
            key(true, "Tab", "Tab"),
            key(true, "Enter", "NumpadEnter"),
        ],
    );
    assert_eq!(
        out,
        "click:left:true:0 click:left:true:0 click:right:true:0"
    );
    assert_eq!(opened, ["https://www.example.test/x"]);
}

#[test]
fn keys_go_to_the_focused_element_with_legacy_codes() {
    let key = |down: bool, key: &str, code: &str| {
        ToEngine::Key(Key {
            down,
            modifiers: 0,
            repeat: false,
            key: key.into(),
            code: code.into(),
        })
    };
    let out = after_input(
        "<body><div id=player tabindex=-1></div></body>",
        "document.getElementById('player').focus(); for (const t of ['keydown', 'keypress', 'keyup']) document.addEventListener(t, e => seen.push([e.type, e.target.id, e.key, e.code, e.keyCode, e.charCode, e.isTrusted, document.activeElement.id].join()));",
        vec![
            key(true, "k", "KeyK"),
            key(false, "k", "KeyK"),
            key(true, "ArrowLeft", "ArrowLeft"),
        ],
    );
    assert_eq!(
        out,
        "keydown,player,k,KeyK,75,0,true,player keypress,player,k,KeyK,107,107,true,player keyup,player,k,KeyK,75,0,true,player keydown,player,ArrowLeft,ArrowLeft,37,0,true,player"
    );
}

#[test]
fn the_wheel_and_focus_changes() {
    let out = after_input(
        "<body><input id=i><span id=s>x</span></body>",
        "document.addEventListener('wheel', e => seen.push([e.constructor.name, e.deltaY, e.deltaMode, e.clientX].join()));
         var i = document.getElementById('i'); i.addEventListener('focus', log); i.addEventListener('blur', e => seen.push('blur:' + (e.relatedTarget && e.relatedTarget.id)));
         i.focus(); seen.push(document.activeElement.id); document.getElementById('s').focus(); seen.push(document.activeElement.id); i.blur(); seen.push(document.activeElement.localName);",
        vec![ToEngine::Wheel(Wheel {
            x: 1.0,
            y: 2.0,
            dx: 0.0,
            dy: 120.0,
            modifiers: 0,
        })],
    );
    assert_eq!(out, "focus:i i i blur:null body WheelEvent,120,0,1");
}

#[test]
fn inline_styles_keep_only_what_parses() {
    let mut p = page(TREE);
    let out = [
        THROWN,
        "var s = document.getElementById('a').style; s.width = 'banana'; s.top = '1px;color:red'; s.setProperty('color', 'red !important'); s.cssText",
        "s['background-color'] = '#f00'; s.setProperty('Z-INDEX', '2.5'); [s.backgroundColor, s['background-color'], s.zIndex].join()",
        "s.margin = '0 auto'; [s.marginLeft, s.marginTop, s.margin, s.length].join()",
        "s.marginLeft = '3px'; [s.margin, s.cssText].join('/')",
        "[s[0], s[6], s.item(6), s.length].join()",
        "s.width = '2px'; s.width = null; s.setProperty('frobnicate', '1'); s.cssText",
        "s.transform = 'rotate(1deg)'; s.webkitTransform",
        "var d = document.createElement('div'); d.innerHTML = '<b>x</b>'; d.innerHTML = null; var i = document.createElement('input'); i.value = null; [d.innerHTML, i.value, d.childNodes.length].join()",
    ]
    .iter()
    .map(|probe| eval(&mut p, probe))
    .collect::<Vec<_>>()
    .join("|");
    assert_eq!(
        out,
        "undefined||rgb(255, 0, 0),rgb(255, 0, 0),|auto,0px,0px auto,5|0px auto 0px 3px/background-color: rgb(255, 0, 0); margin: 0px auto 0px 3px;|background-color,,,5|background-color: rgb(255, 0, 0); margin: 0px auto 0px 3px;|rotate(1deg)|,,0"
    );
    let d = p.diagnostics();
    assert_eq!(d.unimplemented.get("CSS value check: transform"), Some(&1));
    assert_eq!(
        d.unimplemented
            .get("CSSStyleDeclaration property frobnicate"),
        Some(&1)
    );
}

#[test]
fn pictures_and_fullscreen_fail_as_browsers_report_it() {
    let mut p = page(TREE);
    eval(
        &mut p,
        "window.log = []; var img = new Image(); img.onerror = e => log.push('error:' + e.isTrusted); img.src = 'https://www.example.test/p.png';
         document.body.addEventListener('fullscreenerror', e => log.push('fs:' + [e.isTrusted, e.composed, e.bubbles].join(':')));
         document.getElementById('a').requestFullscreen().catch(() => log.push('rejected')); log.push('sync')",
    );
    p.run_until_idle(Duration::from_secs(5));
    let out = [
        "log.join()",
        "var l = document.createElement('link').relList, r = document.createElement('a').relList; [l.supports('preload'), l.supports('stylesheet'), r.supports('noopener'), r.supports('noreferrer'), r.supports('opener')].join()",
    ]
    .iter()
    .map(|probe| eval(&mut p, probe))
    .collect::<Vec<_>>()
    .join("|");
    assert_eq!(
        out,
        "sync,rejected,error:true,fs:true:true:true|false,false,true,true,false"
    );
    assert_eq!(
        p.diagnostics().unimplemented.get("HTMLImageElement load"),
        Some(&1)
    );
}

#[test]
fn named_and_indexed_properties_follow_webidl() {
    let out = run(
        r#"<div id=a class="x y" data-0=z hidden></div><ul><li>1</li></ul>"#,
        &[
            THROWN,
            "var a = document.getElementById('a'); [a.attributes.CLASS, 'CLASS' in a.attributes, a.attributes.class.value].join()",
            "[a.dataset[0], Object.keys(a.dataset).join(), '0' in a.dataset].join()",
            "a.dataset[1] = 'q'; delete a.dataset[0]; [a.getAttribute('data-1'), a.hasAttribute('data-0')].join()",
            "var c = document.getElementsByTagName('li'); c[9] = 1; [c[9], thrown(() => { 'use strict'; c[9] = 1 }), thrown(() => Object.defineProperty(c, 0, { value: 1 })), c[0].nodeName].join()",
            "thrown(() => Object.getOwnPropertyDescriptor(HTMLElement.prototype, 'style').set.call({}, 'x'))",
            "var h = a.getAttributeNode('hidden'); a.hidden = false; h.value = 'x'; [h.ownerElement, a.hasAttribute('hidden'), h.value].join()",
            "a.dataset.k = '1'; var k = a.getAttributeNode('data-k'); delete a.dataset.k; k.value = '2'; [k.ownerElement, a.hasAttribute('data-k')].join()",
        ],
    );
    assert_eq!(
        out,
        "undefined|,false,x y|z,0,true|q,false|,TypeError,TypeError,LI|TypeError|,false,x|,false"
    );
}

/// A renderer that gives every element the same box.
struct Boxes;

impl ircord_web::render::Renderer for Boxes {
    fn set_viewport(&mut self, _viewport: ircord_web::render::Viewport) {}
    fn update(
        &mut self,
        _dom: &ircord_web::dom::Dom,
        _document: ircord_web::dom::NodeId,
        _mutations: &[ircord_web::dom::Mutation],
    ) {
    }
    fn paint(&mut self, _dom: &ircord_web::dom::Dom) -> Option<ircord_web::render::Picture> {
        None
    }
    fn hit_test(
        &self,
        _dom: &ircord_web::dom::Dom,
        _x: f32,
        _y: f32,
    ) -> Option<ircord_web::dom::NodeId> {
        None
    }
    fn border_box(
        &self,
        _dom: &ircord_web::dom::Dom,
        _node: ircord_web::dom::NodeId,
    ) -> Option<ircord_web::render::Rect> {
        Some(ircord_web::render::Rect {
            x: 1.0,
            y: 2.0,
            width: 30.0,
            height: 40.0,
        })
    }
}

#[test]
fn rect_lists_hand_out_one_rect_per_index() {
    let mut p = Page::new(Config {
        allow: Box::new(|_| true),
        renderer: Box::new(Boxes),
        ..Config::default()
    })
    .expect("a page");
    p.load_html(Url::parse("https://www.example.test/").unwrap(), TREE);
    p.run_until_idle(Duration::from_secs(5));
    let out = eval(
        &mut p,
        "var l = document.getElementById('a').getClientRects(); l[0].x = 9; [l.length, l[0] === l.item(0), l[0].x, l[0].bottom, l[1], document.body.getBoundingClientRect().right].join()",
    );
    assert_eq!(out, "1,true,9,42,,31");
}

#[test]
fn names_and_serialization_follow_the_current_dom() {
    let out = run(
        TREE,
        &[
            THROWN,
            "[thrown(() => document.createElementNS('urn:x', 'a:1b')), thrown(() => document.createElement('x·y')), document.createElement('x·y').localName, thrown(() => document.createElement('1x')), thrown(() => document.implementation.createDocumentType('a b', '', ''))].join()",
            "var e = document.createElement('i'); e.setAttributeNS('urn:x', 'p:a', '1'); e.appendChild(document.createElementNS('urn:x', 'q:w')); e.outerHTML",
            "[typeof window.onfocusin, 'onfocusout' in document.body, Object.getOwnPropertyNames(HTMLScriptElement.prototype).includes('nonce'), 'nonce' in document.createElement('script')].join()",
        ],
    );
    assert_eq!(
        out,
        "undefined|InvalidCharacterError,none,x·y,InvalidCharacterError,InvalidCharacterError|<i p:a=\"1\"><q:w></q:w></i>|undefined,false,false,true"
    );
}

#[test]
fn webidl_details_page_script_can_see() {
    let out = run(
        TREE,
        &[
            THROWN,
            "'use strict'; document.fullscreen = true; [document.fullscreen, Object.getPrototypeOf(Element.prototype[Symbol.unscopables]), Object.keys(Element.prototype[Symbol.unscopables]).sort().join(' '), Document.prototype[Symbol.unscopables].fullscreen].join()",
            "var a = document.getElementById('a'); with (a) { [typeof append, typeof id] }",
            "var before = Image.prototype; Image.prototype = {}; [Image.prototype === before, Image.prototype === HTMLImageElement.prototype].join()",
            "var real = DOMException; window.DOMException = function () { return { name: 'fake' } }; var n = thrown(() => document.querySelector('[')); window.DOMException = real; n",
        ],
    );
    assert_eq!(
        out,
        "undefined|false,,after append before prepend remove replaceChildren replaceWith slot,true|undefined,string|true,true|SyntaxError"
    );
}

#[test]
fn element_details_players_reach() {
    let mut p = page(TREE);
    let out = [
        THROWN,
        "var c = document.createElement('canvas'); c.setAttribute('width', '3000000000'); var w1 = c.width; c.height = 4294967295; [w1, c.height, c.getAttribute('height'), c.getContext('2d')].join()",
        "var l = document.createElement('a'); l.href = 'https://h.test:1/p'; l.port = '8080abc'; var p1 = l.port; l.port = '99999'; [p1, l.port, (l.host = 'x.test:9', l.href)].join()",
        "[document.elementFromPoint(5, 5) === document.documentElement, document.elementFromPoint(-1, 5), document.elementsFromPoint(1, 1).length].join()",
        "var b = document.body; [thrown(() => b.setPointerCapture(12345)), thrown(() => b.setPointerCapture(1)), b.hasPointerCapture(1), thrown(() => b.releasePointerCapture(7))].join()",
        "[document.documentElement.lookupNamespaceURI(null), document.getElementById('s').lookupNamespaceURI(null), document.getElementById('s').isDefaultNamespace('http://www.w3.org/2000/svg'), document.body.lookupPrefix('http://www.w3.org/1999/xhtml')].join()",
        "var st = document.createElement('style'); st.innerHTML = 'a > b { color: red }'; [st.innerHTML, st.childNodes.length].join()",
        "var t = document.createElement('template'); var f = t.content; thrown(() => f.appendChild(t))",
        "var u = document.getElementById('l'); [u.children.item.id, typeof u.children.item, document.getElementById('a').dataset.toString === Object.prototype.toString].join()",
        "var x = document.createElement('input'); x.type = 'checkbox'; var v1 = x.value; var h = document.createElement('input'); h.type = 'hidden'; h.value = 'q'; [v1, h.getAttribute('value'), document.createElement('div').tabIndex, document.createElement('a').tabIndex, document.createElement('button').tabIndex].join()",
        "var o = document.createElement('div'); o.innerHTML = 'a<b>x</b>c'; o.querySelector('b').outerText = 'y'; [o.childNodes.length, o.textContent].join()",
    ]
    .iter()
    .map(|probe| eval(&mut p, probe))
    .collect::<Vec<_>>()
    .join("|");
    assert_eq!(
        out,
        "undefined|300,150,150,|8080,8080,https://x.test:9/p|true,,1|NotFoundError,none,false,NotFoundError|http://www.w3.org/1999/xhtml,http://www.w3.org/2000/svg,true,|a > b { color: red },1|HierarchyRequestError|,function,true|on,q,-1,0,0|1,ayc"
    );
    let d = p.diagnostics();
    assert_eq!(
        d.unimplemented.get("HTMLCanvasElement.getContext 2d"),
        Some(&1)
    );
}

#[test]
fn hostile_shapes_do_not_take_the_engine_down() {
    let out = run(
        TREE,
        &[
            THROWN,
            "var t = document.createElement('template'), t2 = document.createElement('template'); t.content.appendChild(t2); [thrown(() => t2.content.appendChild(t)), thrown(() => t2.content.appendChild(t2))].join()",
            "var at = document.createElement('div'), root = at; at.textContent = 'deep'; for (let i = 0; i < 100000; i++) { const d = document.createElement('div'); d.appendChild(root); root = d } var copy = root.cloneNode(true); [copy.isEqualNode(root), root.outerHTML.length > 500000, root.innerText, root.querySelectorAll('div').length, at.matches('div div div')].join()",
            "[thrown(() => document.querySelector(':not('.repeat(10000) + 'a' + ')'.repeat(10000))), thrown(() => document.querySelector(':is('.repeat(10000) + 'a' + ')'.repeat(10000))), thrown(() => document.querySelector('li:nth-child(99999999999999999999n+1)'))].join()",
        ],
    );
    assert_eq!(
        out,
        "undefined|HierarchyRequestError,HierarchyRequestError|true,true,deep,100000,true|SyntaxError,none,none"
    );
}

#[test]
fn focus_and_abort_signals_after_the_fact() {
    let out = run(
        TREE,
        &[
            "var i = document.getElementById('i'); i.focus(); var was = document.activeElement.id; i.remove(); [was, document.activeElement === document.body].join()",
            "var ctl = new AbortController(), n = 0, f = () => n++; document.addEventListener('z', f, {signal: ctl.signal}); document.addEventListener('z', f, {signal: ctl.signal}); document.dispatchEvent(new Event('z')); ctl.abort(); document.dispatchEvent(new Event('z')); document.addEventListener('z', f); document.dispatchEvent(new Event('z')); n",
            "var c2 = new AbortController(), m = 0, g = () => m++; document.addEventListener('w', g); document.addEventListener('w', g, {signal: c2.signal}); c2.abort(); document.dispatchEvent(new Event('w')); m",
        ],
    );
    // A duplicate add registers nothing, so its signal has nothing to
    // remove: aborting takes away only the registration it made.
    assert_eq!(out, "i,true|2|1");
}
