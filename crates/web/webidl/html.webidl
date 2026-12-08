// HTML Standard (https://html.spec.whatwg.org/), the members the player uses.

typedef EventHandlerNonNull? EventHandler;
callback EventHandlerNonNull = any (Event event);

[Exposed=Window]
interface HTMLElement : Element {
  [CEReactions] attribute DOMString title;
  [CEReactions] attribute DOMString lang;
  [CEReactions] attribute boolean translate;
  [CEReactions] attribute DOMString dir;
  [CEReactions] attribute boolean hidden;
  [CEReactions] attribute boolean inert;
  undefined click();
  [CEReactions] attribute DOMString accessKey;
  [CEReactions] attribute boolean draggable;
  [CEReactions] attribute boolean spellcheck;
  [CEReactions] attribute DOMString autocapitalize;
  [CEReactions] attribute [LegacyNullToEmptyString] DOMString innerText;
  [CEReactions] attribute [LegacyNullToEmptyString] DOMString outerText;
  [CEReactions] attribute DOMString? popover;
};

// HTML's ElementContentEditable: nothing in this engine is editable.
partial interface HTMLElement {
  [CEReactions] attribute DOMString contentEditable;
  [CEReactions] attribute DOMString enterKeyHint;
  readonly attribute boolean isContentEditable;
  [CEReactions] attribute DOMString inputMode;
};

// CSSOM View's additions to HTMLElement, from the renderer's boxes.
partial interface HTMLElement {
  readonly attribute Element? offsetParent;
  readonly attribute long offsetTop;
  readonly attribute long offsetLeft;
  readonly attribute long offsetWidth;
  readonly attribute long offsetHeight;
};

interface mixin HTMLOrSVGElement {
  [SameObject] readonly attribute DOMStringMap dataset;
  attribute DOMString nonce;
  [CEReactions] attribute boolean autofocus;
  [CEReactions] attribute long tabIndex;
  undefined focus(optional any options = {});
  undefined blur();
};
HTMLElement includes HTMLOrSVGElement;
SVGElement includes HTMLOrSVGElement;

interface mixin ElementCSSInlineStyle {
  [SameObject, PutForwards=cssText] readonly attribute CSSStyleDeclaration style;
};
HTMLElement includes ElementCSSInlineStyle;
SVGElement includes ElementCSSInlineStyle;

[Exposed=Window, LegacyOverrideBuiltIns]
interface DOMStringMap {
  getter DOMString (DOMString name);
  [CEReactions] setter undefined (DOMString name, DOMString value);
  [CEReactions] deleter undefined (DOMString name);
};

