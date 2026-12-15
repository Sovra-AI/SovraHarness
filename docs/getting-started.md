# Getting started with Sovra

Sovra is a native desktop workspace for chatting with helpers, remembering useful
details and working with your files. Your choice of model determines where chat
content is processed: a cloud connection sends it to that provider; a local
model runs on its configured computer.

## Install Sovra

The [project page](../README.md) has a download button for each system. They
fetch the newest installer from
[GitHub Releases](https://github.com/Sovra-AI/SovraHarness/releases):

| Your computer | File |
| --- | --- |
| Mac with an Apple chip | `SovraHarness-osx-Setup.pkg` |
| Windows, 64-bit | `SovraHarness-win-Setup.exe` |
| Linux, 64-bit | Not in the signed download. `SovraHarness.AppImage` is not published until it can be signed. |

On Windows, setup checks for Microsoft Edge WebView2, which displays plugin
workspaces, and the Visual C++ runtime. It can install either when needed. Keep
Internet access available during setup. The Linux installer is not on the
release; the notes below are for a file you already have.

macOS and Windows installers on the release are signed. The Linux installer is
not published, because this project has no Linux signing secret. Sovra does not check for updates by itself: come back to the
releases page for a newer version (see the [roadmap](roadmap.md)).

### Linux: Ubuntu 24.04 setup

A future signed Linux download is for 64-bit Intel/AMD computers. It needs some
system libraries installed separately, including WebKitGTK 4.1 for plugin
workspaces. Without them, the AppImage may fail before any window appears.

1. Use an **X11** desktop session. Save any open work and sign out. On Ubuntu's
   sign-in screen, select your name, choose **Ubuntu on Xorg** from the session
   menu, then sign in. Plugin workspaces do not currently open under Wayland.
2. Open **Terminal** and run these commands. Ubuntu may ask for your computer's
   password; this installs the libraries Sovra needs:

   ```sh
   sudo apt update
   sudo apt install ca-certificates fonts-dejavu-core libasound2t64 \
     libfontconfig1 libfuse2t64 libvulkan1 libwayland-client0 \
     libwebkit2gtk-4.1-0 libx11-xcb1 libxkbcommon-x11-0 libzstd1 \
     mesa-vulkan-drivers
   ```

3. When a signed `SovraHarness.AppImage` is published, download it from
   [GitHub Releases](https://github.com/Sovra-AI/SovraHarness/releases). If it is
   in your **Downloads** folder, make it executable and open it:

   ```sh
   chmod +x "$HOME/Downloads/SovraHarness.AppImage"
   "$HOME/Downloads/SovraHarness.AppImage"
   ```

Sovra should show its sign-in screen, where **Continue as guest** lets you try
it without an account. To try a workspace without connecting an AI, open
**Skills → Add extra tools, charts and planning boards → Try the example**.

If startup reports a missing `.so` library, finish step 2 and launch again.
For a FUSE error, check that `libfuse2t64` installed successfully; that is the
Ubuntu 24.04 package named in the [AppImage FUSE guide](https://docs.appimage.org/user-guide/troubleshooting/fuse.html).
Other distributions use different package names. See the
[packaging limitations](releasing.md#release-limitations) before choosing a
different Linux setup.

## Launch and sign in

For a source checkout, follow [Native development](development.md) to install
the build prerequisites and run `cargo xtask dev`. Installed builds can be
launched normally. The interface starts in English. On the sign-in screen,
**English** and **العربية** switch the language; Arabic uses a right-to-left
layout. Other languages, and **Text size** from 75–200%, are in **Settings**.
**View → Zoom In**, **Zoom Out** and **Actual Size** change that same text size.

If you see **Continue with Google**, select it and sign in with Google in your
browser. Sovra brings your workspace forward when sign-in succeeds. Your Google account
appears under **Connections → Google**. Choose **Choose Google services** there to allow access.

To create a local account on a fresh workspace, type your
name and press **Create account & start**, or choose **Continue as guest** and
use Sovra without a name, email, or password. Email and password are optional
and must be supplied together. Press Enter in the password box to sign in or
finish creating the account. A name-only account can be reopened with
**Sign in to Sovra** and that name on this computer. A guest visit is
remembered on the next launch until you sign out. Creating an account or
signing in replaces that visit. A guest is not a second person for accepting or
ending a company decision.
Later launches restore the session or ask you to sign in. Google sign-in needs a
configured desktop OAuth client; see [Google](google.md). Local accounts do not
establish separate encrypted data stores or company SSO. The current sign-in
limits are documented in [development](development.md#sign-in-integration-status).

## The guided tour

The first time you sign in, on an empty Chat page, a guided tour opens above
the page and walks you through Sovra in 14 short steps: what Sovra is, giving
it an AI, asking a question, **Skills**, **Plugins**, **Knowledge**,
**Connections**, the AI **Team**, **Code**, **Schedules**, saved work
(**Artifacts**), **Groups**, **Training** and **Settings**. Each step says
what the page is for in everyday words and suggests one thing to try.

Step 2, *Give Sovra a brain*, offers two choices with numbered steps:

- **OpenRouter** (online, works on any computer): **Open OpenRouter** opens its key
  page in your browser; make a free account, create a key, copy it, then press
  **Paste my key**.
- **Ollama** (free and private, runs on this computer): **Get Ollama** opens its
  download page; install it, then press **Set up Ollama** to pick a free model.

If an AI already works, the step says so and asks you to press **Next**. If a
service is connected but no AI is chosen, press **Pick your AI**, then **Use
this model**. **End tour** leaves at any point and is remembered. Until you
finish or skip it, **Take a guided tour** is at the bottom of the sidebar.
After that, **Take a tour** in **Settings** is how you watch it again.

## Send your first message

On an empty Chat, before an AI is ready, Sovra shows **First, connect an AI**.

Press **New Chat** at the top of the chat list, the plus button when the
sidebar is only a narrow rail, or **Start your first chat** when that list is
empty. You can also type `/new` or `/new-chat`. Chat opens with an empty
message box, and the cursor is in that box, so the next keys you type go there
even if you were on another page or in another field. An empty chat that still
has the title **New chat**, has no messages, and is not a helper chat is used
again instead of starting a second one. Words you typed but did not send are
cleared. A chat you already sent, renamed, or filled with helpers starts a
separate chat. Opening an older chat from the list does not move the cursor
into the box.

1. Press **Connect an AI**, or **Use a free AI on this computer**. You can also
   open **Models**. The guided path offers OpenRouter; local servers and
   compatible services are also supported.
2. When a service is connected, press **Pick your AI**, choose a chat model,
   then **Use this model**. If the model still needs a key, press **Add your key**.
3. Ask a simple question in Chat. A successful connection check alone does not
   prove that the provider allows inference or has available credit.
4. Open **Skills** to find capabilities in plain words. **Try in chat** or
   **Try the example** starts one.

The [Models guide](models.md) explains keys, discovery, costs and capabilities.
Install Ollama once; Sovra starts its local server when you test, refresh,
download or use a model. Other local programs need their server started
separately. See [local model setup](local-models.md) for presets and troubleshooting.
A local chat model alone does not disable web search, remote
tools or group networking; see [network destinations](network.md#network-destinations).

## Keep a company decision

Open **Artifacts → Records → Decisions → New decision**, or choose **Record a decision**
under a completed chat reply. Add the question, your company's criteria, quoted
evidence, a review date and what would end the decision, then save the draft.

A second person signs in with a different local account to review and accept
it. Continuing as a guest does not count. Use **Sign out**, then **Create another account** if that person is new here.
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
finished model. The [Training guide](training.md) covers your own text, the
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
| See or change your chat AI | [My AIs](models.md#my-ais) |
| Attach a document, picture or recording | [Files in chat](files.md) |
| Read or search a folder | [Skills and file knowledge](skills-and-file-knowledge.md) |
| See what Sovra remembers and where it came from | [Reviewing knowledge](knowledge.md) |
| Ask several helpers together or keep a reply | [Teams and artifacts](teams-and-artifacts.md) |
| Keep a decision, its evidence and acceptance | [Decision records](decisions.md) |
| Keep a page per supplier, keep each customer's work apart, make a pack or a plan | [Company records](company-records.md) |
| Run something later | [Schedules](schedules.md) |
| Share a detail with family or colleagues | [Groups](groups.md) |
| Train your own small AI, alone or with my group | [Training](training.md) |
| Connect WhatsApp or Telegram | [Messaging](communications.md) |
| Use Google services | [Google](google.md) |
| Use Microsoft services | [Microsoft 365](microsoft-365.md) |
| Speak a draft or hear a message | [Voice](voice.md) |
| Use Sovra from a paired phone | [Phone access](remote-control.md#enable-and-stop-access) |
| Build or change a project | [Code](code-tab.md) |
| Add a plugin or open its interactive page | [Plugins](plugins.md) and [Plugin workspaces](plugin-workspaces.md) |
| Work with online files | [Online storage](online-storage.md) |
| Add tools from another service | [MCP servers](connected-services.md) |
| Let a helper run a computer command | [Terminal](terminal.md) |

Memory extraction happens in the background, so a newly stated fact may only be
available on a later turn. Check its source before relying on it. Save useful
replies and code blocks to Artifacts; editing saved work keeps versions.

For missing keys, data locations and startup settings, see
[Configuration and local data](configuration.md). For the full documentation map,
see [the docs index](README.md).
