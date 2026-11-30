# The settings shell, Account and About (package S0).

settings-title = Settings
settings-empty = No settings yet.

# The sample messages at the top of Appearance and Messages
settings-preview = Preview
settings-preview-time = 09:41
settings-preview-time-12h = 9:41 AM
settings-preview-first-name = Jules
settings-preview-first = anyone up for a code review?
settings-preview-second-name = Noah
settings-preview-second = sure, send the link
settings-preview-channel = #development

# The headings the sections are listed under
settings-group-user = User settings
settings-group-app = App settings
settings-group-server = IRCord

# Search
settings-search = Search settings
settings-search-placeholder = Search settings
settings-results = Matching settings
settings-no-matches = No settings match “{ $query }”.
settings-no-matches-hint = Try another word, such as “password” or “theme”.
settings-result-label = { $label }, in { $section }

# Saving
settings-saving = Saving…
settings-saved = Saved
settings-save-failed = Couldn’t save: { $error }

# Account
settings-account = Account
settings-account-summary = Also your account on the server’s IRC network. Created { $created }. Deleted after 90 days without a visit (currently { $expires }).
settings-account-loading = Loading your account…
settings-account-load-failed = Couldn’t load your account: { $error }
settings-account-retry = Try again
settings-account-password = Password
settings-account-password-label = Change password
settings-account-password-keywords = current password, new password, security, login
settings-account-current-password = Current password
settings-account-new-password = New password
settings-account-new-password-help = At least 8 characters, no spaces. It changes on the server’s IRC network too.
settings-account-change-password = Change password
settings-account-changing-password = Changing…
settings-account-password-changed = Password changed.
settings-account-password-short = The new password needs at least 8 characters.
settings-account-password-spaces = The new password cannot contain spaces.
settings-account-session = Session
settings-account-log-out = Log out
settings-account-log-out-description = On this device. Sign back in with your username and password.
settings-account-log-out-keywords = sign out, logout, session
settings-account-log-out-title = Log out?
settings-account-log-out-body = IRCord signs out on this device and returns to the sign-in screen.
settings-account-log-out-only-reader = This is your only device that can read your encrypted chats. Its keys stay on this computer when you log out, and signing in here again opens them; if this computer or its keys are lost, your encrypted history goes with them.
settings-account-log-out-only-identity = No other device or passkey holds your encryption identity: if this device's keys are lost, your encrypted chats start fresh.
settings-account-log-out-second-device = Approve a second device, or let a passkey add devices, in Settings → Encryption.
settings-account-delete = Delete account
settings-account-delete-description = Removes your networks, logins, history and settings.
settings-account-delete-keywords = remove account, close account, erase
settings-account-delete-title = Delete your account?
settings-account-delete-body = Your networks, saved logins, history and settings are deleted for good. Enter your password to confirm.
settings-account-deleting = Deleting…
settings-account-use-passkey = Use a passkey
settings-account-use-password = Use your current password
settings-account-passkey-hint = Your passkey confirms the change in place of your current password. Your browser opens to ask for it.
settings-account-passkey-waiting = Confirm with your passkey in the browser that opened.
settings-account-passkey-return-title = Return to IRCord
settings-account-passkey-return-body = You can close this tab. IRCord finishes in the app.
settings-account-passkey-timed-out = The browser didn’t confirm in time. Try again.
settings-account-passkey-expired = That confirmation expired or was already used. Try again.
settings-account-passkey-unavailable = This server can’t confirm a passkey for the app. Use your password.
settings-account-passkey-none = Your account has no passkey any more. Use your password.
settings-account-passkey-failed = Couldn’t confirm with your passkey: { $error }

