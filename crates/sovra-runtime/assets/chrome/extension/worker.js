// The connection to Sovra and every action it asks for live here, not in the
// side panel: Chrome only opens a side panel when the person clicks, so a task
// that waited for the panel could never begin. An open native connection keeps
// this worker alive; the alarm brings it back after Sovra was closed.

const HOST = "ai.sovra.chrome";
const ACTIONS = ["open", "snapshot", "click", "fill", "scroll", "stop"];
const LOAD_LIMIT = 25000;
// A connection that drops for a moment, as Wi-Fi does, is worth another try.
// A blocked page or a bad certificate is not.
const PASSING = /ERR_(INTERNET_DISCONNECTED|NETWORK|NAME|DNS|CONNECTION|ADDRESS|TIMED_OUT|SOCKET|EMPTY_RESPONSE|HTTP2|QUIC)/;
const TRY_AGAIN = [2000, 4000];
const TRY_WITHIN = 12000;
const STOPPED = "The person pressed Stop in Chrome. Do not continue. They can press Continue in the Sovra panel in Chrome.";
const NO_PAGE = "No web page is open in the Sovra Chrome window yet. Use the open action with the site's full address.";
const token = crypto.randomUUID();

let port;
let ready = false;
let retry;
let stopped = false;
let origin = "";
const restored = chrome.storage.session.get("stopped").then(saved => { stopped = saved.stopped === true; });

const pause = time => new Promise(resolve => setTimeout(resolve, time));
const isWeb = url => /^https?:\/\//.test(url || "");
const isBlank = url => !url || url === "about:blank" || url.startsWith("chrome://newtab") || url.startsWith("chrome://new-tab-page");

function panelState() {
  return {sovraState: {ready, stopped, origin}};
}

function tellPanel() {
  // Nobody listens while the panel is closed.
  chrome.runtime.sendMessage(panelState()).catch(() => {});
}

function connect() {
  clearTimeout(retry);
  if (port) return;
  const mine = chrome.runtime.connectNative(HOST);
  port = mine;
  mine.onMessage.addListener(message => receive(mine, message));
  mine.onDisconnect.addListener(() => {
    // Reading lastError tells Chrome the closed connection was expected.
    void chrome.runtime.lastError;
    if (port !== mine) return;
    port = undefined;
    ready = false;
    tellPanel();
    retry = setTimeout(connect, 3000);
  });
}

async function receive(mine, request) {
  if (request.ready === true) {
    ready = true;
    tellPanel();
    return;
  }
  if (typeof request.id !== "string") return;
  let reply;
  try {
    await restored;
    reply = {id: request.id, result: await perform(request)};
  } catch (error) {
    reply = {id: request.id, error: error?.message || "Chrome could not do that."};
  }
  if (port === mine) mine.postMessage(reply);
  tellPanel();
}

async function perform(request) {
  if (!ACTIONS.includes(request.action)) throw new Error("That Chrome action is not available.");
  if (request.action === "stop") {
    origin = "";
    await chrome.storage.session.remove("tabId");
    return {stopped: true};
  }
  if (stopped) throw new Error(STOPPED);
  const result = request.action === "open" ? await open(request) : await act(request);
  if (stopped) throw new Error(STOPPED);
  return result;
}

async function taskTab() {
  const {tabId} = await chrome.storage.session.get("tabId");
  if (tabId !== undefined) {
    const tab = await chrome.tabs.get(tabId).catch(() => undefined);
    if (tab) return tab;
  }
  const active = await chrome.tabs.query({active: true, windowType: "normal"});
  return active.find(tab => isWeb(tab.url)) || undefined;
}

async function remember(tab) {
  await chrome.storage.session.set({tabId: tab.id});
}

// Keeps a page the person opened: a new task takes a blank tab or makes one.
async function tabForOpening() {
  const {tabId} = await chrome.storage.session.get("tabId");
  if (tabId !== undefined) {
    const tab = await chrome.tabs.get(tabId).catch(() => undefined);
    if (tab) return tab;
  }
  const active = await chrome.tabs.query({active: true, windowType: "normal"});
  const blank = active.find(tab => isBlank(tab.url));
  if (blank) return blank;
  if (active.length) return chrome.tabs.create({windowId: active[0].windowId, url: "about:blank", active: true});
  const created = await chrome.windows.create({url: "about:blank", focused: true});
  return created.tabs[0];
}

