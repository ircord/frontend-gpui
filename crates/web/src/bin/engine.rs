//! The engine's process on its own, without the app: what
//! `ircord --web-engine` runs. The tests start it as the app would.

fn main() {
    std::process::exit(ircord_web::child::main());
}
