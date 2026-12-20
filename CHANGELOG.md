# Changelog

## Unreleased

### Fixed

- IRCord looks for a new release every four hours while it runs, and when you open Settings → About, instead of only once after it starts. A copy left running in the tray now offers each new release once.
- A test build, which does not update itself, says so in Settings → About and links to the release page.

## v0.19.0 — 2026-12-20

### New

- A small seasonal surprise.

## v0.18.0 — 2026-12-14

### New

- Voice channels, as in the web client: on a server that offers them, the sidebar lists its voice rooms and who is in each. Click one to join with your microphone off, then unmute, deafen or leave from the call controls at the foot of the sidebar, see who is speaking, and set how loud each person plays for you. Server owners create, rename and delete rooms and choose each room's audio bitrate, up to 192 kbps. Settings → Voice chooses the microphone and speaker, sets noise suppression (Off, Standard, or Enhanced with RNNoise), echo cancellation, automatic gain and microphone gain, and tests the microphone by recording four seconds in private and playing them back. It needs a server updated for it.

## v0.17.0 — 2026-12-13

### New

- Videos in the timeline now play on macOS, as on Windows and Linux. `IRCORD_VIDEO=0` turns video off.
- Settings → Experimental → Higher quality lets the YouTube player in the message take YouTube's adaptive streams, 720p and up, decoded by IRCord itself (AV1, VP9, Opus, AAC, up to 1080p at 30 frames). A video YouTube withholds those streams from shows its link card instead of playing here. Off by default.
- Links cards have a Copy link button, and Ctrl+Shift+C (⌘⇧C on a Mac) copies the chosen card's link; a card hidden behind its NSFW notice copies nothing until shown. The key can be changed in Settings → Shortcuts.

## v0.16.0 — 2026-12-07

### New

- Channel tags and server-wide views, as in the web client. Channel settings → Overview lets operators tag a channel as News or Gallery and choose whether it takes part in server-wide views (Auto, Include or Exclude); members see both read-only, with a line saying whether your server-wide views include the channel. Links without chosen channels is now the server-wide view: secret, private, invite-only and password-protected channels stay out unless their operators include them, and NSFW channels stay out until you turn on Include NSFW. `channel-tag:` narrows Links and search to tagged channels, Links keeps its tag filter and Include NSFW in your account's preferences, and the channel guide shows each channel's tags. Open views follow a channel's tags, NSFW mark, participation, hiding modes and membership as they change. It needs a server updated for it.
- A Gallery page: the pictures and GIFs posted in your server-wide channels tagged Gallery, newest first, or in the gallery channels you choose above them. Channels marked NSFW stay out until you turn on Include NSFW, which is kept in your account's preferences, and sensitive pictures stay covered until you show them. It opens from Gallery in the sidebar, under Links, and from a channel's own gallery; a picture opens in the viewer, and the line under it jumps to its post.
- News reads the pages, videos, audio and YouTube links shared in channels tagged News as a feed: each story's headline, site, picture and summary, who shared it where and how often, newest first. Open it from the sidebar once one of your channels is tagged News, for your server-wide news channels (NSFW channels stay out until you turn on Include NSFW, which is kept in your account's preferences), or from a news channel's menu for that channel alone; the channel pills narrow the feed, and Enter jumps to the chosen story's post. A story shared in a channel marked NSFW, or one not classified yet, stays hidden behind a notice until you show it, unless your NSFW content setting allows it. It follows channels gaining or losing the tag, and says what to do when none of your channels has it.
- Server owners can add channel tags of their own beside News and Gallery, rename them and remove them, in Administration → Channel tags. Operators choose them in channel settings, Links and search filter by them, and every place that shows tags uses the name the owner gave each one. Removing a tag says first how many channels lose it, and the server's reason shows when it refuses a name or an ID. It needs a server updated for it.

### Fixed

