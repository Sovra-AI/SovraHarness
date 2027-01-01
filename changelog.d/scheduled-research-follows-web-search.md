- **Turning web search off also stops scheduled searches.** A task in Schedules
  that looks something up now waits while **Web search** is off: it searches for
  nothing and sends nothing. It says "Waiting: web search is off", with a button
  to turn it on. Waiting is not counted as a failure, and a task does not run many
  times to catch up when you turn web search on again. The switch's own text in
  Settings now names everything it covers.
