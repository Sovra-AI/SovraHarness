//! Preparation of new coding work stays tied to the chat that requested it.
//! A folder is resolved locally before the isolated research query can leave the machine.

use crate::code::readout::NOT_PASSED_ON;
use crate::code_preparation::{Preparation, context};
use crate::workspace::EarlierWords;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Locate(String),
    Prepare {
        parent: Option<String>,
        name: String,
        query: Option<String>,
    },
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub id: u64,
    pub action: Action,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Folders(Vec<String>),
    Ready { folder: String, notes: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    pub id: u64,
    pub result: Result<Outcome, String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Looking,
    Choose(Vec<String>),
    Preparing,
    Failed(String),
    Ready { folder: String, notes: String },
}

#[derive(Debug)]
pub struct Journey {
    pub chat: String,
    pub prompt: String,
    pub plan: Preparation,
    pub parent: Option<String>,
    pub step: Step,
    earlier: EarlierWords,
    id: u64,
}

impl Journey {
    pub fn new(chat: String, prompt: String, earlier: EarlierWords, plan: Preparation) -> Self {
        Self {
            chat,
            prompt,
            plan,
            parent: None,
            step: Step::Looking,
            earlier,
            id: 0,
        }
    }

    /// Each retry and each step gets a fresh id. Late answers cannot move
    /// another conversation, or a retried search, into Code.
    pub fn request(&mut self, id: u64) -> Request {
        self.id = id;
        let action = if self.parent.is_none()
            && let Some(wanted) = &self.plan.folder
        {
            self.step = Step::Looking;
            Action::Locate(wanted.clone())
        } else {
            self.step = Step::Preparing;
            Action::Prepare {
                parent: self.parent.clone(),
                name: self.plan.folder_name.clone(),
                query: self.plan.query.clone(),
            }
        };
        Request { id, action }
    }

    /// True only when the unique match should automatically advance to research.
    pub fn accept(&mut self, response: &Response) -> bool {
        if response.id != self.id || !matches!(self.step, Step::Looking | Step::Preparing) {
            return false;
        }
        self.step = match &response.result {
            Err(problem) => Step::Failed(problem.clone()),
            Ok(Outcome::Folders(folders)) if self.step == Step::Looking => {
                if let [only] = folders.as_slice() {
                    self.parent = Some(only.clone());
                    self.step = Step::Preparing;
                    return true;
                }
                Step::Choose(folders.clone())
            }
            Ok(Outcome::Ready { folder, notes }) if self.step == Step::Preparing => Step::Ready {
                folder: folder.clone(),
                notes: notes.clone(),
            },
            Ok(_) => return false,
        };
        false
    }

    pub fn review(&self) -> Option<(String, String)> {
        let Step::Ready { folder, notes } = &self.step else {
            return None;
        };
        // The person reads it with the request, and the helper knows that something is missing.
        let missing = self.earlier.left_out.then_some(NOT_PASSED_ON);
        let earlier = (self.earlier.messages.iter().map(String::as_str))
            .chain(missing)
            .collect::<Vec<_>>();
        Some((folder.clone(), context(&self.prompt, &earlier, notes)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn journey() -> Journey {
        Journey::new(
            "one".into(),
            "Build a page".into(),
            EarlierWords {
                messages: vec!["Use large type".into()],
                left_out: false,
            },
            Preparation {
                folder: Some("my site".into()),
                query: Some("React setup".into()),
                folder_name: "page".into(),
            },
        )
    }

    #[test]
    fn research_waits_for_a_unique_match_and_late_answers_do_not_win() {
        let mut prep = journey();
        assert_eq!(prep.request(5).action, Action::Locate("my site".into()));
        let folders = |id, paths| Response {
            id,
            result: Ok(Outcome::Folders(paths)),
        };
        assert!(!prep.accept(&folders(5, vec!["/a".into(), "/b".into()])));
        assert!(matches!(prep.step, Step::Choose(_)));
        assert!(prep.review().is_none());
        prep.request(6);
        assert!(!prep.accept(&folders(5, vec!["/stale".into()])));
        assert!(prep.accept(&folders(6, vec!["/right".into()])));
        assert_eq!(
            prep.request(7).action,
            Action::Prepare {
                parent: Some("/right".into()),
                name: "page".into(),
                query: Some("React setup".into())
            }
        );
        assert!(prep.review().is_none());
        prep.accept(&Response {
            id: 7,
            result: Ok(Outcome::Ready {
                folder: "/right/page".into(),
                notes: "Current guide".into(),
            }),
        });
        let (path, context) = prep.review().unwrap();
        assert_eq!(path, "/right/page");
        for part in ["Build a page", "Use large type", "Current guide"] {
            assert!(context.contains(part));
        }
    }
}
