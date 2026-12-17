# Screens made from a description

A screen is a small interface made for one person: a dashboard, board, tracker, form or
calculator. You say what you want to see; the chat model writes it and Sovra shows it beside
the chat.

## Make one

1. Connect the service that holds your information in **Connections**, if it needs one.
2. In chat, type `/build-ui` and describe the screen, or open **Skills** and choose
   **Build a screen of your own**. For example:
   `/build-ui A board of my open court cases, with anything overdue at the top.`
3. Press **Allow** if the screen wants to show information from a service. It names each thing
   it will read. Sovra remembers this for that screen.

A screen needs a chat model that can use tools. Smaller models are quick and cheap but make more
mistakes, so check the result and ask for a change when something is off.

## Use and change it

| Button | What it does |
| --- | --- |
| **Keep** | Saves the screen. One you do not keep goes after 7 days |
| **Change** | Press a part of the screen, then say what to do with it in the chat |
| **Undo** | Puts the previous version back |
| **See the code** | Shows what the model wrote. You never need it |
| **Throw away** / **Delete** | Removes the screen. It asks twice |
| **Ask Sovra to fix it** | Appears when part of the screen is not working |

You can also type any change in the chat while the screen is open. Kept screens are in
**Artifacts**: **Open** runs the screen, and **Details** has its folder and favorites.

When a button on a screen would change something in a service, Sovra shows what will be sent and
waits for **Allow this once**. When the number of a record matches one record the service listed,
the question gives its name too. After the change the screen loads its information again.

## What a screen can reach

- It has no internet access, cannot load outside scripts, pictures or fonts, and has no browser storage.
- It can ask only for the connected tools it was made with. Tools marked by their service as
  read-only run after **Allow**. A tool that makes changes asks every time. A tool that does not
  say runs with its allowed details, and asks when a detail is added.
- The service itself decides whether a tool is marked read-only, so connect services you trust.
- It can keep one small set of its own details, such as ticked boxes, on this computer.
- A link opens in your browser only after you agree to the whole address.

## For contributors

Rules, limits and the model's guide are in `crates/sovra-core/src/screens.rs` and
`crates/sovra-core/src/screens/`. The runtime side is `crates/sovra-runtime/src/screens.rs`, the
chat tools are `crates/sovra-adk/src/screens.rs`, and the pane is
`crates/sovra-ui/src/screen_pane.rs`. A page runs in the same sealed browser as a
[plugin page](plugin-workspaces.md).

Before a screen is shown, Sovra repairs or sends back mistakes models often make: escaped quotes,
a page reload, `confirm()` and `prompt()`, and data names the screen does not have. The model must
also have called each read-only tool in that chat, so it uses the real field names.
