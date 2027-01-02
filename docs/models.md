# Models and connections

Connect an AI service, choose a chat model, and check where your requests will go.
A catalog entry describes advertised capabilities; only an actual chat verifies
that a service can answer with your account and available credit.

## Connect and choose a model

1. Open **Models**. Use the guided OpenRouter setup or configure a local/compatible
   service from Connections. Sovra starts installed local Ollama servers when
   needed; start other local servers in their own programs.
2. For a service that needs a key, open **Models → API keys**, choose the provider
   or named connection, check its address, then paste and save the key. You can
   also open the key field directly from a model that needs it. **Check key** checks whether OpenRouter
   accepts it; saving a key and checking a key are distinct actions. A saved key
   is not proof of successful inference.
3. Choose **Next: pick a chat model**, then **Use this model** on a suitable choice.
   Wait for the saved selection to be confirmed.
4. Open Chat and send a short question. If it fails, review the connection error,
   exact model ID, provider permissions, and available credit.

Suggestions use catalog prices and advertised capabilities. Estimates are not
billing guarantees, model-quality rankings, or promises that a free model will
remain available. **Browse all models** opens the full catalog. Cached results
remain visible during refresh or when a server is offline.

## Switch models in Chat

Select **Change the chat model** above the message box. Type part of a model or
provider name to search all connected chat models. Clear the search to see the
list again. Scroll through the results and choose **Show more models** to see
the next 30. The current model stays named above the search box.

Select a model to return to Chat. Its name appears above your draft once the
change is confirmed. Switching starts fresh provider history. **Cancel change**
or Escape returns to the same draft without switching. If no other models are
listed, open **Models** to connect a service or refresh its list.

## A focused Models home

**Models** opens on **Your chat AI**. Once connected, it shows **Ready to answer in
Chat**, the AI's name, estimated message cost and advertised strengths. **Go to
chat** is the primary action.
**Change model** reveals a searchable list of ready alternatives; **Cancel change**
closes it without changing your selection. A choice stays pending until the runtime
confirms it. Switching starts fresh provider history, explained beside the choice.
Until a chat AI is ready, the same place shows the next setup step instead.
In a narrow window, Models tightens the spacing in the setup steps and uses
more compact recommendation cards to keep **Use this model** and **Go to chat**
within reach.

