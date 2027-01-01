//! Request-scoped review of saved file relationships and their original evidence.

use super::{
    IndexCommand, IndexError,
    graph::{GraphEvidence, GraphPage, GraphQuery},
};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KnowledgeBrowserState {
    pub query: GraphQuery,
    pub page: Option<GraphPage>,
    pub loading: bool,
    pub error: Option<String>,
    pub evidence: Option<GraphEvidence>,
    pub evidence_id: Option<u64>,
    pub reading: bool,
    pub evidence_error: Option<String>,
    request_id: u64,
    /// The question that has no answer yet. Only one is asked at a time: what
    /// is asked while the runtime is busy is refused, and while a person types
    /// that would be their newest words.
    on_its_way: Option<u64>,
    evidence_request: u64,
}

impl KnowledgeBrowserState {
    /// Takes in what is asked now. Gives the command when it can be asked at
    /// once; otherwise [`Self::next_question`] gives it after the answer that
    /// is on its way.
    #[must_use]
    pub fn browse(&mut self, query: GraphQuery) -> Option<IndexCommand> {
        self.request_id = self.request_id.saturating_add(1);
        self.query = query;
        self.page = None;
        self.loading = true;
        self.error = None;
        self.close_evidence();
        self.next_question()
    }

    /// The newest question, when it waited and nothing is on its way any more.
    #[must_use]
    pub fn next_question(&mut self) -> Option<IndexCommand> {
        if !self.loading || self.on_its_way.is_some() {
            return None;
        }
        self.on_its_way = Some(self.request_id);
        Some(IndexCommand::BrowseKnowledge {
            request_id: self.request_id,
            query: self.query.clone(),
        })
    }

    pub fn read_evidence(&mut self, id: u64) -> Option<IndexCommand> {
        if !self
            .page
            .as_ref()
            .is_some_and(|p| p.sources.iter().any(|s| s.id == id))
        {
            return None;
        }
        self.close_evidence();
        self.evidence_id = Some(id);
        self.reading = true;
        Some(IndexCommand::KnowledgeEvidence {
            request_id: self.evidence_request,
            id,
        })
    }

    pub fn close_evidence(&mut self) {
        self.evidence_request = self.evidence_request.saturating_add(1);
        self.evidence = None;
        self.evidence_id = None;
        self.reading = false;
        self.evidence_error = None;
    }

    pub fn invalidate(&mut self) {
        self.request_id = self.request_id.saturating_add(1);
        self.page = None;
        self.loading = false;
        self.error =
            Some("Folder access or included files changed. Reload saved relationships.".into());
        self.close_evidence();
    }

    pub(super) fn finish(&mut self, id: u64, result: &Result<GraphPage, IndexError>) {
        if self.on_its_way == Some(id) {
            self.on_its_way = None;
        }
        if id != self.request_id || !self.loading {
            return;
        }
        self.loading = false;
        match result {
            Ok(page) => self.page = Some(page.clone()),
            Err(error) => self.error = Some(error.to_string()),
        }
    }

