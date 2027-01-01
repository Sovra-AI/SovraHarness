use super::*;
use crate::code::FileChange;

use CheckKind::{Build, Lint, Test};

#[test]
fn detect_knows_the_common_test_build_and_lint_commands() {
    let cases: &[(&str, CheckKind)] = &[
        ("cargo test", Test),
        ("cargo t -p sovra-core", Test),
        ("cargo +nightly test --workspace -- --nocapture", Test),
        ("cargo nextest run -p sovra-core checks::", Test),
        ("cargo clippy --all-targets -- -D warnings", Lint),
        ("cargo fmt --check", Lint),
        ("cargo build --release", Build),
        ("cargo check", Build),
        ("npm test", Test),
        ("npm run test", Test),
        ("npm run test:unit -- --watch=false", Test),
        ("npm run build", Build),
        ("npm run lint", Lint),
        ("npm run typecheck", Lint),
        ("pnpm test", Test),
        ("pnpm build", Build),
        ("pnpm run lint", Lint),
        ("yarn test --coverage", Test),
        ("yarn lint", Lint),
        ("yarn type-check", Lint),
        ("bun test", Test),
        ("bun run build", Build),
        ("npx jest src/login.test.ts", Test),
        ("npx vitest run", Test),
        ("./node_modules/.bin/vitest run", Test),
        ("pnpm exec playwright test", Test),
        ("pytest -q", Test),
        ("python -m pytest tests/", Test),
        ("python3 -m unittest discover", Test),
        ("uv run pytest -x", Test),
        ("poetry run mypy src", Lint),
        ("python manage.py test", Test),
        ("go test ./...", Test),
        ("go build ./cmd/server", Build),
        ("go vet ./...", Lint),
        ("make test", Test),
        ("make check", Test),
        ("make -j8 build", Build),
        ("just lint", Lint),
        ("swift test", Test),
        ("swift build -c release", Build),
        ("xcodebuild -scheme App test", Test),
        ("xcodebuild -scheme App -configuration Debug", Build),
        ("gradle test", Test),
        ("./gradlew :app:testDebugUnitTest", Test),
        ("./gradlew assembleDebug", Build),
        ("./gradlew lintDebug", Lint),
        ("mvn -q verify", Test),
        ("dotnet test", Test),
        ("dotnet build", Build),
        ("deno test", Test),
        ("ruff check .", Lint),
        ("ruff format --check .", Lint),
        ("eslint src --ext .ts", Lint),
        ("tsc --noEmit", Lint),
        ("tsc -p tsconfig.json", Build),
        ("mypy .", Lint),
        ("prettier --check .", Lint),
        ("golangci-lint run", Lint),
        ("cmake --build build", Build),
    ];
    for (command, kind) in cases {
        assert_eq!(detect(command), Some(*kind), "{command}");
    }
}

#[test]
fn detect_reads_past_what_only_sets_the_scene() {
    let cases: &[(&str, CheckKind)] = &[
        ("cd crates/sovra-core && cargo test", Test),
        ("RUST_BACKTRACE=1 cargo test", Test),
        ("CI=true FORCE_COLOR=0 npm test", Test),
        ("env CARGO_TARGET_DIR=/tmp/t cargo nextest run", Test),
        ("sudo -E make test", Test),
        ("timeout 300 cargo test", Test),
        ("time go test ./...", Test),
        ("cargo test 2>&1 | tail -40", Test),
        ("cargo test > out.txt 2>&1", Test),
        ("(cd web && npm run build)", Build),
        ("bash -lc \"cargo test -p sovra-core\"", Test),
        ("sh -c 'npm run lint'", Lint),
        ("cargo build && cargo test", Test),
        ("cargo clippy; cargo build", Lint),
        ("npm run lint\nnpm test", Test),
        ("# first the tests\ncargo test", Test),
        ("cargo test \\\n  --workspace", Test),
        ("/usr/local/bin/pytest", Test),
    ];
    for (command, kind) in cases {
        assert_eq!(detect(command), Some(*kind), "{command}");
    }
}

#[test]
fn detect_ignores_a_command_that_only_mentions_test() {
    let not_checks = [
        "",
        "   ",
        "cat tests/login.rs",
        "ls test",
        "grep -rn \"cargo test\" docs",
        "rg test src",
        "echo \"run cargo test && npm test\"",
        "echo 'then; cargo test'",
        "git commit -m \"fix: cargo test now passes\"",
        "git commit -m 'run npm test; then build'",
        "git add tests && git commit -m test",
        "mkdir build",
        "rm -rf build test",
        "vim test.py",
        "cargo run --bin test",
        "cargo add proptest",
        "cargo nextest list",
        "cargo fmt",
        "npm install jest",
        "npm run dev",
        "npm start",
        "yarn add vitest",
        "yarn install",
        "pnpm add -D eslint",
        "go run ./cmd/test",
        "go mod tidy",
        "make install",
        "make",
        "ruff format .",
        "prettier --write .",
        "python test.py",
        "python -m http.server",
        "node test.js",
        "npx create-vite app",
        "bash -c",
        "sh script.sh",
        "TEST=1",
        "cargo",
        "# cargo test",
        "curl https://example.com/test",
        "docker build .",
        // A tool asked about itself, or for a list, runs nothing.
        "xcodebuild -version",
        "xcodebuild -list",
        "xcodebuild -showBuildSettings -scheme App",
        "tsc --version",
        "tsc --init",
        "ruff --version",
        "eslint --version",
        "eslint --init",
        "mypy --help",
        "pytest --version",
        "pytest --collect-only",
        "pytest --co -q",
        "python -m pytest --collect-only",
        "jest --listTests",
        "cargo test -- --list",
        "cargo -V",
        "cargo test --help",
        "go test -h",
        "npm test -- --help",
        "make test --version",
        "bash -c 'pytest --version'",
    ];
    for command in not_checks {
        assert_eq!(detect(command), None, "{command}");
    }
    // `-V` is "say more" to these two, which still run.
    assert_eq!(detect("ctest -V"), Some(Test));
    assert_eq!(detect("mvn -V test"), Some(Test));
    // The switch of one command says nothing of the next.
    assert_eq!(detect("tsc --version && tsc --noEmit"), Some(Lint));
}

