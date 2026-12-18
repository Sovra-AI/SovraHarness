//! The person's local date, time and time zone, told to the model on every call.
//!
//! Without it a model guesses the date from its training, or from UTC stamps
//! it sees, and "tomorrow at 9" or "what day is it" comes out wrong for anyone
//! whose evening is already tomorrow in UTC.

use crate::{AdkHarness, Error};
use adk_core::{Content, Llm, LlmRequest, LlmResponseStream};
use sovra_core::{LocalZone, Timestamp};
use std::sync::Arc;

/// This computer's time zone, found by name. UTC, marked as not found, when the
/// system will not say, so the model is told the zone is a stand-in.
pub(crate) fn system_zone() -> LocalZone {
    jiff::tz::TimeZone::try_system().map_or_else(
        |error| {
            tracing::debug!(%error, "time zone not found; telling the AI times in UTC");
            LocalZone::unknown(0)
        },
        LocalZone::new,
    )
}

/// Wall-clock now, in milliseconds since 1970 UTC.
pub(crate) fn now() -> Timestamp {
    Timestamp(jiff::Timestamp::now().as_millisecond())
}

/// Puts one line of standing context ahead of every model call.
struct LeadingLine {
    inner: Arc<dyn Llm>,
    line: String,
}

#[async_trait::async_trait]
impl Llm for LeadingLine {
    fn name(&self) -> &str {
        self.inner.name()
    }
    fn schema_adapter(&self) -> &dyn adk_core::SchemaAdapter {
        self.inner.schema_adapter()
    }
    fn uses_interactions_api(&self) -> bool {
        self.inner.uses_interactions_api()
    }
    async fn generate_content(
        &self,
        mut request: LlmRequest,
        stream: bool,
    ) -> adk_core::Result<LlmResponseStream> {
        crate::admission::mark_required(&mut request, 0)?;
        request
            .contents
            .insert(0, Content::new("system").with_text(self.line.clone()));
        self.inner.generate_content(request, stream).await
    }
}

impl AdkHarness {
    /// Every model call this turn (the main helper, its delegates and team
    /// members) is told the person's local date, time and zone as of `now`.
    pub fn with_local_time(&self, zone: &LocalZone, now: Timestamp) -> Result<Self, Error> {
        let mut base = self.clone();
        base.keep_plain_model();
        base.llm = Arc::new(LeadingLine {
            inner: self.llm.clone(),
            line: zone.now_for_ai(now),
        });
        base.rebuild(self.base_instruction.clone(), self.base_tools.clone())
    }

    /// Tells every model call this turn which project the chat is in and what
    /// the person wrote about it. `None` leaves the turn unchanged.
    pub fn with_project(&self, guidance: Option<String>) -> Result<Self, Error> {
        let Some(line) = guidance else {
            return Ok(self.clone());
        };
        let mut base = self.clone();
        base.keep_plain_model();
        base.llm = Arc::new(LeadingLine {
            inner: self.llm.clone(),
            line,
        });
        base.rebuild(self.base_instruction.clone(), self.base_tools.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use adk_core::LlmResponse;
    use sovra_core::AgentConfig;
    use std::sync::Mutex;

    struct Model(Mutex<Vec<LlmRequest>>);
    #[async_trait::async_trait]
    impl Llm for Model {
        fn name(&self) -> &'static str {
            "local-time-test"
        }
        async fn generate_content(
            &self,
            request: LlmRequest,
            _stream: bool,
        ) -> adk_core::Result<LlmResponseStream> {
            self.0.lock().unwrap().push(request);
            Ok(Box::pin(futures::stream::once(async {
                Ok(LlmResponse::new(Content::new("model").with_text("Monday")))
            })))
        }
    }

    /// Late Monday evening in New York is already Tuesday in UTC; the model is
    /// told Monday, the person's own day.
    #[tokio::test]
    async fn the_model_is_told_the_persons_own_date_and_time() {
        let model = Arc::new(Model(Mutex::new(Vec::new())));
        let base =
            AdkHarness::with_llm_and_tools(&AgentConfig::default(), model.clone(), vec![]).unwrap();
        let new_york = LocalZone::new(jiff::tz::TimeZone::posix("EST5EDT,M3.2.0,M11.1.0").unwrap());
        // 2026-12-08 02:30 UTC.
        let at = Timestamp(1_796_697_000_000);
        let harness = base.with_local_time(&new_york, at).unwrap();
        let (events, _received) = async_channel::unbounded();
        harness.run_prompt("chat", "What day is it?", &events).await;
        let requests = model.0.lock().unwrap();
        let text = serde_json::to_string(&requests[0]).unwrap();
        assert!(text.contains("2026-12-07 (Monday) 21:30"), "{text}");
        assert!(text.contains("UTC-5"), "{text}");
    }
}
