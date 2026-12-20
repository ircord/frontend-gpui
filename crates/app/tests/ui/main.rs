//! Headless UI tests: real views in GPUI test windows, driven by simulated
//! clicks and keys. `fixture` opens a window over a session; each module
//! below holds one area's tests, so packages add tests without editing the
//! same file.

mod fixture;
mod registries;
mod shell;

mod admin;
mod appearance;
mod attract;
mod audio_card;
mod audit;
mod avatar_frames;
mod backdrop;
mod bots;
mod channel_settings;
mod channels;
mod christmas;
mod commands;
mod copy_lines;
mod desktop;
mod diagrams;
mod drafts;
mod emoji;
mod emotes;
mod emoticons;
mod encryption;
mod inbox_saved;
mod ircoid;
mod link_previews;
mod links_view;
mod media;
mod menu_order;
mod message_actions;
mod networks;
mod news_motion;
mod news_view;
mod notifications;
mod notify_picture;
mod parties;
mod people;
mod profile;
mod search;
mod sending;
mod server_window;
mod settings;
mod settings_messages;
mod sidebar;
mod sidebar_glide;
mod sign_in_browser;
mod text;
mod text_blocks;
mod theme_fade;
mod timeline;
mod updates;
mod uploads;
mod video;
mod voice;
mod web_player;
