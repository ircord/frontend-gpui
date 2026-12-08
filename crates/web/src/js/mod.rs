//! V8: started once per process, then one isolate per page.

pub mod glue;
pub mod values;

use std::sync::Once;

static INIT: Once = Once::new();

/// Start V8. `jitless` runs it without its JIT; only the first call
/// decides.
pub fn init(jitless: bool) {
    INIT.call_once(|| {
        if jitless {
            v8::V8::set_flags_from_string("--jitless");
        }
        let platform = v8::new_default_platform(0, false).make_shared();
        v8::V8::initialize_platform(platform);
        v8::V8::initialize();
    });
}

pub fn version() -> &'static str {
    v8::V8::get_version()
}