#[test]
fn detect_ignores_a_heredoc_body() {
    let not_checks = [
        "cat > ci.sh <<'EOF'\ncargo test\nEOF",
        "cat > ci.sh <<EOF\ncargo test\nEOF\n",
        "cat > ci.sh << \"EOF\"\nnpm test && cargo build\nEOF",
        "cat <<-END > Makefile\n\ttest:\n\t\tcargo test\n\tEND",
        "cat<<EOF>notes.md\npytest\nEOF",
        "python3 - <<'PY'\nimport pytest\npytest\nPY",
        "tee a.sh <<A b.sh <<B\ncargo test\nA\nnpm test\nB",
        // Never ended: all that is left is its text.
        "cat > ci.sh <<EOF\ncargo test\nnpm test",
        "cat <<EOF\r\ncargo test\r\nEOF\r\n",
        // `<<<` hands over one word.
        "grep -c test <<< 'cargo test'",
        "bash -c \"cat > ci.sh <<EOF\ncargo test\nEOF\"",
    ];
    for command in not_checks {
        assert_eq!(detect(command), None, "{command:?}");
    }
    // What runs on the line that opens it, and after it ends, still counts.
    assert_eq!(
        detect("cat > ci.sh <<'EOF'\ncargo build\nEOF\ncargo test"),
        Some(Test)
    );
    assert_eq!(
        detect("cat <<EOF > notes.md && cargo clippy\ncargo test\nEOF"),
        Some(Lint)
    );
    assert_eq!(
        detect("cat <<EOF | tee notes.md; npm run build\nhello\nEOF"),
        Some(Build)
    );
    // A line that only holds the word ends it, not one that starts with it.
    assert_eq!(
        detect("cat <<EOF\nEOF2\ncargo test\nEOF\ngo vet ./..."),
        Some(Lint)
    );
    // A script written to a file is not a run of what it names.
    let talk = transcript(vec![
        command("Run cargo build", CallState::Done, CARGO_BUILD_OK),
        command(
            "Run cat > ci.sh <<'EOF'\ncargo test\nEOF",
            CallState::Done,
            "",
        ),
    ]);
    assert_eq!(
        last_check(&talk).map(|line| line.command),
        Some("cargo build".to_owned())
    );
}

#[test]
fn detect_follows_a_nested_shell_only_so_far() {
    assert_eq!(detect("bash -c \"sh -c 'cargo test'\""), Some(Test));
    assert_eq!(
        detect("bash -c \"sh -c 'zsh -c \\\"cargo test\\\"'\""),
        None,
        "three shells deep is not followed"
    );
}

const CARGO_TEST: &str = "\
   Compiling sovra-core v0.83.1 (/work/crates/sovra-core)
    Finished `test` profile [unoptimized + debuginfo] target(s) in 12.40s
     Running unittests src/lib.rs (target/debug/deps/sovra_core-0a1b2c3d4e5f6a7b)

running 9 tests
test code::checks::tests::detect_knows ... ok
test code::checks::tests::summary_reads ... FAILED
test code::checks::tests::slow ... ignored

failures:

---- code::checks::tests::summary_reads stdout ----
thread 'code::checks::tests::summary_reads' panicked at src/code/checks_tests.rs:10:5:
assertion `left == right` failed
  left: 1
 right: 2

failures:
    code::checks::tests::summary_reads

test result: FAILED. 7 passed; 1 failed; 1 ignored; 0 measured; 212 filtered out; finished in 0.52s

error: test failed, to rerun pass `-p sovra-core --lib`
";

const CARGO_TEST_MANY: &str = "\
running 5 tests
.....
test result: ok. 5 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s

     Running tests/integration.rs (target/debug/deps/integration-1122334455667788)

running 7 tests
.......
test result: ok. 7 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 1.20s

   Doc-tests sovra_core

running 2 tests
test src/lib.rs - add (line 4) ... ok
test src/lib.rs - sub (line 9) ... ok

test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.31s
";

const NEXTEST: &str = "\
    Finished `test` profile [unoptimized] target(s) in 0.31s
────────────
 Nextest run ID 3f2c1d1e-0a0b-4c4d-8e8f-112233445566 with nextest profile: default
    Starting 15 tests across 2 binaries (212 tests skipped)
        PASS [   0.012s] sovra-core code::checks::tests::detect_knows
        FAIL [   0.020s] sovra-core code::checks::tests::summary_reads
