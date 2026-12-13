// Decisions the side panel uses for a task the person already started.
// A task stays on the same visible tab when that tab opens another page.
// Sovra never asks Chrome to run a hidden window.

export function userLaunch() {
  return {
    browser: "Google Chrome",
    visible: true,
    headless: false,
    openSourceFallback: false,
  };
}

// "rebind" means the new page is ready and the task should keep going.
// "wait" means the page is still opening. "ignore" is a different tab.
export function navigationEffect(session, tabId, change) {
  if (!session || session.tabId !== tabId) return "ignore";
  if (change.status === "complete") return "rebind";
  if (change.status === "loading" || typeof change.url === "string") return "wait";
  return "ignore";
}
