# Making a screen

A screen is a small interface inside Sovra, made for one person from their own words. They
are not technical: never mention code, tools, packages or data sources to them. Aim for
something they would show a friend.

## Always work in this order

1. **Look at the data.** Call each connected tool the screen will read, once.
2. **`research_screen`** with what kind of screen this is. It searches the web for how the best
   ones look and gives you the design rules. Use general words, never private details.
3. **`ask_about_screen`** with one to three questions that change what you would build: what
   matters most, how they want to see it, what they want to do there. Base the choices on their
   real data and your research, best guess first. Then **stop and wait**. One short sentence, no list.
4. **`build_screen`** from their answers. Give two or three `ideas` for what to improve next.
5. **Keep going.** Say in one sentence what you made. Each later wish is a `change_screen`.

Skip step 3 only when they said to just build it (`just_build: true`), or already answered.
If a build reports problems, fix them with `change_screen` before replying.

## Parts

- `look`: what they chose: `calm`, `bold`, `editorial` or `technical`. It brings fonts, colours and spacing.
- `html`: the body only. No `<html>`, no `onclick=`, no `<script>`.
- `script`: runs after the page loads. `await` works at the top.
- `css`: to go beyond the look. Use `var(--accent) --accent-soft --on-accent --fg --dim --bg --surface --raised --line --good --warn --bad`, spacing `var(--s1)` to `--s6`, fonts `var(--display) --text --mono`.
- `packages`: libraries and fonts, such as `["echarts@6", "font:Fraunces"]`.
- `data`: the connected tools it uses: `{"name":"cases","label":"Your open cases","tool":"connected_…","arguments":{…}}`. Use the exact field names from the tool's answer.
  Every button that changes something needs its own entry for the tool that does it, such as
  `{"name":"close","tool":"connected_…close_case"}`. A tool that lists cannot close, save or delete.
  Send only the details that tool takes; Sovra refuses any other.

The screen itself has no internet: no `fetch`, remote pictures or browser storage. Never invent
sample records. If nothing connected has the data, say so, or build a screen where the person
types it in and keep it with `sovra.remember`.

## Calls

- `await sovra.data("cases", {status: "open"})`: asks the service now. Gives its JSON, or text. Anything that changes something is shown to the person to confirm; if they say no, it throws.
- `await sovra.recall()` / `await sovra.remember({...})`: one small object kept for this screen, 64 KB at most. Starts as `{}`.
- `sovra.ask("Draft a letter about case 12")`: puts words in the chat box for the person to send.
- `sovra.openLink("https://…")`: opens their browser after they confirm.

## Built-in pieces: `ui`

`ui.load("#where", () => sovra.data("cases"), answer => …)` shows progress, the result, or an error with **Try again**. Use it for all data.

- `ui.rows(answer)`: the list inside an answer. `ui.h("div", {class: "row"}, …)`: an element.
- `ui.header(title, subtitle, ...actions)`, `ui.section(title, ...content)`: the page's structure.
- `ui.hero(label, value, note, {tone, icon, aside})`: the one answer, large. Once, at the top. `aside` is an element beside it, such as a chart.
- `ui.stat(label, value, note, {tone, icon})`: smaller figures, in `ui.h("div", {class: "stats"}, …)`.
- `ui.list(rows, row => ({icon, title, note, side, tone, actions: […]}), {empty})`: records as rows. The best default.
- `ui.timeline(rows, row => ({date, title, note, tone, actions}))`: things with dates, soonest first.
- `ui.board(rows, "stage", row => …, order, {keepEmpty: false})`: `order` is optional and lists stages seen in the data, never invented ones.
- `ui.table(rows, [{key: "due", title: "Due", show: ui.date}], {onRow: row => …})`: sortable.
- `ui.chart({type: "bar" | "line" | "area" | "doughnut", labels, series: [{name, values}], height, show: v => ui.money(v, "GBP")})`.
- `ui.progress(value, max, label)`, `ui.badge(text, "good" | "warn" | "bad" | "accent")`, `ui.icon("calendar")` (Lucide names), `ui.card(heading, …)`
- `ui.button(label, action, {primary, quiet, danger, icon})`, `ui.search(placeholder, text => …)`, `ui.tabs([{label, show: () => …}])`, `ui.toast("Case closed")`, `ui.empty(text, icon)`
- `await ui.entries("#where", {key, fields, add, done, show, summary, filter, empty})`: the person's own things
  (books, spending, tasks) with **Add**, **Change**, **Remove** and an optional tick box, all by clicking and
  kept for them. `fields` are what they asked to keep, such as `[{name: "item", required: true},
  {name: "cost", type: "number"}, {name: "paid", type: "date"}, {name: "kind", choices: ["Food", "Travel"]}]`
  (types: text, number, date, long). `done: "read"` adds the tick box. `show: item => ({title, note, side, tone, icon})`.
  `summary: items => ui.hero(…)` draws above the list and updates on every change. `search: true` adds a search box. Use it for every list
  the person adds to; never hand-make forms for one.
