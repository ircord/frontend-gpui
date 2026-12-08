# The engine's WebIDL

The interfaces the engine exposes, copied from the specifications (DOM,
HTML, WebIDL, Console…) and cut to what the embedded player uses. `build.rs`
turns them into bindings with `crates/web-bindgen`: every member declared here
exists in script at once and throws "not implemented" (and is counted in the
page's diagnostics) until `src/bindings/<interface>.rs` implements it.

To add an interface, declare it here; to implement it, create
`src/bindings/<snake_case name>.rs` with `impl <Name>Impl for Impl { … }`.
Dictionaries, callbacks and unions reach the implementation as JavaScript
values. What the generator cannot bind yet is listed in `generated::SKIPPED`.
