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
`every weekday at 9`, `Fridays at 4`, `every 4 hours`, `every 10 minutes`, and
`every 10 minutes for 1 hour`. That last phrase is one job. It sends when you save
it, then every 10 minutes, and it stops before the hour is over. It is not six
separate reminders and it is not every hour. You can also ask the
schedule helper in chat to create or manage a task. Check the saved task rather
than treating a conversational promise as confirmation.

`hourly`, `every hour`, and `every one hour` all mean once every 60 minutes.
`every 10 minutes`, `every minute` and `every half hour` repeat at that gap; the
shortest gap is one minute.

The page shows active and paused tasks, recent results and a timeline. Use
**Run in chat** (or **Send now** for a timed message), **Pause**, **Resume**, or **Delete** on a task. Pause prevents future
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
recorded as **Skipped**. On restart, a prompt run that was still going is marked
failed; timed messages follow the retry rules below.

Only one running copy of Sovra runs the schedules on a computer. A second window
opened on the same data shows the saved tasks, fires nothing, and refuses changes
with a plain message, so a task cannot run twice or have its saved state
overwritten. When the first copy closes, the other takes over within a few seconds.

Each task stores a fixed UTC offset captured when it is created. The runtime
reads the computer's offset at startup (falling back to UTC if unavailable).
Schedules do not track named time zones or automatically adjust saved offsets
for daylight saving or travel. Recreate time-sensitive tasks after checking the
new offset. The run history retains at most 200 entries across the schedule book.

## Timed messages

The chat helper can create a confirmed WhatsApp or Telegram text with the app,
recipient, exact wording and time. Creating this job authorizes the later send;
there is no second **Send** review when it fires. Use a concrete recipient, such
as an international number, exact chat/group ID, or the name of one saved person.
A name that matches one saved person is stored as that person. If several people
match, their names are shown and the job is not saved. A saved person with no
WhatsApp number is not given a made-up number. The channel must be connected when the job runs.
See [Messaging](communications.md) for recipient and delivery limitations.

For different wording each time, ask the chat helper for messages that take turns,
for example: “Every hour, send my partner a WhatsApp saying I love you in Thai in
different ways.” The helper resolves the saved person and stores between 2 and
100 exact messages using `send_texts`. One message goes out per run, in order;
after the last, the set repeats. This does not generate new wording on every run
or need a model connection to send. The next text survives restarting the app and
clearing old run history. A dispatched attempt advances the rotation even if the
channel fails; skipped overlaps and failed schedule saves do not advance it.

A confirmed web search can be saved the same way for one WhatsApp group, or for
one saved person. The words to search for are stored. Nothing is sent when the
job is saved. A group gets one short note when the job fires. A saved person
gets one new finding each time, and only that finding: a lookup that finds
nothing, or only a finding this job already sent, sends nothing and does not
make a finding up. "Every 10 minutes for 1 hour" to Dad is still one job. It
sends at the start and every 10 minutes through 50 minutes, then stops. A unique
group name is stored as that group's id. A unique saved name is stored as that
person. If the name matches more than one person or group, or none, the job is
refused in plain words and is not scheduled. `every morning at 6:15 am` and `every morning at 615 am`
both mean every day at 06:15 in the task's saved UTC offset. At offset +240
(Dubai / UAE), 06:15 local is 02:15 UTC. The app must be running and WhatsApp
connected when the job fires. A disconnected WhatsApp records a failed run and
sends nothing. A second fire while that run is still going is recorded as
**Skipped** and does not send again.

### A fixed number of messages

For a set number of messages spaced apart, ask for them in one go: "Send Dad these
10 messages on WhatsApp, one every 10 minutes." The helper saves **one** task with
all the messages (`send_texts` with `send_texts_once`). Each goes out once, in
order, and the task stops after the last; the first goes out after one gap. A
message that is late does not lose its place: the ones behind it wait their turn.
A one-off time such as `in 10 minutes` is refused for a set, because it has no gap.

### When a message cannot go out

A timed message that cannot go out for a passing reason is **tried again on its
own**. The run shows **Trying again soon** with the reason, and the same words go
out when the next try works. Passing reasons are a link that is down (including
the first seconds after the app starts, before WhatsApp has reconnected), a
messaging service that is busy, and storage that is briefly unavailable.

- Waits start at about 5 seconds and double up to 5 minutes, each spread a little
  so several waiting messages do not return at the same instant.
- Trying stops 2 hours after the message was due. A repeating text stops sooner,
  just before its next turn, which replaces it.
- A reason that trying again cannot fix ends the run at once: a name that matches
  nobody or several people, wording the service will not take, or a refusal from
  the service. The run shows **Didn't finish** with the reason, and the Schedules
  page reports it.
- Pausing or deleting the task cancels a waiting try.
- A waiting try survives closing the app. A message that was mid-send when the app
  closed is **not** sent again, because it may already have arrived; the run says
  so.

### What "Succeeded" means

On WhatsApp, a run is **Succeeded** only after WhatsApp's servers answer that they
took that message. Writing the words to the connection is not enough, since a
connection that has just died accepts them and loses them. If WhatsApp refuses the
message, the run fails with the code. If no answer comes within 20 seconds, the
same message is sent again under the same message id, which WhatsApp treats as one
message, so it cannot arrive twice. After three unanswered repeats the run ends as
failed.

The message card under the chat goes from **Accepted** to **Delivered to their
device** when the other person's phone reports it has the message. A message that
stays **Accepted** reached WhatsApp and has not reached their phone yet, for
example because the phone is off. Telegram answers in the same call that sends,
and reports no delivery.

## Storage and implementation

Tasks and run history live in `schedules.json` under the [app data directory](configuration.md).
The file contains prompt and timed-message text. An unfinished timed message keeps
its exact words on its run until it is sent or given up.

- **Saving.** The new book is written to `schedules.json.tmp`, flushed to disk, and
  renamed over the old one. The book it replaces is kept as `schedules.json.bak`.
- **Loading.** A book that cannot be read is copied to
  `schedules.unreadable-<time>.json` and the backup is loaded instead. If there is
  no usable backup the page reports the problem and names the kept file. Nothing
  overwrites the only copy of what was scheduled.
- **One owner.** The running copy holds an OS lock on `schedules.lock`, released
  when it exits, however it exits.

The runtime restores the previous schedule book after a failed save and does not
dispatch a run until its run record has been saved. This prevents a failed
persistence operation from silently starting an unsaved task. Sending is
at-least-once with a guard against repeats: a retry happens only when nothing went
out, or under the same message id.

The log (`logs/` in the app data directory) records each fire, attempt, retry,
confirmation and refusal with the run's id.

- [Core rules](../crates/sovra-core/src/schedules.rs): cadence parsing, due times,
  overlap handling, bounded history and reducers.
- [Runtime](../crates/sovra-runtime/src/schedules.rs): persistence, wake loop and dispatch.
- [Native page](../crates/sovra-ui/src/schedules_view.rs): task form, list and timeline.
