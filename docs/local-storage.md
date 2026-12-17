# Storage on this computer

Open **Connections → Storage** and click **Set up SQLite**. SQLite comes with
Sovra, so it works without a download. Choose **Set up MySQL** if you want
Sovra to keep the records in a separate MySQL server on this computer.

The first MySQL setup downloads and verifies MySQL Community Server and its
required libraries, prepares the database, starts it and connects its tools.
Automatic MySQL setup is available on 64-bit x86 Linux with glibc 2.28 or later,
and on Apple silicon with macOS 15 or later. Use SQLite on the other platforms.
Setup uses your own account and puts the database in Sovra's app data folder.
MySQL may take several minutes the first time. You can cancel setup and pick up
an interrupted download by choosing **Turn on MySQL**. If setup fails, check the
message on the card and choose **Try again**.

When the card says **Connected and ready to use in chat**, try asking:

> Save “Banana bread” with two bananas and a cup of flour in my Recipes list
> in SQLite. Then show me what I saved.

Open **Skills → Read and change records in a local database** to find your
lists, or to add, edit, archive and restore records in chat. Each record can
have its own named fields. Archiving hides the record from the usual list
and keeps it available to restore. For example, try
`/database-records Restore the banana bread recipe I archived in SQLite`.
Include the database name in your request if both are on. The record files stay
on this computer. The chat model you choose receives the records its tools
return, including when it runs online.

Open **Skills → Set up and manage local databases → Manage databases** to
start, pause or turn a database back on. **Manage database tools** opens the
MCP servers page, where each tool has its own switch. Pausing or removing
the connection keeps the saved records. Sovra restarts enabled connections
when it opens. You can also type `/local-storage` to open the same screen,
`/local-storage sqlite` to set up SQLite, or `/local-storage mysql pause`
and `/local-storage mysql resume` to control MySQL.

For buckets or folders on a server, see [Online storage](online-storage.md).

[SQLite zero-configuration](https://www.sqlite.org/zeroconf.html) ·
[MySQL Community Server](https://dev.mysql.com/downloads/mysql/8.4.html) ·
[MySQL local connection options](https://dev.mysql.com/doc/refman/8.4/en/server-system-variables.html)