────────────
     Summary [   0.052s] 15 tests run: 12 passed (1 flaky), 2 failed, 1 timed out, 212 skipped
        FAIL [   0.020s] sovra-core code::checks::tests::summary_reads
error: test run failed
";

const NEXTEST_OK_COLOURED: &str = "\u{1b}[32;1m     Summary\u{1b}[0m [   1.204s] \u{1b}[1m38\u{1b}[0m tests run: \u{1b}[1m38\u{1b}[0m \u{1b}[32;1mpassed\u{1b}[0m, \u{1b}[1m4\u{1b}[0m \u{1b}[33;1mskipped\u{1b}[0m\n";

const JEST: &str = "\
 PASS  src/utils/format.test.ts
 FAIL  src/login.test.ts
  ● login › rejects a wrong password

    expect(received).toBe(expected) // Object.is equality

    Expected: 401
    Received: 200

Test Suites: 1 failed, 3 passed, 4 total
Tests:       2 failed, 1 skipped, 14 passed, 17 total
Snapshots:   0 total
Time:        3.412 s
Ran all test suites.
";

const NPM_JEST_OK: &str = "\n\
> shop@1.0.0 test
> jest

 PASS  src/cart.test.js
 PASS  src/price.test.js

Test Suites: 2 passed, 2 total
Tests:       9 passed, 9 total
Snapshots:   0 total
Time:        1.02 s, estimated 2 s
Ran all test suites.
";

const VITEST: &str = "\n\
 RUN  v2.1.4 /work/web

 ✓ src/format.test.ts (4 tests) 6ms
 ❯ src/login.test.ts (3 tests | 2 failed) 21ms
   × login > rejects a wrong password 12ms
     → expected 200 to be 401 // Object.is equality

 Test Files  1 failed | 3 passed (4)
      Tests  2 failed | 14 passed | 1 skipped (17)
   Start at  10:14:02
   Duration  1.12s (transform 80ms, setup 0ms, collect 210ms, tests 44ms)
";

const VITEST_OK: &str = "\
 ✓ src/format.test.ts (4 tests) 6ms

 Test Files  1 passed (1)
      Tests  4 passed (4)
   Start at  10:14:02
   Duration  312ms
";

const MOCHA: &str = "\n\
  login
    ✔ accepts the right password
    1) rejects a wrong password
    - is rate limited


  14 passing (52ms)
  1 pending
  2 failing

  1) login
       rejects a wrong password:
     AssertionError [ERR_ASSERTION]: Expected values to be strictly equal:
";

const PYTEST: &str = "\
============================= test session starts ==============================
platform darwin -- Python 3.12.4, pytest-8.3.2, pluggy-1.5.0
rootdir: /work
collected 17 items

tests/test_login.py ..F.s                                                [ 29%]
tests/test_cart.py ............                                          [100%]

=================================== FAILURES ===================================
______________________________ test_wrong_password _____________________________

    def test_wrong_password():
>       assert login('a', 'b') == 401
E       assert 200 == 401

tests/test_login.py:12: AssertionError
=========================== short test summary info ============================
FAILED tests/test_login.py::test_wrong_password - assert 200 == 401
ERROR tests/test_db.py::test_connect - ConnectionError
============== 1 failed, 14 passed, 1 skipped, 3 warnings, 1 error in 0.52s ==============
";

const PYTEST_QUIET: &str = "\
.................                                                        [100%]
17 passed in 0.12s
";

const PYTEST_NONE: &str = "\
============================ no tests ran in 0.01s =============================
";

const GO_TEST: &str = "\
--- FAIL: TestWrongPassword (0.00s)
    login_test.go:21: got 200, want 401
FAIL
FAIL\texample.com/shop/login\t0.214s
ok  \texample.com/shop/cart\t0.112s
ok  \texample.com/shop/price\t(cached)
?   \texample.com/shop/cmd\t[no test files]
FAIL
";

const GO_TEST_OK: &str = "\
ok  \texample.com/shop/cart\t0.112s
ok  \texample.com/shop/login\t0.214s\tcoverage: 81.2% of statements
";

const GO_TEST_VERBOSE: &str = "\
=== RUN   TestAdd
--- PASS: TestAdd (0.00s)
=== RUN   TestTable
=== RUN   TestTable/one
=== RUN   TestTable/two
--- PASS: TestTable (0.00s)
    --- PASS: TestTable/one (0.00s)
    --- PASS: TestTable/two (0.00s)
=== RUN   TestWrongPassword
    login_test.go:21: got 200, want 401
--- FAIL: TestWrongPassword (0.00s)
=== RUN   TestSlow
    slow_test.go:9: skipped in short mode
--- SKIP: TestSlow (0.00s)
FAIL
FAIL\texample.com/shop/login\t0.214s
FAIL
";

const UNITTEST: &str = "\
..F.E.s.......
======================================================================
FAIL: test_wrong_password (tests.test_login.LoginTest.test_wrong_password)
----------------------------------------------------------------------
Traceback (most recent call last):
  File \"/work/tests/test_login.py\", line 12, in test_wrong_password
    self.assertEqual(login('a', 'b'), 401)
AssertionError: 200 != 401

----------------------------------------------------------------------
Ran 14 tests in 0.052s

FAILED (failures=1, errors=1, skipped=1)
";

const UNITTEST_OK: &str = "\
..............
----------------------------------------------------------------------
Ran 14 tests in 0.052s

OK
";

const BUN: &str = "\
bun test v1.1.29 (6d43b366)

