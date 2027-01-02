- **Turning web search off also stops scheduled searches.** A task in Schedules
  that looks something up now waits while **Web search** is off: it searches for
  nothing and sends nothing. It says "Waiting: web search is off", with a button
  to turn it on. Waiting is not counted as a failure, and a task does not run many
  times to catch up when you turn web search on again. The switch's own text in
  Settings now names everything it covers.
- **With web search off, Chrome is no second way to search.** A task that runs by
  itself no longer gets the Chrome helper, and a command that reads a web page asks
  each time, also one you always allowed. A task that is a search or a page to open
  says that web search is off and where to turn it on. In a chat, Sovra opens Chrome
  only when you ask for the browser, give a web address to open, or send
  `/browse-the-web`. With web search on nothing changes.
- **A research plan that waits for you follows the switch too.** If you turn web search
  off while a deep research plan waits, **Start** and the end of the countdown search
  nothing. The plan stays and says where to turn web search on, also on your phone.
- **Claude, Codex and Grok start without their web search while yours is off.** This holds
  in their own screen, each time they start. Sovra cannot do it for OpenCode, for
  Antigravity, or for any of the five in Sovra's conversation. **New session** now says
  which of these holds for the program you choose, and the switch's text points there.
