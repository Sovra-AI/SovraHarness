# Voice

Choose the microphone beside the message box, then **Download Voice**. The
same official plugin is on **Plugins → Made by Sovra**. Setup downloads about
370 MB and needs 1.5 GB of free space. It never starts recording on its own.
The Voice panel shows downloading, checking the download, and installing as
separate steps. A moving indicator stays visible until Voice is ready.
**Cancel setup** pauses a download and keeps the partial files; choose
**Download Voice** to continue.

Choose the microphone, allow access when your computer asks,
and choose **Finish recording** (the checkmark) or the microphone again when
done. A compact waveform responds to actual microphone input. It stays still
and says **No sound yet** when no sound arrives, and **Listening** when sound
does. **Cancel recording** discards only the recording and keeps your draft.
Quiet recordings are amplified locally without changing your system volume.
Recordings last at most two minutes. Sovra adds the words to that
conversation's draft, including if you have switched chats. Review and edit
them, then send when ready. The detected language appears above the draft. Longer recordings are split at quiet boundaries so
Whisper receives every part. If transcription fails, choose **Retry** to use
the kept recording or **Discard recording** to delete it. Kept recordings are
temporary and are removed when Sovra quits.

The microphone stays beside the message box. Voice controls open in a small
panel; click outside or press Escape to close it. Closing that panel does not
cancel recording, playback or setup. The **+** menu contains attachments,
helpers and thinking choices, so those options do not crowd the message box.

Finished chat messages, and Code requests and finished replies, have a play
icon (**Read aloud**). Pressing it reads that message. It does not open the
Voice setup panel. Playback starts with a short phrase while Sovra prepares the
next part. While that message is the one being read, **Pause reading**,
**Resume reading**, and **Stop reading** sit beside it as icons the same size
as Copy. On the Voice card in Plugins those actions stay **Pause**, **Resume**,
and **Stop**. **Speed** there cycles 75%, 100%, 125%, and 150% and applies to
the next message, not the one already playing. Read-aloud uses an English
voice. A message with no words, one too long to read at once, or Voice that is
not ready yet, is left unread and a short note explains what to do. The
detected language of a recording appears above the draft. Whisper
automatically recognizes
spoken languages; recognition and pronunciation quality vary with language,
noise, and names.

Find **Speak instead of typing** and **Listen to a message** in **Skills**.
Send `/dictate` (or `/voice`) and choose **Start recording**. If you need to set up
Voice first, choose **Open Plugins**. To listen, send
`/read-aloud Dinner will be ready at seven.` (alias `/speak`). Send
`/read-aloud` alone and choose **Read aloud** to hear the latest message in
the current chat that has words.

In Plugins, **Turn off** releases audio devices and keeps the downloads.
**Turn on Voice** starts it again. **Remove** (or **Remove downloads**),
followed by **Confirm removal**, deletes the downloaded files; messages and
drafts remain. No speech service account or key is needed.

## Read pasted text with Say

