"use strict";
const $ = id => document.getElementById(id);
const stages = ["Planned", "In progress", "Done"];
let tasks = [], revision = 0, ready = false, busy = false;
function render() {
  const focusedTask = document.activeElement?.closest(".task")?.dataset.taskIndex;
  $("columns").replaceChildren(); $("add").disabled = !ready || busy || tasks.length >= 100;
  for (let stage = 0; stage < stages.length; stage++) {
    const panel = document.createElement("section"), title = document.createElement("h2"), list = document.createElement("ul");
    panel.className = "panel"; title.textContent = stages[stage]; panel.append(title, list);
    for (const [index, task] of tasks.entries()) if (task.stage === stage) {
      const item = document.createElement("li"), text = document.createElement("p"), actions = document.createElement("div");
      item.className = "task"; text.textContent = task.title; actions.className = "row";
      item.dataset.taskIndex = String(index); item.tabIndex = -1;
      item.setAttribute("aria-label", `${task.title}. ${stages[stage]}`);
      for (const destination of [stage - 1, stage + 1].filter(value => value >= 0 && value < stages.length)) {
        const button = document.createElement("button"); button.textContent = `Move to ${stages[destination]}`; button.disabled = busy;
        button.setAttribute("aria-label", `Move ${task.title} to ${stages[destination]}`); button.onclick = () => { tasks[index].stage = destination; save(); }; actions.append(button);
      }
      item.append(text, actions); list.append(item);
    }
    if (!list.children.length) { const empty = document.createElement("p"); empty.className = "muted"; empty.textContent = stage === 0 ? "Add your first task above." : "Tasks you move here will appear here."; panel.append(empty); }
    $("columns").append(panel);
  }
  // Keep keyboard users on the task they moved, including after an async save.
  // If they focused another control meanwhile, leave that control alone.
  if (focusedTask !== undefined) {
    [...$("columns").querySelectorAll(".task")].find(item => item.dataset.taskIndex === focusedTask)?.focus();
  }
}
async function save() {
  if (!ready || busy) return;
  busy = true; $("status").textContent = "Saving…"; $("retry").hidden = true; render();
  try { const saved = await sovra.saveState({ tasks }, revision); revision = saved.revision; $("status").textContent = "Saved on this computer."; $("error").textContent = ""; }
  catch (error) { $("error").textContent = error.message; $("status").textContent = "Your changes are still on screen."; $("retry").hidden = false; }
  finally { busy = false; render(); }
}
function add() {
  if (!ready || busy || tasks.length >= 100) return;
  const title = $("task").value.trim(); if (!title) { $("task").focus(); return; }
  tasks.push({ title, stage: 0 }); $("task").value = ""; save(); $("task").focus();
}
$("add").onclick = add; $("retry").onclick = save; $("task").onkeydown = event => { if (event.key === "Enter") add(); };
(async () => {
  try {
    const saved = await sovra.readState(); revision = saved.revision;
    tasks = Array.isArray(saved.value.tasks) ? saved.value.tasks.filter(task => task && typeof task.title === "string" && task.title.length <= 200 && Number.isInteger(task.stage) && task.stage >= 0 && task.stage < 3).slice(0, 100) : [];
    ready = true; $("status").textContent = "Ready. Add a task to get started."; render();
  } catch (error) { $("error").textContent = error.message; $("status").textContent = "Your saved board has not been changed. Choose Reopen to try again."; }
})();
