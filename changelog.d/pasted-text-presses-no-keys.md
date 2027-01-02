- **Pasted text presses no hidden keys.** Text you paste into a terminal in Code, and a message
  to a program in its own screen, could hide characters that ended the paste early, so the
  rest counted as typed and could run. Sovra now takes out every control character except
  line breaks and tabs. Pasted colour codes lose their effect and show as plain text.
