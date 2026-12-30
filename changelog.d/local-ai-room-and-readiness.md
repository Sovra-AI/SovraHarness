- **Long chats with an AI on your own computer keep its instructions.** Ollama often
  makes room for much less text than a model can hold, and dropped the start of a
  long request without saying so. Sovra now asks how much room there is and leaves
  out older messages instead. When Sovra starts Ollama itself, it asks for enough
  room for its tools.
- **The first answer from an AI on your own computer comes sooner.** Sovra loads it
  while you write instead of after you press send.
