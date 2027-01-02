- **With web search off, no page is fetched through a NotebookLM notebook behind your
  back.** Google fetches a web page or video that is added to a notebook. While **Web
  search** is off, a task that runs by itself no longer adds one, and in a chat it works
  only with an address you typed yourself. The AI says why, and where to turn web search
  on. Everything else in NotebookLM works as before.
- **A task's answer claims no more than is true.** With web search off it now starts with
  "Web search is off, so this was answered without it", because the task may still have
  asked a service you connected.