interface mixin GlobalEventHandlers {
  attribute EventHandler onabort;
  attribute EventHandler onauxclick;
  attribute EventHandler onbeforeinput;
  attribute EventHandler onbeforematch;
  attribute EventHandler onbeforetoggle;
  attribute EventHandler onblur;
  attribute EventHandler oncancel;
  attribute EventHandler oncanplay;
  attribute EventHandler oncanplaythrough;
  attribute EventHandler onchange;
  attribute EventHandler onclick;
  attribute EventHandler onclose;
  attribute EventHandler oncontextlost;
  attribute EventHandler oncontextmenu;
  attribute EventHandler oncontextrestored;
  attribute EventHandler oncopy;
  attribute EventHandler oncuechange;
  attribute EventHandler oncut;
  attribute EventHandler ondblclick;
  attribute EventHandler ondrag;
  attribute EventHandler ondragend;
  attribute EventHandler ondragenter;
  attribute EventHandler ondragleave;
  attribute EventHandler ondragover;
  attribute EventHandler ondragstart;
  attribute EventHandler ondrop;
  attribute EventHandler ondurationchange;
  attribute EventHandler onemptied;
  attribute EventHandler onended;
  attribute EventHandler onerror;
  attribute EventHandler onfocus;
  attribute EventHandler onformdata;
  attribute EventHandler oninput;
  attribute EventHandler oninvalid;
  attribute EventHandler onkeydown;
  attribute EventHandler onkeypress;
  attribute EventHandler onkeyup;
  attribute EventHandler onload;
  attribute EventHandler onloadeddata;
  attribute EventHandler onloadedmetadata;
  attribute EventHandler onloadstart;
  attribute EventHandler onmousedown;
  attribute EventHandler onmouseenter;
  attribute EventHandler onmouseleave;
  attribute EventHandler onmousemove;
  attribute EventHandler onmouseout;
  attribute EventHandler onmouseover;
  attribute EventHandler onmouseup;
  attribute EventHandler onpaste;
  attribute EventHandler onpause;
  attribute EventHandler onplay;
  attribute EventHandler onplaying;
  attribute EventHandler onprogress;
  attribute EventHandler onratechange;
  attribute EventHandler onreset;
  attribute EventHandler onresize;
  attribute EventHandler onscroll;
  attribute EventHandler onscrollend;
  attribute EventHandler onsecuritypolicyviolation;
  attribute EventHandler onseeked;
  attribute EventHandler onseeking;
  attribute EventHandler onselect;
  attribute EventHandler onslotchange;
  attribute EventHandler onstalled;
  attribute EventHandler onsubmit;
  attribute EventHandler onsuspend;
  attribute EventHandler ontimeupdate;
  attribute EventHandler ontoggle;
  attribute EventHandler onvolumechange;
  attribute EventHandler onwaiting;
  attribute EventHandler onwheel;
  attribute EventHandler onanimationstart;
  attribute EventHandler onanimationiteration;
  attribute EventHandler onanimationend;
  attribute EventHandler onanimationcancel;
  attribute EventHandler ontransitionrun;
  attribute EventHandler ontransitionstart;
  attribute EventHandler ontransitionend;
  attribute EventHandler ontransitioncancel;
  attribute EventHandler ongotpointercapture;
  attribute EventHandler onlostpointercapture;
  attribute EventHandler onpointerdown;
  attribute EventHandler onpointermove;
  attribute EventHandler onpointerrawupdate;
  attribute EventHandler onpointerup;
  attribute EventHandler onpointercancel;
  attribute EventHandler onpointerover;
  attribute EventHandler onpointerout;
  attribute EventHandler onpointerenter;
  attribute EventHandler onpointerleave;
  attribute EventHandler onselectstart;
  attribute EventHandler onselectionchange;
};
HTMLElement includes GlobalEventHandlers;
SVGElement includes GlobalEventHandlers;
Window includes GlobalEventHandlers;

