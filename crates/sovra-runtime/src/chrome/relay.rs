//! Carries messages between Chrome and the Sovra that is open.
//!
//! Chrome only talks to a program it started itself, so it starts Sovra again
//! with a flag. That copy opens no window: it passes bytes to the private
//! socket and leaves when either side does.

use std::io::{Read, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::net::UnixStream;

use super::{bridge::runtime_dir, extension_id};

/// `caller` is the helper's address, which Chrome passes as the first argument.
pub fn run_chrome_relay(caller: &str) -> std::io::Result<()> {
    let ours = extension_id().map(|id| format!("chrome-extension://{id}/"));
    if ours.as_deref() != Some(caller) {
        return Err(refused("only Sovra's own helper may connect"));
    }
    let dir = runtime_dir();
    let info = std::fs::symlink_metadata(&dir)?;
    if !info.is_dir()
        || info.uid() != nix::unistd::Uid::current().as_raw()
        || info.permissions().mode() & 0o077 != 0
    {
        return Err(refused("the connection folder is not private"));
    }
    let socket = UnixStream::connect(dir.join("bridge.sock"))?;
    let mut to_sovra = socket.try_clone()?;
    std::thread::Builder::new()
        .name("chrome-to-sovra".to_owned())
        .spawn(move || {
            let _ = pass(&mut std::io::stdin().lock(), &mut to_sovra);
            // Chrome closed the window. Ends the other direction too.
            let _ = to_sovra.shutdown(std::net::Shutdown::Both);
        })?;
    pass(&mut &socket, &mut std::io::stdout().lock())
}

fn refused(reason: &str) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::PermissionDenied, reason)
}

/// Passes each piece on at once; a held-back reply would look like a slow page.
fn pass(from: &mut impl Read, to: &mut impl Write) -> std::io::Result<()> {
    let mut buffer = [0_u8; 16 * 1024];
    loop {
        let read = match from.read(&mut buffer) {
            Ok(0) => return Ok(()),
            Ok(read) => read,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        to.write_all(&buffer[..read])?;
        to.flush()?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_sovra_helper_is_connected() {
        let error = run_chrome_relay("chrome-extension://someoneelse/").expect_err("refused");
        assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
    }
}
