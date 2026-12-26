- **Coding sessions no longer keep the processor busy while a helper works.** Every
  turning "busy" sign redrew the page by itself, up to 120 times a second for one
  inside a button. All of them now turn together, about twelve times a second, and in
  a long conversation new words appear with the same step. Nothing is drawn for them
  once they are gone.
- **Work on one page no longer redraws the others.** A coding helper writing, a folder
  being read or a model being trained redrew the whole window several times a second,
  whichever page was open.
- **The start page rests.** The typed **/help** hint redrew the window ten times a
  second. It now does so only when its next letter is due, and stands still while
  another program is in front.
- **Scrolling a long chat is lighter.** Answers that did not change are no longer
  searched again on every step.
