"""Exercise the shipped example pages and bridge in an isolated headless Chrome.

Requires Python Playwright and Chrome already installed. Run from any directory:
    python3 examples/plugin-workspaces/test_browser.py

All requests are intercepted; no server, account or live data is used. The fake
host exercises page/bridge behavior, not the Rust runtime or native embedding.
"""

import asyncio
import copy
import json
import re
from pathlib import Path

from playwright.async_api import async_playwright, expect

ROOT = Path(__file__).resolve().parents[2]
EXAMPLES = ROOT / "examples/plugin-workspaces"
VIEW = ROOT / "crates/sovra-ui/src/plugin_workspace.rs"
BRIDGE = (ROOT / "crates/sovra-core/src/plugins/workspace/bridge.js").read_text()
POLICY = re.search(r'pub const WORKSPACE_POLICY: &str = "([^"]+)";', (ROOT / "crates/sovra-core/src/plugins/workspace.rs").read_text()).group(1)
ORIGIN = "http://sovra-workspace.s17/"


class Host:
    def __init__(self, value=None):
        self.value = copy.deepcopy(value or {})
        self.revision = 0
        self.fail_next_save = False
        self.read_gate = asyncio.Event()
        self.read_gate.set()
        self.save_gate = asyncio.Event()
        self.save_gate.set()
        self.writes = []

    async def request(self, _source, message):
        request = json.loads(message)
        assert request["version"] == 1
        assert 0 < request["request_id"] <= 0xFFFFFFFF
        reply = {"version": 1, "request_id": request["request_id"]}
        action = request["action"]
        if action["type"] == "read_state":
            await self.read_gate.wait()
        elif action["type"] == "save_state":
            await self.save_gate.wait()
            if self.fail_next_save:
                self.fail_next_save = False
                return dict(reply, status="error", message="Test save failed. Try again.")
            if action["expected_revision"] != self.revision:
                return dict(reply, status="error", message="This workspace changed elsewhere.")
            self.value = copy.deepcopy(action["value"])
            self.writes.append(copy.deepcopy(self.value))
            self.revision += 1
        else:
            raise AssertionError(f"Unexpected example action: {action['type']}")
        return dict(reply, status="ok", value={"revision": self.revision, "value": self.value})


async def open_example(browser, name, host, width=640, height=420, font=16, dark=False):
    context = await browser.new_context(
        viewport={"width": width, "height": height},
        color_scheme="dark" if dark else "light",
    )
    context.set_default_timeout(5000)
    await context.expose_binding("__testHost", host.request)
    await context.add_init_script(
        "window.ipc = { postMessage(message) { "
        "window.__testHost(message).then(reply => window.__sovraReceive(reply)); } };\n"
        + BRIDGE + "\n" + (ROOT / "crates/sovra-ui/src/plugin_workspace/development.js").read_text()
    )
    package = EXAMPLES / name
    manifest = json.loads((package / "sovra-workspace.json").read_text())
    unexpected = []

    async def serve(route):
        path = route.request.url.removeprefix(ORIGIN)
        if not route.request.url.startswith(ORIGIN) or path not in manifest["assets"]:
            unexpected.append(route.request.url)
            await route.abort()
            return
        mime = {".html": "text/html", ".css": "text/css", ".js": "text/javascript"}
        await route.fulfill(
            body=(package / path).read_bytes(),
            headers={
                "Content-Type": mime[Path(path).suffix] + "; charset=utf-8",
                "Content-Security-Policy": POLICY,
                "Access-Control-Allow-Origin": "*",
                "X-Content-Type-Options": "nosniff",
                "Referrer-Policy": "no-referrer",
            },
        )

    await context.route("**/*", serve)
    page = await context.new_page()
    errors = []
    page.on("pageerror", lambda error: errors.append(str(error)))
    await page.goto(ORIGIN + manifest["entry"])
    await page.evaluate(
        "theme => window.__sovraTheme(theme)",
        {"colors": {}, "font_size": font, "dark": dark, "reduce_motion": True},
    )
    return context, page, errors, unexpected


async def assert_ready(page):
    await expect(page.locator("#status")).to_contain_text("Ready")


async def assert_saved(page):
    await expect(page.locator("#status")).to_have_text("Saved on this computer.")


