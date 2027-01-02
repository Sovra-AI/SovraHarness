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
fields. A blank timing field means every day at 9:00. The name can be at most
120 characters and the instruction 4,000. You can keep 100 tasks. A blank name
or instruction is refused, and nothing is saved.

Examples of supported cadence text are `in 1 minute`, `just once`,
`every weekday at 9`, `Fridays at 4pm`, `every evening at 7`, `every day at noon`,
`every 4 hours`, `every 10 minutes`, `every 10 minutes for 1 hour`, `tomorrow at 9`, `today at 5 pm`, `tonight` and
`next Monday at 8`. `every 10 minutes for 1 hour` is one job: it sends when you
save it, then every 10 minutes, and it stops before the hour is over. It is not
six separate reminders and it is not every hour. A word like "tomorrow", "tonight" or "next Friday" makes a
single run at that time; a time that has already passed is refused. "Evening",
"night" and "afternoon" turn a bare 1–11 into p.m. A time may be written
`9:30 pm`, `9.30 pm`, `9.30pm` or `9.30 p.m.`. A bare 12 with "night",
"nightly", "tonight" or "midnight" is midnight (`every night at 12`,
`every day at 12 midnight`); `at 12` alone and `12 noon` are noon, and a written
`12am` or `12pm` is kept as written. `tonight at 12`, `tonight at midnight` and
`today at midnight` are the coming midnight at the end of today, and
`tomorrow night at 12` the one at the end of tomorrow; a small-hours time with
"tonight" (`tonight at 1am`) is likewise after that midnight. Wording a task
cannot follow (every few seconds, every other day, weekends, monthly, `weekly`
with no day, more than one day such as `Mondays and Fridays`, or a day left out
such as `every day except Sunday`, or anything unrecognised) is refused in plain
words and nothing is saved, rather than guessed. For several days, make one task
for each day. You can also ask the
schedule helper in chat to create or manage a task. Check the saved task rather
than treating a conversational promise as confirmation.

`hourly`, `every hour`, and `every one hour` all mean once every 60 minutes.
`every 10 minutes`, `every minute` and `every half hour` repeat at that gap; the
shortest gap is one minute.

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

A skill of yours with **Use it on its own when a request fits** off is only started by
you. Add the task on this page yourself, or name the skill when you ask in chat: "every
Friday at 9 run /pay-bills". The AI can ask you something first: Sovra looks at what you
typed yourself in your last three messages of that chat, on the computer or on your
paired phone. Words that a button or a task sent for you do not count, nor do words that a
screen put in the message box unless you changed them, messages on WhatsApp or Telegram,
or ones from before this was added. If you did not name the
skill, the AI cannot put it in a task, and cannot start or resume a task that begins
with it. It tells you to do that here. Tasks you already have keep running.

### On a computer without an AI of its own