- Links hides a whole card shared in a channel marked NSFW, or one not classified yet, behind a notice until you show it, as the web client does: before, only its picture was covered, its title and text showed, and a card shared in a safe channel first was not covered at all. Its preview is no longer fetched until shown.
- Opening a channel's links again shows that channel's links, not the filters left from the last visit, also after leaving through a conversation, and Links and the Gallery page read again on every such visit; two windows signed in at once keep their own Links, Gallery page and channel gallery.
- Typing a filter into Links key by key (`in:`, `type:`, `channel-tag:`) no longer searches for the filter's name as text once typing pauses.
- Text typed into Settings → Emotes → Discover and deleted again before the search starts is no longer searched for.
- A quick second click on a channel's Mark as NSFW switch turns it back off instead of being lost.

## v0.15.0 — 2026-12-02

### New

- Settings has a Bots section. Add a bot with its password, then change its profile, picture and password from your own account, or hand it over to someone else. A bot's profile card shows who manages it, and server owners can assign a bot's owner in Administration. It needs a server updated for it, and confirming with a passkey needs a web client updated for it too.

## v0.14.1 — 2026-12-01

### Fixed

- Enter in the message box now takes the highlighted suggestion even when you have typed it out in full, so `@nickname` comes back with a space after it and you can go on writing instead of sending just the name. A `/command` or `#channel` typed out in full now takes Enter twice as well, as in the web client: the first takes it, the second sends. Enter sends once no suggestions are showing.

## v0.14.0 — 2026-11-30

### New

- Settings → Account lists your passkeys (name, when it was added and last used), renames and removes them, and warns before you remove your last one, as the web client does. Add a passkey opens Add a passkey in the web client in your browser (an older web client shows its home page, with directions here), and the new one shows when you come back to the app.
- Experimental: Log out says when this is your only device that can read your encrypted chats, or when no other device or passkey holds your encryption identity (Log out in your menu now asks first too, as in Settings), and Settings → Encryption suggests approving a second device while this is the only one, as the web client does. Add a passkey in Settings → Encryption opens Add a passkey in the web client (it needs a web client updated for it).
- Experimental: scan a QR code with the camera in encrypted chats. Settings → Encryption → Approve a device has Scan QR code for the new device's code, and an encrypted chat's panel has Scan their code (for each person, in a group), which verifies that person when their security code matches yours and warns when it does not. Typing the code still works. On Linux the camera goes through GStreamer (`v4l2src`, part of its good plugins). Windows uses Media Foundation and macOS AVFoundation, which asks you for the camera the first time.
- Settings → Account can change your password or delete your account with a passkey instead of the current password, as the web client does: Use a passkey opens your browser for the passkey prompt, and the app finishes the change. It needs a server and web client updated for it.

## v0.13.0 — 2026-11-30

### New

- Experimental: this app can let a passkey add devices to your encrypted chats itself, with a switch for each of your passkeys in Settings → Encryption, so an account whose only encrypted device is this app no longer has to approve a browser with a code first. Your browser opens for the passkey prompt, and the app seals your identity key under the passkey only when the answer carries a one-time secret that the server gives the page for that passkey. It needs a server and web client updated for it.

## v0.12.0 — 2026-11-29

### New

- Experimental: a passkey you turned on in the web client can add this app to your encrypted chats with no other device at hand, as Use a passkey beside the approval code or straight from Sign in with your browser; the other devices of your account show a notice for a device they did not add, Settings → Encryption shows how each device was added, and every approved device can now approve the next one. Which devices join an encrypted chat is now decided by the encryption core from the server's answers as they arrived, so a key package the server labels as another device's, or a device list it withholds or swaps, adds nothing; the chat says when someone's new devices are on hold, and a device signed out is also taken out of chats by the other person when your own devices could not. It needs a server and web client updated for it.

### Fixed

- Security: encrypted chats and groups now include only devices that your own verified device list shows. A server can no longer add its own device to a new group, or bring back a device you signed out of.

## v0.11.0 — 2026-11-29

### New

- Sign in with your browser: on a server that offers passkeys, the sign-in screen offers Sign in with your browser, which opens the server's page, where you sign in with a passkey (or your password); the app is then signed in as a device of its own. It needs a server and web client updated for it.