src/login.test.ts:
✓ login > accepts the right password [0.41ms]
✗ login > rejects a wrong password [1.02ms]

 14 pass
 1 skip
 2 fail
 31 expect() calls
Ran 17 tests across 3 files. [112.00ms]
";

const NODE_TEST: &str = "\
✔ adds (0.61ms)
✖ rejects a wrong password (1.2ms)
ℹ tests 16
ℹ suites 2
ℹ pass 14
ℹ fail 1
ℹ cancelled 0
ℹ skipped 1
ℹ todo 0
ℹ duration_ms 71.2
";

const DENO: &str = "\
running 3 tests from ./login_test.ts
accepts the right password ... ok (2ms)
rejects a wrong password ... FAILED (1ms)

FAILED | 12 passed | 2 failed | 1 ignored (52ms)

error: Test failed
";

const XCTEST: &str = "\
Test Suite 'LoginTests' failed at 2027-01-01 10:14:02.118.
\t Executed 6 tests, with 1 failure (0 unexpected) in 0.102 (0.103) seconds
Test Suite 'All tests' failed at 2027-01-01 10:14:02.120.
\t Executed 14 tests, with 1 test skipped and 2 failures (0 unexpected) in 0.512 (0.514) seconds
";

const SWIFT_TESTING_OK: &str = "\
◇ Test run started.
✔ Test \"adds\" passed after 0.001 seconds.
✔ Test run with 14 tests passed after 0.5 seconds.
";

const SWIFT_TESTING_FAILED: &str = "\
✘ Test \"rejects a wrong password\" failed after 0.001 seconds with 1 issue.
✘ Test run with 14 tests failed after 0.5 seconds with 2 issues.
";

const GRADLE: &str = "\
> Task :app:testDebugUnitTest FAILED

LoginTest > rejectsAWrongPassword FAILED
    org.junit.ComparisonFailure at LoginTest.kt:21

14 tests completed, 2 failed, 1 skipped

FAILURE: Build failed with an exception.

BUILD FAILED in 8s
";

const MAVEN: &str = "\
[INFO] Running shop.LoginTest
[ERROR] Tests run: 6, Failures: 1, Errors: 0, Skipped: 0, Time elapsed: 0.102 s <<< FAILURE! -- in shop.LoginTest
[INFO]
[INFO] Results:
[INFO]
[ERROR] Failures:
[ERROR]   LoginTest.rejectsAWrongPassword:21 expected:<401> but was:<200>
[INFO]
[ERROR] Tests run: 14, Failures: 1, Errors: 1, Skipped: 1
[INFO]
[INFO] BUILD FAILURE
";

const DOTNET: &str = "\
Passed!  - Failed:     0, Passed:     9, Skipped:     1, Total:    10, Duration: 112 ms - Shop.Cart.Tests.dll (net8.0)
Failed!  - Failed:     2, Passed:     5, Skipped:     0, Total:     7, Duration: 204 ms - Shop.Login.Tests.dll (net8.0)
";

const RSPEC: &str = "\
Finished in 0.05213 seconds (files took 0.31 seconds to load)
14 examples, 2 failures, 1 pending

Failed examples:

rspec ./spec/login_spec.rb:12 # login rejects a wrong password
";

const PHPUNIT_OK: &str = "\
..............                                                    14 / 14 (100%)

Time: 00:00.052, Memory: 8.00 MB

OK (14 tests, 30 assertions)
";

const PHPUNIT_FAILED: &str = "\
FAILURES!
Tests: 14, Assertions: 30, Failures: 2, Skipped: 1.
";

