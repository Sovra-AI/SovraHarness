# Schedules

Use **Schedules** to run a prompt once or repeatedly on this computer. Sovra must
be running and the computer awake; this is not a hosted scheduler or an OS wake-up
service. Prompt runs use the configured chat model and may incur provider costs.

## Create and manage a task

1. Open **Schedules → Create schedule**.
2. Give it a name, a cadence in ordinary words, and the prompt to run.
3. Choose **Save schedule**, then check the next-run time in the list.

The form stays open while saving. If saving fails, your entries remain available
to retry. **Hide form** keeps the unfinished task for this session; **Continue
task** reopens it. After a confirmed save, the next new task starts with empty
fields. A blank timing field means every day at 9:00.

Examples of supported cadence text are `in 1 minute`, `just once`,
`every weekday at 9`, `Fridays at 4pm`, `every evening at 7`, `every day at noon`,
`every 4 hours`, `tomorrow at 9`, `today at 5 pm`, `tonight` and
`next Monday at 8`. A word like "tomorrow", "tonight" or "next Friday" makes a
single run at that time; a time that has already passed is refused. "Evening",
"night" and "afternoon" turn a bare 1–11 into p.m. Wording a task cannot follow
(every few minutes, every other day, weekends, monthly, `weekly` with no day, or
anything unrecognised) is refused in plain words and nothing is saved, rather
than guessed as every day at 9:00. You can also ask the
schedule helper in chat to create or manage a task. Check the saved task rather
than treating a conversational promise as confirmation.

The page shows active and paused tasks, recent results and a timeline. Use
**Run in chat**, **Pause**, **Resume**, or **Delete** on a task. Pause prevents future
scheduled starts; it does not cancel work already running. One-shot tasks pause
after firing. Resuming one schedules its delay again.

If saving a change fails, the previously saved task stays in effect. A new task
does not become active, and a requested run does not start, until the scheduler
has saved the change. Automatic runs retry after 30 seconds when storage is
unavailable; other controls remain available during that wait.

## Timing and results

Due tasks run once when the scheduler next wakes. Repeating tasks calculate their
next time from that wake, rather than replaying every interval missed while the
app was closed. If the same task is still running, the overlapping occurrence is
recorded as **Skipped**. On restart, unfinished runs are marked failed ("Sovra
was closed before this finished"). A chat-prompt run with no end after two hours
is also marked failed, so a lost signal cannot block the task for good. Timed
messages and search notes are never closed this way, because a second fire could
send the same message twice; they report their own end. A run that could
not start because no AI is connected, that you stopped, or whose search failed is
recorded as **Didn't finish** with its reason, never as a success. A scheduled
web search runs beside the scheduler, so a slow search does not delay other tasks.

Each task stores the UTC offset it runs in. The runtime reads the computer's
offset at startup. When it differs from a task's saved offset (daylight saving
or travel), the task moves to the new offset and keeps its wall-clock time:
9:00 stays 9:00. "Every N hours" and one-shot tasks keep their exact instant.
If the offset cannot be read, new tasks use the newest saved task's offset (UTC
when there are none) and saved tasks are left alone. A change while Sovra stays
open is picked up at the next start. Runs more than a week ahead show their date.
The run history retains at most 200 entries across the schedule book.

## Timed messages

The chat helper can create a confirmed WhatsApp or Telegram text with the app,
recipient, exact wording and time. Creating this job authorizes the later send;
there is no second **Send** review when it fires. Use a concrete recipient, such
as an international number, exact chat/group ID or a selected saved person.
A first name alone is refused. The channel must be connected when the job runs.
See [Messaging](communications.md) for recipient and delivery limitations.

A confirmed web search can be saved the same way for one WhatsApp group. The
words to search for are stored; the short note is written when the job fires,
from that search, and sent to the one group named when you confirmed. A unique
group name is stored as that group's id. Nothing is sent when the job is saved.
If the name matches more than one group, or none, the job is refused in plain
words and is not scheduled. `every morning at 6:15 am` and `every morning at 615 am`
both mean every day at 06:15 in the task's saved UTC offset. At offset +240
(Dubai / UAE), 06:15 local is 02:15 UTC. The app must be running and WhatsApp
connected when the job fires. A disconnected WhatsApp records a failed run and
sends nothing. A second fire while that run is still going is recorded as
**Skipped** and does not send again.

A failed send keeps its reason on the run. Inspect the result before scheduling
another message; service acceptance does not establish delivery or reading.

## Storage and implementation

Tasks and run history live in `schedules.json` under the [app data directory](configuration.md).
The file contains prompt and timed-message text. Writes go to a temporary file
that is flushed to disk before it replaces the old one. If the file cannot be
read, Sovra keeps a copy named `schedules.unreadable-<time>.json` beside it
before anything is saved over it, and says so. The runtime restores the previous schedule book after a failed save and
does not dispatch a run until its run record has been saved. This prevents a
failed persistence operation from silently starting an unsaved task; it does not
guarantee exactly-once delivery by an external messaging service.

- [Core rules](../crates/sovra-core/src/schedules.rs): cadence parsing, due times,
  overlap handling, bounded history and reducers.
- [Runtime](../crates/sovra-runtime/src/schedules.rs): persistence, wake loop and dispatch.
- [Native page](../crates/sovra-ui/src/schedules_view.rs): task form, list and timeline.
