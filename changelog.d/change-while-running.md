- **Change the model, thinking and mode while an agent works.** Under **More**,
  **Model** and **How much it thinks** (and another helper's own choices, such as
  Grok's *Reasoning Effort*) are no longer greyed out while it works: a new choice is
  saved at once and takes hold when the current step ends, and the line under it
  says so (*Grok 4 Fast from its next step*). See
  [Change how it works while it works](docs/code-tab.md#change-how-it-works-while-it-works).
- **A mode picked while it works really applies.** The next step is judged by it, a
  step already waiting runs at once when the new mode allows it, another helper with
  modes of its own is told straight away, and **More** and the agent's card on
  **Agents** name the mode too.
- **Who does the coding says why it waits.** While the agent works, **More** says
  *Grok is working. You can switch when it finishes this step.* with a
  **Stop and switch** button, and every control there that cannot be used says why to
  a screen reader.