async def board_journey(browser):
    host = Host()
    context, page, errors, unexpected = await open_example(browser, "project-board", host)
    try:
        await assert_ready(page)
        # Sovra asks before leaving only while this is true.
        assert await page.evaluate("window.__sovraUnsaved()") is False
        await page.get_by_label("New task", exact=True).fill("Choose a venue")
        assert await page.evaluate("window.__sovraUnsaved()") is True
        await page.get_by_label("New task", exact=True).press("Enter")
        await assert_saved(page)
        assert await page.evaluate("window.__sovraUnsaved()") is False
        assert host.value == {"tasks": [{"title": "Choose a venue", "stage": 0}]}
        move = page.get_by_role("button", name="Move Choose a venue to In progress")
        await move.focus()
        await page.keyboard.press("Enter")
        await assert_saved(page)
        assert host.value["tasks"][0]["stage"] == 1
        await expect(page.locator("#columns li").filter(has_text="Choose a venue")).to_be_focused()
        host.fail_next_save = True
        await page.keyboard.press("Tab")
        await page.keyboard.press("Tab")
        await expect(page.get_by_role("button", name="Move Choose a venue to Done")).to_be_focused()
        await page.keyboard.press("Enter")
        await expect(page.locator("#error")).to_contain_text("Test save failed")
        await expect(page.locator("#columns section").nth(2)).to_contain_text("Choose a venue")
        await expect(page.locator("#columns li").filter(has_text="Choose a venue")).to_be_focused()
        assert host.value["tasks"][0]["stage"] == 1
        await page.get_by_role("button", name="Try saving again").click()
        await assert_saved(page)
        assert host.value["tasks"][0]["stage"] == 2
        assert not errors, errors
        assert not unexpected, unexpected
    finally:
        await context.close()
    context, page, errors, _ = await open_example(browser, "project-board", host)
    try:
        await assert_ready(page)
        await expect(page.locator("#columns section").nth(2)).to_contain_text("Choose a venue")
        assert not errors, errors
    finally:
        await context.close()


async def market_panel(page, name):
    button = page.locator(".market-tabs").get_by_role("button", name=name, exact=True)
    if await button.is_visible():
        await button.click()


async def chart_journey(browser):
    host = Host({"notes": "Previously saved notes"})
    host.read_gate.clear()
    context, page, errors, unexpected = await open_example(browser, "stock-chart", host, width=1400, height=900)
    try:
        await expect(page.get_by_label("My notes", exact=True)).to_be_disabled()
        host.read_gate.set()
        await assert_ready(page)
        await expect(page.get_by_label("My notes", exact=True)).to_have_value("Previously saved notes")
        await page.get_by_role("combobox", name="Company", exact=True).select_option("HARBOR")
        await assert_saved(page)
        await page.get_by_role("button", name="Add to watchlist").click()
        await assert_saved(page)
        await expect(page.get_by_role("button", name="Harbor", exact=True)).to_be_focused()
        await page.keyboard.press("Tab")
        await expect(page.get_by_role("button", name="Remove Harbor from watchlist")).to_be_focused()
        await page.keyboard.press("Enter")
        await assert_saved(page)
        await expect(page.get_by_role("button", name="Add to watchlist")).to_be_focused()
        await page.keyboard.press("Enter")
        await assert_saved(page)
        await page.get_by_role("combobox", name="Timeframe", exact=True).select_option("7")
        await assert_saved(page)
        await page.get_by_text("Price history", exact=True).click()
        await page.get_by_label("Moving average").check()
        await assert_saved(page)
        await expect(page.locator("#chart .moving-average")).to_have_count(1)
        await expect(page.locator("#prices tr")).to_have_count(7)
        await expect(page.locator("#chart .candle")).to_have_count(7)
        await expect(page.locator("#chart .volume-bar")).to_have_count(7)
        await page.locator("#chart").focus()
        await page.keyboard.press("Home")
        await expect(page.locator("#candle-detail")).to_contain_text("2026-03-25")
        await page.keyboard.press("ArrowRight")
        await expect(page.locator("#candle-detail")).to_contain_text("2026-03-26")
        await page.get_by_label("Volume", exact=True).uncheck()
        await assert_saved(page)
        await expect(page.locator("#chart .volume-bar")).to_have_count(0)
        await page.get_by_label("Volume", exact=True).check()
        await assert_saved(page)
        await page.get_by_label("My notes", exact=True).fill("Remember this observation")
        host.fail_next_save = True
        await page.get_by_role("button", name="Save now").click()
        await expect(page.locator("#error")).to_contain_text("Test save failed")
        await expect(page.get_by_label("My notes", exact=True)).to_have_value("Remember this observation")
        await page.get_by_role("button", name="Save now").click()
        await assert_saved(page)
        assert host.value == {
            "symbol": "HARBOR", "range": 7, "watchlist": ["HARBOR"],
            "notes": "Remember this observation", "average": True, "volume": True, "marks": [], "orders": [],
        }
        assert not errors, errors
        assert not unexpected, unexpected
    finally:
        host.read_gate.set()
        await context.close()
    context, page, errors, _ = await open_example(browser, "stock-chart", host)
    try:
        await assert_ready(page)
        await market_panel(page, "Watchlist & notes")
        await expect(page.get_by_label("My notes", exact=True)).to_have_value("Remember this observation")
        await expect(page.locator("#watchlist")).to_contain_text("Harbor")
        await expect(page.locator("#chart .moving-average")).to_have_count(1)
        assert not errors, errors
    finally:
        await context.close()