#[test]
fn summary_reads_cargo_npm_pytest_and_go_output() {
    let cases: &[(&str, &str, &str, Option<bool>)] = &[
        (
            "cargo test",
            CARGO_TEST,
            "7 passed, 1 failed, 1 skipped",
            Some(false),
        ),
        (
            "cargo test, several programs",
            CARGO_TEST_MANY,
            "14 passed",
            Some(true),
        ),
        (
            "nextest",
            NEXTEST,
            "12 passed, 3 failed, 212 skipped",
            Some(false),
        ),
        (
            "nextest in colour",
            NEXTEST_OK_COLOURED,
            "38 passed, 4 skipped",
            Some(true),
        ),
        ("jest", JEST, "14 passed, 2 failed, 1 skipped", Some(false)),
        ("npm test running jest", NPM_JEST_OK, "9 passed", Some(true)),
        (
            "vitest",
            VITEST,
            "14 passed, 2 failed, 1 skipped",
            Some(false),
        ),
        ("vitest, all passing", VITEST_OK, "4 passed", Some(true)),
        (
            "mocha",
            MOCHA,
            "14 passed, 2 failed, 1 skipped",
            Some(false),
        ),
        (
            "pytest",
            PYTEST,
            "14 passed, 2 failed, 1 skipped",
            Some(false),
        ),
        ("pytest -q", PYTEST_QUIET, "17 passed", Some(true)),
        (
            "pytest with nothing to run",
            PYTEST_NONE,
            "no tests ran",
            None,
        ),
        (
            "go test",
            GO_TEST,
            "2 packages passed, 1 failed",
            Some(false),
        ),
        (
            "go test, all passing",
            GO_TEST_OK,
            "2 packages passed",
            Some(true),
        ),
        (
            "go test -v",
            GO_TEST_VERBOSE,
            "2 passed, 1 failed, 1 skipped",
            Some(false),
        ),
        (
            "unittest",
            UNITTEST,
            "11 passed, 2 failed, 1 skipped",
            Some(false),
        ),
        (
            "unittest, all passing",
            UNITTEST_OK,
            "14 passed",
            Some(true),
        ),
        (
            "bun test",
            BUN,
            "14 passed, 2 failed, 1 skipped",
            Some(false),
        ),
        (
            "node --test",
            NODE_TEST,
            "14 passed, 1 failed, 1 skipped",
            Some(false),
        ),
        (
            "deno test",
            DENO,
            "12 passed, 2 failed, 1 skipped",
            Some(false),
        ),
        (
            "swift test (XCTest)",
            XCTEST,
            "11 passed, 2 failed, 1 skipped",
            Some(false),
        ),
        (
            "swift test (Swift Testing)",
            SWIFT_TESTING_OK,
            "14 passed",
            Some(true),
        ),
        (
            "swift test with issues",
            SWIFT_TESTING_FAILED,
            "14 tests ran, 2 problems",
            Some(false),
        ),
        (
            "gradle test",
            GRADLE,
            "11 passed, 2 failed, 1 skipped",
            Some(false),
        ),
        (
            "mvn test",
            MAVEN,
            "11 passed, 2 failed, 1 skipped",
            Some(false),
        ),
        (
            "dotnet test",
            DOTNET,
            "14 passed, 2 failed, 1 skipped",
            Some(false),
        ),
        (
            "rspec",
            RSPEC,
            "11 passed, 2 failed, 1 skipped",
            Some(false),
        ),
        ("phpunit", PHPUNIT_OK, "14 passed", Some(true)),
        (
            "phpunit with failures",
            PHPUNIT_FAILED,
            "11 passed, 2 failed, 1 skipped",
            Some(false),
        ),
    ];
    for (tool, output, words, passed) in cases {
        let read = reading(Test, output).unwrap_or_else(|| panic!("{tool}: nothing read"));
        assert_eq!(read.words, *words, "{tool}");
        assert_eq!(read.passed, *passed, "{tool}");
        assert_eq!(summary(Test, output).as_deref(), Some(*words), "{tool}");
    }
}

#[test]
fn summary_reads_windows_line_ends_and_redrawn_lines() {
    let windows = CARGO_TEST.replace('\n', "\r\n");
    assert_eq!(
        summary(Test, &windows).as_deref(),
        Some("7 passed, 1 failed, 1 skipped")
    );
    // A progress bar redraws its line before the summary takes its place.
    let redrawn = "  Building [=====>   ] 12/40\rtest result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n";
    assert_eq!(summary(Test, redrawn).as_deref(), Some("3 passed"));
}

#[test]
fn summary_reads_only_the_tail_that_was_kept() {
    // The first program's result scrolled out of the kept tail.
    let tail = CARGO_TEST_MANY
        .split_once("Running tests/integration.rs")
        .map(|(_, rest)| rest)
        .expect("the second program");
    assert_eq!(summary(Test, tail).as_deref(), Some("9 passed"));
}

const CARGO_BUILD_FAILED: &str = "\
   Compiling sovra-core v0.83.1 (/work/crates/sovra-core)
warning: unused variable: `x`
 --> crates/sovra-core/src/lib.rs:3:9
error[E0308]: mismatched types
 --> crates/sovra-core/src/lib.rs:9:5
error[E0425]: cannot find value `y` in this scope
 --> crates/sovra-core/src/lib.rs:12:5
warning: `sovra-core` (lib) generated 1 warning
error: could not compile `sovra-core` (lib) due to 2 previous errors; 1 warning emitted
";

const CARGO_BUILD_WARNINGS: &str = "\
warning: unused import: `std::fmt`
warning: `sovra-core` (lib) generated 2 warnings (run `cargo fix --lib -p sovra-core` to apply 1 suggestion)
warning: `sovra-runtime` (lib) generated 1 warning
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 4.02s
";

const CARGO_BUILD_OK: &str = "\
   Compiling sovra-core v0.83.1 (/work/crates/sovra-core)
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 4.02s
";

const CARGO_OLD_ERROR: &str = "\
error: aborting due to previous error
error: could not compile `shop` due to previous error
";

const TSC: &str = "\
src/login.ts:12:7 - error TS2322: Type 'string' is not assignable to type 'number'.

12   const code: number = '401';
         ~~~~

Found 3 errors in 2 files.

Errors  Files
     2  src/login.ts:12
     1  src/cart.ts:4
";

const TSC_ONE: &str = "\nFound 1 error in src/login.ts:12\n\n";

const ESLINT: &str = "\n\
/work/src/login.ts
  12:7  error    'code' is assigned a value but never used  @typescript-eslint/no-unused-vars
  14:1  warning  Unexpected console statement               no-console

✖ 5 problems (3 errors, 2 warnings)
  1 error and 0 warnings potentially fixable with the `--fix` option.
";

const ESLINT_WARNINGS: &str = "\n✖ 2 problems (0 errors, 2 warnings)\n";

const RUFF: &str = "\
src/login.py:3:8: F401 [*] `os` imported but unused
Found 3 errors.
[*] 1 fixable with the `--fix` option.
";

const RUFF_OK: &str = "All checks passed!\n";

