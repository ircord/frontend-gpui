// File API (https://w3c.github.io/FileAPI/): Blob.

typedef (BufferSource or Blob or USVString) BlobPart;

dictionary BlobPropertyBag {
  DOMString type = "";
  EndingType endings = "transparent";
};

enum EndingType { "transparent", "native" };

[Exposed=*]
interface Blob {
  constructor(optional sequence<BlobPart> blobParts, optional BlobPropertyBag options = {});
  readonly attribute unsigned long long size;
  readonly attribute DOMString type;
  [NewObject] Blob slice(optional [Clamp] long long start, optional [Clamp] long long end, optional DOMString contentType);
  [NewObject] Promise<USVString> text();
  [NewObject] Promise<ArrayBuffer> arrayBuffer();
  [NewObject] Promise<Uint8Array> bytes();
};