async def practice_journey(browser):
    host = Host()
    context, page, errors, _ = await open_example(browser, "stock-chart", host, width=390, height=844)
    try:
        await assert_ready(page)
        await page.get_by_role("button", name="Mark selected price", exact=True).click()
        await assert_saved(page)
        assert len(host.value["marks"]) == 1
        await market_panel(page, "Practice")
        await page.get_by_label("Shares", exact=True).fill("2")
        await page.get_by_role("button", name="Review practice order", exact=True).click()
        await page.get_by_role("button", name="Cancel", exact=True).click()
        assert host.value["orders"] == []
        await page.get_by_role("button", name="Review practice order", exact=True).click()
        await page.get_by_role("button", name="Confirm practice order", exact=True).click()
        await assert_saved(page)
        assert len(host.value["orders"]) == 1
        assert host.value["orders"][0]["quantity"] == 2
        await page.get_by_role("combobox", name=re.compile("^Action")).select_option("sell")
        await page.get_by_label("Shares", exact=True).fill("3")
        await page.get_by_role("button", name="Review practice order", exact=True).click()
        await expect(page.locator("#order-status")).to_contain_text("You hold 2")
        assert len(host.value["orders"]) == 1
        await page.get_by_label("Shares", exact=True).fill("2")
        await page.get_by_role("button", name="Review practice order", exact=True).click()
        await page.get_by_role("button", name="Confirm practice order", exact=True).click()
        await assert_saved(page)
        assert len(host.value["orders"]) == 2
        await expect(page.locator("#account")).to_contain_text("Cash $100,000.00")
        assert not errors, errors
    finally:
        await context.close()
    context, page, errors, _ = await open_example(browser, "stock-chart", host)
    try:
        await assert_ready(page)
        await market_panel(page, "Practice")
        await expect(page.locator("#orders tr")).to_have_count(2)
        assert not errors, errors
    finally:
        await context.close()

async def responsive_examples(browser):
    for name in ("project-board", "stock-chart"):
        for width, height, font in (
            (320, 240, 16), (640, 420, 32), (900, 700, 16),
            (900, 700, 32), (1024, 768, 32), (1280, 768, 32),
            (2560, 1440, 16), (2560, 1440, 32),
        ):
            for dark in (False, True):
                context, page, errors, unexpected = await open_example(
                    browser, name, Host(), width, height, font, dark
                )
                try:
                    await assert_ready(page)
                    if name == "project-board":
                        await page.get_by_label("New task", exact=True).fill("A" * 200)
                        await page.get_by_role("button", name="Add task", exact=True).click()
                        await assert_saved(page)
                    else:
                        await page.get_by_text("Price history", exact=True).click()
                    dimensions = await page.evaluate(
                        "({ width: innerWidth, content: document.documentElement.scrollWidth })"
                    )
                    assert dimensions["content"] <= dimensions["width"], (name, width, font, dimensions)
                    assert not errors, errors
                    assert not unexpected, unexpected
                finally:
                    await context.close()


async def browser_boundary(browser):
    title = '<img src="https://example.invalid/" onerror="window.injected=true">'
    host = Host({"tasks": [{"title": title, "stage": 0}]})
    context, page, errors, unexpected = await open_example(browser, "project-board", host)
    try:
        await assert_ready(page)
        await expect(page.locator("#columns")).to_contain_text(title)
        await expect(page.locator("#columns img")).to_have_count(0)
        result = await page.evaluate("""async () => {
            let fetched = false, stored = false;
            try { await fetch('https://example.invalid/private'); fetched = true; } catch {}
            try { localStorage.setItem('bypass', 'value'); stored = true; } catch {}
            return {
                fetched, stored,
                injected: window.injected === true,
                immutable: Object.isFrozen(window.sovra),
                worker: typeof Worker,
                peer: typeof RTCPeerConnection,
                privateStorage: ['indexedDB', 'webkitIndexedDB', 'localStorage',
                    'sessionStorage', 'caches', 'openDatabase'].every(name =>
                    window[name] === undefined &&
                    Object.getOwnPropertyDescriptor(window, name).configurable === false),
            };
        }""")
        assert result == {
            "fetched": False, "stored": False, "injected": False,
            "immutable": True, "worker": "undefined", "peer": "undefined",
            "privateStorage": True,
        }, result
        assert not unexpected, unexpected
        assert not errors, errors
    finally:
        await context.close()


