# Coding standards

Reviewers check every pull request against these rules. A PR that breaks one is sent back.

## Tests for bug fixes

1. **The test fails without the fix.** Write or adapt the test first and run it against the unfixed code. If it passes there, it does not test the bug.
2. **Show it in the PR.** The PR body contains the test output before the fix (red, with the failing assertion) and after it (green). For timing or hang bugs, also say how the bug was reproduced.
3. **Test behaviour, not constants.** `assert!(STEP < WATCHDOG)` proves nothing about the loop that uses `STEP`. Test the code path that the bug was in.
4. **Loops and waits go into functions.** A wait loop, retry loop or timeout in `main.rs` belongs in a small function that takes its clock, heartbeat and sleep as parameters (see `fokus_abwarten` in `desktop/src/main.rs`). The test drives it with simulated time and checks what it did, for example that the heartbeat came in time. Removing the line that matters must turn the test red.

## Safety rules

- Every key press is released, also on error paths. Modifiers never stay pressed. Keyboards are released on exit, panic and watchdog.
- Long waits and loops in the main loop set the heartbeat (watchdog 2 s) or run on another thread.
- No typed content in logs, `eprintln!` or error texts: no abbreviations, snippet text, clipboard content, window titles or key sequences. Event type, duration, counts and error kind are fine.
- No `unwrap`/`expect`/indexing on data from keys, windows, files, the server or the environment. Cut strings at UTF-8 boundaries.
- New visible texts go into `i18n.rs` in German and English. Commands, options and environment variables are English.
- Tests never grab a real keyboard and never register anything in the user's desktop session (tray, notifications, D-Bus names). Such tests are `#[ignore]` and run in CI in an isolated session.
- `cargo check`, `cargo clippy` and `cargo test` pass.
