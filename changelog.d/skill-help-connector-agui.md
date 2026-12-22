- **Bare `/<skill>` shows plain-language help, capability highlights, and clean skill staging in Chat.**
  Typing `/groups`, `/browse-the-web`, `/google-workspace`, or any other `/<skill>`
  with no arguments and pressing Enter opens that skill's plain-language explanation
  and concise capability highlights in Chat without dumping hardcoded example text
  into your draft. Choosing **Use skill** stages only the clean skill pill in the
  composer with a greyed-out example hint that disappears as soon as you type, while
  `/groups` lists all eight group pages with **Open**. Phrasings like “I just asked
  if it can see a group I creat” also stay on local Sovra Groups help instead of
  looking through WhatsApp, while messages that name WhatsApp, Telegram, or another
  chat app still go to that app.
- **In-chat connector prompts and live AG-UI setup progress.** Skills that require a
  connector or official plugin (Chrome helper, Google, Microsoft 365, GitHub, local
  database plugin, Raspberry Pi plugin, messaging, storage, or Voice) now show an
  AG-UI setup card directly in Chat and on paired phones with live step-by-step
  progress, error/retry states, and a fallback link to Connections, Plugins, or
  Settings. Only allowlisted built-in connectors and official plugins can be started
  through the new `connector_status` and `install_connector` remote-control queries.