const MYPY: &str = "\
src/login.py:12: error: Incompatible types in assignment (expression has type \"str\", variable has type \"int\")  [assignment]
Found 2 errors in 1 file (checked 10 source files)
";

const MYPY_OK: &str = "Success: no issues found in 10 source files\n";

const PYRIGHT: &str = "\
/work/src/login.py:12:5 - error: Type \"str\" is not assignable to declared type \"int\"
3 errors, 1 warning, 0 informations
";

const GOLANGCI: &str = "\
login.go:12:2: ineffectual assignment to err (ineffassign)
3 issues:
* errcheck: 2
* ineffassign: 1
";

#[test]
fn summary_reads_build_and_lint_output() {
    let cases: &[(CheckKind, &str, &str, &str, Option<bool>)] = &[
        (
            Build,
            "cargo build, failed",
            CARGO_BUILD_FAILED,
            "2 errors, 1 warning",
            Some(false),
        ),
        (
            Build,
            "cargo build, warnings",
            CARGO_BUILD_WARNINGS,
            "3 warnings",
            Some(true),
        ),
        (
            Build,
            "cargo build",
            CARGO_BUILD_OK,
            "no problems",
            Some(true),
        ),
        (
            Build,
            "an older cargo",
            CARGO_OLD_ERROR,
            "1 error",
            Some(false),
        ),
        (
            Lint,
            "cargo clippy",
            CARGO_BUILD_WARNINGS,
            "3 warnings",
            Some(true),
        ),
        (Build, "tsc", TSC, "3 errors", Some(false)),
        (Lint, "tsc --noEmit, one", TSC_ONE, "1 error", Some(false)),
        (Lint, "eslint", ESLINT, "3 errors, 2 warnings", Some(false)),
        (
            Lint,
            "eslint, warnings only",
            ESLINT_WARNINGS,
            "2 warnings",
            Some(true),
        ),
        (Lint, "ruff", RUFF, "3 errors", Some(false)),
        (Lint, "ruff, clean", RUFF_OK, "no problems", Some(true)),
        (Lint, "mypy", MYPY, "2 errors", Some(false)),
        (Lint, "mypy, clean", MYPY_OK, "no problems", Some(true)),
        (Lint, "pyright", PYRIGHT, "3 errors, 1 warning", Some(false)),
        (Lint, "golangci-lint", GOLANGCI, "3 problems", Some(false)),
    ];
    for (kind, tool, output, words, passed) in cases {
        let read = reading(*kind, output).unwrap_or_else(|| panic!("{tool}: nothing read"));
        assert_eq!(read.words, *words, "{tool}");
        assert_eq!(read.passed, *passed, "{tool}");
    }
}

#[test]
fn tests_that_did_not_build_say_so() {
    let read = reading(Test, CARGO_BUILD_FAILED).expect("read");
    assert_eq!(read.words, "did not build: 2 errors");
    assert_eq!(read.passed, Some(false));
    // Warnings on the way to tests that then ran are not a result.
    assert_eq!(reading(Test, CARGO_BUILD_WARNINGS), None);
}

#[test]
fn summary_is_none_for_output_it_does_not_know() {
    let unknown = [
        "",
        "\n\n",
        "hello world",
        "Exit code 1.",
        "make: *** [test] Error 2",
        "npm ERR! Missing script: \"test\"",
        "bash: pytest: command not found",
        "BUILD SUCCESSFUL in 2s\n3 actionable tasks: 3 executed",
        "5 files changed, 14 insertions(+), 2 deletions(-)",
        "The test passed and nothing failed.",
        "Listing 14 passed orders; 2 failed orders",
        "FAIL",
        "ok",
        "Found it",
        "Tests: see the report",
        "Ran the script in 2s",
    ];
    for output in unknown {
        for kind in [Test, Build, Lint] {
            assert_eq!(summary(kind, output), None, "{kind:?}: {output:?}");
        }
    }
    // A test reader does not read lint output, and the other way round.
    assert_eq!(summary(Test, ESLINT), None);
    assert_eq!(summary(Lint, JEST), None);
}

fn command(summary: &str, state: CallState, output: &str) -> CodeEntry {
    CodeEntry::Call(CodeCall {
        call_id: summary.to_owned(),
        kind: CallKind::Command,
        summary: summary.to_owned(),
        state,
        note: (state == CallState::Failed).then(|| "exit 101".to_owned()),
        output: output.to_owned(),
        change: None,
        more_changes: Vec::new(),
        request: None,
    })
}

fn edit(path: &str, state: CallState) -> CodeEntry {
    CodeEntry::Call(CodeCall {
        call_id: path.to_owned(),
        kind: CallKind::Change,
        summary: format!("Edit {path}"),
        state,
        note: None,
        output: String::new(),
        change: Some(FileChange::between(path, Some("a\n"), "b\n")),
        more_changes: Vec::new(),
        request: None,
    })
}

fn transcript(entries: Vec<CodeEntry>) -> CodeTranscript {
    CodeTranscript {
        entries,
        ..CodeTranscript::default()
    }
}

#[test]
fn last_check_reads_the_latest_run() {
    let talk = transcript(vec![
        CodeEntry::Prompt("Fix the login".into()),
        command("Run cargo build", CallState::Done, CARGO_BUILD_OK),
        command("Run cargo test", CallState::Failed, CARGO_TEST),
        command("Run ls -la", CallState::Done, "total 0"),
        CodeEntry::Reply {
            text: "One test fails.".into(),
            thinking: String::new(),
        },
    ]);
    assert_eq!(
        last_check(&talk),
        Some(CheckLine {
            kind: Test,
            command: "cargo test".into(),
            words: "7 passed, 1 failed, 1 skipped".into(),
            passed: Some(false),
            stale: false,
        })
    );
}

