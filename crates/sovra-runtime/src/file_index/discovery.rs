//! One local, resumable worker per index. Regular scans never wait for analysis.
use super::{Event, FileIndex, IndexError, IndexEvent, Sender};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::task::JoinHandle;

/// How a background worker learns there may be something new to do.
pub(super) struct Wake {
    /// Notified by the scan actor when a folder's saved content may have changed.
    pub(super) content: Arc<tokio::sync::Notify>,
    pub(super) controls: super::SharedControls,
}

impl Wake {
    /// A scan is queued or running, so new content keeps arriving.
    fn scanning(&self) -> bool {
        !self
            .controls
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .cancellations
            .is_empty()
    }

    /// Returns when content changed, or after a while in case it was not announced.
    pub(super) async fn rest(&self) {
        let pause = if self.scanning() {
            WHILE_SCANNING
        } else {
            RESTING
        };
        tokio::select! {
            () = self.content.notified() => {}
            () = tokio::time::sleep(pause) => {}
        }
    }
}

/// While a scan runs, how often to pick up what it has saved so far.
const WHILE_SCANNING: Duration = Duration::from_secs(2);
/// With nothing announced, a slow look for work that depends only on the
/// time, such as a reading that has moved into a new day.
const RESTING: Duration = Duration::from_mins(1);

pub(super) fn start(
    store: Arc<dyn FileIndex>,
    events: Sender<Event>,
    handle: &tokio::runtime::Handle,
    wake: Wake,
) -> JoinHandle<()> {
    handle.spawn(async move {
        let mut revision = None;
        let mut published = Instant::now();
        let mut last_error = None;
        loop {
            let reader = store.clone();
            let publish = revision.is_none() || published.elapsed() >= Duration::from_millis(700);
            let result = tokio::task::spawn_blocking(move || {
                let Some(index) = reader.automatic() else {
                    return Ok((false, None));
                };
                let work = index.advance(&crate::user_zone())?;
                let overview = if publish || !work {
                    index.overview(revision)?
                } else {
                    None
                };
                Ok::<_, IndexError>((work, overview))
            })
            .await;
            let more = match result {
                Ok(Ok((more, overview))) => {
                    last_error = None;
                    if let Some(overview) = overview {
                        revision = Some(overview.revision);
                        published = Instant::now();
                        if events
                            .send(Event::FileIndex(IndexEvent::Discoveries(Ok(overview))))
                            .await
                            .is_err()
                        {
                            return;
                        }
                    }
                    more
                }
                failure => {
                    let error = match failure {
                        Ok(Err(error)) => error,
                        _ => IndexError("Local knowledge analysis was interrupted.".into()),
                    };
                    if last_error.as_ref() != Some(&error) {
                        last_error = Some(error.clone());
                        if events
                            .send(Event::FileIndex(IndexEvent::Discoveries(Err(error))))
                            .await
                            .is_err()
                        {
                            return;
                        }
                    }
                    revision = None;
                    false
                }
            };
            if more {
                tokio::time::sleep(Duration::from_millis(15)).await;
                continue;
            }
            // Nothing left to do: rest until the scan actor says content
            // changed, rather than asking the index every two seconds.
            wake.rest().await;
        }
    })
}
