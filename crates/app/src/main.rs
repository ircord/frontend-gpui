// A release build is a windowed app with no console; it logs to
// `ircord.log` in its settings folder instead.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

fn main() {
    // SAFETY: the first thing the program does; no other thread exists yet.
    #[cfg(target_os = "linux")]
    unsafe {
        ircord_platform::appimage::restore_system_env();
    }
    // The web engine for embedded players runs as a child of the app
    // (`ircord_web::child`), speaking on stdin and stdout. Built without
    // it, the child ends at once with status 2, which tells the parent
    // there is no engine.
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--web-engine")) {
        #[cfg(feature = "web-engine")]
        std::process::exit(ircord_web::child::main());
        #[cfg(not(feature = "web-engine"))]
        {
            eprintln!("this build of IRCord has no web engine");
            std::process::exit(2);
        }
    }
    // One running copy: a second launch (an irc:// link clicked elsewhere,
    // the start menu again) hands its links to the first and exits.
    if ircord_app::features::desktop::hand_over() {
        return;
    }
    ircord_app::run();
}
