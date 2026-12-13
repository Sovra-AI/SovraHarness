import {navigationEffect, userLaunch} from "./launch.js";

const launch = userLaunch();
if (launch.headless || !launch.visible || launch.browser !== "Google Chrome" || launch.openSourceFallback) {
  throw new Error("Sovra only drives a visible Google Chrome window.");
}

const ui = Object.fromEntries([...document.querySelectorAll("[id]")].map(node => [node.id, node]));
let sharing;

async function runOnPage(session, command) {
  const target = {tabId: session.tabId};
  if (session.documentId) target.documentIds = [session.documentId];
  await chrome.scripting.executeScript({
    target, world: "ISOLATED", files: ["page.js"],
  });
  const [injection] = await chrome.scripting.executeScript({
    target,
    world: "ISOLATED",
    func: (token, command) => globalThis.sovraPageCommand(token, command),
    args: [session.token, command],
  });
  if (!injection?.result || injection.result.error) {
    throw new Error(injection?.result?.error || "The shared document is unavailable.");
  }
  return injection;
}

function end(session, message) {
  if (!session || sharing !== session) return;
  sharing = undefined;
  clearTimeout(session.connectTimer);
  clearTimeout(session.loadTimer);
  session.port?.disconnect();
  if (session.documentId) runOnPage(session, {action: "stop"}).catch(() => {});
  ui.share.hidden = false;
  ui.stop.hidden = true;
  ui.origin.textContent = "";
  ui.status.textContent = message;
}

async function rebind(session) {
  session.documentId = undefined;
  const injection = await runOnPage(session, {action: "share"});
  if (sharing !== session) return;
  session.documentId = injection.documentId;
  session.navigating = false;
  ui.origin.textContent = injection.result.origin || "";
  ui.status.textContent = "Working in Chrome";
  session.loadWait?.();
  session.loadWait = undefined;
}

function waitForPage(session) {
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => {
      session.loadWait = undefined;
      reject(new Error("The page took too long to open."));
    }, 20000);
    session.loadTimer = timer;
    session.loadWait = () => {
      clearTimeout(timer);
      resolve();
    };
  });
}

async function onRequest(session, request) {
  if (sharing !== session) return;
  if (request.error && !request.id) {
    end(session, request.error);
    return;
  }
  if (request.ready === true && !session.ready) {
    session.ready = true;
    clearTimeout(session.connectTimer);
    ui.status.textContent = "Working in Chrome";
    return;
  }
  if (!session.ready || session.busy || typeof request.id !== "string" ||
      !["snapshot", "scroll", "click", "fill", "open", "stop"].includes(request.action)) {
    end(session, "The bridge sent an unexpected message. Start the task again.");
    return;
  }
  session.busy = true;
  let reply;
  try {
    if (request.action === "stop") {
      reply = {id: request.id, result: {stopped: true}};
      session.port.postMessage(reply);
      end(session, "Stopped.");
      return;
    }
    if (session.navigating) throw new Error("The page is still opening.");
    if (request.action === "open") {
      const url = String(request.url || "");
      if (!/^https?:\/\//.test(url) || url.length > 2000) throw new Error("Sovra only opens web pages.");
      const pending = waitForPage(session);
      session.navigating = true;
      session.documentId = undefined;
      await chrome.tabs.update(session.tabId, {url, active: true});
      await chrome.windows.update(session.windowId, {focused: true});
      await pending;
      reply = {id: request.id, result: {opened: true}};
    } else {
      const {result} = await runOnPage(session, {...request, phase: "apply"});
      reply = {id: request.id, result};
    }
  } catch (error) {
    if (request.action === "click" && session.navigating) {
      const started = Date.now();
      while (sharing === session && session.navigating && Date.now() - started < 20000) {
        await new Promise(resolve => setTimeout(resolve, 50));
      }
      reply = sharing === session && !session.navigating
        ? {id: request.id, result: {applied: true, navigated: true}}
        : {id: request.id, error: error.message};
    } else {
      reply = {id: request.id, error: error.message};
    }
  } finally {
    session.busy = false;
  }
  if (sharing === session && reply) session.port.postMessage(reply);
}

async function share() {
  if (sharing) return;
  const session = {token: crypto.randomUUID()};
  sharing = session;
  ui.share.hidden = true;
  ui.stop.hidden = false;
  ui.status.textContent = "Connecting…";
  try {
    const [tab] = await chrome.tabs.query({active: true, currentWindow: true});
    if (sharing !== session) return;
    if (!tab || !/^https?:\/\//.test(tab.url || "")) {
      throw new Error("Open a web page, then start the task from Sovra or press Start.");
    }
    session.tabId = tab.id;
    session.windowId = tab.windowId;
    const injection = await runOnPage(session, {action: "share"});
    if (sharing !== session) return;
    session.documentId = injection.documentId;
    ui.origin.textContent = injection.result.origin;
    session.port = chrome.runtime.connectNative("ai.sovra.chrome");
    session.port.onDisconnect.addListener(() => {
      const error = chrome.runtime.lastError;
      end(session, error ? "Could not reach Sovra. Press Set up Chrome in Sovra, then start again." : "Stopped.");
    });
    session.port.onMessage.addListener(request => onRequest(session, request));
    session.connectTimer = setTimeout(() => end(session, "Connection timed out. Press Set up Chrome in Sovra."), 5000);
  } catch (error) {
    end(session, error.message);
  }
}

ui.share.addEventListener("click", share);
ui.stop.addEventListener("click", () => end(sharing, "Stopped."));
chrome.tabs.onActivated.addListener(({tabId, windowId}) => {
  if (sharing?.windowId === windowId && sharing.tabId !== tabId) end(sharing, "Tab changed. The task stopped.");
});
chrome.tabs.onRemoved.addListener(tabId => {
  if (sharing?.tabId === tabId) end(sharing, "Tab closed. The task stopped.");
});
chrome.tabs.onUpdated.addListener((tabId, change) => {
  const effect = navigationEffect(sharing, tabId, change);
  if (effect === "wait") {
    sharing.navigating = true;
    sharing.documentId = undefined;
  } else if (effect === "rebind") {
    rebind(sharing).catch(error => end(sharing, error.message));
  }
});
window.addEventListener("pagehide", () => end(sharing, "Stopped."));