Your chats can [borrow an AI from a group](groups.md#ask-the-group-or-borrow-an-ai). A
task that runs by itself cannot, because it is not certain which group may read it, and
nobody is there to say so. The run is recorded as **Didn't finish** and tells you that.
Connect an AI in **Models**, and the task can run. The same goes for a message that
somebody else sends you on WhatsApp or Telegram: Sovra does not hand it to a group, and
**Connections** says why.

### What the page shows

The page shows active and paused tasks, how many are on, how many ran today,
and how many finished in the last 30 days, plus recent results and a timeline
for 24 hours, 7 days or 30 days. A prompt task has **Run in chat**, **Pause**
or **Resume**, and **Delete**. **Run in chat** asks the AI in the open chat and
does not send a message. When the open chat is for a group, or in a group's project, it
opens a new chat instead. A task the AI wrote in a chat for a group always runs in a new
chat for that group, or in a new **Just me** chat when this computer has left the group.
The task says so above its buttons. What you typed in a chat and did not send stays in
that chat. On a one-time prompt it also pauses the task, so the
saved time does not run as well unless you resume it. A timed message or a
search note has no **Run in chat**. **Delete** asks you to click again. When
you are in a group, a prompt task has **Share…**, which sends the group a copy of
the task. With more than one group you choose which one; Sovra does not guess it. A
task that sends is not shared. Pause stops later starts and a waiting retry. It does not
stop work already going out. One-shot tasks pause after they fire. One that
already succeeded cannot be turned back on; make a new task. A delay you paused
before it was due keeps that time when you resume it. A dated one-off resumed
after its time runs soon.

Nobody types what a task asks when it runs by itself, so Sovra does not remember those
words as something you said. What you type in the chat of a run is remembered as usual.
When the AI wrote the task in a chat for a group, the chat of its run is for that group
too ([why](groups.md#use-a-group-in-a-chat)).
A schedule you added from a group's **Shared** page is your own copy. Sovra does not
remember which group it came from, so **Run in chat** treats it like a task you wrote
yourself and can ask it in the chat that is open. Read it first when it is about something
that only that group should see.

If saving a change fails, the previously saved task stays in effect. A new task
does not become active, and a requested run does not start, until the scheduler
has saved the change. Automatic runs retry after 30 seconds when storage is
unavailable; other controls remain available during that wait.

## Timing and results

Due tasks run once when the scheduler next wakes. Repeating tasks calculate their
next time from that wake, rather than replaying every interval missed while the
app was closed. If the same task is still running, the overlapping occurrence is
recorded as **Skipped**. A fixed set of messages is not skipped: the next one
waits its turn. On restart, a chat run that was still going is **Didn't finish**
("Sovra was closed before this finished"); a timed message waiting to be tried
again keeps waiting (see below). A chat-prompt run with no end after two hours
is also **Didn't finish** ("It took more than two hours, so Sovra stopped waiting
for it."), so a lost signal cannot block the task for good. Timed
messages and search notes are never closed this way, because a second fire could
send the same message twice; they report their own end. A run that could
not start because no AI is connected, that you stopped, or whose search failed is
recorded as **Didn't finish** with its reason, never as a success. A scheduled
web search runs beside the scheduler, so a slow search does not delay other tasks.
A search that has not answered after two minutes is tried again.
While **Web search** is off, no search is started at all; see
[When web search is off](#when-web-search-is-off).

Runs more than a week ahead show their date.
The run history keeps at most 200 finished runs. A run that is still open is
never dropped to make room.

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
there is no second **Send** review when it fires. It can go to your own chat,
or to one saved person by name. A phone number, chat id or group id is refused
for these exact words, because nobody reviews the message before it leaves.
A name that matches one saved person is stored as that person. If several people
match, their names are shown and the job is not saved. A saved person with no
address on that app is not given a made-up one. The channel must be connected when the job runs.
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
nothing, or only a finding this job already sent, sends nothing, does not
make a finding up, and the run is **Didn't finish** ("Nothing new to send."). "Every 10 minutes for 1 hour" to Dad is still one job. It
sends at the start and every 10 minutes through 50 minutes, then stops. A unique
group name is stored as that group's id. A unique saved name is stored as that
person. If the name matches more than one person or group, or none, nothing is saved. `every morning at 6:15 am` and `every morning at 615 am`
both mean every day at 06:15 in the computer's time zone. In Dubai (UTC+4)
(Dubai / UAE), 06:15 local is 02:15 UTC. The app must be running and WhatsApp
connected when the job fires. A disconnected WhatsApp sends nothing until it
reconnects; the message is tried again on its own (see below). A second fire while that run is still going is recorded as
**Skipped** and does not send again.

### A fixed number of messages

For a set number of messages spaced apart, ask for them in one go: "Send Dad these
10 messages on WhatsApp, one every 10 minutes." The helper saves **one** task with
all the messages (`send_texts` with `send_texts_once`). Each goes out once, in
order, and the task stops after the last; the first goes out after one gap. A
message that is late does not lose its place: the ones behind it wait their turn.
A one-off time such as `in 10 minutes` is refused for a set, because it has no gap.

### When Sovra was closed at the set time

Closed here means that Sovra had quit. Schedules still run while Sovra carries on
without its window, but a schedule alone does not keep it running: with nothing else
to do, closing the window quits Sovra. A [workflow](workflows.md#let-it-start-by-itself)
that is switched on does keep it running.

A timed message or search note is only sent within an hour of its time. If
Sovra was closed or the computer was off for longer, it is not sent late: the
run is recorded as **Didn't finish** ("Sovra was not open at the set time"), a
repeating message waits for its next time, and a one-off is finished. Ordinary
tasks are different: they catch up once when Sovra opens, however late, because
only you see the result.

### When web search is off

**Web search** under **Settings → Memory & tools** also covers the tasks here that
look something up and send it. While it is off, such a task looks nothing up and
sends nothing. It stays in Schedules with "Waiting: web search is off" and a
**Turn on web search** button. That button turns on the same setting, so chat and
Code can search the web again too. A task you make while the switch is off is
saved, waits in the same way, and the chat helper tells you so.

Waiting is not a failure. A time that passes while the switch is off is treated
like one that passed while Sovra was closed: within the hour the task runs once
when you turn web search on, and after that it goes on with its next time. It
never runs several times to catch up. The results then show one line, **Skipped**
with "Web search was off.", however long the switch was off. A one-off whose time
is more than an hour gone is finished; make a new task. A search already waiting
to be tried again is kept or given up by the same hour.

Tasks that ask the AI follow the switch too, and they do not wait. While it is off:

- The AI gets no web search, no [Chrome helper](plugins.md#chrome) and no research
  helper. Nobody is there to watch the browser window, so a task cannot use it to
  look things up instead, also when its words name the browser or a web address.
- A task that is a search or a page to open does not run. Examples are a task that
  starts with `/web-search` or `/deep-research`, "Search the web for …" and "Open
  bbc.co.uk and …". The run shows **Didn't finish** with "Web search is off, so this
  task can’t look anything up. Turn it on in Settings under Memory & tools." It runs
  again at its next time.
- A task that may need something from the internet, such as the weather, runs without
  it. Its answer starts with "Web search is off, so this was answered without it."
- A [terminal command](terminal.md) that reads a web page, such as `curl`, asks each
  time, also when you chose **Always allow** for it before. With nobody there to
  answer, it does not run.

The switch does not cover plugins and services you connected yourself, such as
GitHub or Google. Each has its own switch, and a task can use them. One thing is
covered: a task adds no web page or video to a [NotebookLM](connected-services.md#notebooklm)
notebook, because Google would fetch it. The switch also does not cover what a program
or script does by itself once you chose **Always allow** for it.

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

The message card under the chat says "Accepted by the messaging service.
Delivery and reading are not confirmed." until the other person's phone reports
it, and then "Delivered to their device." A card that stays accepted reached
WhatsApp and has not reached their phone yet, for example because the phone is
off. Telegram answers in the same call that sends, and that card does not later
change to delivered.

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
guarantee exactly-once delivery by an external messaging service. Sending is
at-least-once with a guard against repeats: a retry happens only when nothing went
out, or under the same message id. An unfinished timed message keeps its exact
words on its run until it is sent or given up.

The log (`logs/` in the app data directory) records each fire, attempt, retry,
confirmation and refusal with the run's id.

- [Core rules](../crates/sovra-core/src/schedules.rs): cadence parsing, due times,
  overlap handling, bounded history and reducers.
- [Runtime](../crates/sovra-runtime/src/schedules.rs): persistence, wake loop and dispatch.
- [Native page](../crates/sovra-ui/src/schedules_view.rs): task form, list and timeline.
