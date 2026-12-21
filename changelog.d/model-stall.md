- **Coding helpers no longer stop halfway through writing a file.** A model that
  streamed a long file change (a Gemini model on OpenRouter, or a local Ollama model)
  was cut off with "The model stopped answering for 120 seconds" while it was still
  sending. Sovra now gives up only when the AI service sends nothing at all for
  2 minutes (10 minutes for a model on this computer), says so in plain words, and
  does not make you wait that long again by retrying; a step still unfinished after
  15 minutes is the only other limit. Chat and document reading keep their
  10-minute limit, so models that think for a long time still answer there. See
  [Code tab](docs/code-tab.md#long-sessions).
