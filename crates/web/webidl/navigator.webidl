// What HTML and other specifications add to Navigator beyond
// `window.webidl`: automation (WebDriver), touch points (Pointer Events),
// the PDF viewer and plugins (HTML), beacons (Beacon).

partial interface Navigator {
  readonly attribute boolean webdriver;
  readonly attribute long maxTouchPoints;
  readonly attribute boolean pdfViewerEnabled;
  [SameObject] readonly attribute PluginArray plugins;
  [SameObject] readonly attribute MimeTypeArray mimeTypes;
  boolean javaEnabled();
  boolean sendBeacon(USVString url, optional BodyInit? data = null);
};

// No PDF viewer, so both lists are empty, as HTML says.
[Exposed=Window]
interface PluginArray {
  undefined refresh();
  readonly attribute unsigned long length;
  any item(unsigned long index);
  any namedItem(DOMString name);
};

[Exposed=Window]
interface MimeTypeArray {
  readonly attribute unsigned long length;
  any item(unsigned long index);
  any namedItem(DOMString name);
};
