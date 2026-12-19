# Projects

A project keeps the chats, files, folders and notes for one thing together: a
kitchen refit, a course, a client. Chats in a project can use what you add to it,
and what is said in a project stays there.

## Start one

1. Open **Projects**.
2. Type a name and press **Create project**. A name is all it needs.
3. Press **New chat** and ask.

You can also type `/projects Kitchen refit` in a chat. It opens the page with the
name filled in; you press **Create project**.

To put a chat you already had in a project, open it, then press **Put in a
project** under its name in the chat list. Choose a project, or type the name of
a new one. From inside a project, use **Add → A chat you already had**.

## Add things

Press **Add**, or drag files and folders onto the project's page or onto the
conversation in one of its chats. A file dropped on the message box goes with that
message only, as in any chat.

| What you add | What happens |
| --- | --- |
| Files | Copied into the project. Your own file is not changed, and later changes to it are not picked up. Up to 512 MB each. |
| A folder | Read where it is. Sovra keeps up with changes in it. |
| A note | Saved as a text file in the project, named after its first line. |
| A chat | Moved into the project with everything said in it. |

A new file or folder shows **Reading…** until Sovra has finished with it.

Above the message box, a project chat shows the project's name and **Using 3
things**. Press it to switch any of them off or on. The change applies from the
next thing Sovra looks up. **More**, then **Instructions**, on the project's
page is for anything every chat there should know.

**Chats** and **Saved work** appear on the page once there are some. Saved work
lists what you saved from the project's chats; it is also in **Artifacts**.

## What a project can and cannot see

| | In a project's chat | In any other chat |
| --- | --- | --- |
| The project's files, notes and folders | Yes, when switched on | No |
| Folders connected in **Knowledge** | Only if you add them to the project | Yes |
| What was said in the project | Yes | No |
| What Sovra learned in ordinary chats, and details you typed in **Knowledge** | Yes | Yes |

- A folder you had already connected in **Knowledge** stays available to your
  other chats when you add it to a project. Connecting a project's folder in
  **Knowledge** later makes it available to them too.
- You see everything on the **Knowledge** page, including what was said in
  projects. The rule is about what a chat may use.
- Code and questions from a group count as other chats.
- Until Sovra has read your projects after it starts, chats cannot look anything
  up. If the projects cannot be read, look-ups are refused rather than allowed.
- Commands you approve in the terminal, plugins and connected services are not
  limited by a project. They keep their own permissions.

The limit is on this computer, between your own chats. A chat still sends what it
looks up to the AI you chose, as any chat does.

## Take things out, or delete a project

- Press a file, folder or note to open it in the app your computer uses for it. That is
  how to read or change a note, including one that came from a group.
- The cross beside a thing asks once more, then takes it out. Your own files and
  folders are never touched. A folder that only this project used is also
  disconnected from search.
- The cross beside a chat takes it out of the project and keeps it. Your other
  chats can then use what was said in it.
- **More**, then **Delete**, asks once more, then puts the project and its chats away. Open
  **Recently deleted** on the Projects page and press **Restore** to bring
  everything back. Until then, what it held stays out of your other chats.

## Share it with a group

You need to be in a [group](groups.md) first. Projects use the group that is open on
the **Groups** page.

1. Open the project and press **Share**.
2. Untick **Saved work** if it should stay with you, and tick any chats they may read.
   Nothing but saved work is ticked to begin with. In a group of three or more you can
   choose one person instead of everyone.
3. Press **See what they get**. Sovra shows the text that will be sent.
4. Press **Share with** and the group's name.

| Goes to the group | Stays on your computer |
| --- | --- |
| The project's name, instructions and notes | Your files and folders; only their names go |
| | Anything switched off in the project |
| Saved work, when ticked | What Sovra remembers from your chats |
| Chats you tick, without pictures | Every other chat |

It can be up to 512 KB. The other person sees it on their **Projects** page under
**Shared with you** and presses **Add to my projects**. That makes a project of their
own with your words in it as a note; their chats there are theirs. Nothing they add
comes back to you unless they share their project too. If they delete that project, it is not offered again: **Restore** under **Recently deleted** brings it back.

To send changes, press **Shared** on the project. It says who has it, and the new version
goes to the same people. Then press **See what they get** and **Share
this version**. Chats you had shared start ticked; untick any you want to leave out. They see **Get it** on their copy. If they had written in the shared
note, their version stays in the project as **My changed copy**. **Stop sharing** asks once more, then
their Sovra stops using the shared text. It cannot take back a copy someone already added.

What you share becomes one of the group's shared documents. Helpers on the
computers of everyone who has it may use it, in ordinary chats as well, and that includes yours.

## With a keyboard or a screen reader

Everything on these pages works with Tab, Enter and Escape. A screen reader says
each control's name, whether **Add**, **Share** and **More** are open, and
where the keyboard landed after a page changes: "Projects", or "The project" and
its name. **Delete** says "Delete project?" before the second press.

**Limit:** a message that appears on its own, such as "Write something in the
note first.", is shown but not read out. See the [roadmap](roadmap.md#screen-readers).

## Where it is kept

Projects are saved with your chats in Sovra's own database. Copied files and
notes are in `projects` inside the [data folder](configuration.md), readable only
by your user account on macOS and Linux. A removed copy is moved to a hidden
`.removed` folder there. You can have up to 500 projects, each with 200 things.

