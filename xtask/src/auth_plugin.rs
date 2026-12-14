//! Build-time staging of the independently versioned public sign-in plugin.

use std::{path::Path, process::Command};

pub(crate) fn stage(root: &Path, destination: &Path) -> anyhow::Result<()> {
    let python = if cfg!(windows) { "python" } else { "python3" };
    crate::run(
        Command::new(python)
            .arg(root.join("scripts/build-auth-plugin.py"))
            .arg(destination)
            .current_dir(root),
    )
}
