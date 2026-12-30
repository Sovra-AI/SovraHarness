//! Serves the stand-in app of the tests on this computer until it is stopped, to try
//! connected apps in workflows by hand without a real account.
//!
//! `cargo run -p sovra-runtime --example stand_in_app -- 8791`, then add
//! `http://127.0.0.1:8791/mcp` under Connections. Its sign-in page has one button.

#[path = "../../../tests/support/stand_in_app.rs"]
#[allow(
    dead_code,
    clippy::unwrap_used,
    reason = "shared with the tests, which use more of it and fail loudly by design"
)]
mod stand_in_app;

use std::io::Write as _;
use std::time::Duration;

use stand_in_app::{Speaks, StandIn};

fn main() -> std::io::Result<()> {
    let given = |name: &str| {
        std::env::args()
            .skip_while(|argument| argument != name)
            .nth(1)
    };
    let port = std::env::args()
        .nth(1)
        .and_then(|argument| argument.parse().ok())
        .unwrap_or(8791);
    let speaks = if std::env::args().any(|argument| argument == "--newest") {
        Speaks::Newest
    } else {
        Speaks::WithSession
    };
    let app = StandIn::start_at(speaks, port);
    if !std::env::args().any(|argument| argument == "--no-page") {
        app.asks_before_letting_in();
    }
    if let Some(secs) = given("--access-lasts").and_then(|secs| secs.parse().ok()) {
        app.access_lasts(Duration::from_secs(secs));
    }
    let origin = app.address().trim_end_matches("/mcp").to_owned();
    let mut out = std::io::stdout();
    writeln!(out, "The stand-in app is at {}", app.address())?;
    writeln!(out, "What it was asked:     {origin}/switch/seen")?;
    writeln!(out, "Its switches, each a page to open:")?;
    for (switch, what) in [
        ("let-in", "presses Allow on the newest sign-in page"),
        ("change-tool", "the tool that looks describes itself anew"),
        ("change-tool-back", "and as before"),
        ("orders", "it answers with orders for Sovra"),
        ("say?words=…", "it answers with those words"),
        ("slow", "it does not answer"),
        ("go-on", "it answers, as before"),
        ("end-access", "access ends, and Sovra renews it"),
        ("end-sign-in", "the sign-in ends, and a person is needed"),
        ("away", "it hangs up on everyone"),
        ("back", "it answers again"),
    ] {
        writeln!(out, "  {origin}/switch/{switch:<17} {what}")?;
    }
    writeln!(out, "Stop it with Ctrl+C.")?;
    out.flush()?;
    loop {
        std::thread::park();
    }
}
