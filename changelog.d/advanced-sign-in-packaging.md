- **Advanced sign-in can launch on macOS.** Keep authentication build metadata
  outside the application bundle so it does not prevent code signing.
- **Advanced sign-in starts with ordinary project accounts.** The initial Supabase
  choice asks for the project URL and publishable key. Existing saved connections
  still restore their chosen service.
- **Switching sign-in services keeps your place.** Each service remembers its own
  connection fields while the form is open. Passwords and verification codes clear when you switch.
- **Continue with Google from Advanced sign-in.** Use the configured desktop client
  in your browser, or choose your own registration when needed.
- **Sign-in feedback works with assistive technology.** Progress, recovery instructions
  and errors are exposed as a named status on the form.
- **Get the right help after an incorrect Supabase password or code.** The sign-in
  form recognizes the project's response and tells you which step to retry.
- **Sign-out finishes removing the saved account before another sign-in begins.**
  Returning to the form immediately no longer interrupts that cleanup.
  The form explains when the saved account is gone and a fresh sign-in is needed.
- Windows installer verification uses the default installation path on a fresh runner.
- Installer builds stage the current desktop and companion outside the Cargo cache.