#[test]
fn last_check_says_how_the_step_ended_when_it_reads_no_counts() {
    let done = transcript(vec![command("Run cargo test", CallState::Done, "")]);
    let line = last_check(&done).expect("a check");
    assert_eq!(line.words, "Ran cargo test · exit 0");
    assert_eq!(line.passed, Some(true));

    let failed = transcript(vec![command(
        "Run npm run lint",
        CallState::Failed,
        "sh: eslint: command not found",
    )]);
    let line = last_check(&failed).expect("a check");
    assert_eq!(line.kind, Lint);
    assert_eq!(line.words, "Ran npm run lint · exit 101");
    assert_eq!(line.passed, Some(false));
}

#[test]
fn last_check_does_not_call_a_run_of_no_tests_a_pass() {
    const NONE_RAN: &str = "running 0 tests\n\ntest result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 3 filtered out; finished in 0.00s\n";
    const ONLY_SKIPPED: &str = "running 3 tests\n\ntest result: ok. 0 passed; 0 failed; 3 ignored; 0 measured; 0 filtered out; finished in 0.00s\n";
    // The output was read and no test ran: ending well is not passing.
    let line = last_check(&transcript(vec![command(
        "Run cargo test login",
        CallState::Done,
        NONE_RAN,
    )]))
    .expect("a check");
    assert_eq!(line.words, "no tests ran");
    assert_eq!(line.passed, None);
    let line = last_check(&transcript(vec![command(
        "Run cargo test",
        CallState::Done,
        ONLY_SKIPPED,
    )]))
    .expect("a check");
    assert_eq!(line.words, "no tests ran, 3 skipped");
    assert_eq!(line.passed, None);
    // A step that failed did not go well, whatever was read.
    let line = last_check(&transcript(vec![command(
        "Run cargo test login",
        CallState::Failed,
        NONE_RAN,
    )]))
    .expect("a check");
    assert_eq!(line.passed, Some(false));
    // Nothing to read at all: how the step ended is all there is to go by.
    let line = last_check(&transcript(vec![command(
        "Run make test",
        CallState::Done,
        "ok\n",
    )]))
    .expect("a check");
    assert_eq!(line.words, "Ran make test · exit 0");
    assert_eq!(line.passed, Some(true));
    // Counts that were read decide.
    let line = last_check(&transcript(vec![command(
        "Run cargo test",
        CallState::Done,
        CARGO_TEST_MANY,
    )]))
    .expect("a check");
    assert_eq!(line.passed, Some(true));
}

#[test]
fn last_check_trusts_failing_counts_over_a_clean_exit() {
    // `cargo test | tail` ends well whatever the tests did.
    let talk = transcript(vec![command(
        "Run cargo test 2>&1 | tail -20",
        CallState::Done,
        CARGO_TEST,
    )]);
    assert_eq!(last_check(&talk).and_then(|line| line.passed), Some(false));
    // And a failed step is a failure whatever was counted before it stopped.
    let talk = transcript(vec![command(
        "Run cargo test && cargo build",
        CallState::Failed,
        CARGO_TEST_MANY,
    )]);
    assert_eq!(last_check(&talk).and_then(|line| line.passed), Some(false));
}

#[test]
fn last_check_is_stale_after_a_later_edit() {
    let mut entries = vec![
        edit("src/login.rs", CallState::Done),
        command("Run cargo test", CallState::Done, CARGO_TEST_MANY),
    ];
    assert_eq!(
        last_check(&transcript(entries.clone())).map(|line| line.stale),
        Some(false),
        "an edit before the run does not make it stale"
    );
    // A change that was declined or is still asked about changed nothing.
    entries.push(edit("src/cart.rs", CallState::Declined));
    entries.push(edit("src/cart.rs", CallState::Asking));
    assert_eq!(
        last_check(&transcript(entries.clone())).map(|line| line.stale),
        Some(false)
    );
    entries.push(edit("src/cart.rs", CallState::Done));
    let line = last_check(&transcript(entries)).expect("a check");
    assert!(line.stale);
    assert_eq!(line.words, "14 passed");
}

#[test]
fn last_check_skips_runs_that_never_finished() {
    let talk = transcript(vec![
        command("Run cargo test", CallState::Done, CARGO_TEST_MANY),
        command("Run npm test", CallState::Declined, ""),
        command("Run pytest", CallState::Refused, ""),
        command("Run go test ./...", CallState::Asking, ""),
        command("Run in the background npm test", CallState::Background, ""),
        command("Run make test", CallState::Running, ""),
    ]);
    assert_eq!(
        last_check(&talk).map(|line| line.command),
        Some("cargo test".to_owned())
    );
    assert_eq!(last_check(&transcript(Vec::new())), None);
    assert_eq!(
        last_check(&transcript(vec![command("Run ls", CallState::Done, "")])),
        None
    );
}

