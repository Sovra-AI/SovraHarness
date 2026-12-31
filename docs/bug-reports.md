# Report a problem with Sovra

Open **Settings → About → Bug reports**, choose **Report a problem with Sovra** in
Skills, or type `/report-bug` in chat. Use **Describe a problem on GitHub** for
a freeze, an incorrect result, or another problem you can describe. Switch to
your browser to review and post the GitHub issue. If you can't find the tab,
choose **Copy report link** and paste it into your browser. Sign in to GitHub
there if asked.

When Sovra detects a Rust panic, it saves one recent record on this computer.
If automatic delivery is off or needs your help, the app shows a report button
at the top, including the next time it opens. With GitHub connected, **Post
public crash report** sends a recognized crash in one click, under your account.
Sovra checks for an existing issue first and shows **View crash report on GitHub**
when it finds or posts one. Otherwise, **Review saved crash on
GitHub** opens a prefilled draft for you to post. **Discard saved crash** clears
the saved record.

The **Bug reports** section shows the app version, operating system and CPU
architecture, and the Sovra source file and line when available. Choose **Review
crash report on GitHub** to open a draft with those details, or **Discard saved
crash** to clear the local copy. If you post a draft yourself, discard the saved
copy when you are done.

## Automatic reports

Connect GitHub and choose **Turn on automatic reports**. Sovra can then post the
saved crash and future crashes with a recognized source location as public issues
in the SovraHarness repository under that GitHub account. It checks for an
existing issue first and shows **View matching GitHub issue** when it finds one
or posts successfully. If GitHub is unavailable, Sovra keeps the details locally
and tries again with a delay, up to three attempts for that signature. You can
still open a draft yourself.

Automatic reporting starts off. Choose **Turn off automatic reports** or
disconnect GitHub to stop future sending. GitHub keeps issues already posted.
The connected account needs permission to open issues in the SovraHarness
repository. Reports contain build and crash-location details only. Panic text,
logs, conversations, work files, absolute paths, and credentials stay out of the
report. Freezes, forced shutdowns, and native crashes that bypass the Rust panic
hook may leave no record. Use [the GitHub bug form](https://github.com/Sovra-AI/SovraHarness/issues/new?template=bug.yml)
if Sovra can't open.

For a possible security vulnerability, use the
[private reporting instructions](../SECURITY.md#reporting-a-vulnerability).
