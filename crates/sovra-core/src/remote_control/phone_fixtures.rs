//! The examples the phone apps are built and tested against, made by the tests
//! from the code itself, so an example can never show what the code does not
//! send.
//!
//! A test compares its value with the file. With `SOVRA_WRITE_PHONE_FIXTURES`
//! set it writes the file instead, which is how one is made or brought up to
//! date.

use serde_json::Value;

use super::workflow_pages::with_keys_in_order;

/// Compares `made` with the example called `name`, or writes it.
pub(super) fn is_the_example(name: &str, made: &Value) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/remote_control/fixtures")
        .join(name);
    if std::env::var_os("SOVRA_WRITE_PHONE_FIXTURES").is_some() {
        // In one order in every build, so that only what changed is written.
        let mut text = serde_json::to_string_pretty(&with_keys_in_order(made)).unwrap();
        text.push('\n');
        std::fs::write(&path, text).unwrap();
        return;
    }
    let kept = std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{name}: {error}"));
    let kept: Value = serde_json::from_str(&kept).unwrap();
    assert_eq!(*made, kept, "{name} is not what the code makes any more");
}
