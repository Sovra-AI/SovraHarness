- **A workflow is built sooner with an AI on your own computer.** The plan and the
  workflow now go to the AI in the one note that holds what changes, so it does not read
  its instructions and the whole chat again. With qwen2.5-coder 7B, **Build it** took 3.7
  seconds in place of 6.0, and a question between two changes 1.6 in place of 6.3. The
  larger qwen3-coder 30B answered such a question after reading 765 tokens, not 11,646.
- **Sovra says itself that the plan is on its card**, and that a workflow which was built
  in one go is made. The AI is no longer asked for one more reply to say so. This holds
  while you have replies in English.
- **A change you ask for is made, and not only said to be made.** With an AI on your own
  computer, a reply could say "The workflow now starts every Monday" when nothing had
  changed: nine times of nine with qwen2.5-coder 7B. Sovra now asks it once more and takes
  the change. If your message has a question mark, it does not.
- **"Ask me before …" is put into the workflow by a small AI too.** Asked to put a question
  before the notification, qwen2.5-coder 7B wrote only the question, and the workflow stayed
  as it was. Sovra now asks once more for all steps with the question in its place.
- **Fewer calls of a small AI are turned down while it builds.** An If for the no, a step
  that says when it is done, a question that also says it speaks in the chat, steps that are written again with a new one first, and the
  same steps once more are now read as what they mean: 3 were turned down in 60 tasks, and
  11 before.
- **A reply that goes round in circles is stopped** when it writes the same passage for
  the third time. One went on for two and a half minutes.
- **The AI is told whether your workflow is on.** Asked about a draft with a start time, a
  small AI could say that it is on.
