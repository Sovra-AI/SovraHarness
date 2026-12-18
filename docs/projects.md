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

Press **Add**, or drag files and folders onto the project's page or onto one of
its chats.

| What you add | What happens |
| --- | --- |
| Files | Copied into the project. Your own file is not changed, and later changes to it are not picked up. Up to 512 MB each. |
| A folder | Read where it is. Sovra keeps up with changes in it. |
| A note | Saved as a text file in the project. |
| A chat | Moved into the project with everything said in it. |

A new file or folder shows **Reading…** until Sovra has finished with it.

Above the message box, a project chat shows the project's name and **Using 3
things**. Press it to switch any of them off or on. The change applies from the
next thing Sovra looks up. **Instructions** on the project's page is for anything
every chat there should know.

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

- **Remove** beside a thing asks once more, then takes it out. Your own files and
  folders are never touched. A folder that only this project used is also
  disconnected from search.
- The cross beside a chat takes it out of the project and keeps it. Your other
  chats can then use what was said in it.
- **Delete** asks once more, then puts the project and its chats away. Open
  **Recently deleted** on the Projects page and press **Restore** to bring
  everything back. Until then, what it held stays out of your other chats.

## Where it is kept

Projects are saved with your chats in Sovra's own database. Copied files and
notes are in `projects` inside the [data folder](configuration.md), readable only
by your user account on macOS and Linux. A removed copy is moved to a hidden
`.removed` folder there. You can have up to 500 projects, each with 200 things.

Sharing a project with a [group](groups.md) is not available yet.
