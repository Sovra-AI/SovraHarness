// Shows what the worker is doing and carries Stop. A task does not need this
// panel to be open.

const ui = Object.fromEntries([...document.querySelectorAll("[id]")].map(node => [node.id, node]));

function show({ready, stopped, origin}) {
  ui.status.textContent = stopped
    ? "Stopped. Sovra cannot use this window."
    : ready ? "Connected to Sovra." : "Waiting for Sovra. Open Sovra on this computer.";
  ui.origin.textContent = stopped ? "" : origin;
  ui.stop.hidden = stopped;
  ui.resume.hidden = !stopped;
}

chrome.runtime.onMessage.addListener(message => {
  if (message?.sovraState) show(message.sovraState);
});
ui.stop.addEventListener("click", () => chrome.runtime.sendMessage({panel: "stop"}).catch(() => {}));
ui.resume.addEventListener("click", () => chrome.runtime.sendMessage({panel: "continue"}).catch(() => {}));
chrome.runtime.sendMessage({panel: "state"}).then(reply => reply?.sovraState && show(reply.sovraState)).catch(() => {});
