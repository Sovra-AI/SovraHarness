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
| OpenRouter (`openrouter.ai`) | Catalog refresh for the default connection; inference after selecting its model | Catalog metadata and, for inference, model inputs. Remove the connection to stop its catalog refresh; choose another model to stop using its inference. |
| Ollama (`localhost:11434` by default) | Catalog discovery, inference, optional embeddings, explicit model pulls, and **Add to Ollama** on the Training page | Content goes to the configured server. A model pull asks that server to download a model; its downloads may use the Internet. **Add to Ollama** sends a finished model as a GGUF file to the Ollama on this computer only, then asks it to write one byte to check the model runs. |
| Your storage bucket (the address you give on the Training page) | **Back up now**, or a finished run with **Back up finished models** on | One signed upload per file: a finished model trained here, its GGUF form and a short description. Nothing else is sent and nothing is read back. The address must be `https://` unless it is on this computer. Off until you save a bucket. See [Training](training.md#back-up-to-your-own-storage-bucket). |
| OpenAI-compatible and Anthropic endpoints | When configured and used | Model inputs go to the configured URL. Check the destination before saving a connection. |
| Gemini | Agent fallback when `GEMINI_API_KEY` or `GOOGLE_API_KEY` is configured | Model inputs. Remove unused environment credentials. |
| MWMBL, English Wikipedia, optional SearXNG | Helper web search; scheduled research jobs | Search queries. Ordinary helper web search starts enabled; turn it off in helper settings. Review or remove scheduled research separately. |
| Public web pages | Reading search results | Requests to the selected URLs. The web reader checks addresses and refuses private/loopback destinations. |
| Google OAuth and APIs | Sign-in and connected Google tools | Consent, drafts, events, tasks, and requested files. Disconnect or disable individual services. |
| Microsoft sign-in and Graph | Sign-in and enabled Microsoft tools | Account consent and requested mail, calendar, files and other enabled service data. Disconnect in Connections; see [Microsoft 365](microsoft-365.md). |
| Online storage places | Linking, checking, browsing, reading or explicitly enabled saves | Requests go to the configured S3, Azure Blob or WebDAV destination. These connections are separate from training backups. See [Online storage](online-storage.md). |
| GitHub OAuth and REST | Device sign-in, token validation, and GitHub tools | Account/repository operations. Disconnect in Sovra; revoke the token on GitHub to remove server-side access. |
| WhatsApp Web and Telegram Bot API | While linked, including incoming messages and approved sends | Messaging content and account/session information. Unlink to stop the connection. |
| Group peers, discovery, and encrypted relays | Group transport startup and synchronization. One connection stays open to each online group computer, with a small keep-alive every few seconds | Peer metadata and encrypted group traffic. The relay and the lookup service see this computer's public key and network addresses, not group content. `SOVRA_GROUP_REACH=local` removes Internet discovery and relays, but still permits direct peer traffic. |
| Group training: helping | While a run started with **Train with my group** is running, with group computers that have **Help the group train** on or were chosen by hand | To helpers: pieces of the chosen text (up to 4,096 bytes each), the current model values and the settings for that piece. Back to the owner: an update made of numbers. Uses the group connection; no other destination. **Pause**, **Carry on without my group**, **Stop helping** and turning the Groups switch off stop it. The owner's grant is never saved, so nothing is shared after a restart until a new run is started with the group. See [Training](training.md#privacy-and-consent). |
| Group training: model delivery | After a shared run finishes or **Share with my group**; every member's computer also asks the others for new models at start, when **Training** opens, and about every 30 seconds for computers seen recently | Finished model files (at most 16 MiB, in parts of up to 2 MiB) and their descriptions, to current group members only. Each computer fetches the file itself and checks it before keeping it. Leaving the group stops it. The built-in small-model route downloads no starting model; the separate chat-model route uses Hugging Face as listed below. |
| Phone-control peers, discovery, and encrypted relays | While phone access is enabled: from launch once a phone is paired, until **Stop phone control** | Remote-control traffic, plus a QUIC keep-alive every 10 seconds to each connected phone. The lookup service holds this computer's key, relay and direct addresses (including a router-mapped port) so a paired phone can dial it directly. `SOVRA_REMOTE_REACH=local` limits reach; it does not enable access. |
| Hugging Face (`huggingface.co` and its download servers) | Only after **Download Laya** on My AIs | A one-time download of about 680 MB of Laya's files from a fixed revision of `convaiinnovations/laya`. Every file is checked against its SHA-256 before use. No messages or account details are sent. **Delete Laya** removes the files; after that, sorting uses the quick rules. |
| Hugging Face (`huggingface.co` and its download servers) | Only after **Download and teach** or **Download** under **Teach a real AI model** on Training | A one-time download of the chosen model's files from a fixed revision: about 271 MB (SmolLM2 135M), 726 MB (SmolLM2 360M) or 995 MB (Qwen2.5 0.5B). A paused or interrupted download asks only for the rest of a file. Every file is checked against its pinned size and SHA-256 before use. No text, messages or account details are sent. **Remove download** deletes the files. |
| Plugin repositories and catalogs | Installing a plugin, loading a catalog or checking for updates | Public package metadata and files, including pinned dependencies when declared. Approved plugin tools may reach their declared network hosts. Interactive pages use the host bridge, not unrestricted browser networking. See [Plugins](plugins.md) and [Plugin workspaces](plugin-workspaces.md). |
| Voice package on GitHub Releases | **Download Voice** | Pinned speech executables and model files from `k2-fsa/sherpa-onnx`, checked before use. Recording and speech processing run locally after setup. See [Voice](voice.md). |
| Sovra update feed (`github.com/Sovra-AI/SovraHarness` releases) | An installed copy, quietly every few hours and when **Check for updates** is used | Version metadata and the new installer package. No chats, files or account details are sent. A copy built from source never contacts the feed. See [Notifications and updates](notifications.md). |
| A selected search-helper service | After explicitly choosing a service for meaning search | Saved details or authorized folder passages and queries go to that service. **Built into Sovra** uses no service request. See [Meaning search](skills-and-file-knowledge.md#meaning-search). |
| Remote MCP servers | Reconnecting configured services and calling enabled tools | Tool arguments and configured credentials. Disable or remove the service. Local MCP programs have their own network access. |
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
3. Disable helper web search and remove scheduled research tasks.
4. Leave Laya downloaded or use the quick rules; neither sends your messages anywhere.
5. Leave unused cloud credentials and `SOVRA_SEARXNG_URL` unset.
6. Disconnect messaging, Google, Microsoft, GitHub, online storage and remote MCP services. Review local
   MCP programs and terminal commands separately; they are not network sandboxes.
7. Keep **Built into Sovra** selected for meaning search, or choose a local
   embedding service. A remote search helper sends text and queries to that service.
8. Set `SOVRA_GROUP_REACH=local`; do not join a group if you want no peer traffic.
   Keep phone access off. Avoid browser previews that load external resources.

Download any chat model, Laya or Voice files you need before going offline.
Avoid plugin installs and updates, model pulls, training bucket backups and
computer-pool jobs while expecting local-only operation.

These settings control known integration paths. They do not provide a global
"offline mode" or prevent arbitrary commands or web content from networking.
Verify traffic in your deployment environment before relying on isolation.
An installed copy checks the Sovra update feed by itself. See
[Notifications and updates](notifications.md). A copy built from source does not.
