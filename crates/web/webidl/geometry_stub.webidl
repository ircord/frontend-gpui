// STUB for stream A3 (the observers' rectangles): Geometry Interfaces'
// DOMRectReadOnly (https://drafts.fxtf.org/geometry/), read-only and
// without a constructor. Stream A2 owns DOMRect and DOMRectReadOnly; when
// its declaration lands, this file and `src/bindings/dom_rect_read_only.rs`
// give way to it (`bindings::dom_rect_read_only::new` is what the
// observers call).

[Exposed=*]
interface DOMRectReadOnly {
  readonly attribute unrestricted double x;
  readonly attribute unrestricted double y;
  readonly attribute unrestricted double width;
  readonly attribute unrestricted double height;
  readonly attribute unrestricted double top;
  readonly attribute unrestricted double right;
  readonly attribute unrestricted double bottom;
  readonly attribute unrestricted double left;
  object toJSON();
};
