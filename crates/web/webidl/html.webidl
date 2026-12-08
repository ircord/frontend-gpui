// HTML Standard (https://html.spec.whatwg.org/), the members the player uses.

typedef EventHandlerNonNull? EventHandler;
callback EventHandlerNonNull = any (Event event);

[Exposed=Window]
interface HTMLElement : Element {
  [CEReactions] attribute DOMString title;
  [CEReactions] attribute DOMString lang;
  [CEReactions] attribute DOMString dir;
  [CEReactions] attribute boolean hidden;
  undefined click();
  [CEReactions] attribute DOMString innerText;
};

interface mixin GlobalEventHandlers {
  attribute EventHandler onabort;
  attribute EventHandler onblur;
  attribute EventHandler onclick;
  attribute EventHandler onerror;
  attribute EventHandler onfocus;
  attribute EventHandler onkeydown;
  attribute EventHandler onkeyup;
  attribute EventHandler onload;
  attribute EventHandler onmousedown;
  attribute EventHandler onmousemove;
  attribute EventHandler onmouseup;
  attribute EventHandler onresize;
  attribute EventHandler onscroll;
};
HTMLElement includes GlobalEventHandlers;
Window includes GlobalEventHandlers;

[Exposed=Window] interface HTMLHtmlElement : HTMLElement {};
[Exposed=Window] interface HTMLHeadElement : HTMLElement {};
[Exposed=Window] interface HTMLBodyElement : HTMLElement {};
[Exposed=Window] interface HTMLDivElement : HTMLElement {};
[Exposed=Window] interface HTMLSpanElement : HTMLElement {};
[Exposed=Window] interface HTMLUnknownElement : HTMLElement {};

[Exposed=Window]
interface HTMLScriptElement : HTMLElement {
  [CEReactions] attribute USVString src;
  [CEReactions] attribute DOMString type;
  [CEReactions] attribute boolean noModule;
  [CEReactions] attribute boolean async;
  [CEReactions] attribute boolean defer;
  [CEReactions] attribute DOMString? crossOrigin;
  [CEReactions] attribute DOMString text;
  [CEReactions] attribute DOMString integrity;
  [CEReactions] attribute DOMString referrerPolicy;
  [CEReactions] attribute DOMString nonce;
};

[Exposed=Window]
interface HTMLIFrameElement : HTMLElement {
  [CEReactions] attribute USVString src;
  [CEReactions] attribute DOMString name;
  [CEReactions] attribute DOMString allow;
  [CEReactions] attribute DOMString width;
  [CEReactions] attribute DOMString height;
  readonly attribute Document? contentDocument;
  readonly attribute WindowProxy? contentWindow;
};
