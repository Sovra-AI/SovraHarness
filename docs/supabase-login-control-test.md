# Temporary Supabase login control

Status: Docker cleanup, live Supabase control, authentication-plugin lifecycle,
and Supabase MCP checks passed. Native sign-in, wrong-password rejection and sign-out also passed. The one-click plugin startup path is now being implemented and has not yet passed its live test.

This task uses a disposable local Supabase deployment to test the separate
authentication plugin and compare its result with Sovra's native sign-in path.
The requested test account and password must be supplied privately at runtime,
never committed to this repository or included in test output.

## Preparation evidence

- Removed old Docker application containers, unused images, all volumes and build
  cache under the user's explicit clean-Docker authorization.
- Docker reported 43.19 GB reclaimed by system prune. Available host disk rose
  from approximately 9 GiB to 78 GiB.
- Docker Desktop's built-in Kubernetes still owns 18 internal containers and
  nine images. Normal container listing hides them. macOS denies access to
  Docker's settings file; the installed Desktop CLI has no Kubernetes disable
  command. The user disabled Kubernetes in Docker Settings. After restarting
  Docker and pruning again, container/image/volume/build-cache counts were all zero.
- Supabase CLI 3.6.0 was downloaded to temporary storage and its archive SHA-256
  checked against the upstream release checksums. The system CLI remains 2.48.3.
- Initialized a disposable project in `tests/fixtures/supabase-control`.
- Inspected the Supabase setup and sign-in skills and the authentication plugin's
  Supabase project adapter. The adapter requires HTTPS; local Supabase defaults
  to HTTP. Local TLS testing must retain certificate verification.
- Native Advanced sign-in is in open PR #94, not the current main revision.
  Testing only Supabase's REST API cannot establish that native journey works.

## Required checks

1. Verify Docker is empty before starting the temporary deployment.
2. Start local Supabase with loopback-only exposure and healthy Auth/database.
3. Confirm the plugin's local MCP connection exposes the expected tools.
4. Create the requested disposable account through Auth's administrative API.
5. Establish the control: valid password succeeds, wrong password fails, and the
   authenticated user endpoint returns the expected account.
6. Exercise the authentication plugin with the same live backend: login,
   credential persistence, verified restoration, logout, and rejection of revoked
   refresh credentials. Never claim immediate access-JWT invalidation merely
   because a refresh token or account was removed.
7. Exercise the native login controls through Development MCP, including failure
   and retry. Keep application data isolated from the user's normal workspace.
8. Run relevant regressions and the required repository CI gate for any code fixes.
9. Remove the temporary account, credential-store entries, test deployment,
   containers, volumes, images and temporary secrets. Verify final Docker usage.

The isolated native checkout now uses `test/supabase-native-20261213` at PR #94's
head, so its actual Advanced sign-in implementation can be tested. Main and the
other agent's checkout remain unchanged.

Supabase CLI startup is queued through the shared-machine scheduler. A dedicated
Docker network defaults published ports to loopback. The fixture enables HTTPS
with a disposable certificate; its private key and test credentials live outside
the checkout. Published ports must still be inspected after startup.

The standalone test in the authentication plugin's separate worktree uses real
Auth HTTP requests, native-host protocol subprocesses and the OS keychain. It
temporarily adds the disposable certificate to that worktree's private Python
certificate bundle, preserving verification and restoring the original bundle
afterward. It must not be represented as an interactive native-app test.

## Live results

- Supabase CLI 3.6.0 started the full local stack successfully; Auth, database,
  gateway and Studio reported healthy. Every published host port was bound to
  `127.0.0.1`; the Auth API used HTTPS with certificate verification enabled.
- Created the requested confirmed test account via the local administrative API.
  Correct password login and authenticated user lookup passed; a wrong password
  was rejected.
- The actual authentication-plugin `host` subprocess accepted the correct login
  and rejected the wrong password. Its verified public account ID matched the
  credential-store principal for the created user.
- Credentials persisted in the OS keychain. A new host subprocess restored and
  verified the session. Logout removed the keychain entry, subsequent restoration
  failed, and a direct refresh request using the former refresh token was rejected.
- The script removed its test account and restored both the private virtualenv's
  certificate bundle and any pre-existing public connection settings.
- Supabase MCP initialized through verified HTTPS, advertised `list_tables`, and
  executed that tool against the local database successfully.
- The default certificate store rejected the disposable certificate, confirming
  that the successful live tests did not disable TLS verification.
- Authentication-plugin regression tests for project accounts, host protocol and
  project configuration passed: 46 tests. The live control driver passed Ruff.

The first live run exposed a test-driver field mismatch (`subject` versus the
protocol's public `account_id`), after successful plugin login. The driver was
corrected to compare the public ID with the saved verified principal. The entire
live control then passed. No product authentication check was weakened.

The native Development MCP test reached the workspace using the requested account;
the credential-store principal matched the disposable user's UUID. Sign-out returned
to Advanced sign-in, removed the saved credentials, and Use saved sign-in reported
that none were found. The app was stopped, account deleted, original public setup
restored, and the manual control deployment stopped without a backup.

The original control used **local Docker**, with TLS only to satisfy the old helper's
HTTPS requirement; no hosted project was used. It did not establish one-click plugin
startup. The user clarified that this is required. The follow-up adds plugin-owned
local startup and literal-loopback HTTP support in the authentication companion.

A macOS packaging regression was found and fixed first: helper build metadata in
Contents/MacOS caused host codesign to fail. Moving metadata beside the host bundle
passed all five builder tests and allowed the native app to launch.
