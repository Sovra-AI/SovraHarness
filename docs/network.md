# Network access and local operation

Sovra stores workspace data on this computer, but model calls and connected tools
can send content elsewhere. Choosing a local chat model does not disable other
connections. Data locations and credentials are described in
[Configuration](configuration.md) and [Security](../SECURITY.md).

## Network destinations

This inventory covers the application integrations in the current code. Custom
provider URLs, MCP servers, terminal commands, and generated websites can contact
additional destinations; it is not a network allowlist.

| Connection | When it is used | Data and controls |
| --- | --- | --- |
| OpenRouter (`https://openrouter.ai/api/v1`) | Catalog refresh for the built-in connection, which is present until you remove it; inference after selecting its model | At startup the model list is requested unless a saved catalog is less than 15 minutes old. That list does not need a key. A saved key, or `OPENROUTER_API_KEY` on this default address, is sent with the list and with inference. Remove the connection to stop the list request; choose another model to stop inference. |
| Ollama (`http://localhost:11434` by default) | Catalog discovery, inference, optional embeddings, explicit model pulls, and **Add to Ollama** on the Training page | Chat, embeddings and pulls use the configured server. The built-in connection asks that server for its model list at every startup. A pull asks the server to download a model, which may use the Internet. Sovra starts an installed Ollama only when that connection is the one in use and its address is plain `http` on this computer. **Add to Ollama** always uses the default local Ollama, not a custom server: it sends the finished model as a GGUF file, then asks Ollama to write one token to check that it runs. |
| Your storage bucket (the address you give on the Training page) | **Back up now**, or a finished run with **Back up finished models** on | One signed upload per file: a finished model trained here, its GGUF form and a short description. Nothing else is sent and nothing is read back. The address must be `https://` unless it is on this computer. Off until you save a bucket. See [Training](training.md#back-up-to-your-own-storage-bucket). |
| OpenAI-compatible and Anthropic endpoints | When configured and used, also by a step of a [workflow](workflows.md#ask-the-ai) that asks the AI, at a set time too | Model inputs go to the configured URL. Check the destination before saving a connection. |
| Gemini (`generativelanguage.googleapis.com`) | Chat only when no model is selected in Models and a Gemini key is set | Model inputs. `GEMINI_API_KEY` is used first; a blank value does not hide `GOOGLE_API_KEY`. A model selected in Models is used instead and does not call Gemini. Unset both variables to stop this path. |
| Mwmbl (`api.mwmbl.org`), English Wikipedia (`en.wikipedia.org`), optional SearXNG | Helper web search and Code search; scheduled research | Search queries. **Web search** under Settings → Memory & tools starts on and covers chat, Code and scheduled research. While it is off, Chrome opens only when the person asks for it in a chat. `SOVRA_SEARXNG_URL` adds one more source and does not turn the others off. |
| Public web pages | Reading a chosen search result | Requests to the selected URLs. Before the request, on every redirect, and after DNS, the reader refuses this computer, loopback, link-local, private, and other non-public addresses. |
| Google OAuth and APIs | Sign-in and connected Google tools | Consent, mail drafts, calendar events, contacts, tasks, and requested files. Disconnect or disable individual services. |
| Microsoft sign-in and Graph | Sign-in and enabled Microsoft tools | Account consent and requested mail, calendar, files and other enabled service data. Disconnect in Connections; see [Microsoft 365](microsoft-365.md). |
| MySQL setup | Setting up MySQL the first time | Downloads fixed MySQL Community Server archives from Oracle and, on Linux, supporting libraries from Debian. Sovra checks each download against its pinned SHA-256. The installed MySQL server communicates over a private Unix socket. See [Storage on this computer](local-storage.md). |
| Online storage places | Linking, checking, browsing, reading or explicitly enabled saves | Requests go to the configured S3, Azure Blob or WebDAV destination. S3 and Azure addresses must be `https://`, except on this computer. WebDAV may also use plain `http://` on a home-network address. These connections are separate from training backups. See [Online storage](online-storage.md). |
| Public GitHub bug reports | A click on the crash notice or **Settings → Bug reports**, or explicit automatic-report consent | Sovra version, platform and Sovra source location when available. In-app posting uses the connected account. See [Bug reports](bug-reports.md). |
| GitHub OAuth and REST | Device sign-in, token validation, and GitHub tools | Account/repository operations. Disconnect in Sovra; revoke the token on GitHub to remove server-side access. |
| Public phone releases on GitHub | When you choose to install the phone app or check again | Public release metadata for the selected phone. No GitHub credentials, chat or device data are sent. Your phone opens the installation link. [Phone access](remote-control.md#install-the-phone-app). |
| WhatsApp Web and Telegram Bot API | While linked, including incoming messages and approved sends | Messaging content and account/session information. Unlink to stop the connection. |
| Group peers, discovery, and encrypted relays | Starts at launch when the device key can be read, before any group is joined. One connection then stays open to each online group computer, with a QUIC keep-alive about every 5 seconds. Same-room codes can also announce on the local network except in relay-only mode. When multicast is blocked, the person can use a private invite link instead | Encrypted group traffic. Internet reach is the default: lookup uses `dns.iroh.link`, and the relays are `use1-1`, `usw1-1`, `euc1-1` and `aps1-1.relay.n0.iroh.link`. They see this computer's public key and network addresses, not group content. **Relay settings…** can use one relay you run instead. `SOVRA_GROUP_REACH=local` is direct connections only. `SOVRA_GROUP_REACH=relay` sends every packet through a relay and never connects directly. A chat's question goes to a group's computers only when the chat uses that group and **Ask this group from my chats** is on for it. Pressing **Ask group** sends that one question to the open group. With **Borrow an AI when this computer has none** on, chat text can go to a computer that has **Lend this computer's AI** on, but only when this computer has neither a selected model nor a Gemini key. |
| Group training: helping | While a run started with **Train with my group** is running, with group computers that have **Help the group train** on or were chosen by hand | To helpers: pieces of the chosen text (up to 4,096 bytes each), the current model values and the settings for that piece. Back to the owner: an update made of numbers. Uses the group connection; no other destination. **Pause**, **Carry on without my group**, **Stop helping** and turning the Groups switch off stop it. After a restart nothing is sent until **Resume**, and then only to the group of that run. See [Training](training.md#privacy-and-consent). |
| Group training: model delivery | After a shared run finishes, or after the person shares a model with one group, chosen by name when there are several. Each member also asks the others at startup, when **Training** opens, about every 30 seconds for computers that are online, and about every 2 minutes for the rest | Finished model files (at most 16 MiB, in parts of up to 2 MiB) and their descriptions, to current members of that one group only. Each computer fetches the file itself and checks it before keeping it. Leaving the group stops it. The built-in small-model route downloads no starting model; the separate chat-model route uses Hugging Face as listed below. |
| Phone-control peers, discovery, and encrypted relays | While phone access is on. After a phone is paired, listening comes back at launch until the last phone disconnects. With no paired phone, it listens only during setup | Remote-control traffic, plus a QUIC keep-alive every 10 seconds to each connected phone. Internet reach publishes this computer's key, relay and direct addresses, including a router-mapped port, at `https://dns.iroh.link/pkarr`, and listens on n0's public relays. `SOVRA_REMOTE_RELAY` replaces those relays but still publishes through `dns.iroh.link`. `SOVRA_REMOTE_REACH=local` drops discovery and relays. It does not turn phone access on. |
| Hugging Face (`huggingface.co` and its download servers) | Only after **Download Laya** on Models | A one-time download of about 680 MB of Laya's files from a fixed revision of `convaiinnovations/laya`. Every file is checked against its SHA-256 before use. No messages or account details are sent. **Delete Laya** removes the files; after that, sorting uses the quick rules. |
| Hugging Face (`huggingface.co` and its download servers) | Only after **Download and teach** or **Download** under **Teach a real AI model** on Training | A download of the chosen model's files from a fixed revision: about 271 MB (SmolLM2 135M), 726 MB (SmolLM2 360M) or 995 MB (Qwen2.5 0.5B). A paused or interrupted download asks for the rest of that file; if the server sends the whole file again, that file starts over. Every file is checked against its pinned size and SHA-256 before use. No text, messages or account details are sent. **Remove download** deletes the files. |
| Plugin repositories and catalogs | Installing a plugin, loading a catalog or checking for updates | Public package metadata and files, including pinned dependencies when declared. Redirects are not followed. Approved plugin code may use HTTPS on port 443 to its declared public host names only; this computer and the local network are refused after DNS. Interactive pages use the host bridge, not unrestricted browser networking. See [Plugins](plugins.md) and [Plugin workspaces](plugin-workspaces.md). |
| Voice package on GitHub Releases | **Download Voice** | Pinned speech executables and model files from `k2-fsa/sherpa-onnx`, checked before use. Recording and speech processing run locally after setup. See [Voice](voice.md). |
| Sovra update feed (`github.com/Sovra-AI/SovraHarness` releases) | Quietly every few hours and when **Check for updates** is used by existing installs | Version metadata and, if available, an installer package. Binary release publishing is paused; source builds get changes by pulling and rebuilding. No chats, files or account details are sent. See [Notifications and updates](notifications.md). |
| A selected search-helper service | After explicitly choosing a service for meaning search | Saved details or authorized folder passages and queries go to that service. **Built into Sovra** uses no service request. See [Meaning search](skills-and-file-knowledge.md#meaning-search). |
| Remote MCP servers | Reconnecting configured services as soon as Sovra starts, calling enabled tools in a chat, and steps of a [workflow](workflows.md) that use the service, also at a set time with nobody there | Tool arguments and configured credentials. A workflow's step asks the service for its list of tools before each call. Workflows use a service only as far as you allowed under Connections. Disable or remove the service. Local MCP programs have their own network access. |
| The sign-in service a remote MCP server names | Signing in, and renewing access: shortly before it ends, or once when the server refuses it | Sovra's name, a one-time code or the saved renewal secret, and which server it is for. Remove the server to stop it. See [A sign-in that lasts](connected-services.md#a-sign-in-that-lasts). |
| OpenStreetMap tiles (`https://tile.openstreetmap.org`) | Only when a chat reply shows places with valid coordinates | Integer map tile coordinates (`z/x/y`) only; no prompt, place name, or chat text is sent. Tiles are cached on disk for 7 days (up to 500 tiles) with at most 2 concurrent requests and visible `© OpenStreetMap contributors` attribution. |
| jsDelivr and cdnjs | Making or opening a [screen](screens.md) whose libraries or fonts are not saved yet | Library names and versions, downloaded by Sovra. The screen itself has no internet. |
| jsDelivr | Opening a Mermaid artifact in the browser | The browser downloads the Mermaid script. Review generated web content for its own external resources. |

Implementation: [composition root](../crates/sovra-app/src/main.rs),
[provider adapters](../crates/sovra-providers/src),
[search sources](../crates/sovra-adk/src/web_search/sources.rs),
[group transport](../crates/sovra-mesh/src), and
[browser previews](../crates/sovra-core/src/artifacts.rs).

Sorting messages by difficulty runs inside the Sovra executable and sends no routing
requests to a separate service. Laya, the optional sorting AI, also runs inside the
executable, on this computer's processor; only its files are downloaded, once.

## Configure local operation

1. Install a local model server with the models you need already available.
   Sovra starts installed Ollama on the selected loopback address when needed;
   start other programs separately. See [local model setup](local-models.md).
2. Choose its local connection in Models and remove unused remote connections,
   including the default OpenRouter connection if you do not want catalog requests.
3. Turn off **Web search** under Settings → Memory & tools. That switch also covers Sovra's own helper in Code and scheduled research: those tasks wait and send nothing while it is off. Claude, Codex, Grok, OpenCode and Antigravity have [web tools of their own](code-tab.md#web-search-off-in-other-programs) and need their maker's service, so do not choose them for local operation.
4. Leave Laya downloaded or use the quick rules; neither sends your messages anywhere.
5. Leave unused cloud credentials and `SOVRA_SEARXNG_URL` unset.
6. Disconnect messaging, Google, Microsoft, GitHub, online storage and remote MCP services. Review local
   MCP programs and terminal commands separately; they are not network sandboxes.
7. Keep **Built into Sovra** selected for meaning search, or choose a local
   embedding service. A remote search helper sends text and queries to that service.
8. Set `SOVRA_GROUP_REACH=local` before launch if you want no Internet discovery or relays. Not joining a group does not stop that startup contact, and `SOVRA_GROUP_REACH=relay` still uses a relay. Keep phone access off. `SOVRA_REMOTE_REACH=local` is what drops phone discovery; `SOVRA_REMOTE_RELAY` alone still publishes through `dns.iroh.link`. Avoid browser previews that load external resources.

Download any chat model, Laya or Voice files you need before going offline.
Avoid plugin installs and updates, model pulls, training bucket backups and
computer-pool jobs while expecting local-only operation.

These settings control known integration paths. They do not provide a global
"offline mode" or prevent arbitrary commands or web content from networking.
Verify traffic in your deployment environment before relying on isolation.
Sovra checks the update feed by itself, including a copy built from source. See
[Notifications and updates](notifications.md).
