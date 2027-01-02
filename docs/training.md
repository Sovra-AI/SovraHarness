# Train a model from your own text

Training teaches a model from text you choose, inside Sovra on your computer.
No chat provider or API key is needed. Open **Training**, or find **Teach your
own AI model with your group** on **Skills** and choose **Try in chat**. The
`/training` shortcut opens the same page.

## Choose what you want to teach

| Your goal | Choose | What you get |
| --- | --- | --- |
| Watch a small model learn your writing style | **Start training** with a built-in starting point | A text continuation model under **Your models**. No download. Starter, Small and Medium can train with your group; Large trains locally. |
| Teach an existing chat model from your writing | **Teach a real AI model → Download and teach** | A local taught version under **Your taught AI models**, with **Talk to it** and comparison against the original. The first use downloads the chosen model. |
| Prepare marked knowledge for a separate computer pool | **Use what I marked → Make ready for a computer pool** | A folder of text and a manifest. Running a pool job is a separate step through the Computer pool plugin. |

Neither kind of training replaces the AI answering your ordinary chats. The
chat-model route runs on this computer's processor only; group training,
graphics cards, Ollama copies and bucket backups below apply to the small
models. See [Teach a real AI model](#teach-a-real-ai-model) for that separate
journey and [Limits](#limits) for the supported boundaries.

Start with the sample to learn the controls. Before choosing private writing,
read [Privacy and consent](#privacy-and-consent): a group helper receives pieces
of the training text, and a finished model can repeat what it learned.

## Your first run

1. Open **Training** in the sidebar. It is also on **Skills** as
   **Teach your own AI model with your group**, and in the guided tour.
2. Look at the **This computer** card. It shows what this computer has to train
   with, whether training will use its graphics card, and which model sizes it
   is comfortable with.
3. Under **What should it learn?**, leave **Try the sample** selected. The
   built-in garden sample is about 2,000 characters.
4. Leave the suggested **Starting point** and the **How thorough?** choice as
   they are, or pick **Quick try** to finish sooner.
5. If you are in a group, decide about **Train with my group**. Leave it on to
   let the group help and to give everyone the finished model. Turn it off to
   keep this run on this computer. If you are in more than one group, it starts
   off, and you [choose the group by name](#when-you-are-in-more-than-one-group).
   Read [Privacy and consent](#privacy-and-consent) before sharing your own text.
6. Press **Start training**.
7. Watch the chart fall and the sample under **What it writes right now**
   change from noise into words. **Pause** and **Resume** continue the same
   run. **Finish now and keep the model** ends the run early; nothing is lost.
8. When the run finishes, the model appears in **Your models**. Press
   **Try it**, type a beginning, and press **Continue this text**.

To teach it your own writing, choose **Use my text** and paste, or
**Use a text file** and pick a file. Text must be 32 bytes to 4 MiB of plain
UTF-8. A file must end in `.txt` or `.md`. Sovra uses only the text you choose
on this page: chats and shared notes are never added, and your knowledge only
where you marked it, as the next section explains.

## Train from what you marked

Folders, saved work and the details under **About you** each have an
**OK to train on** switch. Every switch starts off, so nothing is used for
training until you turn it on.

| Where | The switch |
| --- | --- |
| **Knowledge → Folders** | In **Settings for this folder**, when a folder is open. The folder's current files are used, not older versions or removed files. |
| **Saved work** | On an open piece of written work: documents, checklists, tables, code and notes. Pictures, web pages, diagrams, data and website projects do not have it. A marked piece shows **OK to train on** on its card. |
| **Knowledge → About you** | One switch for all your current saved details. Stopped or replaced details are never used. |

Then, under **What should it learn?**, choose **Use what I marked**. The page
reads the marks and shows how many places are marked, how much text that is and
the largest ones. It reads them again each time you open Training, or when you
press **Check again**. **Start training** reads the marks once more, so a switch
turned off a moment ago is never used.

One run uses up to 4 MiB. When more is marked, each place gets an even share
and a small place's unused share goes to the larger ones, so one big folder
cannot crowd out a letter or your About you details. Text that appears twice,
such as the same file in two folders, is used once. Places take turns, so the
part a run keeps back to check itself comes from all of them. Line endings,
stray control characters and runs of blank lines are tidied first. The same
marks always give the same text.

### Make it ready for a computer pool

**Make ready for a computer pool** writes the marked text, up to 64 MiB, to the
`knowledge-set` folder inside `training/` in the
[app data directory](configuration.md#data-location). The page shows the full
path.

| File | Contents |
| --- | --- |
| `part-0001.txt`, `part-0002.txt`, … | The text, plain UTF-8, at most 960 KiB each, split between passages |
| `manifest.json` | Format `sovra-training-set/1`; each part's size and BLAKE3 hash; the marked places it came from |
| `README.txt` | How to use it on a pool, in plain words |

The folder is built beside the old one and swapped in whole, so a pool never
sees half of it, and it is made again each time you press the button. It holds
only what you marked.

- **Sovra Compute Pool (`dist-alloc`).** Ask Sovra to run a training job on
  your computer pool. The plugin's **Run a job on my computer pool** skill finds
  this folder, makes it a dataset with
  `dist-alloc dataset create sovra-knowledge part-*.txt`, and gives each copy of
  the job its parts with `--dataset sovra-knowledge --partition`. The pool
  names each file by its BLAKE3 hash, the same hash as in the manifest, so a
  part that did not change is not sent again.
- **Kubernetes (the plugin's K3s pool).** Each part fits in one ConfigMap,
  which Kubernetes keeps under 1 MiB, for example
  `kubectl create configmap sovra-knowledge-0001 --from-file=part-0001.txt`. For
  many parts, copy the folder to a volume the job mounts.

Training gives way to chat. While Sovra's chat AI is answering, training waits
and carries on afterwards. This is not operating-system idle detection, and
there are no power or temperature budgets.

## Train with your group

Group training needs a group first: [create or join one](groups.md#start-or-join).
Keep Sovra open on the computers taking part.

```mermaid
sequenceDiagram
  participant Owner as Your computer
  participant Helper as A group computer with Help the group train on
  participant Member as Every other group computer
  Owner->>Owner: Start training with Train with my group on
  Helper->>Owner: Is a training run going?
  Owner-->>Helper: Yes, with its name and progress
  loop While the run is going
    Helper->>Owner: Ask for a piece of work
    Owner-->>Helper: A short piece of the chosen text and the current model
    Helper->>Owner: An update made of numbers
    Owner->>Owner: Check it, fold it in, save
  end
  Owner->>Owner: Finish and save the model to Your models
  Owner->>Helper: A finished model is ready
  Owner->>Member: A finished model is ready
  Helper->>Owner: Fetch the model file
  Member->>Owner: Fetch the model file
  Helper-->>Owner: Received
  Member-->>Owner: Received
```

### On the computer that owns the run

1. Choose the text, starting point and thoroughness as for a run on one computer.
2. Leave **Train with my group** on and press **Start training**. This one
   choice, made for this run, is what allows group computers to receive pieces
   of the chosen text. Nothing else grants it.
3. The **Helpers** tile shows how many computers are helping now and how many
   rounds they have given. Your computer keeps training on its own as well, so
   the run never waits for a helper.
4. **Pause** stops this computer's work and stops giving out work.
   **Carry on without my group** keeps the run going on this computer only, and
   its finished model stays here. You can also press it while the run is paused.

#### When you are in more than one group

Sovra does not guess which group you mean, and the group you looked at last does
not count.

- The switch is called **Train with one of my groups** and starts off. Turn it on
  and **Which group?** lists your groups by name. **Start training** is off until
  you choose one.
- The group you chose is named on the switch and on the button, for example
  **Start training with Family**. Only its computers get pieces of your text, and
  only they get the finished model.
- If this computer leaves that group before you start, the switch goes off. It
  never moves to another group.
- The same happens when a saved group could not be opened: Sovra names the group
  that is there, and waits for you to choose it.

#### A run stays with its group

The run keeps the group it was started with, whatever you open or join in
**Groups** meanwhile, and also after **Pause**, a restart and **Resume**.

- After a restart a run waits, paused, and sends nothing. The page says which
  group gets pieces of the text when you press **Resume**, and that the finished
  model goes there too. Press **Carry on without my group** first if you do not want
  that any more.
- If this computer has left that group, or was removed from it, nothing is sent
  to any group. The page says so, and the run goes on here alone. Joining the
  group again does not change that run.
- If Sovra cannot open the group right now, nothing is sent until it can.
- An unfinished run from an earlier version of Sovra did not note which group it
  was with. It goes on on this computer only, and the page says so.
- **Start new training** and **Continue this** are new runs, and use what the
  switch says at that moment.

#### Things that hold a group's words

A reply that your AI wrote from a group's notes can hold that group's words, and so
can what you save from it. So can the folder that Sovra keeps for a project of that
group. When you use **Use what I marked** with a group, saved work and project folders
that can hold the words of another group are left out, and the page says how many.
A model you trained from such work, or got from a group, cannot go to another group,
and another group cannot continue it. On this computer alone you can use all of it.
Sovra can tell this only for work and models saved since it began to note it: models
from earlier versions carry no such note.

The **Large** starting point trains on this computer only, because its work
pieces do not fit in one group message, so **Train with my group** is not
offered for it. To give a finished Large model to the group, press
**Share with my group** on it in **Your models**. In more than one group, press
**Share with a group…** and choose the one.

### On a computer that helps

1. Open **Groups → AI & Settings** and, under **Shared AI & Training**,
   turn on **Help train group models when idle**. It is off until you turn it
   on, and it stays as you left it when Sovra restarts.
2. That is all. Sovra looks only while this computer is idle: the switch is
   on and **Stop helping** has not been pressed since this start, it is not
   training its own model, not holding a run it started with the group
   (including a paused one), not already helping, not writing a model trial,
   not teaching a real model, and not in the middle of a chat answer. Help
   starts only after another computer in this session says it is running a
   shared run. The Training page shows **Helping your group** with who is
   being helped and how many rounds this computer has given.
3. Each group has its own switch. With the switch on for one group only, this
   computer never helps a run of another. Turning it off for a group stops the
   help that is going on there. With more than one group, the page says in which
   one this computer helps.
4. **Stop helping** stops at once and keeps helping off until you restart
   Sovra, or turn **Help the group train** off and on again. Starting your own
   run also ends automatic helping, and your run starts.

A helper works on one piece at a time and sends back only an update made of
numbers. It never sends any of its own text or files, and its own saved run
and models are left as they were. **Advanced** also has **Help one computer
now**, with a **Help now** button beside each group computer; that works
without the switch because choosing the computer is the consent.

### How everyone receives the model

When a run started with **Train with my group** finishes or is stopped, the
owner's computer tells each group computer that a model is ready and keeps
offering it. Each computer then fetches the file itself, checks it, and adds it
to **Your models** marked as coming from that person and computer.

- Receiving does not depend on **Help the group train**. Every current member
  of the group receives finished models.
- The model goes to the group of the run and to no other. A group is not told
  about the models you have with another one. The name on the model is the one you
  have in that group.
- A computer that was switched off gets the model later. Each computer asks the
  others for new models when Sovra starts, when the Training page opens, about
  every 30 seconds for computers it has heard from recently, and about every
  two minutes for the rest.
- The owner's **Your models** shows **On N of M computers in your group** (or
  in the group's name, when you are in more than one),
  names the computers it has still to arrive on, and remembers this across
  restarts.
- A received file is kept only if it is the size its description says, its
  content matches its identity exactly, and the training engine accepts it.
  Otherwise the page says a model did not pass its checks and nothing is kept.
- A model is data. Sovra never runs a received model as a program. It is used
  only by **Try it** and as a starting point for more training.
- To give the group a model trained without the group, press
  **Share with my group** on that model. In more than one group, press **Share
  with a group…** and then the name, such as **Share with Family**. Only the
  computer that trained a model can share it; received models are not passed on.
- A model is shared with one group. To share it with another, this computer first
  has to leave the group it is shared with.

A slow or missing helper does not hold the run up. If a helper disappears, a
fresh piece is given out and its late answer is refused. An update that does
not match its piece (wrong computer, wrong size, wrong count, or numbers that
are not finite) is refused and the saved model stays as it was.

## Watching it learn

While a run is going, and after it, the page shows a progress bar, a chart,
stat tiles and a sample.

| What you see | What it means in plain words |
| --- | --- |
| **Round** x of y | One round reads a handful of short stretches from different places in the text and folds what was learned into the model. The preset decides how many rounds there are. |
| **Speed** | Letters a second: how many next-letter guesses this computer learns from each second. |
| **Time left** | Worked out from the measured speed, and rounded. It says **Measuring…** until a speed is known. Before you start, each preset shows a rough guess for this computer. |
| **Loss** | How surprised the model is by the text it is learning from. Lower is better. An untrained model starts near 5.5, which is a blind guess among all 256 possible bytes, and the page says **Still guessing at random.** The page also says it in words, for example "Narrowed each next letter down to about 10 choices." |
| **Check loss** | The same measure on the end of your text, which is kept back and never learned from (10% unless you change it). It shows whether the model has learned the style or only memorised the text. The tile says **Off** when nothing is kept back, and **Not measured yet** until the first check. |
| **Helpers** | Group computers helping right now and the rounds they have given, or **This computer only**. |
| **What it writes right now** | A short piece of text the model wrote at the last check, so you can read the improvement. |

The chart draws the **Learning loss** as one line and the **Check loss** as a second. Both
should fall. If the loss keeps falling while the check loss rises, the model is
memorising a small text: stop, or give it more text. The **Thorough** preset
finishes early by itself when the check loss has stopped improving.

Loss is a measure of next-letter guessing on your text. It is not a score of
chat quality. The chart keeps at most 240 points; on a long run it thins out
older points and still spans the whole run. After a restart the chart is
restored with the saved run.

## The This computer card

| Fact | Where it comes from |
| --- | --- |
| **Computer** | The operating system's name and version, and the processor type (for example `x86_64` or `aarch64`) |
| **Processor** | The processor's name |
| **Cores** | Cores and threads, for example "8 cores, 16 threads" |
| **Memory** | Total memory and memory free right now. Free memory is refreshed each time the page opens and when you press **Check again**. |
| **Training engine** | **Graphics card** when Sovra trains on this computer's graphics card, otherwise **Built-in processor engine**. See [Graphics cards](#graphics-cards). |
| **Graphics** | The name of the graphics card in use. The row is absent when the processor does the work. |
| Recommendation | One sentence, for example "This computer is comfortable with Small and Medium models." |

The facts are read on this computer through the operating system. Nothing is
run and nothing is sent anywhere, including to your group. A fact that cannot
be read shows **Not known**. A processor name that cannot be read shows
**Unknown processor**. Only when total memory or the thread count cannot be
read do just **Starter** and **Small** count as comfortable. Each starting
point is marked **Recommended for this computer.**, **Comfortable on this
computer.** or **Likely to be slow on this computer.**

The suggested starting point favours seeing a result soon: **Small** on most
computers, **Medium** when training uses a graphics card or there are at least
8 processor threads and 8 GiB of memory, and **Starter** on a very small
computer. **Large** is never suggested for a first run: it needs a long run to
beat Medium.

### Graphics cards

Sovra trains on a graphics card when the computer has one that passes three
checks, made once each time Sovra starts, the first time the Training page
needs them:

1. It is a real card. A software renderer that only imitates one is ignored.
2. It gives the same answers as the processor on a small test model.
3. It is clearly faster: at least one and a half times the processor's speed
   on the Small model. A weak card built into a processor can be the slower
   of the two, and then the processor is used.

A separate card is tried first, then one built into the processor. Nothing is
installed or downloaded for this, and there is no setting to turn on: the
graphics engine is part of the same Sovra executable on macOS (Metal), Windows
(DirectX 12 or Vulkan) and Linux (Vulkan), and uses the driver the computer
already has.

On a card, each round reads four times as much text and a preset takes half
as many rounds: twice the reading of a processor run in a fraction of the
time. The **Starter** table always trains on the processor, where it already
takes seconds.

If the card fails during a run (it runs out of memory because another program
is using it, the driver stops, or the card is unplugged), the step that failed
is done again on the processor and the run carries on there. The card is then
left alone until Sovra is restarted. Nothing is lost, but the rest of that run
is slower, because it keeps its graphics-sized rounds.

Results on a card and on a processor agree to several decimal places, not bit
for bit. A run that must repeat exactly should be compared on one engine.

## Starting points

Every starting point is built into Sovra and starts untrained. They read and
write plain bytes, so there is no vocabulary file and any language or alphabet
works. A model can look back only as far as its **reach**.

| Starting point | What it learns | Size | Reach | Model file | Comfortable with | Group can help train it |
| --- | --- | --- | --- | --- | --- | --- |
| **Starter** | Which letters follow which. Learns in seconds. | 65,536 values | 1 byte | 0.3 MB | 1 thread, 256 MiB | Yes |
| **Small** | Words and short phrases. A good first real try. | 137,216 values | 64 bytes | 0.5 MB | 2 threads, 1 GiB | Yes |
| **Medium** | Sentences and style. A group makes it quicker. | 875,520 values | 128 bytes | 3.3 MB | 4 threads, 2 GiB | Yes |
| **Large** | Longer passages. Slow without a graphics card. | 2,817,280 values | 256 bytes | 10.7 MB | 8 threads, 4 GiB | No, this computer only |

**Starter** is a table of letter pairs. **Small**, **Medium** and **Large** are
small transformers (the same kind of design as large language models, at a
tiny fraction of the size): 2, 4 and 6 layers, 64, 128 and 192 wide.

Below the built-in sizes, the card lists models in **Your models**,
including ones you received, each with a **Continue this** button. The first
three are shown; **Show all N models** opens the rest, and **Show fewer**
closes that list again. Training continues that model with the text you choose
and keeps its size. The result is saved as a new model; the one you started
from is not changed.

## How thorough?

Each preset is a complete set of recommended settings, so Advanced never has
to be opened.

| Preset | In one sentence | Starter rounds | Small rounds | Medium rounds | Large rounds |
| --- | --- | --- | --- | --- | --- |
| **Quick try** | A short run to see it learn. | 80 | 600 | 240 | 120 |
| **Balanced** | A good model in a reasonable time. | 400 | 2,000 | 3,200 | 6,000 |
| **Thorough** | The best result. Leave it running, and pause whenever you like. | 2,000 | 10,000 | 12,000 | 20,000 |

These are the rounds on a processor, where a round of a Small, Medium or Large
model reads about 512 bytes. On a [graphics card](#graphics-cards) a round
reads about 2,048 bytes and each preset takes half the rounds shown.

**Starter** uses more rounds when the text is long, so that all of it is read.
**Thorough** finishes early when the check loss has not improved for 400
(Starter), 2,000 (Small), 2,400 (Medium) or 4,000 (Large) rounds, or half
those on a graphics card.

The bigger a model, the more it must read before it is any good. Measured on
a 280 kB text, Small, Medium and Large all sit near a check loss of 2.3 (about
what the Starter table manages) until they have read roughly 1, 1.6 and 3 to 4
million bytes, and then improve quickly. **Balanced** is sized to get each
model past that point, which is why the larger models get more rounds, not
fewer. **Quick try** stops well short of it for Medium and Large: it shows the
run working, not a finished model.

A short text gets fewer rounds than the table says. Reading the same text
over and over only memorises it (on the built-in sample the check loss is
best after 60 to 150 readings and climbs after about 200), so no preset lets
Small, Medium or Large read the text more than 120 times. On the sample that
is 452 rounds on a processor and 113 on a graphics card, whichever preset is
chosen; texts of about 100 kB and more always get the full number.

Measured on one desktop (AMD Ryzen 7 3700X, 8 cores; NVIDIA RTX 2080 Ti),
release build, while the computer was also doing other work. Loss is shown as
loss at the end (check loss).

**Quick try** on the built-in sample:

| Starting point | Processor | Graphics card |
| --- | --- | --- |
| Starter | 0.5 s, 300,000 guesses a second, 1.99 (2.32) | trains on the processor |
| Small | 10 s, 22,000, 1.02 (2.42) | 1.6 s, 163,000, 1.76 (2.23) |
| Medium | 24 s, 5,100, 1.74 (2.29) | 7 s, 50,000, 1.74 (2.15) |
| Large | 34 s, 1,800, 1.96 (2.20) | 10 s, 16,000, 2.00 (2.18) |

**Balanced** on a 280 kB text (this repository's documentation):

| Starting point | Processor | Graphics card | Textbook trainer on the card, same steps |
| --- | --- | --- | --- |
| Starter | not measured | 3 s, 2.60 (2.78), on the processor | does not apply |
| Small | 50 s, 1.73 (1.70) | 10 s, 1.60 (1.61) | 1.67 (1.54) |
| Medium | 6.8 minutes, 1.72 (1.72) | 70 s, 1.28 (1.41) | 1.35 (1.43) |
| Large | 30 minutes, 1.58 (1.60) | 6.7 minutes, 1.09 (1.43) | 1.01 (1.43) |

Before these settings, the same Balanced runs on the same text ended at check
losses of 2.15 (Small), 2.41 (Medium) and 2.60 (Large), on either engine.

These are one machine's numbers, not a promise for yours; the page measures
your computer's own speed once a run is going. A development build
(`cargo xtask dev`) trains several times slower than a released build. No
speed-up from adding group computers has been measured. That measurement is
on the [roadmap](roadmap.md). To measure your own computer, see
[Measuring it](#measuring-it).

## Advanced reference

**Advanced** is closed by default; **Show advanced settings** opens it.
Changing a setting makes the run a custom one; **Reset to recommended** puts
the preset's settings back. A value outside its
range is refused with a sentence naming the setting, and nothing starts.

Step sizes and other fractions are typed as ordinary decimals, such as 0.003.
The settings are grouped as they are on the page.

**How much training**

| Setting | What it does | Range | Recommended |
| --- | --- | --- | --- |
| Rounds | How many times the model is improved | 20 to 100,000 | From the preset |
| Text per packet | Most bytes of your text handed out in each round. For Small, Medium and Large a packet is short stretches from different places in the text, one for each window when they fit; when they do not, the windows share the stretches that do. | 64 to 4,096, and at least the model's reach plus one | Room for every window: Small 544, Medium 528, Large 520 (four times that on a graphics card); Starter 512 |
| Windows per step | Stretches of text read from the packet in each step | 1 to 64; always 1 for Starter | Small 8, Medium 4, Large 2; on a graphics card 32, 16 and 8 |
| Steps per round | Learning steps taken on a packet before its result is folded in. More than one makes each round cost more without teaching more. | 1 to 16 | 1; Starter 4 |

**Step sizes**

| Setting | What it does | Range | Recommended |
| --- | --- | --- | --- |
| Round step size | How far the model moves each round. This is the step size that matters: lower is steadier, higher is quicker and riskier. | 0.000001 to 1 | Small 0.005, Medium 0.003, Large 0.0015, Starter 0.25 |
| Step size over the run | Whether the round step size stays the same (**Steady**), eases down to a tenth (**Ease down**), or warms up first (**Warm up, then ease down**) | One of the three | Warm up, then ease down; Starter Steady |
| Warm-up rounds | Rounds spent easing the step size up at the start | 0 to the number of rounds | A twentieth of the rounds, at least 5; Starter 0 |
| Learning rate | Step size inside one packet, the same in every round. It mostly sets the direction, so changing it does little. | 0.000001 to 10 | 0.003; Starter 0.1 |
| Steps inside a packet | The rule a computer uses for its learning steps on one packet: **Plain steps (SGD)** or **Adaptive steps (Adam)**. Its memory starts fresh with every packet. With plain steps the round's own Adam sees the whole correction; adaptive steps pass on only its direction, which measured slightly worse. | One of the two | Plain steps (SGD) |
| Weight decay | Gently pulls values towards zero so the model does not just memorise; 0 turns it off | 0 to 1 | 0 |
| Step limit | Largest correction one step may make; 0 means no limit. Each round's folded-in update is always limited as well. | 0 to 1,000 | 1; Starter 0 |

**Checking and sample text**

| Setting | What it does | Range | Recommended |
| --- | --- | --- | --- |
| Check share | Percent of the end of your text kept back to check the model on text it has not learned from; 0 means no check | 0 to 30 | 10; 0 for text under 160 bytes |
| Rounds between checks | Rounds between checks and fresh sample text | 1 to 10,000 | Quick 20, Balanced 50, Thorough 100, or half those on a graphics card; Starter 10, 20, 50 |
| Stop when stalled | Finish early after this many rounds without a better check result; 0 means never | 0 to 100,000 | 0 for Quick and Balanced; see the presets for Thorough |
| Sample variety | How adventurous the sample text is; 0 always picks the likeliest letter | 0 to 5 | 0.8 |
| Sample length | Bytes of sample text written each time | 16 to 512 | 200 |
| Seed | Starting number for the random choices, including which stretches of text each round reads. Keeping it the same makes a run on one computer, without helpers, repeatable on the processor engine; on a graphics card it repeats to several decimal places. | Any whole number from 0 | 42 |

**This computer**

| Setting | What it does | Range | Recommended |
| --- | --- | --- | --- |
| Processor threads | Threads the processor engine uses; 0 lets Sovra decide (up to 4). More rarely helps models this small. It has no effect on work done by a graphics card. | 0 to 64 | 0 |

**Group helpers**

| Setting | What it does | Range | Recommended |
| --- | --- | --- | --- |
| Rounds a helper may lag | A helper's result is turned away once the run has moved this many rounds past where the helper started | 1 to 1,024 | 128 |
| Lag discount | How quickly an older result counts for less, for each round it is behind | 0 to 100 | 0.02 |
| Seconds a helper may keep a packet | How long a helper may hold a packet before it is given to another computer | 5 to 3,600 | 120 |

A **Starter** run on its recommended settings is sent to helpers in the form
that Sovra 0.5.0 understands. Changing its text per packet above 512, its
steps inside a packet, step size over the run, learning rate, weight decay or
step limit moves it to the
newer form, which 0.5.0 helpers cannot read.

## Your models and Try it

**Your models** lists every model on this computer, newest first: its name,
starting point and size, how far it was trained, and where it came from
(**Trained here**, or from a person and computer in your group).

- **Try it:** type a beginning of up to 512 bytes, or nothing, and press
  **Continue this text**. The model continues it with up to 240 bytes. Each try is different, and one try runs
  at a time.
- **Share with my group:** offer a model trained on this computer to your
  group. In more than one group it is **Share with a group…**, and you choose which.
  See [How everyone receives the model](#how-everyone-receives-the-model).
- **Copy file location:** copy where the model file is on this computer.
- **Add to Ollama:** add a Small, Medium or Large model to the Ollama on this
  computer. See [Run your model in Ollama](#run-your-model-in-ollama).
- **Back up now:** copy the model to your storage bucket. See
  [Back up to your own storage bucket](#back-up-to-your-own-storage-bucket).
- **Continue this** under **Starting point** trains a model further.

Each model shows its [privacy check](#does-the-model-repeat-your-text) and
how its copies went: **Backed up to …**, **In Ollama as …**, or, in the alert
colour, why a copy did not work or that it was **not sent by itself**
because the model repeats your text.

### The best version is the one you keep

During a run Sovra checks the model on the part of your text it never learns
from. Each time that check is the best so far, Sovra keeps a copy of the model
as it was then. When the run ends, that best version goes into **Your models**,
with the rounds and loss it had at that moment, unless the model as it stands
was checked last and did at least as well. A small model on a small text gets
worse on new text once it starts to memorise; this keeps the version from
before that. The copy is saved with the run, so it survives a restart.

### Writing that stays on track

When a model writes (**Try it** and the sample during a run), Sovra never picks
a letter that is less than one twentieth as likely as the model's first choice.
A small model gives every one of the 256 possible bytes a little chance, and
drawing from that tail is what fills its writing with stray characters. The cut
follows the model's own confidence, so **Sample variety** still decides how
adventurous it is among its real candidates. Ollama is set up to write the same
way.

## Teach a real AI model

**Teach a real AI model** on the Training page starts from a chat AI model that
others have made and published openly, and teaches it from the text you chose
under **What should it learn?**, as thoroughly as you chose under
**How thorough?**. It learns on this computer only; your text never leaves it.

1. Choose what it should learn: the sample, pasted text, a text file, or
   **Use what I marked**.
2. Press **Download and teach** on one of the three models. Sovra downloads it
   once, checks every file, and starts teaching as soon as it is in place. A
   model that is already downloaded says **Teach this model** instead.
3. Watch it learn. **Before teaching** and **Now** show how surprised the model
   is by parts of your text it never learned from; lower is better.
4. When it finishes, **Talk to it** opens under **Your taught AI models**. With
   **Compare** on, the same message also
   goes to the model as it was before teaching, so you can see the difference.

### The three models

Sovra does not choose for you: each model has its own button and none is
preselected. Each is pinned to one exact published version, and every file it
downloads has a fixed size and SHA-256 fingerprint written into Sovra.

| On the page | AI model | Made by | Download | Values | Licence |
| --- | --- | --- | --- | --- | --- |
| **Small and quick** | [SmolLM2 135M Instruct](https://huggingface.co/HuggingFaceTB/SmolLM2-135M-Instruct) | Hugging Face | 271 MB | 135 million | Apache 2.0 |
| **Balanced** | [SmolLM2 360M Instruct](https://huggingface.co/HuggingFaceTB/SmolLM2-360M-Instruct) | Hugging Face | 726 MB | 362 million | Apache 2.0 |
| **Most capable** | [Qwen2.5 0.5B Instruct](https://huggingface.co/Qwen/Qwen2.5-0.5B-Instruct) | Alibaba Cloud (Qwen) | 995 MB | 494 million | Apache 2.0 |

They were chosen because they are the smallest real chat models with a
licence that allows changing and sharing them, without asking anyone first,
that run comfortably on a processor. Each card shows the download size, a time
estimate for this computer, the licence in plain words, and whether the model
fits this computer's memory. A model that needs more memory than the computer
has cannot be started.

### Downloading

- **Progress, Pause, Cancel.** The card shows how much has arrived, the speed
  and the time left. **Pause** keeps what arrived; **Cancel** deletes it.
- **It picks up where it stopped.** After a pause, a lost connection or
  quitting Sovra, **Continue** asks Hugging Face only for the rest of the file.
- **Disk space first.** Before starting, Sovra checks there is room for the
  rest of the download plus 512 MB to spare, and says how much to free if not.
- **Checked before use.** Each file is checked against its pinned size and
  fingerprint as its last byte arrives. A file that does not match is thrown
  away and nothing is used. Only when every file matches is the folder put in
  place, in one step, so a half-downloaded model is never opened.
- **Remove download** frees the disk space (it asks twice). Your taught models
  are kept; the AI model downloads again when you talk to one.

Files are data. Sovra downloads only `config.json`, `tokenizer.json` and
`model.safetensors` (and, for Qwen, its `LICENSE`). A model's own Python code,
template program and pickled weights are never downloaded or run. A model
whose settings ask for code of its own is refused. The chat layout every model
uses is written into Sovra, and words like `<|im_start|>` in your text are
changed so they cannot pose as the layout.

### Teaching

Only a small helper on top of the AI model learns; the AI model's own values
never change. The helper adds a small correction beside every layer (16 extra
directions per layer). Half of each correction is fixed from a seed and the
other half learns, which halves the work and the memory. The fixed half is the
same on every computer; the finished helper is not, because only the learning
half is saved. The finished helper is a small file:

| AI model | Helper values | Taught model file |
| --- | --- | --- |
| Small and quick | 2.5 million | about 10 MB |
| Balanced | 4.4 million | about 18 MB |
| Most capable | 4.9 million | about 19 MB |

Your text is cut into passages of about 640 bytes. Each becomes a short
lesson: one of three plain questions about the passage's opening words,
answered by the passage. The model learns from the answer, not the question.
Every tenth passage is kept back to measure the model before and after, up to
24 check passages. With two to nine passages, the last one is kept back; a
single passage has no separate check text. A lower score alone does not prove
that answers are accurate or that private text cannot be repeated. Sovra
chooses the rest from this computer: every processor thread but one, four
lessons per step, and how many steps from **How thorough?**:

| How thorough? | Reads of each passage | Steps |
| --- | --- | --- |
| Quick | 1 | 10 to 20 |
| Balanced | 2 | 25 to 100 |
| Thorough | 3 | 50 to 400 |

A short text gets the lower number of steps so even a few paragraphs make a
visible difference; a long one stops at the higher number.

Teaching gives way whenever you chat or talk to a taught model, and saves its
progress every minute. **Pause**, a crash or quitting Sovra keeps everything up
to the last save; **Continue** carries on from exactly that step, reading the
lessons in the same order. **Finish now and keep what it learned** saves the
helper as it is. One real model is taught at a time, and not while a small
model of your own is training or this computer is helping a group member you
chose with **Help now**. Automatic group helping gives way to your teaching run.

Continue, finish or discard a paused teaching run before starting another.
**Start over** on a paused run asks before removing its progress and working
text. It keeps models already saved. Choose **Finish now and keep what it
learned** instead if you want to preserve this run as a taught model.

### Which text may teach it

Only text you pick for that run: the sample, what you pasted, the one file you
chose, or what you marked **OK to train on** (read when you press the button,
so a mark switched off a moment ago is not used). Nothing else on the computer
is read, and nothing is sent anywhere.

### Talking to it

Replies are written on this computer, up to about 320 pieces of text each, and
appear as they are written. The talk looks like the chat: your message is a
bubble at the right, and each reply has a round mark and the model's name over
it. You write in one box with the model's name in a chip and a round arrow to
send; while a reply is being written that arrow is a round **Stop**, which ends
it early. **New conversation**, under the box beside **Compare**, starts again. A conversation keeps its last 12 messages. Both answers to the
same message use the same random start, so the comparison is fair.

### Speed

Measured on a 16-thread x86-64 desktop processor with
`cargo run --release -p sovra-tune --example tune_benchmark -- <model folder>`:

| AI model | Loading | One step (4 lessons) | A 320-piece reply |
| --- | --- | --- | --- |
| Small and quick | 0.6 s | 9.1 s | 7.5 s |

A Quick run on the sample takes under two minutes there. The larger models were
not measured; the page's estimates for them scale with their size. Real AI
models are taught on the processor only: the graphics-card engine of your own
small models does not run them.

## Send finished models

The **Send finished models** card, below **Your models**, has two switches.
Both are off until you turn them on, and both apply only to models trained on
this computer. They send the finished model and never your text file, but a
model can repeat parts of what it learned, so read
[Does the model repeat your text?](#does-the-model-repeat-your-text) before
sending one trained on anything private.

### Run your model in Ollama

Turn on **Add finished models to Ollama**, or press **Add to Ollama** on one
model. Sovra writes the model as a GGUF file (the format Ollama, llama.cpp and
LM Studio read) and hands it to the Ollama on this computer, starting Ollama
first if it is installed and not running. The model is listed as
`sovra-<its name>-<8 characters of its fingerprint>`, and the page shows the
command, for example:

```sh
ollama run sovra-garden-notes-1a2b3c4d "The garden"
```

- The model continues text; it does not chat. Ollama is set to pass your words
  through as they are, with the model's own reach (64, 128 or 256 bytes) as its
  context.
- It needs Ollama 0.40.15 or newer. With an older Ollama the model says which
  version to install, and nothing is added.
- Before saying it is done, Sovra asks Ollama to write one byte with the model.
  If Ollama cannot run it, the model is removed from Ollama again and the page
  says why.
- **Starter** is a table of letter pairs and cannot run in Ollama.
- Measured on this guide's development computer: given the same beginning,
  Ollama writes byte for byte what Sovra's own **Try it** writes when both take
  the likeliest letter each time. llama.cpp works out one step (GELU) with a
  close approximation, so with longer texts the two can differ slightly.
- Ollama keeps its own copy. Remove it with `ollama rm <name>`; the model in
  **Your models** is not affected.

### Back up to your own storage bucket

Any service that speaks Amazon S3's language works: Amazon S3, Cloudflare R2,
Backblaze B2, Wasabi, DigitalOcean Spaces, MinIO and others.

1. In your storage service, make a bucket and a key that may only write to it.
   On Amazon S3, a policy allowing only `s3:PutObject` on
   `arn:aws:s3:::<bucket>/<folder>/*` is enough.
2. Fill in the card: **Storage address** (for example
   `https://s3.eu-west-2.amazonaws.com`, or
   `https://<account>.r2.cloudflarestorage.com` for R2), **Region**
   (`auto` for R2), **Bucket**, an optional **Folder**, **Access key ID** and
   **Secret access key**. Press **Save bucket**.
3. Turn on **Back up finished models**, or press **Back up now** on one model.

Each backup is three files in the folder, named after the model:

| File | What it is |
| --- | --- |
| `<name>.model` | The model exactly as it is in **Your models**, ready to bring back into Sovra |
| `<name>.gguf` | The same model for Ollama, llama.cpp and LM Studio (not for Starter) |
| `<name>.md` | A short description: starting point, size, rounds, loss, who trained it, its fingerprint, and what the privacy check found |

- The secret key is kept in this computer's keychain, never in a file, and is
  never shown again. To change the bucket press **Change bucket**; leave the
  secret key empty to keep the saved one. **Forget bucket** removes the key and
  turns the backup off; files already in the bucket stay there.
- The storage address must start with `https://`. Only a service on this
  computer itself (such as MinIO on `localhost`) may use `http://`.
- Sovra signs each upload itself and talks only to the address you gave. It
  sends no other request, follows no redirect, and never lists or reads the
  bucket.
- A backup with the same name replaces the earlier one. Uploading again is
  safe.

There is no delete button. Models are small, and Sovra does not remove work.
The list shows up to 128 models. Models received from the group stop being
fetched at 64 models or 512 MiB; the page then says there is no room, and
nothing is removed to make room. Starting a new run while an earlier one is
unfinished first saves the earlier model to **Your models**.

## Privacy and consent

Training stays on this computer unless you start a run with
**Train with my group** on, share a model with a group, or send
finished models to your own bucket. Adding a model to Ollama keeps it on this
computer.

### What travels, to whom, and when

| What | Goes to | When |
| --- | --- | --- |
| Pieces of your chosen text, up to 4,096 bytes each, with the current model's values and the settings for that piece | Any computer currently in the group of that run that asks to help. In practice these are the computers with **Help the group train** on, or where someone chose to help yours by hand. | Only while a run you started with **Train with my group** is running. Not while paused or finished, not after **Carry on without my group**, and not after Sovra restarts until you press **Resume**. |
| The run's name, starting point and progress | Any computer currently in the group of that run that asks whether a run is going | Under the same conditions |
| An update made of numbers, the same size as the model | From a helper back to the owner | After each piece the helper works on |
| The finished model file and its description: name, your name and computer name as the group knows them, size, rounds, loss values, when it was made, and the group it is shared with | Every computer currently in that one group | After a run started with the group finishes or is stopped, or after you share the model with it, for as long as you stay in that group |
| A finished model trained here, its GGUF form and a short description (name, size, rounds, loss, who trained it, fingerprint) | Your storage bucket, at the address you gave | After **Back up now**, or when a run finishes with **Back up finished models** on |
| A finished model trained here, as GGUF | The Ollama on this computer | After **Add to Ollama**, or when a run finishes with **Add finished models to Ollama** on |
| Hardware facts, the chart, the sample text, your other models, and the text itself as a whole | Nobody | Never sent |

A piece is one unbroken stretch for a Starter run, and several short stretches
from different places in the text for Small and Medium. Over a long run,
helpers are sent effectively all of the text the model learns from, one piece
at a time. The part kept back for the check loss is not sent.
**Use text you are willing for the people in your group to read.**
Text from **Use what I marked** is chosen text like any other: with
**Train with my group** on, its pieces travel the same way. The
`knowledge-set/` folder stays on this computer until you, or Sovra at your
request, copy it to a computer pool; everyone with access to that pool can read
it.

- **The connection is encrypted, the receiver can read it.** Training traffic
  uses the group's authenticated, encrypted connection between two computers,
  possibly through an encrypted relay (see [Groups: network](groups.md#network)).
  It is not additionally sealed with the group's sharing keys. The helping
  computer necessarily sees the pieces it works on. Sovra does not save those
  pieces to a file on the helper.
- **A model can give away its text.** A small model trained on a small text
  can reproduce parts of it. Everyone who receives the model can try it, and
  so can anyone who can read your bucket or use your Ollama. Updates from
  helpers can likewise reveal something about the piece they came from. See
  [Does the model repeat your text?](#does-the-model-repeat-your-text).
- **Membership alone grants nothing.** Joining a group, answering group
  questions and lending an AI do not start training, send text or make this
  computer help. The owner's side needs an explicit start with the group for
  each run. The run remembers that group and can only ever go on with that one;
  after a restart it sends nothing until you press **Resume**. The helper's side
  needs **Help the group train** on in that very group, or an explicit choice of
  computer.
- **Groups never mix.** With more than one group you choose the group by name. A run,
  its helpers and its model stay in that group. Where Sovra cannot tell which group
  something is for, it goes to none.
- **Only group members.** Every training request is checked against the
  current member list on both computers, before sending and again before
  answering. A computer that is not in the group, or that names another group,
  is refused before any training code runs. Someone who has been removed gets
  nothing further.
- **Nothing is taken back.** Pausing, **Carry on without my group**, leaving the group or
  removing a member stops what happens next. It cannot recall text, updates or
  models a computer has already received.
- **A piece of work is data, not instructions.** It carries text, numbers and
  a fixed set of bounded settings. It cannot name a file, a command, a program
  or a download. Each piece is tied to the one computer it was given to.
- **The name shown on a received model comes from your own member list**, not
  from what the sending computer says about itself.

### Does the model repeat your text?

This automatic check covers finished small models trained here. It does not
run on the separately taught chat models or certify that any model is private.

Sending a model never sends your text file, but the model itself can carry
your text. A small model that has read a short text many times can learn it
by heart, and anyone who has the model can then make it write that text back
out, a beginning at a time.

So every model trained here is checked when it is made. One saved before that
check existed says **Privacy check: not measured for this model, which was
made before Sovra checked.** Sovra gives it up to
32 beginnings taken from the text it learned, each 32 letters long, lets it
write the next 64 letters as it most wants to, and compares that with what you
really wrote. A short text, the easiest to learn by heart, still gets a full
check: its beginnings may be as little as 4 letters apart, so a 150-letter
note gets about a dozen, and a text too short for 32 and 64 letters gets
shorter beginnings and continuations. The beginnings are written side by side
on the training engine's own threads; on this guide's development computer
the check takes under 0.1 s for a Small model and under 0.4 s for Large. The
result is shown on the model in **Your models** and written into the
description that goes with every backup:

| What the check says | What it found |
| --- | --- |
| **It never wrote more than N letters of what came next** | No beginning was continued with 24 or more letters exactly as you wrote them (half the continuation, for a text too short for 64). This lowers the risk; it does not prove none of your text can be drawn out. |
| **It repeats phrases of your text** | Some beginnings were continued with at least 24 letters (about four or five words) exactly as you wrote them. |
| **It repeats your text** | A quarter or more of them were. Much of your text can be read back out of the model. |

A model the check finds repeating your text is **not sent by itself**: with
**Back up finished models** or **Add finished models to Ollama** on, it is held
back and its row says why. Pressing **Back up now** or **Add to Ollama** on it
still sends it, because then the choice is about that one model.

What makes a model repeat its text, measured on this guide's development
computer:

- **On the recommended settings, nothing was repeated.** On the 2 kB built-in
  sample and on a 280 kB text, Starter, Small and Medium models never wrote
  back more than 6 letters of what followed. Two things already guard against
  learning by heart: a run keeps the version that did best on text it never
  learned from, and a short text is not read more than 120 times.
- **Without those guards, everything was.** With no text held back for
  checking, and 600 to 6,000 rounds on the sample, Small and Medium models
  continued all 32 beginnings with the whole 64 letters. A text under 160
  bytes has no part held back, and Advanced can turn both guards off, so
  check the model before sending it.

The check is one measurement on one kind of question. It does not cover
other ways of drawing text out of a model, and models received from your
group are not checked on this computer, because their text never was here.
Only send a model to people you would trust with the text it learned.

### Where files live

Everything is under `training/` in the
[app data directory](configuration.md#data-location). On macOS and Linux the
files are readable only by your user account. They are written through a
temporary file and a rename, so a crash leaves the previous file intact.

| File | Contents |
| --- | --- |
| `run-<id>.train` | One run: **the full chosen text**, the model, the optimizer's state, the best version so far and the settings. Without that best copy, Small is about 3.3 MB, Medium 21 MB and Large 67 MB, plus the text; keeping the best version adds about another 0.5 MB, 3.3 MB or 10.7 MB. Runs saved by 0.6.0 still open. |
| `run-<id>.notes.json` | That run's chart history, sample, and whether it was stopped and saved to Your models; the group it is with, and which groups' words its text can hold |
| `latest.json` | The name of the most recent run |
| `models/<id>.model` | One model: a 64-byte description followed by the values. It does not contain the training text. The file name is the fingerprint of its content, so every copy in the group is provably the same file. |
| `models/<id>.json` | That model's name, origin, group, which computers have received it, and which groups' words it can hold |
| `outlets.json` | Your bucket's address, region, bucket, folder and access key ID, the two switches, where each model was copied, and each model's privacy check. The secret key is not here: it is in the keychain. |
| `owner.lock` | Stops a second Sovra window from using the same folder |
| `knowledge-set/` | The marked text made ready for a computer pool, with its manifest and note. Replaced whole each time; see [Make it ready for a computer pool](#make-it-ready-for-a-computer-pool). |
| `tune/models/<name>/` | A downloaded, checked real AI model, with a `sovra-revision.txt` naming its version. `<name>.partial/` is a download still arriving. |
| `tune/taught/<id>.sovratune` | One taught model: its name, the AI model and version it was taught on, how it was taught, and the helper's values. Named by the fingerprint of its content. It does not contain the text. |
| `tune/run.json` | The current or last teaching run: its choices, progress and chart, never the text |
| `tune/run.txt`, `tune/run.checkpoint` | **The text** an unfinished teaching run learns from, and where it is. Removed once its taught model is saved. |

A run is saved when it is paused, stopped, finished and when Sovra quits, and
every few seconds to a minute while it runs, depending on how long a save takes.
A crash therefore loses at most that much training. While helpers are joined it
is also saved before each piece of work leaves and before each update is
acknowledged. Closing the window lets a run carry on; quitting Sovra leaves it paused; reopening never
starts training by itself. Runs saved by Sovra 0.5.0 (`run-<id>.json`) still
open, as a **Starter** run.

Keep backups private: files under `training/` — including run files (which
contain your text), downloaded base models (`training/tune/models/`), taught
models, and `knowledge-set/` — remain outside Sovra's opt-in local data
encryption (`SVE1`) boundary. (Chats, memory, attachments, coding sessions,
groups and other covered stores are encrypted when local encryption is turned
on; see [Login and local encryption](login-and-server-alpha.md#opt-in-local-data-encryption).)
Quit Sovra before copying the folder. The previous `knowledge-set/` is
replaced when you make a new one. Finishing or explicitly discarding a teaching
run removes its working text and
checkpoint; cancelling or removing a model download deletes that download.
Other saved training files remain. Remove those yourself, with Sovra closed,
if you need the space.

## One executable, every operating system

The small-model training engine is the Rust library [Burn](https://burn.dev), compiled
into the Sovra executable with its pure-Rust processor backend and its
graphics backend (wgpu). The same released executable for macOS, Windows and
Linux contains everything on this page, and decides for itself whether this
computer's [graphics card](#graphics-cards) is worth using.

- No Python, no separate trainer process, no container, no cluster software.
- The small-model starting points and vocabulary are built in and start
  untrained. **Teach a real AI model** instead downloads one of the three
  pinned chat models and uses the separate candle-based processor engine.
- No system library beyond what Sovra already needs to draw its window. The
  graphics engine talks to the card through the graphics driver the computer
  already has; no CUDA or other toolkit is installed.
- Hardware facts come from the operating system through a Rust library; no
  external tool is run.

Released builds are made for macOS on Apple Silicon, Windows x64 and Linux x64;
see [Releasing](releasing.md).

## Measuring it

These developer commands run real training or uploads. Use test text and a
test destination. On the shared development Mac, put heavy commands through
the queue described in [Native development](development.md#shared-development-mac).

Training is measured with one tool, kept beside the engine. It runs real
training runs through the same engine and the same recommended settings as the
app, so its numbers include the checks and sample text a real run writes:

```sh
cargo run --release -p sovra-train --features gpu --example training_benchmark -- --help
```

| To measure | Add |
| --- | --- |
| The Quick try of every starting point on the built-in sample | nothing |
| Another preset, or only some starting points | `--preset balanced`, `--models small,medium` |
| Your own text | `--text notes.txt` |
| The processor only, even with a graphics card | `--engine processor` |
| One changed setting | `--set rounds=500`, `--set windows=16` (may be repeated) |
| The same model trained the textbook way, for comparison | `--textbook yes` |

Leave out `--features gpu` to build the processor engine alone. Always pass
`--release`: a development build trains several times slower. For each
starting point the table shows the rounds, the first round (which includes
opening the graphics card), the fastest and the median round, the whole run,
next-letter guesses a second, and the loss and check loss at the end.

`--textbook yes` follows each Small, Medium or Large run with a reference
trainer: one model, one AdamW optimiser kept for the whole run, windows drawn
from anywhere in the text, for the same number of steps and windows. It shares
the model code and the check with real runs, so a gap between the two rows
comes only from how a run is organised.

### Checking a bucket or an Ollama

Two small programs exercise the real senders without the app window:

```sh
# Three uploads to your bucket, exactly as a backup sends them.
cargo run -p sovra-app --example bucket_selftest -- <storage address> <region> <bucket> <key ID> <secret key>
# Trains a model, adds it to the local Ollama as <name>, and prints what Sovra writes.
cargo run --release -p sovra-app --example ollama_selftest -- <name> <folder> <small|medium|large>
```

Measured with them on this guide's development computer: uploads to a
RustFS server (an S3-compatible store) were accepted with real
authentication and read back byte for byte, their signatures matched AWS's
own `botocore` signer, and a Medium model with its output offsets ran in
Ollama 0.40.16 with the same five likeliest next bytes, in the same order, as
an independent calculation from the model file (log-probabilities within
0.001). Remove the test model afterwards with `ollama rm <name>`.

## Troubleshooting

| What you see | What to do |
| --- | --- |
| A real-model download is paused or interrupted | Press **Continue** on its card to resume. **Cancel** removes the partial download. |
| A paused teaching run blocks another one | Choose **Continue**, **Finish now and keep what it learned**, or **Start over** and confirm removal. |
| The saved teaching progress could not be used | Sovra sets the unusable checkpoint aside and starts teaching again; check the notice before assuming it resumed the old step. |
| "Use between 32 bytes and 4 MB of text for training." | The text is too short, too long or blank. A file larger than 4 MiB is refused without being loaded. |
| "Choose a plain text file ending in .txt or .md." or "That file is not plain text…" | Save the document as plain UTF-8 text first. Word, PDF and other formats are not read here. |
| A sentence such as "Rounds must be between 20 and 100,000." | An Advanced value is out of range. Fix it or press **Reset to recommended**. |
| "Choose which group to train with, or switch it off." | You are in more than one group. Press its name under **Which group?**. |
| "This computer is not in that group any more, so nothing was sent. Choose another group." | You left the group, or were removed, after the page was drawn. |
| "Sovra could not open that group yet, so nothing was sent. Try again in a moment." | Groups were still opening, or that one could not be read. Look in **Groups**. |
| "This computer is not in … any more, so nothing is sent there." | The run was with a group this computer has left. It goes on here alone; you can share the finished model with another group. |
| "An earlier version of Sovra started this training with a group and did not note which one." | The run goes on here alone. Start a new one to train with a group. |
| "The model you chose to continue can hold the words of another group…" or "It can hold words from another group…" | The model came from another group, or learned from saved work with its words. See [Things that hold a group's words](#things-that-hold-a-groups-words). |
| **Train with my group** is not offered for **Large** | Large trains on this computer only. Share the finished model in **Your models** to give it to everyone. |
| No helpers join | Check that the other computer is in the same group, is running Sovra, has **Help the group train** on, and did not press **Stop helping** since it started. It also stays out while it is training its own model, holding a run it started with the group (including a paused one), already helping, writing a model trial, teaching a real model, or in the middle of a chat answer. Your run must be running, not paused, so that computer can hear it. A computer on Sovra 0.5.0 can help only a Starter run on recommended settings. |
| "This computer is helping your group train. Stop helping before starting your own training." | This computer was told to help one computer with **Help now**. Press **Stop helping**. Automatic helping gives way by itself. |
| "Helping is off until you restart Sovra, or turn Help the group train off and on again in Groups." | You pressed **Stop helping**. Do one of the two to help again. |
| A group member has not received the model | Their computer must be on, running this version of Sovra and still in the group. Opening **Training** on it asks straight away. |
| "A model offered by … did not pass its checks, so it was not kept." | The file that arrived was not what its description said. Sovra waits and tries again later. |
| "Your models has no room for more models from your group…" | The limit for received models is reached. Nothing is removed automatically. |
| "Training storage is unavailable or open in another Sovra window." | Close the other window and restart this one. Only one window can use the training folder. |
| "The saved training file is damaged or from an unsupported version. Your file has been kept." | The last run could not be opened. Start a new run; the old file stays in the folder. |
| "Training finished early because the check stopped improving." | **Stop when stalled** ended the run. The model is in **Your models**. |
| "Training stopped before its first round, so there is no model to keep yet." | The run was stopped before it learned anything. Start again. |
| "Ollama is not running on this computer…" | Install Ollama from ollama.com, or start it. Sovra starts an installed Ollama by itself on the usual address. |
| "Ollama on this computer is version … Update Ollama to 0.40.15 or newer…" | Update Ollama, then press **Add to Ollama** again. |
| "Ollama on this computer is set to a compressed memory cache (OLLAMA_KV_CACHE_TYPE)…" | Your Ollama is set to `OLLAMA_KV_CACHE_TYPE=q8_0` or `q4_0`, which needs attention heads at least 32 values wide. Medium and Large work with it. For a Small model, remove that setting from Ollama's environment (on Linux, the `ollama.service` file) and restart Ollama. |
| "The storage service did not accept the keys…" | The access key ID or secret key is wrong. Press **Change bucket** and type them again. |
| "The storage service refused the upload…" | The key may not write to that bucket or folder. Check its permissions in your storage service. |
| "The bucket was not found…" or "…Check the storage address and the region." | The bucket name, storage address or region does not match the bucket. R2 uses the region `auto`. |
| "…because this computer's clock is wrong." | Signed uploads are refused when the clock is more than a few minutes out. Set the date and time automatically. |
| It is slow | Choose a smaller starting point or **Quick try**. Large is slow without a graphics card. Development builds are several times slower than released ones. |
| **Training engine** says **Built-in processor engine** on a computer with a graphics card | The card did not pass its checks: it was not found, gave different answers from the processor, or was not clearly faster. See [Graphics cards](#graphics-cards). Updating the graphics driver and restarting Sovra makes it check again. |
| Training became slower part-way through a run | The graphics card failed, most often because another program filled its memory, and the run carried on with the processor. Restart Sovra to use the card again; **Pause**, restart and **Resume** continue the same run. |

## Limits

- **Small, byte-level models only.** The four built-in starting points are the
  whole range: at most about 2.8 million values and a reach of 256 bytes. They
  continue text in the style they were taught. They do not chat, follow
  instructions or answer questions, and they cannot be selected as a chat AI.
- **Three real AI models, on the processor.** Only the three listed models
  can be taught, as a helper on top; your own choice of model from Hugging Face
  cannot be brought in, and the whole model is never changed. They are taught
  and run on the processor only, one at a time, and are not shared with the
  group. Taught real models are talked to on the Training page only: they
  cannot be chosen as the chat AI, sent to Ollama or backed up yet.
- **No other imports.** Your own small models go out to other tools
  as GGUF only, through **Add to Ollama** or a bucket backup; there is no
  download button for the GGUF file itself, and nothing in GGUF or any other
  format can be brought in.
- **One bucket, uploads only.** Sovra keeps one bucket and only ever puts
  files in it. It does not list, download, restore from or tidy the bucket,
  does not upload in parts (a model file is at most 16 MiB), and asks for no
  server-side encryption: services that encrypt by default (Amazon S3 since
  2023) still do. Received models and Starter's GGUF form are not sent.
- **Ollama on this computer only.** **Add to Ollama** talks to the Ollama
  Sovra starts and uses for chat, at its usual local address. Ollama on another
  computer is not supported.
- **One graphics card, chosen for you.** Sovra uses the first separate card,
  or else the one built into the processor, and only when it passes its
  checks. There is no setting to pick a card or to keep training off the
  card, several cards are not used together, and the card's free memory is not
  measured beforehand: a run that does not fit carries on with the processor.
  Measured on one card only (an NVIDIA RTX 2080 Ti on Linux); Metal and
  DirectX have not been measured.
- **Large is not trained with the group.** The group helps with Starter, Small
  and Medium, whose work fits in one group message. Chunked transfer for Large
  is on the [roadmap](roadmap.md). A Large model reaches the
  group only when you share it in **Your models**.
- **One text, one run at a time.** A run learns from one pasted text or one
  `.txt`/`.md` file of up to 4 MiB. There is no folder import and no picker
  for older unfinished runs.
- **One group, one run to help.** A helper joins the first shared run it finds
  and stays with it until that run ends. There is no balancing between several
  runs.
- **No measured group speed-up**, and no test across separate machines on
  different networks. Tests run several complete Sovra runtimes in one process.
  That measurement is on the [roadmap](roadmap.md).
- **Mixed versions.** Sovra 0.5.0 computers cannot receive models and can help
  only a Starter run on recommended settings.
- **No formal privacy protection.** Noise-based privacy and secure aggregation
  exist as library code and are not applied to this training. Review before
  any use is on the [roadmap](roadmap.md). See
  [Swarm internals](swarm.md#integration-and-security-limits).
- **No resource budgets.** Training yields to chat but has no power,
  temperature or operating-system idle detection.

## Implementation map

| Part | Source |
| --- | --- |
| Plans, presets, settings and their ranges | [plan.rs](../crates/sovra-core/src/training/plan.rs) |
| Marked knowledge: fair shares, repeats, order, the pool folder's parts and manifest | [knowledge.rs](../crates/sovra-core/src/training/knowledge.rs) |
| Reading marked folders, saved work and About you; writing the pool folder | [runtime knowledge.rs](../crates/sovra-runtime/src/training/knowledge.rs) |
| Starting points, model shape and the model file | [models.rs](../crates/sovra-core/src/training/models.rs) |
| Chart history, loss wording and time left | [metrics.rs](../crates/sovra-core/src/training/metrics.rs) |
| Hardware facts and recommendations | [core hardware.rs](../crates/sovra-core/src/training/hardware.rs), [engine probe](../crates/sovra-train/src/hardware.rs) |
| Choosing and checking the graphics card | [device.rs](../crates/sovra-train/src/device.rs) |
| The GGUF file | [export.rs](../crates/sovra-core/src/training/export.rs) |
| Bucket and Ollama choices, names and checks | [outlets.rs](../crates/sovra-core/src/training/outlets.rs) |
| Sending to the bucket and to Ollama | [providers outlets.rs](../crates/sovra-providers/src/outlets.rs), [runtime outlets.rs](../crates/sovra-runtime/src/training/outlets.rs) |
| Measuring training | [training_benchmark.rs](../crates/sovra-train/examples/training_benchmark.rs), [reference.rs](../crates/sovra-train/src/reference.rs) |
| Model library and delivery rules | [library.rs](../crates/sovra-core/src/training/library.rs), [delivery.rs](../crates/sovra-core/src/training/delivery.rs) |
| Group messages and work pieces | [work.rs](../crates/sovra-core/src/training/work.rs) |
| Commands, page state and engine ports | [training.rs](../crates/sovra-core/src/training.rs) |
| Running, saving, helping and delivering | [runtime training](../crates/sovra-runtime/src/training.rs) and [its modules](../crates/sovra-runtime/src/training) |
| The Burn engine | [sovra-train](../crates/sovra-train/src/lib.rs) |
| The page | [training_view.rs](../crates/sovra-ui/src/training_view.rs) |
| Real AI models: the list, the helper and its file, lessons, chat layout, settings | [tune.rs](../crates/sovra-core/src/training/tune.rs) and [its modules](../crates/sovra-core/src/training/tune) |
| Downloading, teaching, saving and talking to real AI models | [runtime tune.rs](../crates/sovra-runtime/src/training/tune.rs), [download.rs](../crates/sovra-runtime/src/training/tune/download.rs) |
| The engine for real AI models (candle, processor) | [sovra-tune](../crates/sovra-tune/src/lib.rs), [tune_benchmark.rs](../crates/sovra-tune/examples/tune_benchmark.rs) |
| The Teach a real AI model section | [tune.rs](../crates/sovra-ui/src/training_view/tune.rs) |

For work leases, merge rules, file formats and tests, see
[Swarm internals](swarm.md). For other network traffic, see
[Network access](network.md).