### Fixed

- Experimental: New encrypted group now waits until the group has started, which can take a while when other IRCord servers are asked who has encryption set up, then opens it, selected among its server's channels in the sidebar, as the web client does. Before, the dialog closed at once and the group appeared later without being opened, out of sight when another server was showing; a group that could not start says why in the dialog.

## v0.10.1 — 2026-11-28

### Changed

- Experimental: New encrypted group moved from the network menu to a lock beside the sidebar's Direct messages heading, where the web client has it. Until this device's encryption is set up, the lock says so and opens Settings → Encryption.
- Experimental: New encrypted group finds people as you type, people you share a conversation with first, then the server's people lookup, and shows the people chosen as removable chips. An account name that matches nobody can still be added; bots and people without an account are marked with the reason.
- Experimental: someone without encryption set up can still be invited to an encrypted group. They get one ordinary message saying they were invited and how to set up encryption, which names neither the group nor its people; they wait as pending in the group's panel, where the creator can cancel the invitation, and are added once they set it up.

## v0.10.0 — 2026-11-28

### New

- Server owners can turn encrypted direct messages on or off in Administration → Encryption, effective at once. Turning it off deletes nothing. When the server configuration sets the mode, the section shows it and why.
- Start encrypted chat in a person's menu opens your direct conversation with them and starts encrypting it; when it can't start yet, the entry says why.

### New, experimental

- Encrypted groups and encrypted chats with people on other IRCord servers of the same network, where the server owner turned encryption on in Administration → Encryption: start a group from the network menu, answer an invitation with Join or Decline, see each person's devices and verify them in the group's panel, and, as its creator or an admin, add and remove people. Every message in an encrypted group notifies unless the group is muted. An account whose encryption is set up on another IRCord server is told so instead of getting a second identity.

### Fixed

- Approving a new device works with the web client in both directions: a device waiting for approval shows the 20-digit code and QR code the web client asks for, and appears as waiting there; Settings → Encryption takes a new device's code to approve it.
- Experimental: turning encryption off in a direct message now turns it off for both of you, also when the other person was offline, and turning it on again works instead of failing with "no current group to replace". Where an earlier version left it on for only one of you, turning it on again repairs it.
- Encrypted direct messages and files work between the desktop and the web client: group IDs are written in hex and files are encrypted with AES-256-GCM, as the encryption specification now says. Encrypted conversations and files from earlier versions keep working on the desktop.
- Experimental: an encrypted chat with someone on another IRCord server, or an encrypted group, now reaches your other devices on the same server too, so you can read and write there from any of them. It needs a server updated for it.

## v0.9.0 — 2026-11-28

### New, experimental

- End-to-end encrypted direct messages, on servers whose operator turned them on: start an encrypted chat from the lock in a direct message's header, compare security codes to verify the other person, and approve a new device from one already set up by comparing a code (or scanning its QR code). Keys and decrypted messages stay on your devices, sealed with a key in the system's credential store, and are searchable there; files are encrypted before upload. There is no recovery key: losing every device means starting fresh. Not yet reviewed by outside experts.

### Fixed

- A direct message can be answered again: the message box no longer says you are not in the conversation, which the server never marks as joined.

## v0.8.0 — 2026-11-27

### New

- Settings → About shows the IRCord mark at the top again. It is said to do more than sit there.

## v0.7.0 — 2026-11-27

### New

- Linux releases now also come as an AppImage, beside the `.deb`. It runs without root on other distributions and installs updates itself, as Windows and macOS do; on its first start it offers to add itself to the applications menu. Videos use the system's GStreamer: when it lacks something, a notice names it with the command that installs it on Debian, Ubuntu, Fedora or Arch, and videos turn on once it is there.

## v0.6.1 — 2026-11-25

### Fixed

- The comet of `/attract` no longer runs over the sender's avatar on a message of one plain line: its outline now reaches below the avatar and its ring, with the same gap it keeps from the text.

## v0.6.0 — 2026-11-25

### New

