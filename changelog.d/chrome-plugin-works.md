- **The Chrome plugin works after one click.** Sovra opened Chrome on a blank
  page and waited until it timed out, because Chrome forgets the helper when it
  closes and the helper only connected after a button in a hidden panel was
  pressed. Sovra now adds the helper at every launch, connects by itself, and
  says **Ready** only when Chrome has connected. It opens the window again when
  you closed it, and reconnects after Sovra restarts.
- **Sovra reads the page it opens.** Opening a site, choosing a link or searching
  returns the words, links and boxes of the page that follows. Plain names such
  as `en.wikipedia.org` open, a search or link named in the request is used
  without further prompting, and "now click the first one" goes on with the open
  page. A connection that drops for a moment no longer ends the task.
- **Linux can add Google Chrome too.** When Chrome is missing, Install Chrome
  adds Google's package after the desktop asks for your password. The plugin no
  longer needs Python.
- **The website example on Skills works as written.** It now names a real site.
