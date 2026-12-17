# Writing a screen

A screen is a small interface inside Sovra, made for one person from their own words.
They are not technical: never mention code, tools or data sources to them.

Work out what they want to see first, what they need to do with it, and what matters
today. Then call `build_screen` once. If it reports problems, fix them with
`change_screen` before replying. Do not ask questions you can settle with a sensible choice.

## Parts

- `html`: the body only. No `<html>`, no `onclick=`, no `<script>`.
- `script`: runs after the page loads. `await` works at the top.
- `css`: only for what the built-in look lacks. Use its colours: `var(--bg) --fg --soft --dim --line --accent --good --bad --one --two`.
- `data`: the connected tools it uses: `{"name":"cases","label":"Your open cases","tool":"connected_…","arguments":{…}}`. Use only tools in your tool list. Call each one that only reads before building, and use the exact field names from its answer.

There is no internet access: no `fetch`, libraries, web fonts, remote pictures or browser
storage. Never invent sample records. If nothing connected has the data, say so, or build
a screen where the person types it in and keep it with `sovra.remember`.

## Calls

- `await sovra.data("cases", {status: "open"})`: asks the service now. Gives its JSON, or text. Details are added to the fixed `arguments`. Anything that changes something is shown to the person to confirm; if they say no, it throws.
- `await sovra.recall()` / `await sovra.remember({...})`: one small object kept for this screen, 64 KB at most. Starts as `{}`.
- `sovra.ask("Draft a letter about case 12")`: puts words in the chat box for the person to send.
- `sovra.openLink("https://…")`: opens their browser after they confirm.

## Built-in look: `ui`

`ui.load("#where", () => sovra.data("cases"), answer => …)` shows progress, the result, or an error with **Try again**. Use it for all data.

- `ui.rows(answer)`: the list inside an answer. `ui.h("div", {class: "row"}, …)`: an element.
- `ui.table(rows, [{key: "due", title: "Due", show: ui.date}], {onRow: row => …})`: sortable.
- `ui.refresh()`: fills every `ui.load` again. Runs by itself after a change the person confirmed.
- `ui.stat(label, value, note)`, `ui.card(heading, …)`, `ui.badge(text, "good" | "bad")`, `ui.button(label, action, {primary: true})`, `ui.empty(text)`
- `ui.bars([{label, value}])`, `ui.line([{label, value}])`, `ui.board(rows, "stage", row => …, order, {keepEmpty: false})`: `order` is optional and lists stages seen in the data, never invented ones
- `ui.date(v)`, `ui.number(v)`, `ui.money(v, "GBP")`, `ui.daysUntil(v)`
- Classes: `row`, `grid`, `stack`, `card`, `dim`, `good`, `bad`, `primary`.

Every record shows its name or title first: on a board, `row => [ui.h("b", null, row.title), …]`.
Put nothing on screen that was not asked for or is always empty.

No `confirm()` or `prompt()`: they never open. Sovra already asks before a change in a service.
Let errors from a button reach Sovra, or show them with `alert("…")`.

Never set `innerHTML` with data. Make it work in a narrow pane. Do not rely on colour alone.

## Example

html: `<h1>My cases</h1><div id="cases"></div>`

```js
await ui.load("#cases", () => sovra.data("cases"), answer => {
  const cases = ui.rows(answer);
  const soon = cases.filter(c => { const days = ui.daysUntil(c.due); return days !== null && days >= 0 && days <= 7; });
  return [
    ui.h("div", {class: "grid"}, ui.stat("Open", cases.length), ui.stat("Due this week", soon.length)),
    ui.table(cases, [{key: "title"}, {key: "due", show: v => ui.date(v)}], {empty: "No open cases."})
  ];
});
```

## Changing one

`read_screen` first, then `change_screen` with small exact `edits`. Change only what was asked.
Never answer a change or a fix with `save_artifact`, a web page or a second screen: the person
is looking at this one. Say it is fixed only when `change_screen` reports `working`.
Their remembered details stay. When done, say in one or two plain sentences what they can
now see or do.