#[test]
fn last_check_finds_the_command_in_every_form_of_summary() {
    let cases = [
        ("Run cargo test", Some("cargo test")),
        ("Run in the background npm test", Some("npm test")),
        (
            "Run the tests: cargo test -p sovra-core",
            Some("cargo test -p sovra-core"),
        ),
        ("Check the types: tsc --noEmit", Some("tsc --noEmit")),
        ("Explore · Run pytest -q", Some("pytest -q")),
        ("cargo clippy", Some("cargo clippy")),
        // A colon inside a quoted message is not a description.
        ("Run echo \"next: cargo test\"", None),
        ("Run git commit -m 'wip: npm test'", None),
        ("Run a command", None),
    ];
    for (summary, want) in cases {
        let talk = transcript(vec![command(summary, CallState::Done, "")]);
        assert_eq!(
            last_check(&talk).map(|line| line.command).as_deref(),
            want,
            "{summary}"
        );
    }
}

#[test]
fn a_long_command_is_cut_on_the_check_line() {
    let long = format!("Run cargo test {}", "--features very-long-name ".repeat(8));
    let line = last_check(&transcript(vec![command(&long, CallState::Done, "")])).expect("a check");
    assert!(line.command.ends_with('…'), "{}", line.command);
    assert_eq!(line.command.chars().count(), MAX_COMMAND_CHARS + 1);
    let lines = "Run cargo test \\\n  --workspace";
    let line = last_check(&transcript(vec![command(lines, CallState::Done, "")])).expect("a check");
    assert_eq!(line.command, "cargo test \\");
}

#[test]
fn every_kind_has_a_label() {
    assert_eq!(
        [Test, Build, Lint].map(CheckKind::label),
        ["Tests", "Build", "Lint"]
    );
}

/// A small repeatable source of test input: the workspace has no property-test
/// crate, and these checks only need many odd strings, the same on every run.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        usize::try_from(self.0 >> 33).unwrap_or(0) % sides
    }

    fn text(&mut self, alphabet: &[&str], most: usize) -> String {
        let length = self.roll(most + 1);
        (0..length)
            .map(|_| alphabet[self.roll(alphabet.len())])
            .collect()
    }
}

const SHELL: &[&str] = &[
    "cargo",
    "test",
    "npm",
    "run",
    "bash",
    "-c",
    "env",
    "timeout",
    "npx",
    "python",
    "-m",
    " ",
    " ",
    " ",
    "'",
    "\"",
    "\\",
    ";",
    "&",
    "&&",
    "|",
    "(",
    ")",
    "<",
    ">",
    "#",
    "=",
    "\n",
    "\t",
    "-",
    "é",
    "\u{1b}[0m",
    "\r",
];

const OUTPUT: &[&str] = &[
    "test result:",
    "passed",
    "failed",
    "skipped",
    "Tests",
    "Tests:",
    "total",
    "ok",
    "FAIL",
    "FAILED",
    "Ran",
    "tests",
    "in",
    "0.5s",
    "Found",
    "errors",
    "error:",
    "could not compile",
    "previous",
    "warning:",
    " generated ",
    "problems",
    "Executed",
    "with",
    "issues",
    "# ",
    "pass",
    "--- PASS:",
    "=",
    " ",
    " ",
    "\n",
    "\n",
    "\t",
    "|",
    ",",
    ";",
    "(",
    ")",
    "0",
    "7",
    "14",
    "99999999999999999999999",
    "\u{1b}[",
    "\u{1b}]",
    "\u{1b}",
    "\r",
    "é",
    "ℹ",
];

/// Whatever a helper runs or prints, reading it never panics.
#[test]
fn any_command_and_output_can_be_read() {
    let mut dice = Dice(7);
    for _ in 0..4000 {
        let command = dice.text(SHELL, 24);
        let _ = detect(&command);
        let output = dice.text(OUTPUT, 40);
        for kind in [Test, Build, Lint] {
            let _ = summary(kind, &output);
        }
        let talk = transcript(vec![command_entry(&command, &output)]);
        let _ = last_check(&talk);
    }
}

fn command_entry(summary: &str, output: &str) -> CodeEntry {
    command(summary, CallState::Done, output)
}

/// A quoted mention is never the program that runs.
#[test]
fn a_quoted_mention_is_not_a_check() {
    let mut dice = Dice(11);
    let inside: Vec<&str> = SHELL
        .iter()
        .copied()
        .filter(|piece| !piece.contains(['\'', '\\']))
        .collect();
    for _ in 0..2000 {
        let words = dice.text(&inside, 12);
        let command = format!("echo '{words} cargo test'");
        assert_eq!(detect(&command), None, "{command:?}");
    }
}

/// The counts a runner printed are the counts read.
#[test]
fn cargo_counts_are_read_back() {
    let mut dice = Dice(13);
    for _ in 0..500 {
        let (passed, failed, ignored) = (dice.roll(5000), dice.roll(3), dice.roll(3));
        let output = format!(
            "test result: FAILED. {passed} passed; {failed} failed; {ignored} ignored; 0 measured; 0 filtered out; finished in 1.00s\n"
        );
        let read = reading(Test, &output).expect("read");
        if passed + failed > 0 {
            assert!(read.words.starts_with(&format!("{passed} passed")));
            assert_eq!(read.passed, Some(failed == 0));
        } else {
            assert_eq!(read.passed, None);
        }
        assert_eq!(read.words.contains("failed"), failed > 0, "{output}");
        assert_eq!(read.words.contains("skipped"), ignored > 0, "{output}");
    }
}