In **Plugins → Add from GitHub**, add
[Sovra Say](https://github.com/Sovra-AI/sovra-say-plugin), and wait for Say to show **On**. Enter `/say Dinner will be ready at seven.` in chat. You can also
choose **Read pasted text aloud → Try in chat** from **Skills**. Paste the words
after the shortcut and send. The same repository accepts HTTPS and SSH
addresses from either Plugins or `/install-plugin`. You can also add a local
copy of the repository or install it from the
[Say catalog](https://raw.githubusercontent.com/Sovra-AI/sovra-say-plugin/main/catalog/catalog.json).
An existing enabled GitHub installation exposes the shortcuts as soon as an
updated Sovra build opens. The text stays in your draft so you can edit it or
play it again. The reading panel has **Pause**, **Resume** and **Stop**.

If Voice has never been set up, your first `/say` with text downloads it and reads the
pending passage when ready. Choose **Cancel setup** to keep your draft and
stop the pending reading, or **Download Voice** to retry a failed download.
If you turned Voice off, choose **Turn on Voice** to resume. Setup and loading
the speech model can take longer than later readings.

Choose **Reading settings** on Say's plugin card, open **Change the reading
voice and speed** from **Skills**, or enter `/say-settings`. Pick a voice and a speed for your next reading. These choices
are saved locally and shared with the built-in Voice controls. Turning off Say
removes its shortcuts.

## Privacy and supported computers

After setup, speech processing happens on this computer. Temporary audio is
removed when its job finishes, when you discard a kept recording, or when
Sovra quits. Dictation text is only sent to your chosen chat AI when you send
the message. Sovra does not log recordings or transcripts. The pinned upstream
speech executable accepts one-shot read-aloud text as a process argument.
When the installed speech library can stay loaded, the same words are written
to that resident process on its input instead, so a later sentence does not
load the voice again. Other software with access to your process list can see
one-shot text while it runs. Remote phone
controls cannot start Voice on this computer, including the microphone and
read-aloud.

Voice supports macOS on Apple silicon and Intel, Windows x64, and Linux x64.
A connected microphone and speakers are needed. On macOS, enable microphone
permission for **Sovra** (or **Sovra Development** after `cargo xtask dev`) in
System Settings if access was denied. Sovra checks authorization before opening the
stream, requests it on first use, and offers **Open microphone settings** after
a denial. Cancelling while permission is pending never starts a recording
afterwards. Windows checks the public microphone consent API before capture and after a
stream failure. **Open microphone settings** opens the Windows microphone
privacy page; enable microphone access and **Let desktop apps access your
microphone**. Unsupported or ambiguous consent results are not treated as a
grant: the native device open still has to succeed. Sovra ships as a desktop
executable, not a Microsoft Store/UWP package.

Linux uses the default audio device and does not show a macOS-style permission
prompt. Select and unmute your microphone in Sound settings if no audio
arrives. Sovra does not ship a Flatpak.

## Package and architecture

Voice is a first-party **native plugin**, managed separately from instruction
and WebAssembly plugins. Ordinary plugin capabilities and sandbox limits are
unchanged. No downloaded executable path, shell command, or audio-device access
is exposed to arbitrary plugins or chat models. The enabled Say repository
adds user-invoked shortcuts for the same native controls.

- [sherpa-onnx v2.0.3](https://github.com/k2-fsa/sherpa-onnx/tree/v2.0.3)
  supplies the native CPU executables and ONNX Runtime libraries.
- [Whisper base](https://github.com/openai/whisper) provides multilingual
  recognition using the upstream sherpa ONNX int8 conversion.
- [Kokoro-82M v1.0](https://huggingface.co/hexgrad/Kokoro-82M) provides English
  read-aloud using the upstream sherpa int8 conversion with Heart, Bella and Adam voices.
  Sherpa v2 uses the package's pronunciation lexicon. Its unused legacy
  eSpeak data is excluded from installation.

The engine is Apache-2.0, Whisper is MIT, and Kokoro weights are Apache-2.0;
see the [voice notices](../plugins/voice/NOTICE.md). These speech components
have their own licenses; Sovra's host application retains its existing license.

The pinned URLs, sizes and SHA-256 digests are in
`crates/sovra-runtime/src/voice/package.rs`. Downloads use the same resumable,
verified downloader as Training. Extraction rejects traversal, links, and
oversized packages; only a completed package becomes installed. Hardware IO
belongs to `sovra-audio` behind the core `AudioDevice` port; the runtime owns
cancellable jobs and fixed local child processes. UI state travels through
`Command::Voice` and `Event::Voice`.

The host binary carries only audio capture/playback and management code.
Speech executables and model weights live under the app data directory's
`voice/` folder. The packaged macOS app and raw executable both carry the
microphone usage description. Hardened builds grant audio input without
adding JIT or unsigned-memory exceptions.

## Microphone authorization sources

Apple requires [authorization before media capture on macOS](https://developer.apple.com/documentation/bundleresources/requesting-authorization-for-media-capture-on-macos).
Denied access can deliver [zero-filled audio](https://developer.apple.com/documentation/avfaudio/avaudioapplication/requestrecordpermission(completionhandler:));
it must not be treated as quiet speech. The native audio adapter uses the
MIT/Apache-2.0 [macos-privacy](https://docs.rs/macos-privacy/0.1.0/macos_privacy/) callback API
for AVFoundation authorization, without adding unsafe code or another async runtime.
Hardened builds also carry Apple's [audio input entitlement](https://developer.apple.com/documentation/bundleresources/entitlements/com.apple.security.device.audio-input).

Windows sources: [desktop microphone access](https://support.microsoft.com/en-us/windows/privacy/turn-on-app-permissions-for-your-microphone-in-windows),
[AppCapability.CheckAccess](https://learn.microsoft.com/en-us/uwp/api/windows.security.authorization.appcapabilityaccess.appcapability.checkaccess),
and [consent statuses](https://learn.microsoft.com/en-us/uwp/api/windows.security.authorization.appcapabilityaccess.appcapabilityaccessstatus).
