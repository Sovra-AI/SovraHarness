- **Inline media cards and full-screen viewer in chat.** Recordings, saved
  artifacts, project documents, and chat attachments now appear inline in chat
  messages styled by file type (audio, video, image, PDF, document, code, table,
  webpage, diagram, screen, or file), with an **Expand** full-screen viewer
  (**Escape** or **Close** returns) and **Show in chat** in desktop Artifacts
  and Projects.
- **Play and view on the device you are using.** On desktop, WAV audio plays
  inline via streaming playback (`AudioPlaybackDevice`). On a paired phone,
  playing a recording or opening a file fetches bounded 512 KiB chunks over the
  authenticated, end-to-end encrypted Iroh QUIC connection (`DataQuery::Media`)
  and plays or displays it locally on the phone without triggering the
  computer's speakers, media players, or browser. `DataQuery::LibraryItem`
  still refuses `"recording"` as a text-reader query, and recordings remain
  excluded from search indexes, AI audio uploads/context, and group sharing.
- **Agent tools for presenting authorized items.** Agents can use
  `list_viewable_items` (exposing recording metadata only, never raw audio
  bytes) and `show_in_chat` to present authorized recordings, artifacts,
  project documents, and chat attachments as inline cards on both desktop and
  paired phones.
- **Hardened media serving and previews.** `DataQuery::Media` enforces
  active-project membership before and after read, `SavedRecording::parse_name`,
  `O_NOFOLLOW`, regular non-executable files with `nlink == 1`, container
  magic-byte validation (`RIFF..WAVE..data` or EBML), optional `version_ms`,
  `offset <= len`, bounded 512 KiB chunks, and soft-delete exclusion.
  `render_image` rejects arbitrary local filesystem paths, HTML/SVG/Mermaid
  remain source-only previews on desktop, and `ArtifactKind::Screen` stays
  confined to the sealed plugin browser.
- **Chrome browsing screenshots in chat.** When Sovra drives Chrome, the
  extension captures bounded JPEG screenshots of each step (skipped when a
  visible payment field or filled password field is on screen) and posts them
  inline as maximizable `ChatMediaKind::Image` cards on desktop and paired
  phones via `DataQuery::Media`. Screenshot bytes are stored locally as managed
  chat attachments, stripped before tool results reach the model, and never
  persisted as base64 in chat history.