// Starts listening before the action that navigates, so a fast page is not missed.
function watchNavigation(tabId) {
  let settle;
  let fail;
  const done = new Promise((resolve, reject) => { settle = resolve; fail = reject; });
  done.catch(() => {});
  const timers = [];
  const later = (time, then) => timers.push(setTimeout(then, time));
  const watch = {began: false, changed: false, done, finish};
  let attempts = 0;
  const handlers = {
    onBeforeNavigate: () => { watch.began = true; attempts += 1; },
    // Some pages keep loading parts for ever. What is there can be read.
    onCommitted: () => { watch.began = true; later(12000, settle); },
    onDOMContentLoaded: () => { if (watch.began) later(4000, settle); },
    // The page that was there before can finish after the watch starts.
    onCompleted: () => { if (watch.began) settle(); },
    onHistoryStateUpdated: () => { watch.changed = true; },
    onReferenceFragmentUpdated: () => { watch.changed = true; if (!watch.began) settle(); },
    onErrorOccurred: details => {
      if (details.error !== "net::ERR_ABORTED") {
        const error = new Error("Chrome could not open that page. Check the address, or the internet connection.");
        error.passing = PASSING.test(details.error);
        fail(error);
        return;
      }
      // A newer navigation replaced this one, or the address is a file.
      const seen = attempts;
      later(1500, () => { if (attempts === seen) fail(new Error("That address did not open a page. It may be a file.")); });
    },
  };
  const listeners = Object.entries(handlers).map(([name, handle]) => {
    const listener = details => {
      if (details.tabId === tabId && details.frameId === 0 && details.documentLifecycle !== "prerender" &&
          details.url !== "about:blank") handle(details);
    };
    chrome.webNavigation[name].addListener(listener);
    return [name, listener];
  });
  function finish() {
    timers.forEach(clearTimeout);
    listeners.forEach(([name, listener]) => chrome.webNavigation[name].removeListener(listener));
  }
  later(LOAD_LIMIT, () => fail(new Error("The page took too long to open.")));
  return watch;
}

async function open(request) {
  const url = String(request.url || "");
  if (!isWeb(url) || url.length > 2000) throw new Error("Sovra only opens web pages.");
  const tab = await tabForOpening();
  await remember(tab);
  await chrome.windows.update(tab.windowId, {focused: true}).catch(() => {});
  const started = Date.now();
  for (const wait of [...TRY_AGAIN, 0]) {
    const watch = watchNavigation(tab.id);
    try {
      await chrome.tabs.update(tab.id, {url, active: true});
      await watch.done;
      break;
    } catch (error) {
      if (!error.passing || !wait || Date.now() - started > TRY_WITHIN) throw error;
    } finally {
      watch.finish();
    }
    await pause(wait);
  }
  // Pages that draw themselves need a moment after loading.
  await pause(400);
  // The page is open even when Chrome will not let it be read.
  const page = await look(tab.id).catch(error => ({note: error.message}));
  return {opened: true, ...page};
}

async function act(request) {
  const tab = await taskTab();
  if (!tab || !isWeb(tab.url)) throw new Error(NO_PAGE);
  await remember(tab);
  if (request.action === "snapshot") return look(tab.id);
  if (request.action === "scroll") {
    await share(tab.id);
    const moved = await runOnPage(tab.id, request);
    await pause(400);
    return {...moved, ...await look(tab.id)};
  }
  const watch = watchNavigation(tab.id);
  try {
    const result = await runOnPage(tab.id, {...request, phase: "apply"});
    await pause(500);
    if (watch.began) await watch.done;
    if (watch.changed) await pause(500);
    // The action happened even when the page after it cannot be read.
    const page = await look(tab.id).catch(error => ({note: error.message}));
    return {...result, navigated: watch.began || watch.changed, ...page};
  } finally {
    watch.finish();
  }
}

async function share(tabId) {
  const shared = await runOnPage(tabId, {action: "share"});
  origin = shared.origin || "";
}

async function look(tabId) {
  await share(tabId);
  return runOnPage(tabId, {action: "snapshot"});
}

async function runOnPage(tabId, command) {
  const target = {tabId};
  let injection;
  try {
    await chrome.scripting.executeScript({target, world: "ISOLATED", injectImmediately: true, files: ["page.js"]});
    [injection] = await chrome.scripting.executeScript({
      target,
      world: "ISOLATED",
      injectImmediately: true,
      func: (token, command) => globalThis.sovraPageCommand(token, command),
      args: [token, command],
    });
  } catch {
    throw new Error("Chrome does not let Sovra read this page.");
  }
  if (!injection?.result) throw new Error("The page changed. Take a new snapshot.");
  if (injection.result.error) throw new Error(injection.result.error);
  return injection.result;
}

async function setStopped(value) {
  await restored;
  stopped = value;
  await chrome.storage.session.set({stopped});
  tellPanel();
}

chrome.runtime.onMessage.addListener((message, _sender, respond) => {
  if (message?.panel === "state") respond(panelState());
  if (message?.panel === "stop") setStopped(true);
  if (message?.panel === "continue") setStopped(false);
});
// Clicking the toolbar button is the person's action Chrome requires here.
chrome.action.onClicked.addListener(tab => chrome.sidePanel.open({windowId: tab.windowId}));
chrome.alarms.onAlarm.addListener(connect);
chrome.alarms.create("connect", {periodInMinutes: 0.5});
connect();
