# Getting started with Sovra

Sovra is a native desktop workspace for chatting with helpers, remembering useful
details and working with your files. Your choice of model determines where chat
content is processed: a cloud connection sends it to that provider; a local
model runs on its configured computer.

## Build Sovra from source

Sovra is built on your own computer from its source code. Installers are not
published right now. One command does everything: it installs what is missing,
downloads the source to a `SovraHarness` folder in your home folder, builds the
app and prints where it is. The first build takes 20–60 minutes; later builds
are faster.

| Your computer | Open | Paste this and press Enter |
| --- | --- | --- |
| Mac with an Apple chip | **Terminal** | `curl -fsSL https://raw.githubusercontent.com/Sovra-AI/SovraHarness/main/scripts/build-macos.sh \| bash` |
| Windows, 64-bit | **PowerShell** | `irm https://raw.githubusercontent.com/Sovra-AI/SovraHarness/main/scripts/build-windows.ps1 \| iex` |
| Linux, 64-bit (Ubuntu or Debian) | **Terminal** | `curl -fsSL https://raw.githubusercontent.com/Sovra-AI/SovraHarness/main/scripts/build-linux.sh \| bash` |

What each command installs when it is missing:

- **Mac:** the Xcode command-line tools (a window asks you to install them; run
  the command again afterwards) and Rust.
- **Windows:** Git, the Visual Studio C++ build tools and Rust, through
  `winget`. Windows may ask for permission. Plugin workspaces also need
  Microsoft Edge WebView2, which Windows 10 and 11 normally have.
- **Linux:** the system libraries listed in
  [install-linux-deps.sh](../scripts/install-linux-deps.sh), including
  WebKitGTK 4.1 for plugin workspaces, then Rust. Ubuntu may ask for your
  password.

The command ends by printing where Sovra is, for example
`~/SovraHarness/target/release/sovra` (`sovra.exe` on Windows). Run that to
start Sovra. To update, run the same command again: it downloads the newest
source and rebuilds. If you already have the source, run
`./scripts/build-macos.sh`, `./scripts/build-linux.sh` or
`scripts\build-windows.ps1` from inside it. Set `SOVRA_SOURCE_DIR` to use a
different folder.

### Linux: plugin workspaces need X11

Use an **X11** desktop session. Save any open work and sign out. On Ubuntu's
sign-in screen, select your name, choose **Ubuntu on Xorg** from the session
menu, then sign in. Plugin workspaces do not currently open under Wayland.

Sovra should show its sign-in screen, where **Continue as guest** lets you try
it without an account. To try a workspace without connecting an AI, open
**Skills → Add extra tools, charts and planning boards → Try the example**.

## Launch and sign in

For a source checkout, follow [Native development](development.md) to install
the build prerequisites and run `cargo xtask dev`. The interface starts in
English. On the sign-in screen,
**English** and **العربية** switch the language; Arabic uses a right-to-left
layout. Other languages and **Text size** are in **Settings**.

Hold **Ctrl** and roll the mouse wheel up to make Sovra larger or down to
make it smaller. Release Ctrl to scroll normally. Sovra remembers your size
from 75% to 200%. To return to 100%, click the percentage beside **Text size**.
**View → Zoom In**, **Zoom Out** and **Actual Size** change that same text size.

If you see **Continue with Google**, select it and sign in with Google in your
browser. Sovra brings your workspace forward when sign-in succeeds. Your Google account
appears under **Connections → Google** as **Signed in (identity only)**. Choose
**Choose Google services** there to allow access to Gmail, Calendar, Files, Contacts or To-dos.

