# Text for voice channels. IDs start with `voice-`.

# The rooms in the sidebar
voice-channels = Voice channels
voice-join = Join voice in { $room }
voice-in-room = { $room }, your call
voice-people = People in { $room }
voice-full = Full
voice-unavailable = Unavailable
voice-full-reason = This voice channel is full.
voice-unavailable-reason = Voice is unavailable in this channel right now.
voice-other-call-reason = Leave your current voice call to join this channel.
voice-testing-reason = Finish your microphone test to join voice.
voice-speaking = { $name }, speaking
voice-volume-title = Playback volume for { $name }
voice-reset-volume = Reset to 100%
voice-percent = { $value }%

# Server owners manage the rooms
voice-create-room = Create voice channel
voice-create-action = Create channel
voice-edit-room = Edit voice channel
voice-save-room = Save
voice-delete-room = Delete voice channel
voice-delete-title = Delete { $room }?
voice-delete-body = Remove this voice channel and end any active call in it.
voice-room-actions = Actions for { $room }
voice-room-name = Voice channel name
voice-room-access = Anyone signed in to this IRCord server can join.
voice-no-rooms = Use the plus button to create a voice channel.
voice-bitrate-label = Audio bitrate
voice-bitrate = { $bitrate } kbps
voice-bitrate-help = Higher bitrates use more bandwidth. Changes apply the next time each caller joins.

# The call, under the sidebar's list
voice-call-controls = Voice call controls
voice-joining = Joining voice…
voice-connected = Voice connected
voice-reconnecting = Reconnecting voice…
voice-deafened-status = Deafened
voice-mute = Mute microphone
voice-unmute = Unmute microphone
voice-deafen = Deafen
voice-undeafen = Undeafen
voice-settings = Voice settings
voice-leave = Leave voice
voice-quality-detail = { $quality } connection · up to { $bitrate } kbps
voice-quality-excellent = Excellent
voice-quality-good = Good
voice-quality-poor = Poor
voice-quality-lost = Lost
voice-quality-unknown = Measuring

# What went wrong
voice-connect-failed = Could not connect to voice. Try again.
voice-connection-ended = Voice disconnected.
voice-microphone-failed = Could not use the microphone. Check that it is connected and that IRCord may use it, or choose another one in Voice settings.
voice-audio-unavailable = No sound device could be opened: you cannot hear or be heard in this call.

# Settings → Voice
voice-settings-title = Voice
voice-settings-keywords = voice, audio, sound, microphone, mic, speaker, headphones, echo, noise, gain, test
voice-microphone = Microphone
voice-microphone-help = The microphone you speak into in voice channels.
voice-microphone-keywords = microphone, mic, input, device
voice-speaker = Speaker
voice-speaker-help = Where you hear voice channels.
voice-speaker-keywords = speaker, headphones, output, device
voice-system-default = System default
voice-missing-device = { $device } (not connected)
voice-no-devices = No sound devices found.
voice-devices-loading = Looking for sound devices…
voice-echo-cancellation = Echo cancellation
voice-echo-cancellation-help = Remove the sound of your speakers from your microphone, so others do not hear themselves.
voice-echo-cancellation-keywords = echo, cancellation, speakers, feedback
voice-noise-suppression = Noise suppression
voice-noise-suppression-help = Enhanced uses RNNoise to reduce background sounds such as typing and fans.
voice-noise-suppression-keywords = noise, suppression, cancellation, background, fan, typing, rnnoise
voice-noise-off = Off
voice-noise-standard = Standard
voice-noise-enhanced = Enhanced
voice-auto-gain = Automatic gain
voice-auto-gain-help = Keep your voice at a steady level.
voice-auto-gain-keywords = gain, volume, level, automatic
voice-gain = Microphone gain
voice-gain-help = Set how loud you sound to others.
voice-gain-keywords = gain, input, volume, level, loud
voice-test = Test microphone
voice-test-help = Record four seconds in private and hear them back. Speak while typing to compare noise suppression. Check speaker echo in a call with speakers on.
voice-test-keywords = test, microphone, mic, echo, playback, record
voice-test-start = Start test
voice-test-cancel = Cancel test
voice-test-play = Play again
voice-test-connecting = Starting private microphone test…
voice-test-recording = Speak now. Recording for four seconds…
voice-test-failed = Could not complete the microphone test. Check your microphone and try again.
voice-test-leave-call = Leave your current voice call to test the microphone.
voice-test-no-room = A voice channel must be available to test your microphone.
voice-test-unavailable = Voice is unavailable right now.
voice-test-played = Noise suppression was { $mode }.
voice-test-echo-on = Echo cancellation was on.
voice-test-echo-off = Echo cancellation was off.
voice-applies-now = Changes apply at once, in a call too.