    pub(super) fn finish_evidence(
        &mut self,
        id: u64,
        result: &Result<Box<GraphEvidence>, IndexError>,
    ) {
        if id != self.evidence_request || !self.reading {
            return;
        }
        self.reading = false;
        match result {
            Ok(evidence) if Some(evidence.source.id) == self.evidence_id => {
                self.evidence = Some(evidence.as_ref().clone());
            }
            Ok(_) => {
                self.evidence_error =
                    Some("The saved text did not match this reference. Try again.".into());
            }
            Err(error) => self.evidence_error = Some(error.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::file_index::{
        IndexPassage, PassageRef,
        graph::{GraphCursor, GraphSource},
    };

    #[test]
    fn evidence_retry_close_and_revocation_reject_old_or_mismatched_text() {
        let source = GraphSource {
            id: 7,
            reference: PassageRef {
                root_id: "r".into(),
                file_id: "f".into(),
                version_id: "v".into(),
                ordinal: 0,
            },
            path: "brief.txt".into(),
            start_line: 1,
            end_line: 1,
            current: true,
        };
        let evidence = GraphEvidence {
            passage: IndexPassage {
                reference: source.reference.clone(),
                path: source.path.clone(),
                text: "Original passage".into(),
                start_line: 1,
                end_line: 1,
                mime_type: "text/plain".into(),
                note: None,
                observed_at: 1,
                modified_at: None,
            },
            source: source.clone(),
        };
        let mut state = KnowledgeBrowserState {
            page: Some(GraphPage {
                entities: vec![],
                relations: vec![],
                sources: vec![source],
                truncated: false,
                next: None,
            }),
            ..Default::default()
        };
        let IndexCommand::KnowledgeEvidence { request_id, .. } = state.read_evidence(7).unwrap()
        else {
            panic!()
        };
        let mut wrong = evidence.clone();
        wrong.source.id = 8;
        state.finish_evidence(request_id, &Ok(Box::new(wrong)));
        assert!(state.evidence.is_none());
        assert!(state.evidence_error.is_some());
        let IndexCommand::KnowledgeEvidence {
            request_id: retry, ..
        } = state.read_evidence(7).unwrap()
        else {
            panic!()
        };
        state.finish_evidence(request_id, &Ok(Box::new(evidence.clone())));
        assert!(state.reading);
        state.finish_evidence(retry, &Ok(Box::new(evidence.clone())));
        assert_eq!(state.evidence, Some(evidence.clone()));
        let IndexCommand::KnowledgeEvidence {
            request_id: late, ..
        } = state.read_evidence(7).unwrap()
        else {
            panic!()
        };
        state.close_evidence();
        state.finish_evidence(late, &Ok(Box::new(evidence.clone())));
        assert!(state.evidence.is_none());
        let IndexCommand::KnowledgeEvidence {
            request_id: revoked,
            ..
        } = state.read_evidence(7).unwrap()
        else {
            panic!()
        };
        state.invalidate();
        state.finish_evidence(revoked, &Ok(Box::new(evidence)));
        assert!(state.evidence.is_none());
        assert!(state.page.is_none());
    }

    #[test]
    fn cursor_validation_rejects_ambiguous_multihop_paging_and_invalid_boundaries() {
        let mut query = GraphQuery {
            before: Some(GraphCursor {
                recorded_at: 1,
                id: "r".into(),
            }),
            ..Default::default()
        };
        assert!(query.validate().is_ok());
        query.hops = 2;
        assert!(query.validate().is_err());
        query.hops = 1;
        query.before.as_mut().unwrap().recorded_at = u64::MAX;
        assert!(query.validate().is_err());
        query.before.as_mut().unwrap().recorded_at = 1;
        query.before.as_mut().unwrap().id.clear();
        assert!(query.validate().is_err());
    }
    #[test]
    fn late_results_and_access_changes_cannot_restore_a_previous_page() {
        let mut state = KnowledgeBrowserState::default();
        let Some(IndexCommand::BrowseKnowledge { request_id, .. }) =
            state.browse(GraphQuery::default())
        else {
            panic!()
        };
        let page = GraphPage {
            entities: vec![],
            relations: vec![],
            sources: vec![],
            truncated: false,
            next: None,
        };
        state.invalidate();
        state.finish(request_id, &Ok(page.clone()));
        assert!(state.page.is_none());
        assert!(state.error.is_some());
        let Some(IndexCommand::BrowseKnowledge {
            request_id: next, ..
        }) = state.browse(GraphQuery::default())
        else {
            panic!()
        };
        state.finish(request_id, &Err(IndexError("late failure".into())));
        assert!(state.loading);
        state.finish(next, &Ok(page.clone()));
        assert_eq!(state.page, Some(page));
        assert!(!state.loading);
        assert!(state.read_evidence(999).is_none());
    }

    #[test]
    fn one_question_at_a_time_and_the_newest_words_come_next() {
        let words = |text: &str| GraphQuery {
            text: Some(text.into()),
            ..Default::default()
        };
        let asked = |command: Option<IndexCommand>| match command {
            Some(IndexCommand::BrowseKnowledge { request_id, query }) => {
                (request_id, query.text.unwrap_or_default())
            }
            other => panic!("{other:?}"),
        };
        let page = GraphPage {
            entities: vec![],
            relations: vec![],
            sources: vec![],
            truncated: false,
            next: None,
        };
        let mut state = KnowledgeBrowserState::default();
        assert!(state.next_question().is_none(), "nothing was asked");
        let (first, text) = asked(state.browse(words("g")));
        assert_eq!(text, "g");
        for newer in ["ga", "gar", "gard", "garden", "garden p"] {
            assert!(state.browse(words(newer)).is_none(), "{newer} waits");
            assert!(state.next_question().is_none());
        }
        state.finish(first, &Ok(page.clone()));
        assert!(
            state.page.is_none() && state.loading,
            "not what is asked now"
        );
        let (newest, text) = asked(state.next_question());
        assert_eq!(text, "garden p", "nothing in between is asked");
        assert!(state.next_question().is_none(), "asked once");
        state.finish(newest, &Err(IndexError("busy".into())));
        assert_eq!(state.error.as_deref(), Some("busy"));
        assert!(state.next_question().is_none(), "it has its answer");

        // Folders that changed take the question back, not the one on its way.
        let (late, _) = asked(state.browse(words("garden")));
        state.invalidate();
        assert!(state.next_question().is_none());
        assert!(state.browse(words("garden")).is_none());
        state.finish(late, &Ok(page.clone()));
        let (again, _) = asked(state.next_question());
        state.finish(again, &Ok(page.clone()));
        assert_eq!(state.page, Some(page));
    }
}