To create a local account on a fresh workspace, type your
name and press **Create account & start**, or choose **Continue as guest** and
use Sovra without a name, email, or password. To protect your account with a
sign-in password, check **Add an email and password (optional)** — email and
password are supplied together, with live strength feedback and a **Confirm
password** field. To encrypt Sovra's local data on this computer from the
start, check **Encrypt Sovra's local data on this computer** (reusing your
account password when set, or choosing a 15+-character encryption passphrase
for name-only signups). Press Enter in the password box
to sign in or finish creating the account. A name-only account can be reopened
with **Sign in to Sovra** and that name on this computer. A guest visit is
remembered on the next launch until you sign out. Creating an account or
signing in replaces that visit. A guest is not a second person for accepting or
ending a company decision.
Later launches restore the session or ask you to unlock/sign in. To rename your
account, add or change a password, sign out explicitly, lock Sovra (`/lock`),
or turn local data encryption on or off later, open **Settings → Account &
security** (or click your account profile in the sidebar, or run `/encryption`).
Google sign-in needs a configured desktop OAuth client; see [Google](google.md).
Local accounts share one workspace profile per OS user (use separate OS
accounts to isolate people on one computer) and do not provide company SSO;
see [Login and local encryption](login-and-server-alpha.md) and
[development](development.md#sign-in-integration-status).

## The guided tour

The first time you sign in, on an empty Chat page, a guided tour opens above
the page and walks you through Sovra in **17 short steps** grouped into
**4 chapters**. Each step opens the page it is about, explains what it is for
in everyday words, and suggests one thing to try:

- **Getting started:** **Welcome to Sovra**, **Give Sovra a brain**
  (OpenRouter, Ollama, plus automatic difficulty sorting in **Models**), and
  **Ask, speak or drop in a file** (chat, photos and documents, voice dictation
  and read-aloud).
- **Everyday work:** **See everything Sovra can do** (**Skills**), **Keep one
  project together** (**Projects** with meetings, task board, linked code and
  group sharing), **Sovra remembers & reads your folders** (**Knowledge**,
  connected folders and file map), **Saved work, custom screens & records**
  (**Artifacts**, `/build-ui` custom screens, and **Records** for company
  decisions, suppliers and plans), and **Meet your AI team** (**Team**).
- **Connect & build:** **Link your apps & storage** (Google, Microsoft 365,
  GitHub, WhatsApp, Telegram, local databases, online storage and extra tool
  servers), **Add Chrome, Voice & extra tools** (**Plugins** — **Made by
  Sovra** Chrome and Voice plus community plugins switched off until approved),
  **Put jobs on autopilot** (**Schedules** — one-time and repeating jobs, timed
  messages), **Hand over a routine task** (**Workflows** — multi-step tasks
  built in chat or step by step), **Build and fix software** (**Code** — Sovra,
  Claude, Codex, Grok, OpenCode or Antigravity, parallel sessions, terminal,
  Goals, Raspberry Pi, carry on and undo), **Share with family or a team**
  (**Groups** — invite links, roles, private notes, borrow or lend AI), and
  **Teach your own AI** (**Training** — small AI, marked folders and **Teach a
  real AI**).
- **Privacy & yours:** **Keep your data private & locked** (opens
  **Settings → Account & security** for your local account, password, optional
  local encryption and recovery key, and `/lock`), and **Make Sovra yours & use
  it anywhere** (**Settings** — personal instructions, language, look and text
  size, **This computer** phone pairing for Android and iPhone, background work
  when closing the window, bug reports and updates).

Step 2, *Give Sovra a brain*, offers two choices with numbered steps:

- **OpenRouter** (online, works on any computer): **Open OpenRouter** opens its key
  page in your browser; make a free account, create a key, copy it, then press
  **Paste my key**.
- **Ollama** (free and private, runs on this computer): **Get Ollama** opens its
  download page; install it, then press **Set up Ollama** to pick a free model.

If an AI already works, the step says so and asks you to press **Next**. If a
service is connected but no AI is chosen, press **Pick your AI**, then **Use
this model**. Click any segment in the tour progress bar to jump straight to
that step. **End tour** leaves at any point and is remembered. Until you
finish or skip it, **Take a guided tour** is at the bottom of the sidebar.
After that, press **Take a tour** in **Settings** anytime to watch it again.

## Find a setting

Open **Settings** or type `/settings` in chat. Browse the page or type in
**Find a setting**. Try **phone** to find **This computer**, **password** for
**Account & security**, or a language name to narrow the list of languages.
Choose **Back to Settings** to return to the same results. If nothing matches,
try a shorter word or choose **Clear search** to see everything again.

**Chat** has personal instructions, reply style, memory and tools. **Advanced**
has Development mode, Terminal and the optional server connection. **About**
has the version, bug reports and what happens when you close Sovra.

## Send your first message

On an empty Chat, before an AI is ready, Sovra shows **First, connect an AI**.

Once an AI is ready, the Sovra bird says one thing it can do for you. Press **Try it**
to put the start of that message in the box and finish it in your own words, or
**Something else** for another idea. Nothing is sent until you send it.

Press **New Chat** at the top of the chat list, the pencil button when the
sidebar is only a narrow rail, or **Start your first chat** when that list is
empty. You can also send `/new` or `/new-chat` and choose **Start fresh chat**.
Chat opens with an empty
message box, and the cursor is in that box, so the next keys you type go there
even if you were on another page or in another field. An empty chat that still
has the title **New chat**, has no messages, and is not a helper chat is used
again instead of starting a second one. Words you typed but did not send are
cleared. A chat you already sent, renamed, or filled with helpers starts a
separate chat. Opening an older chat from the list does not move the cursor
into the box.

1. Press **Connect an AI**, or **Use a free AI on this computer**. You can also
   open **Models**. The guided path offers OpenRouter; local servers and
   compatible services are also supported. To enter a provider key directly, open
   **Models → API keys** and choose the service.
2. When a service is connected, press **Pick your AI**, choose a chat model,
   then **Use this model**. If the model still needs a key, press **Add your key**.
3. Ask a simple question in Chat. A successful connection check alone does not
   prove that the provider allows inference or has available credit.
4. Open **Skills** and choose **Help & examples**. Pick a suggestion, edit
   the words and press Send. You can also type `group` in Chat to see what you
   can do with [Groups](groups.md), even before connecting an AI.

The [Models guide](models.md) explains keys, discovery, costs and capabilities.
Install Ollama once; Sovra starts its local server when you test, refresh,
download or use a model. Other local programs need their server started
separately. See [local model setup](local-models.md) for presets and troubleshooting.
A local chat model alone does not disable web search, remote
tools or group networking; see [network destinations](network.md#network-destinations).
**Web search** under **Settings → Memory & tools** turns web lookups off for chat, Code and
[scheduled tasks](schedules.md#when-web-search-is-off). [Chrome](plugins.md#chrome) then opens
only when you ask for it in a chat.

### Move around a long conversation

When a chat is taller than the window, a scrollbar stays visible along the edge
so you can see where you are and drag to any spot. Earlier messages load
automatically as you scroll near the top.

Floating controls in the bottom corner give you one-click jumps:

- **Jump to top** loads every earlier message and takes you back to the start.
- **Previous message** and **Next message** step one message at a time, with a
  message counter between them when the window has room.
- **Jump to latest** appears whenever you scroll up and returns you to the
  newest message. In a narrow chat, look for the down arrow pointing at a line.

When there is very little space above the message box, the floating controls
hide so you can still press buttons in the conversation. Use the scrollbar
or the keyboard to move around.

You can also use the keyboard without leaving the message box (unless skill
help or the model picker is open):

- **Alt+Up** / **Alt+Down** — previous or next message
- **Alt+Home** (or **Alt+Page Up**) — jump to the top
- **Alt+End** (or **Alt+Page Down**) — jump to the latest message
- **Shift+Page Up** / **Shift+Page Down** — scroll up or down one page

When the cursor is not in the message box, **Page Up**, **Page Down**, **Home**,
and **End** work on their own.

## Keep a company decision

Open **Artifacts → Records → Decisions → New decision**, or choose **Record a decision**
under a completed chat reply. Add the question, your company's criteria, quoted
evidence, a review date and what would end the decision, then save the draft.

A second person signs in with a different local account to review and accept
it. Continuing as a guest does not count. Open **Settings → Account & security**
(or click your account profile in the sidebar), choose **Sign out**, then
**Create another account** if that person is new here.
The record becomes the company position only after **Confirm acceptance**.
Edits retain earlier versions and need fresh acceptance. See
[Decision records](decisions.md) for hard stops, review dates and the limits of
local-account approval.

**Artifacts → Records** keeps the rest of the company's record: one page
per outside party, pieces of work that only the people on them can open, a check
for a clash before new work starts, packs that show the working, and plans tied
to live decisions. See [Company records](company-records.md).

## Train your own small AI

Open **Training** and press **Start training**. The sample text, a model size
suited to this computer and the **Balanced** preset are already chosen, and no
chat provider or API key is needed. A chart and a sample of the model's own
writing show it learning. When it finishes, find it under **Your models** and
press **Try it**.

If you are in a group, **Train with my group** lets group computers that turned
on **Help the group train** join in, and gives everyone in the group the
finished model. In more than one group, you choose which one. The
[Training guide](training.md) covers your own text, the
group steps, what is shared, and the limits. These are small models that write
in the style you taught them; they do not change the AI answering your chats.

For a model you can talk to, use **Teach a real AI model** on the same page.
Choose the text first, then **Download and teach** on one of the three models.
After teaching, **Talk to it** compares the taught version with the original.
This downloads the model once and teaches it locally on the processor; your
group does not help. See [Teach a real AI model](training.md#teach-a-real-ai-model).

## Find the right feature

| I want to… | Start here |
| --- | --- |
| See or change your chat AI | [Models → Your chat AI](models.md#your-chat-ai) |
| Attach a document, picture or recording | [Files in chat](files.md) |
| Keep the chats and files for one thing together | [Projects](projects.md) |
| Read or search a folder | [Skills and file knowledge](skills-and-file-knowledge.md) |
| See what Sovra remembers and where it came from | [Reviewing knowledge](knowledge.md) |
| Ask several helpers together or keep a reply | [Teams and artifacts](teams-and-artifacts.md) |
| Keep a decision, its evidence and acceptance | [Decision records](decisions.md) |
| Keep a page per supplier, keep each customer's work apart, make a pack or a plan | [Company records](company-records.md) |
| Run something later | [Schedules](schedules.md) |
| Build a task you want done the same way every time | [Workflows](workflows.md). Say what you want, look at the picture Sovra makes of it, and press **Run** |
| Share a detail with family or colleagues | [Groups](groups.md) |
| Train your own small AI, alone or with my group | [Training](training.md) |
| Connect WhatsApp or Telegram | [Messaging](communications.md) |
| Use Google services | [Google](google.md) |
| Use Microsoft services | [Microsoft 365](microsoft-365.md) |
| Speak a draft or hear a message | [Voice](voice.md) |
| Use Sovra from a paired phone | [Phone access](remote-control.md#enable-and-stop-access) |
| Build or change a project | [Code](code-tab.md) |
| Add a plugin or open its interactive page | [Plugins](plugins.md) and [Plugin workspaces](plugin-workspaces.md) |
| Save lists and records in a database on this computer | [Storage on this computer](local-storage.md) |
| Work with online files | [Online storage](online-storage.md) |
| Add tools from another service | [MCP servers](connected-services.md) |
| Let a helper run a computer command | [Terminal](terminal.md) |
| Encrypt local data, lock Sovra or manage your account | [Login and local encryption](login-and-server-alpha.md#opt-in-local-data-encryption) |

Memory extraction happens in the background, so a newly stated fact may only be
available on a later turn. Check its source before relying on it. Save useful
replies and code blocks to Artifacts; editing saved work keeps versions.

For missing keys, data locations and startup settings, see
[Configuration and local data](configuration.md). For the full documentation map,
see [the docs index](README.md).