Under the chat AI are **How long your chat AI thinks** and **Choose an AI by how
hard the question is** ([Your chat AI](#your-chat-ai)). While setup is unfinished
they sit below the setup steps.
**Models for files (optional)** reveals the existing picture, audio and document
assignments. A chat model with image input handles pictures automatically unless you choose a separate picture model. The tour stays in the page header.

The page ends with **Browse all models**. **Open the full list** there, or
**Browse all models** in the page header, opens the advanced catalogue, including
connections, filters, favourites and comparisons. **Back to Models** returns to
your chat AI. Opening **Models** again always starts at the top of the page.

## Find and choose a model

OpenRouter discovery requests `/api/v1/models?output_modalities=all`. This includes
the complete public catalog, including non-chat outputs; the default API response
would omit those. No account preference or hand-maintained model list narrows it.
The public catalog can be browsed without an API key.

The library lists **chat models** by default and labels every model by what it makes:
chat, pictures, video, voices (text to speech), speech to text, search helpers
(embeddings) or other specialist tools. The **Show** picker beside the search box lists
any other type, or every type at once.

Search names, exact IDs, creators, descriptions and connection names. Combine
provider tabs, a connection, creator, input modality, minimum context,
free/paid usage, tool calling, reasoning and structured output. Modality options
come from the catalog. Sort by name, release time,
context or reported token price. Unknown prices remain unknown; they are never
treated as free. Lists show an estimated cost per typical message; details show
exact per-million-token prices, and other pricing dimensions retain their provider
labels and units.

Favorites persist across launches. Open a row for its description, context/output
limits, modalities, capabilities, pricing and available provider metadata. Copy
its exact ID or compare up to three models. At small window sizes, details and
expanded filters use separate panels to preserve usable controls. Lists are
virtualized rather than rendering hundreds of rows at once.

**Use model** selects a text-producing model for subsequent chat requests and
persists the choice. A missing credential opens its connection settings. Models
advertised exclusively for images, video, embeddings, transcription or other
non-chat outputs remain browsable but cannot be selected as the chat assistant.
Batch-only variants (IDs ending in `:batch`) and models whose advertised context
window is under 2,048 tokens (such as tiny text-continuation models added from
**Training**) also remain browsable under **Other specialist tools**, but cannot
be recommended or selected for live chat, file reading or summaries. A saved
batch choice asks you to choose a model without `:batch`; Sovra does not
silently switch to a differently priced model.
The catalog is not an image/video generation interface. Servers that do not
advertise capabilities can be tried explicitly; the server ultimately determines
what the model supports. Switching models starts fresh provider history.

Models taught on **Training** are a separate library. Small models continue
text; taught chat models are used with **Talk to it** on Training. Neither is
selectable here as the ordinary chat AI. See [Training](training.md).

<a id="my-ais"></a>

## Your chat AI

**Your chat AI** is the first part of **Models**. It shows your saved chat AI with
**Go to chat** and **Change model**. If a connection key or a model is missing, it
offers the next setup step instead. The choice is restored when Sovra starts.
Sovra has no separate My AIs page: everything it held is in this part of Models.

`/chat-ai` opens Models at this part. So do `/agents`, `/my-ais`, `/thinking` and
`/think`. Typed alone, a shortcut first explains itself in Chat; **Open your chat
AI** on that card, or Enter, opens the page. On **Skills** the card is **Use a cheap
AI for easy questions and a strong one for hard ones**.

Every control here works from a paired phone too (**More → Models**). Each
picker shows what it is set to; tapping it lists its choices on the phone, and
tapping a choice sets it on the computer. What is below the window's edge is listed
as well. **Go to chat** on the phone opens the chat there, as it does on the computer.
See [Your chat AI on a phone](remote-control.md#your-chat-ai-on-a-phone).

### Thinking levels

The chat box and **Models → How long your chat AI thinks** share one saved level:
**AI decides**, **No thinking**, **Think a little**, **Think**, **Think hard** or
**Think deeply**. The choice on the chat box is the one Models shows. **AI decides**
sends no thinking setting. More thinking gives steadier answers to hard questions
but is slower and costs more. Choosing a level does not change the words in the
message.

While **Choose an AI by how hard the question is** is off, a message uses that
chat level. While it is on, each difficulty keeps its own AI and its own thinking
level. The chat box says so, and changing its choice does not replace those.

Sovra translates an explicit level into that service's own parameter, and only a
value that service accepts:

| Service | What is sent |
| --- | --- |
| OpenRouter | `reasoning.effort` (`none`, `low`, `medium`, `high`, `max`), only when the model lists the `reasoning` parameter. Claude models get `minimal` instead of `none`, which OpenRouter rejects for them. |
| Anthropic | For current thinking models, adaptive thinking with `output_config.effort`. **No thinking** is the lowest effort (`low`), not a switch-off, because newer models cannot disable thinking. Models from before adaptive thinking (Claude 3.7, 4.0, 4.1, 4.5) get a token budget only for an explicit think, not for **AI decides** or **No thinking**. |
| Ollama | `reasoning_effort` only when the model lists thinking: `none`, `low`, `medium`, or `high`. **Think deeply** becomes `high`. Other models get nothing. This stays true even when the model id contains `grok`. |
| Other compatible servers | `reasoning_effort` named `none`, `low`, `medium`, `high`, or `max`. |
| Grok and xAI, on OpenRouter and on other compatible servers | See the Grok table. The parameter is `reasoning.effort` on OpenRouter (and only when the model lists `reasoning`) and `reasoning_effort` on a compatible server. |

| Grok model | No thinking | Think deeply | Other explicit levels |
| --- | --- | --- | --- |
| `grok-3`, `grok-4`, `grok-4-fast-reasoning`, or a multi-agent Grok | nothing is sent | nothing is sent | nothing is sent |
| `grok-4.3` | `none` | `high` | `low`, `medium`, `high` |
| `grok-4.5` | `low` | `high` | `low`, `medium`, `high` |
| `grok-4.6` and later (`grok-4.6` through `grok-4.9`, and `grok-5` and later majors) | `low` | `xhigh` | `low`, `medium`, `high` |
| Any other id containing `grok` (`grok-3-mini`, `grok-4.20` that is not multi-agent, and anything the guide does not list) | `low` | `high` | `low`, `medium`, `high` |

`grok-3`, `grok-4` and `grok-4-fast-reasoning` reject the field. On a multi-agent
Grok the same field means how many agents run, not how deeply one thinks, so
Sovra leaves it unset. `grok-4.5` and later cannot turn thinking off, so **No
thinking** uses their lowest effort. `xhigh` is only sent where the current xAI
reasoning guide accepts it. Those names never appear in the picker.

Structured background requests (memory notes, file summaries) never get a thinking
setting.

### Choose an AI by how hard the question is

Turn on **Choose an AI by how hard the question is** to use up to three AIs: one
for **simple** questions (greetings, quick facts), one for **medium** questions
(emails, summaries, explanations) and one for **complex** questions (code, maths,
plans, research). Each has its own thinking level; by default simple questions do
not think and complex questions think hard. A difficulty left on **Use my chat AI**
uses the chat model at that difficulty's thinking level, so "think hard for complex
questions" works with a single AI too. Each reply's model label says which
difficulty and thinking level answered it and why, for example
*Complex question · Think hard (it contains code)*.

Every message is sorted before it is sent:

- **Quick rules** (always available, instant): words such as "think hard",
  "step by step", "quickly" or "briefly" choose for you; a greeting is simple; pasted
  code, a proof or a very long request is complex; otherwise length and telling
  words decide.
- **Laya, on this computer**: [Laya](https://github.com/NandhaKishorM/laya) is a
  small Apache-2.0 decision model from Convai Innovations. Its multilingual
  checkpoint (mmBERT-base, 322M parameters, 100+ languages) runs inside the Sovra
  executable through the pure-Rust [`laya-candle`](https://crates.io/crates/laya-candle)
  port; there is no server, Python or separate program. **Download Laya** fetches its
  files once (about 680 MB, fixed revision, SHA-256 checked) into the app data folder.
  It loads in about two seconds, takes about 1.3 GB of memory while messages are sorted
  by it, and rates a message in roughly a quarter of a second on a laptop processor.
  The memory is free again when you switch sorting off or choose the quick rules.
  The quick rules still decide unmistakable cases, a firm "complex" verdict is never
  lowered, and if Laya is missing, unsure, or takes longer than 1.5 seconds, the quick
  rules answer instead. Laya's raw checkpoints are not
  tuned for difficulty, so Sovra maps its scores onto the three tiers using bands
  measured on real prompts.

**Try a question** shows where a question would go without sending it to any AI.
A difficulty whose AI cannot be prepared (for example, its connection was removed)
falls back to the chat model instead of failing. Choices are saved with your other
model preferences.

## Connections

Open **Connections**. **An online AI** is OpenRouter. **An AI on this computer**
is local Ollama. **Another compatible service** is Anthropic, Ollama cloud, and
any OpenAI-compatible server. **Microsoft Foundry (Azure)** is greyed out as
**Coming soon** and cannot be opened yet ([roadmap](roadmap.md#model-connections)).
Service type (protocol),
how the key is sent (authentication), wait time and other headers sit behind
**Show technical options**. Use the API base, not a web dashboard URL. Reverse-proxy path
prefixes are preserved. Common full endpoint suffixes are normalized.

| Service | Where | Base URL example | Protocol | Authentication |
| --- | --- | --- | --- | --- |
| OpenRouter | An online AI | `https://openrouter.ai/api/v1` | OpenRouter | Bearer API key for chat |
| Ollama on this computer | An AI on this computer | `http://localhost:11434` | Ollama | None by default |
| Ollama cloud | Models → API keys → Ollama cloud API key | `https://ollama.com` | Ollama | Bearer API key |
| Anthropic Messages | Models → API keys → Anthropic API key | `https://api.anthropic.com` | Anthropic | `x-api-key` |
| Other OpenAI-compatible server | Another compatible service | `https://your-server.example/prefix/v1` | OpenAI-compatible | None, Bearer, or a named API-key header |

Compatible servers use `/models` for discovery and `/chat/completions` for chat.
The preset cannot guarantee compatibility with every gateway: an endpoint that
only implements Responses, Gemini, Azure deployment-specific routes or OAuth
needs its matching adapter. Optional OpenAI organization/project headers and a
custom API-key header name are supported. The timeout is configurable
between 5 and 600 seconds for individual catalog and connection requests. Local
presets default to 600 seconds, and chat turns on loopback Ollama/compatible
connections allow at least ten minutes even with an older saved wait setting.
**Show technical options** also controls streaming and the token-limit field;
the GPT4All preset uses complete replies and `max_tokens`.
See [local model servers](local-models.md) for all 16 alternatives, their official
API references, and version-specific ports and setup requirements.

### If your internet drops during a reply

Chat shows **Sovra is thinking…** as a plain line while waiting for the first result. When two
attempts have brought no answer, it says **No answer yet. Trying again…** and how
long it has been. If the connection drops after work has appeared, you’ll see
**Reconnecting…**. Leave the conversation running. You can switch
chats or press **Stop** to cancel. A paired phone shows the conversation running
on your computer. If you see “OpenRouter request failed before the server returned
a response”, the computer lost contact with the AI service before receiving
response headers. The phone can still be connected to the computer.

Sovra retries the current model request with completed steps included. This keeps
earlier searches and edits from running again. The service may have received and
billed an earlier attempt even if its reply never reached Sovra. Once a model call
has started returning output, Sovra keeps the partial reply and avoids replaying
that call. Check the last step before asking Sovra to continue.

For a temporary failure, the first wait is about two seconds. Later waits grow
to about ten seconds, with up to ten retries per call, including at most three
for timeouts. A service can ask for a longer pause, up to 15 minutes. If the
computer reports no route to the service, cannot resolve its name, or loses
the OpenRouter connection before the response headers arrive, Sovra tries
for up to an hour with pauses of at most 30 seconds. Check the key or
account if the service refuses access or reports insufficient credit.

When Sovra gives up, or the reply breaks off, the chat says so in a paragraph of
its own: the AI stopped before it was finished, or didn’t answer, and your message
is kept. Try again, or choose another model. The words after **From the AI’s
service** are the service’s own message, for whoever helps you. A refused key, a
reply that needs more credit than you have and a lost OpenRouter connection are
explained instead.

The AI can be working before any words appear. In ordinary chat, each attempt allows 30 seconds
to connect and normally ten minutes between reads. For streaming OpenRouter
requests the read limit is the configured timeout or two minutes, whichever is
longer. Keep-alives count. An attempt has up to 15 minutes to produce its first
output. After output starts, the chat timeout measures gaps in progress.
A long file-writing request in chat can also continue while it makes progress.

[Deep research](agent-loop.md#deep-research-in-chat) uses a separate one-hour
idle limit for each helper and its model reads. The connection setting does
not cap the whole run. Connecting still has a 30-second limit. Web services
and model providers can end a request sooner.

**Check connection** verifies discovery and, for OpenRouter, the key endpoint; it
does not send a paid inference request. Saving is also possible when discovery
is unsupported. Use **Add a model by name** on that connection to supply an exact
deployment/model ID, optional context and explicit tool capability. A manual
entry overrides discovered metadata for the same ID. Removing it restores normal
discovery. Removing a connection never deletes models from its server.

Keys are masked in forms. Installed/release builds use the operating system
credential store (`keyring`); debug `SOVRA_DEV=1` uses separate development files
([storage details](configuration.md)). Configuration and cached catalogs contain no API keys. A blank
key keeps the saved key. A replacement overwrites it; **Clear the saved key**
removes the saved override. Save errors keep the draft available for correction.
Changing protocol, destination or authentication requires re-entering or clearing
an existing credential. HTTP redirects are disabled to prevent credential
forwarding. Environment keys `OPENROUTER_API_KEY` and `OLLAMA_API_KEY` apply only to
their built-in connection identity, protocol and default URL. A saved key takes
precedence; clearing it can reveal the environment fallback.

### If Sovra is closed during a reply

A reply does not go on while Sovra is closed, and Sovra does not ask again by
itself when you open it. If the AI had begun, the chat says so: Sovra was closed
before the reply was finished, or no answer was saved. A step that Sovra was closed
in the middle of reads **Not finished**, and the list of steps is open. The step may
have done its work or not. The AI gets the words of the chat with your next message,
and not those steps. So read them first, then say what is left to do. When the reply
was building a [workflow](workflows.md#say-what-you-want), what was made is kept. Open the
workflow and say in the chat beside it what is missing.
The steps read the same when you press **Stop** in the middle of one. While a
reply runs through many steps, Sovra saves the chat at most every 5 seconds (or
ten times as long as the last save took); your message, the end of a reply, a
failure, **Stop**, closing, and locking save right away. Leaving a chat and
coming back to it stops nothing.

## Ollama

Install Ollama once. For a selected local HTTP loopback connection, Sovra checks
the server and starts `ollama serve` if needed. Connection checks, refreshes and
explicit downloads also prepare the server. Startup waits up to 30 seconds and
reports missing installations or startup failures. Remote servers, HTTPS and
reverse-proxy paths remain externally managed. Existing services stay running
when Sovra quits; servers started by Sovra belong to its runtime.

Discovery uses `/api/tags` and bounded
`/api/show` requests for context (including any Modelfile `num_ctx` limit), model
family, parameter size, quantization and capabilities. Advertised maximum context
can still exceed a server's runtime environment limit. A detail lookup failure
does not hide an installed model, and capabilities already listed by `/api/tags`
are kept if `/api/show` omits them.

Direct Anthropic connections advertise tool calling alongside any capabilities
returned by `/v1/models`. OpenAI-compatible discovery reads advertised context and
output limits from common fields (`context_length`, `max_model_len`,
`loaded_context_length`, `max_context_length`, `meta.n_ctx_train`,
`max_output_tokens`, and `max_completion_tokens`).

In the Ollama tab, select a server and click **Download a model** to browse the
live [`ollama.com/library`](https://ollama.com/library) catalog filtered to your
computer's memory and graphics memory (with **Refresh library** to update and a
cached copy for offline use), or enter an exact model tag below. Sizes already
installed on that server are marked **Installed**. Downloads occur on that
server and can be several GB. Progress streams into the Models view; successful
completion refreshes its catalog. Cancel closes the download connection. Ollama
may keep partial layers for a later retry. Editing or removing the destination
also cancels its in-flight download.

## Storage and implementation

Metadata/preferences live under the OS app-data directory in `models/`, with a
`connections.json` file and per-connection `catalogs/` files. Writes replace files
atomically; Unix files are created with mode `0600`. Fresh OpenRouter cache is
reused for up to 15 minutes on startup; explicit Refresh always fetches again.
Other connections are rediscovered on startup. Failed refreshes retain the last
successful result and an error status. Full catalog responses are bounded at
32 MB; Ollama progress records at 1 MB.

`sovra-core::models` owns the protocol, filters and reducer. `sovra-providers`
owns HTTP, keychain and metadata storage behind `ModelProvider`;
`sovra-runtime` owns background tasks, cancellation and selected execution;
`sovra-adk` configures provider clients; `sovra-ui` renders native controls.
No network or keychain work runs on the UI thread. Development uses the
one-shot [native launch](development.md) (`cargo xtask dev`; re-run after edits).

## Native structured results

Supported tools can return cards, confirmations, tables, alerts, progress,
a map of places, pictures, and simple bar or line charts through AG-UI surface
events. GPUI renders the supported components without a WebView. Buttons send
their visible label as a follow-up prompt in the same session, and choosing a
place sends only that place's name. A picture always keeps a name a person can
read, even when the picture itself cannot be shown. A chart is a comparison of
labeled numbers. Ordinary greetings and explanations stay as text. The built-in
MCP sample also demonstrates a native card. Arbitrary remote AG-UI endpoints
and browser-only widgets are not exposed.
See [MCP servers](connected-services.md) and [Teams and artifacts](teams-and-artifacts.md).
