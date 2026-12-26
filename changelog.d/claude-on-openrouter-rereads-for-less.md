- **Claude through OpenRouter costs less when it uses tools.** Each step of such a
  message sends the whole conversation again. Sovra now asks OpenRouter to keep what
  it was already sent, so the later steps pay a tenth of the price for that part.
  Coding sessions, with many steps to a message, gain the most.
