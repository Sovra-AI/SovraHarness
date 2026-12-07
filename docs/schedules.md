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
"night" and "afternoon" turn a bare 1–11 into p.m. A time may be written
`9:30 pm`, `9.30 pm`, `9.30pm` or `9.30 p.m.`. A bare 12 with "night",
"nightly", "tonight" or "midnight" is midnight (`every night at 12`,
`every day at 12 midnight`); `at 12` alone and `12 noon` are noon, and a written
`12am` or `12pm` is kept as written. `tonight at 12`, `tonight at midnight` and
`today at midnight` are the coming midnight at the end of today, and
`tomorrow night at 12` the one at the end of tomorrow; a small-hours time with
"tonight" (`tonight at 1am`) is likewise after that midnight. Wording a task
cannot follow (every few minutes, every other day, weekends, monthly, `weekly`
with no day, more than one day such as `Mondays and Fridays`, or a day left out
such as `every day except Sunday`, or anything unrecognised) is refused in plain
words and nothing is saved, rather than guessed. For several days, make one task
for each day. You can also ask the
schedule helper in chat to create or manage a task. Check the saved task rather
than treating a conversational promise as confirmation.

### Use a skill in a task

A task can use any skill that does work by itself. Start the prompt with the
skill's name, exactly as you would in chat: `/web-search today's headlines` or
`/deep-research electric car prices`. The skill must be the very first thing in
the prompt. A task that starts this way is sent as written; other tasks are sent
with the task's name in front, so the reply says what ran. Before saving, Sovra
refuses a task whose skill is unknown, switched off, missing the details it needs,
or one that only opens a page in Sovra (such as `/schedules`), and says why.
`/team plan this week's meals` hands the task to your helpers, as it does in chat.
Long-running skills such as deep research or a coding run are recorded as
finished, or as **Didn't finish** with the reason, when they end.
Skills that need you there (a file you attach, a Send button, an approval card)
cannot finish unattended: the run is recorded as **Didn't finish** with the reason.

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

Runs more than a week ahead show their date.
The run history retains at most 200 entries across the schedule book.

### Time zones

Tasks run on the clock of the computer's own time zone, by name (for example
`Asia/Dubai` or `Europe/London`), with that zone's rules for daylight saving and
half-hour offsets. The Schedules page says which, for example "Times are in
Dubai time." On Windows the system zone is mapped to its standard name and
Sovra's bundled zone rules are used, so every platform agrees.

- A repeating task is kept as its time on the clock ("9:00 on weekdays"), and
  a dated one-off (`tomorrow at 9`, `next Friday at 4pm`, `tonight at 12`,
  `on 25 Dec at 9`) as a date and time on the clock. The moment it runs is
  worked out from the zone's rules for that date, so a run on the far side of
  a daylight-saving change is right whether or not Sovra was open across it.
  Only delays (`in 3 hours`) and `every N hours` are fixed moments.
- A time the clocks skip (02:30 on a spring-forward night) runs at the first
  moment after the jump (03:00); it is never skipped. A time that happens twice
  (01:30 on a fall-back night) runs once, at the first.
- If the computer's zone changes (travel, or a new zone in its settings),
  clock-time tasks follow the new zone's wall clock, like a phone alarm: 9:00
  stays 9:00. A repeating task (daily, weekdays, weekly) runs at its next time
  after now on the new clock: fly west in the evening and a 21:30 task that has
  not run today still runs at 21:30 tonight. It never runs twice for one day on
  the new clock, so if it already ran today (say at 21:30 in Dubai, 17:30 in
  London), it next runs tomorrow. If the new clock is already past today's
  time (flying east), it does not run straight away; it runs at the next one.
  A dated one-off (`on 8 Dec at 9`) keeps its date and clock time, and delays
  keep their moment. Sovra looks again at startup and at least once a minute
  while open.
- A run missed while Sovra was closed still runs once when Sovra opens again,
  whether or not the zone changed meanwhile: what counts is whether its moment
  has really passed. A timed message more than an hour late is marked as missed
  instead of sent. The catch-up is the missed day's run, not the day it happens
  on: closed through Monday's 9:00 and opened on Tuesday at 8:00, Monday's run
  catches up at 8:00 and Tuesday's 9:00 still runs. A task never runs twice for
  the same day on the current clock.
- If the zone cannot be found, Sovra uses the newest saved task's offset (UTC
  when there are none) with no daylight saving, logs it once, and the page says
  "Sovra could not find this computer's time zone".
- Schedules saved by older versions (which kept only an offset) load as they
  were: each clock-time task keeps its next run and moves into the zone from
  there, without losing or repeating a run.
- The page checks a one-off against the zone the scheduler reports; until the
  scheduler has said, the page leaves that check to the scheduler.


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
both mean every day at 06:15 in the computer's time zone. In Dubai (UTC+4)
(Dubai / UAE), 06:15 local is 02:15 UTC. The app must be running and WhatsApp
connected when the job fires. A disconnected WhatsApp records a failed run and
sends nothing. A second fire while that run is still going is recorded as
**Skipped** and does not send again.

A timed message or search note is only sent within an hour of its time. If
Sovra was closed or the computer was off for longer, it is not sent late: the
run is recorded as **Didn't finish** ("Sovra was not open at the set time"), a
repeating message waits for its next time, and a one-off is finished. Ordinary
tasks are different: they catch up once when Sovra opens, however late, because
only you see the result.

A failed send keeps its reason on the run. Inspect the result before scheduling
another message; service acceptance does not establish delivery or reading.

## Storage and implementation

Tasks and run history live in `schedules.json` under the [app data directory](configuration.md).
The file contains prompt and timed-message text. Writes go to a temporary file
that is flushed to disk before it replaces the old one, and the folder is flushed
after (where the system needs it), so a power cut cannot bring back the old file. If the file cannot be
read, Sovra moves it aside as `schedules.unreadable-<time>.json`, says so, and
starts clean. If it cannot even be opened, nothing is saved over it and Sovra
tries again at its next wake. Only one running Sovra owns the schedules at a
time (it holds `schedules.lock`): a second copy on the same data says so, runs
no tasks and saves nothing, so a task never runs twice and one copy never
replaces the other's tasks. When the first copy closes, the second takes over
within a minute. The runtime restores the previous schedule book after a failed save and
does not dispatch a run until its run record has been saved. This prevents a
failed persistence operation from silently starting an unsaved task; it does not
guarantee exactly-once delivery by an external messaging service.

- [Core rules](../crates/sovra-core/src/schedules.rs): cadence parsing, due times,
  overlap handling, bounded history and reducers.
- [Runtime](../crates/sovra-runtime/src/schedules.rs): persistence, wake loop and dispatch.
- [Native page](../crates/sovra-ui/src/schedules_view.rs): task form, list and timeline.
