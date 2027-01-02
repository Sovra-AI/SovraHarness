# Screens made from a description

A screen is a small interface made for one person: a dashboard, board, tracker, form or
calculator. You say what you want to see; the chat model writes it and Sovra shows it beside
the chat.

## Make one

1. Connect the service that holds your information in **Connections**, if it needs one.
2. In chat, type `/build-ui` and describe the screen, or open **Skills** and choose
   **Build a screen of your own**. For example:
   `/build-ui A board of my open court cases, with anything overdue at the top.`
3. Sovra looks on the web at how good screens of this kind are designed, then shows a short form.
   Press the answers you like and choose **Build it**. Anything you leave is decided for you, and
   **You choose for me** skips the questions. You can also answer in your own words.
4. Press **Allow** if the screen wants to show information from a service. It names each thing
   it will read. Sovra remembers this for that screen.
5. Pick one of the suggested next steps under the reply, or ask for any change.

The last question is always the look: **Calm and clear**, **Bold and colourful**, **Elegant, like a
magazine** or **Compact, lots at once**. Each has its own fonts, colors and spacing in light and
dark. Say "just build it" to go straight to a first version.

A screen needs a chat model that can use tools. Smaller models are quick and cheap but make more
mistakes, so check the result and ask for a change when something is off.

## Use and change it

| Button | What it does |
| --- | --- |
| **Keep** | Saves the screen. One you do not keep goes after 7 days |
| **Full size** / **Show the chat** | Lets the screen fill the window, or puts the chat back beside it |
| **Change** | Press a part of the screen, then say what to do with it in the chat |
| **Undo** | Puts the previous version back |
| **See the code** | Shows what the model wrote. You never need it |
| **Throw away** / **Delete** | Removes the screen. It asks twice |
| **Ask Sovra to fix it** | Appears when part of the screen is not working |
| **Sealed box** | Says what the screen cannot reach, and opens [What a screen can reach](#what-a-screen-can-reach) |

In a wide window the screen sits beside the chat; in a smaller one it covers the chat, and
**Close** brings the chat back. Opening a screen from its card puts the keyboard in it, so Tab
reaches its buttons, and **Close** puts the keyboard back in the message box.
With words or files waiting there, Enter on **Close** stops just before the box, so a second Enter
sends nothing. Press Tab to go on writing.

On the **Code** page, `/build-ui` opens a new chat and builds the screen there. On a paired phone
the questions arrive as text you can answer in your own words, and a saved screen is described
but opens only on the computer.

You can also type any change in the chat while the screen is open. Kept screens are in
**Artifacts**: **Open** runs the screen, and **Details** has its folder and favorites.

Buttons on a screen work by clicking, just as asking in the chat does. A screen where you keep
your own things, such as a reading list or spending, has **Add**, **Change**, **Remove** (press it
twice) and often a tick box and a search box. What you add stays with that screen on this computer. If a press cannot be done,
the screen says so and **Ask Sovra to fix it** appears. When you ask in the chat to change a screen
that is open, Sovra changes it without asking its questions again.

A button can also put words in the message box for you to send. Sovra's AI wrote them, so a
shortcut such as `/pay-bills` arrives without its `/`. A message that still holds them does not
count as typed by you, so it cannot name
[a skill that only you start](skills-and-file-knowledge.md).

When a button on a screen would change something in a service, Sovra shows what will be sent and
waits for **Allow this once**. When the number of a record matches one record the service listed,
the question gives its name too. After the change the screen loads its information again.

## What a screen can reach

A screen is code a model wrote, so it runs in a sealed box, like plugin code does.

- It has no internet access and no browser storage. It cannot load pictures from the web.
- It can use chart, calendar, table and icon libraries and fonts from the public library sites jsDelivr
  and cdnjs. Sovra downloads them, not the screen. Each is fixed to one exact version and checked by
  its contents every time, then given to the screen as a local file. A library that changed is refused.
- Sovra keeps those files on this computer, so a screen you made opens again without internet.
- The web search uses a general description, such as "court case dashboard". The model is told to leave
  out names and private details. Turn off web search in **Settings** to skip it.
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
`crates/sovra-ui/src/screen_pane.rs`. The built-in look is `screens/kit/`, the design advice is
`screens/design.md`, and libraries are handled by `screens/packages.rs` in both crates. A page runs in the same sealed browser as a
[plugin page](plugin-workspaces.md).

Before a screen is shown, Sovra repairs or sends back mistakes models often make: escaped quotes,
a page reload, `confirm()` and `prompt()`, and data names the screen does not have. The model must
also have called each read-only tool in that chat, so it uses the real field names. A button
that sends a tool details it does not take is sent back while the screen is made, and refused
while it runs. A new screen
needs `research_screen` and `ask_about_screen` first, and a plain first draft goes back with design
notes, at most twice.
