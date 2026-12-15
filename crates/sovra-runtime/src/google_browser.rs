//! Opens the current Google authorization page in the system browser.
use std::time::Duration;

pub(crate) fn open(
    url: String,
    task: &mut Option<tokio::task::JoinHandle<()>>,
    handle: &tokio::runtime::Handle,
) {
    if task.as_ref().is_some_and(|task| !task.is_finished()) {
        return;
    }
    *task = Some(handle.spawn(async move {
        // A packaged app may have different launch settings from the desktop.
        // The portal opens the link using the host session and its default browser.
        #[cfg(target_os = "linux")]
        if let Ok(uri) = ashpd::Uri::parse(&url) {
            let request = ashpd::desktop::open_uri::OpenFileRequest::default()
                .send_uri(&uri)
                .await;
            match request.and_then(|request| request.response()) {
                Ok(()) | Err(ashpd::Error::Response(ashpd::desktop::ResponseError::Cancelled)) => {
                    return;
                }
                Err(_) => {}
            }
        }
        if !matches!(
            tokio::task::spawn_blocking(move || open::that_detached_with_timeout(
                url,
                Duration::from_secs(1)
            ))
            .await,
            Ok(Ok(()))
        ) {
            tracing::warn!("desktop could not open the Google sign-in page");
        }
    }));
}