[Exposed=Window] interface HTMLHtmlElement : HTMLElement {};
[Exposed=Window] interface HTMLHeadElement : HTMLElement {};
[Exposed=Window] interface HTMLBodyElement : HTMLElement {};
[Exposed=Window] interface HTMLDivElement : HTMLElement {};
[Exposed=Window] interface HTMLSpanElement : HTMLElement {};
[Exposed=Window] interface HTMLUnknownElement : HTMLElement {};
[Exposed=Window] interface HTMLParagraphElement : HTMLElement {};
[Exposed=Window] interface HTMLHeadingElement : HTMLElement {};
[Exposed=Window] interface HTMLPreElement : HTMLElement {};
[Exposed=Window] interface HTMLBRElement : HTMLElement {};
[Exposed=Window] interface HTMLHRElement : HTMLElement {};
[Exposed=Window] interface HTMLUListElement : HTMLElement {};
[Exposed=Window] interface HTMLOListElement : HTMLElement {};
[Exposed=Window] interface HTMLLIElement : HTMLElement {};
[Exposed=Window] interface HTMLDListElement : HTMLElement {};
[Exposed=Window] interface HTMLTableElement : HTMLElement {};
[Exposed=Window] interface HTMLTableSectionElement : HTMLElement {};
[Exposed=Window] interface HTMLTableRowElement : HTMLElement {};
[Exposed=Window] interface HTMLTableCellElement : HTMLElement {};
[Exposed=Window] interface HTMLFormElement : HTMLElement {};
[Exposed=Window] interface HTMLFieldSetElement : HTMLElement {};
[Exposed=Window] interface HTMLLegendElement : HTMLElement {};
[Exposed=Window] interface HTMLSelectElement : HTMLElement {};
[Exposed=Window] interface HTMLOptionElement : HTMLElement {};
[Exposed=Window] interface HTMLTextAreaElement : HTMLElement {};
[Exposed=Window] interface HTMLPictureElement : HTMLElement {};
[Exposed=Window] interface HTMLSourceElement : HTMLElement {};
[Exposed=Window] interface HTMLAreaElement : HTMLElement {};
[Exposed=Window] interface HTMLBaseElement : HTMLElement {};
[Exposed=Window] interface HTMLDataElement : HTMLElement {};
[Exposed=Window] interface HTMLDataListElement : HTMLElement {};
[Exposed=Window] interface HTMLDirectoryElement : HTMLElement {};
[Exposed=Window] interface HTMLEmbedElement : HTMLElement {};
[Exposed=Window] interface HTMLFontElement : HTMLElement {};
[Exposed=Window] interface HTMLFrameElement : HTMLElement {};
[Exposed=Window] interface HTMLFrameSetElement : HTMLElement {};
[Exposed=Window] interface HTMLMapElement : HTMLElement {};
[Exposed=Window] interface HTMLMeterElement : HTMLElement {};
[Exposed=Window] interface HTMLModElement : HTMLElement {};
[Exposed=Window] interface HTMLObjectElement : HTMLElement {};
[Exposed=Window] interface HTMLOptGroupElement : HTMLElement {};
[Exposed=Window] interface HTMLOutputElement : HTMLElement {};
[Exposed=Window] interface HTMLParamElement : HTMLElement {};
[Exposed=Window] interface HTMLProgressElement : HTMLElement {};
[Exposed=Window] interface HTMLQuoteElement : HTMLElement {};
[Exposed=Window] interface HTMLTableCaptionElement : HTMLElement {};
[Exposed=Window] interface HTMLTableColElement : HTMLElement {};
[Exposed=Window] interface HTMLTimeElement : HTMLElement {};
[Exposed=Window] interface HTMLDialogElement : HTMLElement {};
[Exposed=Window] interface HTMLDetailsElement : HTMLElement {};
[Exposed=Window] interface HTMLSlotElement : HTMLElement {};

[Exposed=Window]
interface HTMLAnchorElement : HTMLElement {
  [CEReactions] attribute DOMString target;
  [CEReactions] attribute DOMString download;
  [CEReactions] attribute USVString ping;
  [CEReactions] attribute DOMString rel;
  [SameObject, PutForwards=value] readonly attribute DOMTokenList relList;
  [CEReactions] attribute DOMString hreflang;
  [CEReactions] attribute DOMString type;
  [CEReactions] attribute DOMString text;
  [CEReactions] attribute DOMString referrerPolicy;
};
HTMLAnchorElement includes HTMLHyperlinkElementUtils;

interface mixin HTMLHyperlinkElementUtils {
  [CEReactions] stringifier attribute USVString href;
  readonly attribute USVString origin;
  [CEReactions] attribute USVString protocol;
  [CEReactions] attribute USVString username;
  [CEReactions] attribute USVString password;
  [CEReactions] attribute USVString host;
  [CEReactions] attribute USVString hostname;
  [CEReactions] attribute USVString port;
  [CEReactions] attribute USVString pathname;
  [CEReactions] attribute USVString search;
  [CEReactions] attribute USVString hash;
};