async def saving_does_not_steal_focus(browser):
    host = Host({"tasks": [{"title": "Book a venue", "stage": 0}]})
    host.save_gate.clear()
    context, page, errors, _ = await open_example(browser, "project-board", host)
    try:
        await assert_ready(page)
        await page.get_by_role("button", name="Move Book a venue to In progress").click()
        await expect(page.locator("#status")).to_have_text("Saving…")
        await page.get_by_label("New task", exact=True).focus()
        host.save_gate.set()
        await assert_saved(page)
        await expect(page.get_by_label("New task", exact=True)).to_be_focused()
        assert not errors, errors
    finally:
        host.save_gate.set()
        await context.close()


async def moving_task_stays_visible(browser):
    host = Host({"tasks": [{"title": f"Task {index}", "stage": 0} for index in range(8)]})
    context, page, errors, _ = await open_example(browser, "project-board", host, width=320)
    try:
        await assert_ready(page)
        await page.get_by_role("button", name="Move Task 0 to In progress", exact=True).click()
        await assert_saved(page)
        card = page.locator("#columns li").filter(has_text="Task 0")
        await expect(card).to_be_focused()
        await expect(card).to_be_in_viewport()
        assert not errors, errors
    finally:
        await context.close()


async def development_controls(browser):
    host = Host()
    context, page, errors, unexpected = await open_example(browser, "stock-chart", host, width=1200, height=1100)
    async def call(request):
        return await page.evaluate("request => __sovraDevelopment(request, 'test:workspace:1')", request)
    try:
        await assert_ready(page)
        first = await call({"action": "inspect"})
        assert first["ok"], first
        notes = next(row for row in first["value"]["elements"] if row["label"] == "My notes")
        await call({"action": "inspect"})
        assert not (await call({"action": "click", "target": notes["target"]}))["ok"], "old observations must be refused"
        fresh = await call({"action": "inspect"})
        notes = next(row for row in fresh["value"]["elements"] if row["label"] == "My notes")
        assert (await call({"action": "click", "target": notes["target"]}))["ok"]
        assert (await call({"action": "type", "text": "MCP workspace note"}))["ok"]
        await assert_saved(page)
        assert host.value["notes"] == "MCP workspace note"
        result = await call({"action": "inspect"})
        assert "MCP workspace note" not in json.dumps(result), "input values are omitted"
        assert not (await call({"action": "evaluate", "script": "window.bad=true"}))["ok"]
        await page.evaluate("() => { const field = document.createElement('input'); field.type='password'; field.setAttribute('aria-label','Secret test field'); field.value='never disclose'; document.body.append(field); }")
        result = await call({"action": "inspect"})
        assert "never disclose" not in json.dumps(result)
        assert not errors, errors
        assert not unexpected, unexpected
    finally:
        await context.close()


async def main():
    async with async_playwright() as playwright:
        browser = await playwright.chromium.launch(channel="chrome", headless=True)
        try:
            await development_controls(browser)
            print("PASS: bounded Development controls use current targets, type into real fields and omit input values")
            await board_journey(browser)
            print("PASS: board add, move, save failure, retry and reopen")
            await chart_journey(browser)
            print("PASS: chart loading, controls, notes, save failure and reopen")
            await practice_journey(browser)
            print("PASS: practice cancellation, buy, oversell rejection, sell and reopen; chart marks persist")
            await responsive_examples(browser)
            print("PASS: both examples at compact/intermediate/wide sizes, 100–200% text, both themes")
            await browser_boundary(browser)
            print("PASS: saved text stays inert; CSP blocks network/storage; bridge restrictions hold")
            await saving_does_not_steal_focus(browser)
            print("PASS: a delayed board save preserves focus on another control")
            await moving_task_stays_visible(browser)
            print("PASS: moving a task keeps it visible on a long compact board")
        finally:
            await browser.close()


if __name__ == "__main__":
    asyncio.run(main())