- A new message glides into the conversation instead of moving every row at once, a reaction sends a few sparks from its chip, a message that mentions you gets one glint across its row, and the sidebar's mention badge sends out a ring when its count rises. They play only for news (never for loaded history), pace themselves by the display's frames, and follow Settings → Appearance → Motion: with reduced motion everything stays as it was.
- Three small motions that follow the Motion setting: the conversation list's highlight glides to the conversation you open instead of jumping, a personal theme's background picture drifts a few pixels as you read back into history and returns as you come back to the newest message, and the frames on the profile card and its preview in Settings come alive (the spectrum frame is now the web's four-colour sweep and turns, the gold frame glints, the glow breathes). With reduced motion all three stay as they were.

### Fixed

- The comet of `/attract` keeps the same distance from the message's text below as above it; its outline used to run close under letters that hang below the line, such as g, p and y.

### New

- A change of colours, light or dark, scheme or accent, now fades across the window over a fifth of a second instead of snapping. It follows the Motion setting: with reduced motion the colours change at once.

## v0.5.0 — 2026-11-24

### New

- Files you attach to a message are marked as message files, so a server that keeps them on the IRC network's shared file host can do so, and the attach button and the tray follow that network's own size and type limits. Only files you attach to a message are marked; everything else you upload (banners, profile and theme backgrounds) stays on your server.

### Fixed

- Copying a stretch of the conversation copies it as a log in the web client's format, instead of only the message texts: a line with the day (again wherever the selection crosses midnight), then `[19:10] <nick> text` for each message, `* nick action`, `-nick- notice` and `*** nick joined` for events. The day is written in English, and a message of only an upload or a GIF has no line. A selection inside one message still copies just what is selected.

## v0.4.0 — 2026-11-24

### New

- The theme editor has a Background section, as the web client's: choose an image from your computer for a personal theme, replace or remove it, and set whether it sits behind the conversation or the whole app, how it fits and where, and how much it is dimmed, blurred and covered by the panels.

### Fixed

- Profile pictures and banners of people on other IRCord servers show instead of their initial when your server has cached them, and another server's built-in default pictures show from your own server's copy. Pictures still load only from the server you signed in to.

## v0.3.0 — 2026-11-23

### New

- A personal theme's background picture is drawn behind the conversation or the whole window, as the web client does: the picture is read from your server, the top bar, the conversation list and the conversation turn into frosted panels over it, and a theme without a background looks as before.

## v0.2.0 — 2026-11-23

### New

- A `mermaid` code block in a message draws as its diagram (flowchart, sequence, class, state, ER, gantt, pie, git graph, mind map, timeline, quadrant, XY chart and journey), drawn in the app without a browser or any network request, with Show fullscreen (at full size, scrolling when larger than the window), Show source and Copy source. Other diagram types, and a diagram that cannot be read, show their source as code with a line saying why.
- Messages show Markdown tables as a grid, headings, horizontal rules and task-list boxes, as the web client does; plain IRC clients still see the Markdown text. Editing a message keeps its bold, italic and other formatting as Markdown instead of dropping it.
- Masked links, `[text](https://…)`, show their text as a link and the real address on hover. Text that names another site is not masked: the typed text and its real address stay.

### Improved

- Channel activity also covers operator, half-operator, voice and other status changes handed to people: Hide drops them, Fold folds them into the run of joins and parts ("2 status changes"), Show lists them. Channel-wide modes and bans stay visible, as in the web client.

### Fixed

- Text pasted on Windows sends again instead of failing with "invalid message (maximum 4000 characters / 4096 UTF-8 bytes)": its line breaks go out as the server expects, and a long multi-line paste goes out as one message the server splits within the network's limits, as in the web client.
- The member list draws the profile frame a person picked around their picture, and shows you with the name colour and frame of your profile on that network, as the timeline does, instead of the account's older copy.
- A message that fails to send stays in the conversation as one row of yours, in red with the reason and Retry, Move to draft, Copy text and Remove from outbox under it, as the web client shows it, instead of a second block over the message box.

## v0.1.1 — 2026-11-22

### Improved

- The desktop workspace, message list and composer follow the web layout and use your chosen theme, fonts and density.
- On narrow windows, members open over the conversation. Resize the sidebars from their edges or with the arrow keys, and double-click an edge to reset its width.
- On macOS, drag the window from the top bar and press Command-Q to quit.
- Channel activity describes mode changes in plain language, and your profile chip shows your status emoji.

## v0.1.0 — 2026-11-22

### Fixed

- Starting IRCord while it already runs, for example from the tray, no longer opens a second copy: it says "You already have an instance of IRCord running.", brings the running window to the front and hands it any link it was started with. A copy that crashed no longer stops the next start.
- Fullscreen video fills the whole screen on black with its controls over it, instead of putting the app fullscreen with the video still in its card; Escape, a double-click or Exit fullscreen go back to the card.
- Settings → Emotes → Discover shows each emoji's picture: still in the grid, and playing in the chosen one's preview when it is animated.
- The profile card draws the avatar frame a person chose in their profile accent (else their name colour), and tints its banner, bio and interests with it, as the web client does; Settings › Profile previews the frame in the accent being picked.
- Wait between attempts when chat repeatedly fails to reconnect.
- Every menu lists its entries in the web client's order with its separators, and the conversation menu's notification levels are a Notifications submenu with the chosen one checked. The message menu names its author and adds Mention and Profile; the conversation menu adds Invite someone for a channel and Profile for a direct message.
- A settings change, such as switching off custom CSS, no longer reverts to the server's older copy when it is saved while that setting is being read, and a change from another device during a read is no longer missed.
- Inbox, saved messages, drafts and search look like the web client's: a large title with its description, a count chip and a close button, rows with the sender's picture and coloured name, "Today" over the day's items, and a bar naming the keys each page takes (Up and Down choose, Enter opens, E dismisses from the inbox, Escape returns to the conversation).
- Joins after a reconnect fold into one line again instead of showing every person twice, and the timeline looks like the web client's: a "Today" pill between days, a channel's name and topic at the start of its history, and mentions marked in amber.
- A jump to a message puts it in the middle of the timeline, and "Jump to present" glides back to the newest message instead of jumping, as the web client does (it jumps when reduced motion is on).
- Exported themes say they were made with IRCord GPUI, not IRCord desktop.

### New

- Settings → About has a Check for updates button, and a few seconds after start IRCord checks for a newer release and offers to download it and restart; Linux opens the release page instead, since a `.deb` cannot update itself.
- Install IRCord GPUI from a release: a Windows setup, a macOS disk image and a Debian package, with checksums and signed update files; it installs beside the IRCord desktop app.
- Nickname arguments of commands such as `/kick` and `/invite` suggest people with their picture, presence and name, as the @ list does; `/invite` and the channel's Invite someone leave out the people already in the channel.
- Message text size, the space between groups and the interface scale are sliders, as on the web, and Settings → About shows the IRCord server you are signed in to.
- Typed emoticons such as :) :D :P and <3 turn into emoji when you finish the word. Press Backspace right away to keep the text.
- Videos play in the message on Windows, with the large viewer and the transport bar; a video that cannot play shows its card and says why in the log.
- Videos play in the message on Windows: a click on the picture pauses or plays it, a double-click or the enlarge button opens it fullscreen, and Escape closes it; a video that cannot play shows its card and says why in the log.
- Notifications behave as on the web: an alert while IRCord is in the background shows a notification with the app's icon, a sound-only alert plays the chime, and the settings' test button plays it too.
- Play a sound attached to a message in place, with a bar to pause, seek and mute it; one sound plays at a time, and `.opus` files still open in the browser.
- Use a personal theme's custom CSS for the colours, fonts, corners, scale, message size and gap it sets on the root, when you switch on "Use custom CSS" in Appearance; the rules that restyle parts of the page are counted and not used.
- Connect to your IRCord server, sign in, and stay signed in between launches, with the sign-in kept in your system's credential store.
- Browse your networks and conversations with unread and mention counts, favourites first.
- Read conversations with formatting, links, inline images, day separators, replies and reactions, and load older history by scrolling up.
- Send messages and `/me` actions, retry a message that failed to send, and see who is typing.
- See who is in a channel and whether they are online or away.
- Stay connected: IRCord catches up on missed messages after a reconnect and shows when it is offline.
- See that IRCord is reaching your server while it starts, with a way to sign out if it cannot.
- Get desktop notifications for the messages your server routes to this device, and click one to open its conversation.
- See the sender's picture on a desktop notification, when the message shows who wrote it.
- Keep IRCord running in the tray when you close its window.
- Reply to, react to, edit (Up in an empty box edits your last message), copy, link to and delete messages from the hover toolbar or right-click menu, see earlier versions of an edited message, and put a failed message back into the box; actions a network does not allow say why, and failed messages come back after a restart.
- Run IRCord on Linux, installed from a tarball with a menu entry, and on macOS, built from source on a Mac; keep it in the tray on both, with the sign-in in the Secret Service or the login keychain.
- See the IRCord icon and version on the Windows `.exe` and its window.
- Attach files by picking, dragging or pasting them, watch them upload, and send several as one gallery; open pictures in a full-window viewer with zoom, and download, copy or open any attachment, with sensitive channels' media covered until you show it.
- See quotes, nested lists and code blocks with syntax highlighting and a copy button in messages, with mentions, `#channels` and message links as pills; click a channel to open it (or join it, after asking), and open `irc://` and message links in the app. `**bold**`, `*italic*`, `__underline__`, `~~strike~~` and `` `code` `` typed in the box are sent as IRC formatting.
- Use the web client's slash commands and their short forms (`/join`, `/msg`, `/topic`, `/kick`, `/ignore` and the rest), with suggestions for commands, people and channels as you type, Tab to complete a nick as a mention, a guide to each command's arguments, Ctrl+B, I and U for bold, italic and underline, and typing anywhere to start a message; the box says why you cannot send in a moderated channel and when a message is too long.
- Jump to any message, however old (click a reply's quote to go to the original), or to a date, and page back to the present; see a New messages line (Shift+Page Up jumps to it, Shift+Page Down to the newest), mark a message unread, see mentions and highlight words marked, fold or hide joins and parts, retry history that failed to load, and export a conversation as a text log.
- Get around faster: switch conversations with Ctrl+K, step through conversations, unread ones and networks with Alt and the arrows, open channels 1 to 9 with Ctrl and a number, go back and forward, and see every key with Ctrl+/; drag favourites and channels into your own order, collapse sections, fold the list to icons or show only unread, resize the side panels, and mark read, favourite, mute, leave, connect, disconnect or remove from the right-click menus; networks without an icon get a pattern of their own, with a dot only when something needs a look.
- Open Settings from the top bar, search it and land on the setting you want, change your password, log out, delete your account, see and sign out the devices signed in to it, and find both versions and the release notes under About.
- Open a network's server window (from its menu, `/server` or the connection status under the conversation list) to read the server log with read markers, joins and pings folded, filter it, and send raw IRC lines; see the connection's latency to IRCord and to the server, its TLS certificate and security grade, capabilities and server settings, and the full connection trace.
- Choose how messages look under Settings → Messages: cozy, compact or IRC layout, the message font, text size and space between groups, a 12- or 24-hour clock, coloured names, animated media, the conversation to open at startup, and whether joins and parts show, fold or hide; show NSFW content and edit the people you ignore under Privacy; and give any action your own keys, take keys away, or reset them under Shortcuts, with your changes following your account.
- Add, edit and remove IRC networks: start from a suggested network, have the server check the address before saving, set your identity, login (SASL, NickServ or a server password) and the channels and commands to run on connect, and get asked before typed changes are thrown away; a new account starts with a short set-up that asks only for a nickname. Connect, disconnect, change your nickname or real name and edit a network from its right-click menu, and see every network and its connection in Settings → Networks, with a switch for registering the channels you create.
- Get to know people: click a name in the member list or the timeline for their profile with the channels you share, what the server says about them and, if you ask, their client; message, mention, copy, WHOIS, invite or ignore them from the member menu (ignored people's messages are hidden); find someone in a long member list or message anyone by nick, account or name; set a status that clears after a while, or go away, from your own menu under your name; and see statuses, bots and people on phones in the member list.
- Find your mentions, replies and direct messages from every network in the Inbox, with its unread count on the button in a conversation's header, filter it by kind or to what is unread, open an item at its place in the conversation, and dismiss or restore items; choose Save for later on a message to keep it under Saved messages, where you can filter by text, open it or remove it.
- Search messages, conversations and people from one page (Ctrl+Shift+F, or "search messages" in Ctrl+K), narrowing by sender, mention, channel, kind of content, date and author by typing `from:`, `has:` and the rest or in the filters dialog, with recent searches kept on this device; search a conversation beside it (Ctrl+Alt+F or the search button in its header), including the server's own history where it offers one.
- Leave a message half-written and find it again: each conversation's box keeps its draft when you switch away and after a restart, and the Drafts page (under the conversation list, in your own menu or from a key) lists them newest first to open, copy or discard, with undo.
- See previews of the links in messages, from your server: pages as cards with their picture, title and description, linked photos and GIFs from the server's cache, Instagram, TikTok and Reddit posts with their caption and pictures as a gallery that opens the viewer, files with their type and size, and videos and players as a card that opens your browser; a link to a message shows who wrote it, where and how it starts, and jumps to it.
- Choose how IRCord looks under Settings → Appearance: light, dark or your system's, thirteen colour scheme families and their variants, an accent colour of your own or one of twelve, eight interface fonts bundled with the app, interface scale, sidebar density, corners and reduced motion, kept in step across your devices or on this one only; make your own themes from a scheme with your own colours, use, export, import (custom CSS is kept but not applied) and delete them, or reset to IRCord's own look.
- Choose in Settings → Notifications how and when IRCord notifies you: turn this device's notifications on or off and send a test, pick what each of your devices notifies about, its sound and message previews, set when the last-used device and then every device is notified, have yourself set away when no IRCord is active, silence notifications during quiet hours, and set the channel and direct-message defaults, your own levels and highlight words. A newly signed-in IRCord now shows notifications without any set-up.
- Join channels from a dialog (the + beside Channels, a network's menu, `/list` or a key you set) that shows the server's featured channels to tick and join together, above a search of the network's channel list with topics and member counts; create a channel from a private, open or announcements template, with the server checking the name as you type, the common switches, a key and a user limit, and a list of anything the server could not set up; a one-time notice under the conversation list points to the channel guide once the server's owners have saved one.
- Browse every link posted in your channels on the Links page (under the conversation list, or "Links in this channel" from a channel's menu), grouped by what it points to with its preview, site, title and who posted it where, narrowed by text, type, network, site and date by typing `in:`, `type:`, `host:`, `since:` and `until:`; jump to any post. A channel's gallery, from the header, shows every picture and GIF posted there and opens them in the viewer.
- Accept or decline invitations to groups and channels from the banner across the top; see a group conversation named after its people when it has no name, open its details from its header or menu to rename it, change its description and invite people, and as its owner remove someone, hand over ownership or convert it to an ordinary channel; leave a group from its menu, and be told when a group you are looking at goes away.
- Create an account from the sign-in screen, with the username checked as you type and the registration key when the server asks for one; a new account on the server's own network gets a short setup for its picture (your own or a suggested default), nickname, names and about line, then picks channels from the server's channel guide; and edit your profile per server under Settings → Profile: picture, display name, name colour, about, status with when it clears, headline, pronouns, location, time zone, website, languages, interests, banner, card background, accent colour and avatar frame.
- Open `irc://` and `ircs://` links in IRCord: choose Use IRCord under Settings → This device, and a link clicked in a browser or another app joins its channel after asking, opens its person or network, or offers to add a network you do not have yet. Starting IRCord again brings up the copy that is running instead of a second one, the tray icon shows a red dot while mentions or direct messages wait (switch it off under This device), and the window opens where you left it, maximised if it was.
- Manage a channel from its settings (the conversation menu, `/settings` or `/banlist`): set the topic, what everyone is notified about, who may use `@here`, `@channel` and `@everyone`, and whether it is NSFW; switch its modes; register it with ChanServ, give people roles by account, transfer or unregister it; ask for it to be listed in the channel guide; and keep its bans, exceptions, invite exceptions and quiets, building a mask from a person and seeing what it covers and who here it matches before adding it. Op, voice, kick and ban people from their menu, delete someone else's message or their recent messages, and leave a channel only after confirming.
- Run your IRCord server as an owner from Administration (under the conversation list, your own menu or a key you set): see the backend's health, version and uptime, IRCord's accounts, sessions, networks, connections, messages and database size, the IRC server's users and channels, and recent administration actions; watch database space, configuration and connection waits, sampled every ten seconds; list every account, filter it and make someone an owner (found by username or IRC nickname) or remove one, with a reason for the log; edit the channel guide new members pick from (groups, channels for everyone, suggested or listed, descriptions) with a preview, and approve, edit or decline channel operators' requests to be listed; and choose who may manage the emoji catalog. People who are not owners never see it.
- Pick emoji from a searchable picker with frequently used, this server's emoji, 7TV and skin tones, or type `:name` for suggestions; react with any emoji from a message's menu; see the server's custom emoji as pictures in messages; and send GIFs from Klipy (trending, categories, search and the GIFs you save), with Ctrl+G or `/gif cats`.
- See the server's custom emoji as pictures in the message box as you type, paste or pick them; the caret, Backspace and undo treat each picture as one, and the message still sends its `:name:`.
- Manage this server's emoji in Settings → Emotes: search them, upload a picture, paste a 7TV or FrankerFaceZ link, or browse Discover by source and animation and add from there, with a chat preview; rename, change the aliases of, disable or remove the emoji you may manage.
- Use IRCord from the keyboard and with a screen reader: Tab and Shift+Tab reach every button, tab, choice and link (including the sidebar's rows and the links in messages) with a visible focus ring, Enter or Space runs it, and the sign-in form starts in its first field; screen readers hear one short update for new messages at most every four seconds (who wrote the latest and what, or how many arrived while you were scrolled up), and messages, the timeline and the conversation title are named.
- Link cards look like the web's: a page without a picture gets generated artwork in its site's colours, long titles and descriptions end with an ellipsis instead of running into the line below, and the Links page shows the artwork, or the title over the picture, on every card.
- Find your networks as tabs across the top, as on the web, with Settings and your own menu (status, profile, preferences, notifications, account settings, log out) at the right; the sidebar opens with Search, Inbox, Saved, Links and the server window, the connection status sits at its foot, and a conversation's header has the favourite star, the full topic, the online count that shows or hides the member list, and the conversation's menu.
- See people's pictures beside their messages, in the member list (with their presence) and on their profile card, loaded only from your IRCord server as the web client does; names in each person's own colour, your own name as the network knows you, and a profile card laid out like the web's, with a banner, shared channels and facts as tiles.
- The message box looks like the web's: it says where the message goes ("Message #general"), has a send arrow that fills once there is something to send, lists commands under a heading with their usage and what they do, and suggests people with their picture and name; the emoji picker's groups run down its left, and direct messages in the sidebar show the person's picture, presence and name.
- Watch videos sent as attachments or found behind links right in the message on Linux, with play, pause, seek, mute and a large viewer (Space pauses, Escape closes); one video or sound plays at a time, and a video that cannot play opens in the browser instead.
- Dialogs, menus, settings and the server window look like the web's: primary buttons in the accent colour, menus with a title, separators and destructive actions in red, a "Message actions" button on a message, settings with an icon per section, a live preview and theme miniatures (Escape leaves them), and the server window opening on Status, Latency, Security and Session cards.