// `new Image()` makes one; the engine does not fetch pictures (nothing is
// drawn yet), so `complete` is true at once and no load event comes.
[Exposed=Window, LegacyFactoryFunction=Image(optional unsigned long width, optional unsigned long height)]
interface HTMLImageElement : HTMLElement {
  [CEReactions] attribute DOMString alt;
  [CEReactions] attribute USVString src;
  [CEReactions] attribute USVString srcset;
  [CEReactions] attribute DOMString sizes;
  [CEReactions] attribute DOMString? crossOrigin;
  [CEReactions] attribute DOMString useMap;
  [CEReactions] attribute boolean isMap;
  [CEReactions] attribute unsigned long width;
  [CEReactions] attribute unsigned long height;
  readonly attribute unsigned long naturalWidth;
  readonly attribute unsigned long naturalHeight;
  readonly attribute boolean complete;
  readonly attribute USVString currentSrc;
  [CEReactions] attribute DOMString referrerPolicy;
  [CEReactions] attribute DOMString decoding;
  [CEReactions] attribute DOMString loading;
  [CEReactions] attribute DOMString fetchPriority;
  Promise<undefined> decode();
};

[Exposed=Window]
interface HTMLButtonElement : HTMLElement {
  [CEReactions] attribute boolean disabled;
  [CEReactions] attribute DOMString name;
  [CEReactions] attribute DOMString type;
  [CEReactions] attribute DOMString value;
};

[Exposed=Window]
interface HTMLInputElement : HTMLElement {
  [CEReactions] attribute DOMString accept;
  [CEReactions] attribute DOMString alt;
  [CEReactions] attribute DOMString autocomplete;
  [CEReactions] attribute boolean defaultChecked;
  attribute boolean checked;
  [CEReactions] attribute boolean disabled;
  [CEReactions] attribute DOMString max;
  [CEReactions] attribute DOMString min;
  [CEReactions] attribute DOMString name;
  [CEReactions] attribute DOMString placeholder;
  [CEReactions] attribute boolean readOnly;
  [CEReactions] attribute boolean required;
  [CEReactions] attribute DOMString step;
  [CEReactions] attribute DOMString type;
  [CEReactions] attribute DOMString defaultValue;
  [CEReactions] attribute [LegacyNullToEmptyString] DOMString value;
  undefined select();
};

[Exposed=Window]
interface HTMLLabelElement : HTMLElement {
  [CEReactions] attribute DOMString htmlFor;
};

[Exposed=Window]
interface HTMLTemplateElement : HTMLElement {
  readonly attribute DocumentFragment content;
};

// No drawing yet: getContext answers null for every kind, as a browser
// does for a kind it cannot make.
[Exposed=Window]
interface HTMLCanvasElement : HTMLElement {
  [CEReactions] attribute unsigned long width;
  [CEReactions] attribute unsigned long height;
  any getContext(DOMString contextId, optional any options = null);
};

[Exposed=Window]
interface HTMLStyleElement : HTMLElement {
  [CEReactions] attribute DOMString media;
  [CEReactions] attribute DOMString type;
};

[Exposed=Window]
interface HTMLLinkElement : HTMLElement {
  [CEReactions] attribute USVString href;
  [CEReactions] attribute DOMString? crossOrigin;
  [CEReactions] attribute DOMString rel;
  [CEReactions] attribute DOMString as;
  [SameObject, PutForwards=value] readonly attribute DOMTokenList relList;
  [CEReactions] attribute DOMString media;
  [CEReactions] attribute DOMString hreflang;
  [CEReactions] attribute DOMString type;
};

[Exposed=Window]
interface HTMLMetaElement : HTMLElement {
  [CEReactions] attribute DOMString name;
  [CEReactions] attribute DOMString httpEquiv;
  [CEReactions] attribute DOMString content;
  [CEReactions] attribute DOMString media;
};

[Exposed=Window]
interface HTMLTitleElement : HTMLElement {
  [CEReactions] attribute DOMString text;
};

// SVG 2, as far as scripts building icons reach.
[Exposed=Window]
interface SVGElement : Element {
  readonly attribute SVGSVGElement? ownerSVGElement;
  readonly attribute SVGElement? viewportElement;
};
[Exposed=Window] interface SVGGraphicsElement : SVGElement {};
[Exposed=Window] interface SVGSVGElement : SVGGraphicsElement {};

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