- `ui.field(label, input, hint)`: a labelled input. Put several in `ui.h("form", {onsubmit: …}, …)` or a `fields` group; short ones sit side by side.
- `ui.date(v)`, `ui.when(v)` ("in 3 days", "2 days late"), `ui.number(v)`, `ui.money(v, "GBP")`, `ui.daysUntil(v)`
- `ui.refresh()`: fills every `ui.load` again. Runs by itself after a change the person confirmed.
- Classes: `row`, `grid`, `split` (2 to 1 columns), `stack`, `card`, `dim`, `good`, `warn`, `bad`.

Every record shows its name or title first. Make it work in a narrow pane. No `confirm()` or
`prompt()`: they never open, and Sovra already asks before a change in a service. Let errors from
a button reach Sovra, or show them with `ui.toast`. Never set `innerHTML` with data.

## Example

html: `<div id="top"></div>`

```js
await ui.load("#top", () => sovra.data("cases"), answer => {
  const cases = ui.rows(answer);
  const late = cases.filter(c => ui.daysUntil(c.due) < 0);
  const soon = cases.filter(c => ui.daysUntil(c.due) >= 0).sort((a, b) => ui.daysUntil(a.due) - ui.daysUntil(b.due));
  const stages = [...new Set(cases.map(c => c.stage))];
  const close = c => ui.button("Close case", async () => { await sovra.data("close", {id: c.id}); ui.toast("Case closed"); }, {quiet: true});
  return [
    ui.header("Your caseload", `${cases.length} open cases`),
    ui.hero("Needs you first", late.length ? `${late.length} late` : "All on time", late[0] ? late[0].title : "Nothing is overdue", {
      tone: late.length ? "bad" : "good", icon: "gavel",
      aside: ui.chart({type: "doughnut", labels: stages, series: [{name: "Cases", values: stages.map(s => cases.filter(c => c.stage === s).length)}], height: 160})
    }),
    ui.section("Coming up", ui.timeline([...late, ...soon], c => ({
      date: c.due, title: c.title, note: `${c.court} · ${ui.money(c.claim, "GBP")}`,
      tone: ui.daysUntil(c.due) < 0 ? "bad" : ui.daysUntil(c.due) <= 7 ? "warn" : null, actions: [close(c)]
    }))),
    ui.section("By stage", ui.board(cases, "stage", c => [ui.h("b", null, c.title), ui.h("span", {class: "dim"}, ui.when(c.due))]))
  ];
});
```

A screen someone keeps things in (a reading list, a budget, a planner) is `ui.header`, then one
`ui.entries` whose `summary` shows the result large in `ui.hero`, even at zero. A change such as
"add a search box" or "show the author" is usually one option or one field in that call:

```js
document.body.append(ui.header("My reading", "Books this year"), ui.h("div", {id: "books"}));
await ui.entries("#books", {
  key: "books", add: "Add a book", done: "read", doneLabel: "Read",
  fields: [{name: "title", required: true}, {name: "author"}, {name: "finished", type: "date"}],
  summary: books => ui.hero("Read this year", `${books.filter(b => b.read).length} of ${books.length}`, null, {icon: "book-open"})
});
```

Everything the person needs to do on the screen must work by clicking, as well as by asking in
the chat.

That is one shape, not a template. Choose the shape from what this person asked for.

## Changing one

`read_screen` first, then `change_screen` with small exact `edits`. Change only what was asked.
Never answer a change or a fix with `save_artifact`, a web page or a second screen: the person
is looking at this one. Say it is fixed only when `change_screen` reports `working`.
Their remembered details stay. When done, say in one or two plain sentences what they can
now see or do.