# Passkeys (Account), in the web client's words
settings-passkeys = Passkeys
settings-passkeys-description = Sign in with your fingerprint, face or device PIN.
settings-passkeys-keywords = passkey, security key, fingerprint, face, biometric, webauthn, sign in
settings-passkeys-intro = Sign in with your fingerprint, face or device PIN instead of your password. Your password still works, and it is still your login on the server’s IRC network.
settings-passkeys-off = This server has passkeys turned off.
settings-passkeys-loading = Loading passkeys…
settings-passkeys-load-failed = Couldn’t load your passkeys: { $error }
settings-passkeys-list = Your passkeys
settings-passkeys-none = No passkeys yet.
settings-passkeys-add-second = Add a second passkey on another device. Then you can still sign in if you lose this one.
settings-passkeys-added = Added { $date }
settings-passkeys-last-used = last used { $date }
settings-passkeys-never-used = not used yet
settings-passkeys-synced = syncs between devices
settings-passkeys-encryption = adds devices to encrypted chats
settings-passkeys-add = Add a passkey
settings-passkeys-add-in-browser = Your browser opens IRCord at Add a passkey. Sign in there if it asks; if it shows the home page instead, choose Add a passkey under Settings → Account → Passkeys. The new passkey shows here when you come back to the app.
settings-passkeys-rename = Rename
settings-passkeys-rename-named = Rename { $name }
settings-passkeys-rename-title = Rename passkey
settings-passkeys-name = Passkey name
settings-passkeys-save = Save
settings-passkeys-renamed = Passkey renamed to “{ $name }”.
settings-passkeys-remove = Remove
settings-passkeys-remove-named = Remove { $name }
settings-passkeys-remove-title = Remove “{ $name }”?
settings-passkeys-remove-body = This passkey can no longer sign in. Your password and other passkeys still work.
settings-passkeys-remove-last-body = This is your only passkey. After you remove it, you need your password to sign in.
settings-passkeys-remove-encryption-body = This passkey can add devices to your encrypted chats. Without it you will need another device and a code. Removing it does not take the keys back from a device it already added. If someone else may have used it, start fresh in Settings → Encryption.
settings-passkeys-removed = Passkey “{ $name }” removed.
settings-passkeys-failed = Couldn’t change the passkey: { $error }

# Devices
settings-devices = Devices & sessions
settings-devices-label = Signed-in devices
settings-devices-description = See where you’re signed in and sign out a device.
settings-devices-keywords = devices, sessions, browser, sign out, phone, computer
settings-devices-intro = Where this account is signed in. Each browser or app signs in separately.
settings-devices-loading = Loading devices…
settings-devices-load-failed = Couldn’t load your devices: { $error }
settings-devices-none = No signed-in devices are recorded.
settings-devices-this-device = This device
settings-devices-current-row = { $name }, this device
settings-devices-browser-on-os = { $browser } on { $os }
settings-devices-unknown-browser = Unknown browser
settings-devices-active-now = Active now
settings-devices-connected-now = Connected now
settings-devices-last-seen = Last seen { $time }
settings-devices-last-seen-unknown = Last seen: unknown
settings-devices-signed-in = Signed in { $time }
settings-devices-just-now = just now
settings-devices-minutes-ago = { $n } min ago
settings-devices-hours-ago = { $n } h ago
settings-devices-days-ago = { $n } d ago
settings-devices-weeks-ago = { $n } wk ago
settings-devices-months-ago = { $n } mo ago
settings-devices-years-ago = { $n } yr ago
settings-devices-details = { $browser } · { $kind }
settings-devices-unknown = Unknown
settings-devices-type-desktop = Desktop
settings-devices-type-phone = Phone
settings-devices-type-tablet = Tablet
settings-devices-type-unknown = Unknown type
settings-devices-selected = Selected for notifications
settings-devices-sign-out = Sign out
settings-devices-sign-out-named = Sign out { $name }
settings-devices-signing-out = Signing out…
settings-devices-sign-out-this-title = Sign out this device?
settings-devices-sign-out-this-body = IRCord signs out on this device and returns to the sign-in screen.
settings-devices-sign-out-other-title = Sign out { $name }?
settings-devices-sign-out-other-body = It stops getting this account’s notifications and has to sign in again with your username and password. This device, your other devices and your account stay as they are.
settings-devices-sign-out-other-confirm = Sign out device
settings-devices-signed-out = Signed out { $name }.
settings-devices-already-signed-out = { $name } was already signed out.
settings-devices-sign-out-failed = Couldn’t sign out { $name }: { $error }

# About
settings-about = About
settings-about-label = Version and changelog
settings-about-description = About IRCord, its version and what’s new.
settings-about-keywords = about, version, release, changelog, what’s new, updates
settings-about-tagline = IRCord for the desktop: a persistent, multi-network IRC client. Your server stays connected to your networks while you are away and keeps the history.
settings-about-app-version = App
settings-about-server-version = Server
settings-about-server-unknown = Not known yet
settings-about-server = IRCord server: { $address }
settings-about-license = License
settings-about-license-text = MIT
settings-about-links = IRCord links
settings-about-website = Website
settings-about-report = Report a problem
settings-about-collaborators = The people who build IRCord
settings-about-release-notes = Release notes
settings-about-release-notes-app = This app
settings-about-release-notes-server = The server
settings-about-unreleased = Not released yet
settings-about-release-heading = { $version } · { $date }
settings-about-notes-loading = Loading the server’s release notes…
settings-about-notes-failed = Couldn’t load the server’s release notes: { $error }
settings-about-notes-none = No release notes yet.
