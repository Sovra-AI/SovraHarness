//! Owned goal reviews and continuations. The actor serialises durable transitions;
//! a model review always carries the exact revision it observed.

use std::collections::HashMap;
use std::time::Duration;

use async_channel::Sender;
use sovra_core::code::CodeEvent;
use sovra_core::code::goal::{self, GoalDecision, GoalInput, GoalState, GoalStatus, GoalVerdict};

use super::{Actor, store::Book};

const REVIEW_DEADLINE: Duration = Duration::from_mins(2);
const WAIT_LIMIT: Duration = Duration::from_mins(30);

pub(super) struct Reviewed {
    generation: u64,
    session: String,
    expected: GoalState,
    used_tools: bool,
    background: Vec<String>,
    result: Result<GoalVerdict, String>,
}

struct Review {
    generation: u64,
    expected: GoalState,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Review {
    fn drop(&mut self) {
        self.task.abort();
    }
}

struct Pending {
    expected: GoalState,
    prompt: String,
    shown: String,
}

struct Waiting {
    expected: GoalState,
    background: Vec<String>,
    since: tokio::time::Instant,
}

pub(super) struct Work {
    serial: u64,
    reviews: HashMap<String, Review>,
    pending: HashMap<String, Pending>,
    waiting: HashMap<String, Waiting>,
    completed: Sender<Reviewed>,
}

impl Work {
    pub(super) fn new(completed: Sender<Reviewed>) -> Self {
        Self {
            serial: 0,
            reviews: HashMap::new(),
            pending: HashMap::new(),
            waiting: HashMap::new(),
            completed,
        }
    }

    pub(super) fn waiting(&self) -> bool {
        !self.waiting.is_empty()
    }

    pub(super) async fn cancel_review(&mut self, session: &str) {
        self.waiting.remove(session);
        if let Some(mut review) = self.reviews.remove(session) {
            review.task.abort();
            // Do not let a late compaction race the next worker's conversation.
            let _ = (&mut review.task).await;
        }
    }

    pub(super) fn stop_all(&mut self) {
        self.reviews.clear();
        self.pending.clear();
        self.waiting.clear();
    }
}

impl Actor {
    /// A failed save never leaves an automatic loop running on uncommitted state.
    async fn save_goal_book(&mut self, session: &str, next: Book) -> Result<(), String> {
        if let Err(message) = self.save(next).await {
            self.goals.cancel_review(session).await;
            self.goals.pending.remove(session);
            if let Some(previous) = self.book.goals.get(session)
                && previous.status == GoalStatus::Active
            {
                let paused = previous.pause(&format!(
                    "Paused in this run because the goal could not be saved: {message}"
                ));
                self.book.goals.insert(session.to_owned(), paused);
                self.emit_goal(session).await;
            }
            return Err(message);
        }
        self.emit_goal(session).await;
        Ok(())
    }

    pub(super) async fn emit_goal(&self, session: &str) {
        self.emit(CodeEvent::GoalChanged {
            session_id: session.to_owned(),
            goal: self.book.goals.get(session).cloned(),
        })
        .await;
    }

    pub(super) async fn persist_goal(
        &mut self,
        session: &str,
        goal: GoalState,
    ) -> Result<(), String> {
        let mut next = self.book.clone();
        next.goals.insert(session.to_owned(), goal);
        self.save_goal_book(session, next).await
    }

    pub(super) async fn pause_goal(&mut self, session: &str, reason: &str) -> Result<(), String> {
        self.goals.cancel_review(session).await;
        self.goals.pending.remove(session);
        if let Some(goal) = self.book.goals.get(session)
            && goal.status == GoalStatus::Active
        {
            self.persist_goal(session, goal.pause(reason)).await?;
        }
        Ok(())
    }

    pub(super) async fn goal_command(
        &mut self,
        session: String,
        input: String,
    ) -> Result<(), String> {
        let index = self.index(&session)?;
        if self.book.sessions[index].archived {
            return Err("Open this project before changing its goal.".into());
        }
        let command = goal::parse_input(&input)?;
        let current = self.book.goals.get(&session).cloned();
        let mut pending = None;
        match command {
            GoalInput::Show => {
                let text = current.as_ref().map_or_else(
                    || goal::USAGE.to_owned(),
                    |goal| {
                        let status = match goal.status {
                            GoalStatus::Active => "Goal active",
                            GoalStatus::Paused => "Goal paused",
                            GoalStatus::Complete => "Goal met",
                        };
                        format!(
                            "{status}: {}\n{}\n{}",
                            goal.objective,
                            goal.reason.as_deref().unwrap_or(""),
                            goal::USAGE
                        )
                    },
                );
                self.emit(CodeEvent::Notice {
                    session_id: session.clone(),
                    text,
                })
                .await;
            }
            GoalInput::Set(words)
                if goal::new_objective(current.as_ref()) == goal::NewObjective::Choose =>
            {
                // Asked on the desktop before it comes here; from anywhere that
                // cannot ask, the words join the goal it has, and it says so.
                let current = current.ok_or("No goal to add to.")?;
                pending = self.add_to_goal(&session, &current, &words).await?;
            }
            GoalInput::Set(objective) => {
                self.goals.cancel_review(&session).await;
                self.goals.pending.remove(&session);
                let mut next = self.book.clone();
                next.goal_serial = next
                    .goal_serial
                    .checked_add(1)
                    .ok_or("The coding goal identifier limit was reached.")?;
                let goal = GoalState::new(next.goal_serial, objective)?;
                next.goals.insert(session.clone(), goal.clone());
                let title = sovra_core::code::title::is_untitled(
                    &next.sessions[index].title,
                    &next.sessions[index].folder,
                )
                .then(|| sovra_core::code::title::clean_title(&goal.objective))
                .flatten();
                if let Some(title) = &title {
                    next.sessions[index].title.clone_from(title);
                }
                self.save_goal_book(&session, next).await?;
                if let Some(title) = title {
                    self.emit(CodeEvent::Renamed {
                        session_id: session.clone(),
                        title,
                    })
                    .await;
                }
                pending = Some(Pending {
                    prompt: goal::kickoff(&goal.objective),
                    shown: format!("Goal: {}", goal.objective),
                    expected: goal,
                });
            }
            GoalInput::Pause => {
                if !current
                    .as_ref()
                    .is_some_and(|goal| goal.status == GoalStatus::Active)
                {
                    return Err("No active goal to pause.".into());
                }
                self.pause_goal(&session, "Paused by the user").await?;
            }
            GoalInput::Resume => {
                let current = current
                    .ok_or("No saved goal to continue. Use /goal <objective> to set one.")?;
                match current.status {
                    GoalStatus::Active => {
                        // A duplicate continuation must not cancel a review, replace
                        // queued work, or reset the current goal's safety limits.
                        self.emit(CodeEvent::Notice {
                            session_id: session.clone(),
                            text: "The current goal is already active. Sovra will keep working toward it.".into(),
                        })
                        .await;
                    }
                    GoalStatus::Paused => {
                        let resumed = current.resume()?;
                        self.goals.cancel_review(&session).await;
                        self.persist_goal(&session, resumed.clone()).await?;
                        pending = Some(Pending {
                            prompt: goal::continuation(
                                &resumed.objective,
                                "The user resumed this goal.",
                            ),
                            shown: String::new(),
                            expected: resumed,
                        });
                    }
                    GoalStatus::Complete => {
                        return Err(
                            "This goal is already met. Use /goal <objective> to start another."
                                .into(),
                        );
                    }
                }
            }
            GoalInput::Clear => {
                if current.is_none() {
                    return Err("No goal is set.".into());
                }
                self.goals.cancel_review(&session).await;
                self.goals.pending.remove(&session);
                let mut next = self.book.clone();
                next.goals.remove(&session);
                self.save_goal_book(&session, next).await?;
            }
        }
        self.emit(CodeEvent::GoalAccepted {
            session_id: session.clone(),
            input,
        })
        .await;
        if let Some(pending) = pending {
            self.goals.pending.insert(session.clone(), pending);
            self.start_pending_goal(&session).await?;
        }
        Ok(())
    }

    /// The person's further words become one more point of the goal. A review of
    /// the shorter goal is dropped. A helper at work reads the words at its next
    /// step and the goal is reviewed as a whole when its turn ends; one that is not
    /// working is sent on with them now.
    async fn add_to_goal(
        &mut self,
        session: &str,
        current: &GoalState,
        words: &str,
    ) -> Result<Option<Pending>, String> {
        let added = current.add(words)?;
        let busy = self.busy(session);
        // Nothing changes unless the words can reach a helper at work: a goal saved
        // longer for words it never read would get them a second time on a retry.
        if busy {
            self.room_to_wait(session)?;
        }
        self.goals.cancel_review(session).await;
        self.goals.pending.remove(session);
        self.persist_goal(session, added.clone()).await?;
        self.emit(CodeEvent::Notice {
            session_id: session.to_owned(),
            text: goal::added_notice(words),
        })
        .await;
        if busy {
            self.enqueue(
                session,
                &goal::added_feedback(words),
                sovra_core::code::inbox::Delivery::Steer,
            )
            .await?;
            return Ok(None);
        }
        Ok(Some(Pending {
            prompt: goal::continuation(&added.objective, &goal::added_feedback(words)),
            shown: format!("Added to the goal: {}", words.trim()),
            expected: added,
        }))
    }

    /// Starts `objective` as the goal of a new agent beside `session`, with the
    /// same helper, mode, own-copy choice and overall goal. `session` keeps its own.
    pub(super) async fn separate_goal(
        &mut self,
        session: &str,
        objective: &str,
    ) -> Result<(), String> {
        self.own_helper_only(session, "Goals work")?;
        let objective = match goal::parse_input(objective)? {
            GoalInput::Set(objective) => objective,
            GoalInput::Show | GoalInput::Pause | GoalInput::Resume | GoalInput::Clear => {
                return Err("Say what the separate goal should be.".into());
            }
        };
        let from = self.book.sessions[self.index(session)?].clone();
        let start = goal::separate_start(&from, &objective);
        if let Err(message) = self.start_agent(start, Some(goal::Alike::of(&from))).await {
            self.emit(CodeEvent::AgentNotStarted {
                title: sovra_core::code::board::title_for(&objective),
                message,
            })
            .await;
        }
        Ok(())
    }

    /// A replacement or resumed goal waits for the current worker turn to finish.
    async fn start_pending_goal(&mut self, session: &str) -> Result<bool, String> {
        if self
            .live
            .get(session)
            .is_some_and(|live| live.run.is_some())
        {
            return Ok(false);
        }
        let Some(pending) = self.goals.pending.remove(session) else {
            return Ok(false);
        };
        if self.book.goals.get(session) != Some(&pending.expected)
            || pending.expected.status != GoalStatus::Active
        {
            return Ok(false);
        }
        // The rest of it is Sovra's and the reviewer's: only the goal is the person's.
        let typed = pending.expected.objective;
        if let Err(message) = self
            .send_shown(
                session.to_owned(),
                pending.prompt,
                Some(pending.shown),
                typed,
            )
            .await
        {
            self.pause_goal(session, &format!("Could not start the goal: {message}"))
                .await?;
            return Err(message);
        }
        Ok(true)
    }

    pub(super) async fn goal_after_turn(
        &mut self,
        session: &str,
        error: Option<&str>,
    ) -> Result<(), String> {
        if let Some(error) = error {
            return self
                .pause_goal(session, &format!("The coding turn failed: {error}"))
                .await;
        }
        if self.start_pending_goal(session).await? {
            return Ok(());
        }
        self.review_goal(session).await
    }

    async fn review_goal(&mut self, session: &str) -> Result<(), String> {
        self.start_goal_review(session, false).await
    }

    pub(super) async fn compact_goal(&mut self, session: &str) -> Result<(), String> {
        self.goals.cancel_review(session).await;
        self.start_goal_review(session, true).await
    }

    async fn start_goal_review(
        &mut self,
        session: &str,
        compact_first: bool,
    ) -> Result<(), String> {
        let Some(goal) = self
            .book
            .goals
            .get(session)
            .filter(|goal| goal.status == GoalStatus::Active)
            .cloned()
        else {
            return Ok(());
        };
        if self.goals.reviews.contains_key(session)
            || self
                .live
                .get(session)
                .is_some_and(|live| live.run.is_some())
        {
            return Ok(());
        }
        if goal.rounds >= goal.max_rounds {
            return self
                .pause_goal(
                    session,
                    &format!(
                        "Reached the limit of {} continuation rounds. Resume to keep working.",
                        goal.max_rounds
                    ),
                )
                .await;
        }
        let Some(live) = self.live.get(session) else {
            return self
                .pause_goal(
                    session,
                    "The coding session is unavailable. Resume the goal to try again.",
                )
                .await;
        };
        let Some((_, _, helper)) = &live.helper else {
            return self
                .pause_goal(
                    session,
                    "No coding model is available. Choose a model, then resume the goal.",
                )
                .await;
        };
        let helper = helper.clone();
        let Some(generation) = self.goals.serial.checked_add(1) else {
            return self
                .pause_goal(
                    session,
                    "The review identifier limit was reached. Restart Sovra before resuming.",
                )
                .await;
        };
        self.goals.serial = generation;
        let used_tools = helper.goal_used_tools();
        let background = live.shared.goal_background();
        let completed = live.shared.goal_notices();
        let done = self.goals.completed.clone();
        let id = session.to_owned();
        let expected = goal.clone();
        let task = self.spawner.spawn(async move {
            let review = async {
                if compact_first {
                    helper.compact().await?;
                }
                helper
                    .review_goal(&expected.objective, &background, &completed)
                    .await
            };
            let result = tokio::time::timeout(REVIEW_DEADLINE, review)
                .await
                .unwrap_or_else(|_| {
                    Err("The goal review took too long. Resume to try again.".into())
                });
            let _ = done
                .send(Reviewed {
                    generation,
                    session: id,
                    expected,
                    used_tools,
                    background,
                    result,
                })
                .await;
        });
        self.goals.reviews.insert(
            session.to_owned(),
            Review {
                generation,
                expected: goal,
                task,
            },
        );
        Ok(())
    }

    pub(super) async fn goal_reviewed(&mut self, reviewed: Reviewed) -> Result<(), String> {
        let session = &reviewed.session;
        if !self.goals.reviews.get(session).is_some_and(|review| {
            review.generation == reviewed.generation && review.expected == reviewed.expected
        }) {
            return Ok(());
        }
        self.goals.reviews.remove(session);
        if self.book.goals.get(session) != Some(&reviewed.expected)
            || reviewed.expected.status != GoalStatus::Active
        {
            return Ok(());
        }
        if let Some((_, _, helper)) = self.live.get(session).and_then(|live| live.helper.as_ref())
            && helper.take_compacted_notice()
        {
            self.emit(CodeEvent::Notice {
                session_id: session.clone(),
                text: sovra_core::code::compaction::COMPACTED_NOTICE.into(),
            })
            .await;
        }
        let verdict = match reviewed.result {
            Ok(verdict) => verdict,
            Err(error) => return self.pause_goal(session, &error).await,
        };
        match reviewed.expected.after_review(verdict, reviewed.used_tools) {
            GoalDecision::Settle(next) => self.persist_goal(session, next).await?,
            GoalDecision::Continue { goal, prompt } => {
                self.persist_goal(session, goal.clone()).await?;
                self.goals.pending.insert(
                    session.clone(),
                    Pending {
                        expected: goal,
                        prompt,
                        shown: String::new(),
                    },
                );
                self.start_pending_goal(session).await?;
            }
            GoalDecision::Wait => {
                self.goals.waiting.insert(
                    session.clone(),
                    Waiting {
                        expected: reviewed.expected,
                        background: reviewed.background,
                        since: tokio::time::Instant::now(),
                    },
                );
            }
        }
        Ok(())
    }

    /// Only actual owned process completion wakes a waiting review. A forgotten or
    /// hung command cannot leave a goal labelled active indefinitely.
    pub(super) async fn goal_tick(&mut self) -> Result<(), String> {
        let sessions = self.goals.waiting.keys().cloned().collect::<Vec<_>>();
        for session in sessions {
            let Some(waiting) = self.goals.waiting.get(&session) else {
                continue;
            };
            if self.book.goals.get(&session) != Some(&waiting.expected) {
                self.goals.waiting.remove(&session);
                continue;
            }
            let running = self
                .live
                .get(&session)
                .map(|live| live.shared.goal_background())
                .unwrap_or_default();
            if running != waiting.background {
                self.goals.waiting.remove(&session);
                self.review_goal(&session).await?;
            } else if waiting.since.elapsed() >= WAIT_LIMIT {
                self.pause_goal(&session, "No background work finished for 30 minutes while the goal waited. Resume when it is ready.").await?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::{CodeConfig, CodeServices};
    use super::*;
    use sovra_core::code::{CodeSessionSummary, PermissionMode};
    use std::sync::{Arc, atomic::AtomicU64};

    async fn actor(directory: &std::path::Path) -> Actor {
        let mut actor = Actor {
            terminal: super::super::terminal_agents::Monitor::new(None).0,
            spawner: tokio::runtime::Handle::current(),
            config: Some(CodeConfig {
                directory: directory.join("book"),
                files: Some(Arc::new(super::super::turn::tests::Memory::default())),
                global_instructions: vec![],
                global_commands: None,
                global_config: None,
                projects: None,
                skill_files: None,
                home: None,
                skill_library: None,
                agent_files: None,
                variables: Arc::default(),
            }),
            services: CodeServices::default(),
            knowledge_server: None,
            installing: std::collections::HashSet::new(),
            sign_ins: crate::code::sign_ins::SignIns::default(),
            installed: async_channel::unbounded().0,
            store: None,
            approvals: None,
            projects: None,
            book: Book::default(),
            worked_save: None,
            records: tokio::runtime::Handle::current().spawn(async {}),
            events: async_channel::unbounded().0.into(),
            talk_budget: sovra_core::code::agent_talk::Budget::default(),
            briefed: super::super::neighbours::Briefed::default(),
            joined_told: std::collections::HashSet::new(),
            copies_looked_at: false,
            unsent: super::super::unsent::Unsent::default(),
            live: HashMap::new(),
            slash: HashMap::new(),
            integrating: None,
            git: HashMap::new(),
            browse: HashMap::new(),
            slash_runs: HashMap::new(),
            next_request: HashMap::new(),
            carrying: std::collections::HashSet::new(),
            redo: HashMap::new(),
            attached: HashMap::new(),
            consoles: HashMap::new(),
            terminal_runs: HashMap::new(),
            pages: super::super::live_output::Keeper::start(
                super::super::live_output::Pages::default(),
                async_channel::unbounded().0.into(),
                &tokio::runtime::Handle::current(),
            ),
            service_prompts: HashMap::new(),
            shell_runs: std::collections::HashSet::new(),
            reports: async_channel::unbounded().0,
            finished: async_channel::unbounded().0,
            background: async_channel::unbounded().0,
            pending_background: std::collections::HashSet::new(),
            paused_background: std::collections::HashSet::new(),
            titled: async_channel::unbounded().0,
            named: std::collections::HashSet::new(),
            told_unused_settings: false,
            generation: 0,
            serial: Arc::new(AtomicU64::new(1)),
            goals: Work::new(async_channel::unbounded().0),
        };
        actor.initialize().await.unwrap();
        let session = CodeSessionSummary {
            feature: None,
            last_active: None,
            number: None,
            thinking: sovra_core::ai_tiers::ThinkingLevel::default(),
            engine: None,
            agent: None,
            id: "a".repeat(64),
            title: "Test".into(),
            folder: directory.to_str().unwrap().into(),
            mode: PermissionMode::Manual,
            model: None,
            draft: String::new(),
            archived: false,
            device: None,
            language: None,
            worktree_root: None,
            project: None,
            surface: sovra_core::code::Surface::Transcript,
        };
        actor.book.sessions.push(session.clone());
        actor.book.goal_serial = 1;
        actor.book.goals.insert(
            session.id.clone(),
            GoalState::new(1, "Wait for tests".into()).unwrap(),
        );
        actor
            .live(&session, &sovra_core::code::ProjectConfig::default())
            .await
            .unwrap();
        actor
    }

    #[tokio::test(start_paused = true)]
    async fn goal_wait_watchdog_expires_and_owned_completion_wakes_review() {
        let root = tempfile::tempdir().unwrap();
        let mut actor = actor(root.path()).await;
        let id = "a".repeat(64);
        let expected = actor.book.goals[&id].clone();
        actor.goals.waiting.insert(
            id.clone(),
            Waiting {
                expected: expected.clone(),
                background: vec![],
                since: tokio::time::Instant::now(),
            },
        );
        actor.goal_tick().await.unwrap();
        assert_eq!(actor.book.goals[&id].status, GoalStatus::Active);
        tokio::time::advance(WAIT_LIMIT).await;
        actor.goal_tick().await.unwrap();
        assert_eq!(actor.book.goals[&id].status, GoalStatus::Paused);
        assert!(
            actor.book.goals[&id]
                .reason
                .as_ref()
                .unwrap()
                .contains("30 minutes")
        );
        let resumed = actor.book.goals[&id].resume().unwrap();
        actor.persist_goal(&id, resumed.clone()).await.unwrap();
        actor.goals.waiting.insert(
            id.clone(),
            Waiting {
                expected: resumed,
                background: vec!["finished-job".into()],
                since: tokio::time::Instant::now(),
            },
        );
        actor.goal_tick().await.unwrap();
        assert!(actor.goals.waiting.is_empty());
        // A missing reviewer pauses immediately, proving completion woke the review.
        assert!(
            actor.book.goals[&id]
                .reason
                .as_ref()
                .unwrap()
                .contains("No coding model")
        );
    }

    #[tokio::test]
    async fn goal_stale_review_cannot_complete_a_replacement() {
        let root = tempfile::tempdir().unwrap();
        let mut actor = actor(root.path()).await;
        let id = "a".repeat(64);
        let expected = actor.book.goals[&id].clone();
        actor.goals.reviews.insert(
            id.clone(),
            Review {
                generation: 1,
                expected: expected.clone(),
                task: tokio::runtime::Handle::current().spawn(std::future::pending()),
            },
        );
        let replacement = GoalState::new(2, "Different objective".into()).unwrap();
        actor.book.goal_serial = 2;
        actor.persist_goal(&id, replacement.clone()).await.unwrap();
        actor
            .goal_reviewed(Reviewed {
                generation: 1,
                session: id.clone(),
                expected,
                used_tools: true,
                background: vec![],
                result: Ok(GoalVerdict::Done {
                    reason: "Old result".into(),
                }),
            })
            .await
            .unwrap();
        assert_eq!(actor.book.goals[&id], replacement);
    }

    #[tokio::test]
    async fn goal_queued_verdict_cannot_replace_a_new_review_of_the_same_revision() {
        let root = tempfile::tempdir().unwrap();
        let mut actor = actor(root.path()).await;
        let id = "a".repeat(64);
        let expected = actor.book.goals[&id].clone();
        actor.goals.reviews.insert(
            id.clone(),
            Review {
                generation: 2,
                expected: expected.clone(),
                task: tokio::runtime::Handle::current().spawn(std::future::pending()),
            },
        );
        actor
            .goal_reviewed(Reviewed {
                generation: 1,
                session: id.clone(),
                expected: expected.clone(),
                used_tools: true,
                background: vec![],
                result: Ok(GoalVerdict::Done {
                    reason: "Queued before the user's next turn".into(),
                }),
            })
            .await
            .unwrap();
        assert_eq!(actor.book.goals[&id], expected);
        assert_eq!(actor.goals.reviews[&id].generation, 2);
    }

    #[tokio::test]
    async fn goal_failed_pause_save_stops_automation_in_memory() {
        let root = tempfile::tempdir().unwrap();
        let mut actor = actor(root.path()).await;
        let id = "a".repeat(64);
        actor
            .store
            .as_ref()
            .unwrap()
            .save(&actor.book)
            .await
            .unwrap();
        let path = root.path().join("book/sessions.json");
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        let expected = actor.book.goals[&id].clone();
        actor.goals.reviews.insert(
            id.clone(),
            Review {
                generation: 1,
                expected: expected.clone(),
                task: tokio::runtime::Handle::current().spawn(std::future::pending()),
            },
        );
        actor.goals.pending.insert(
            id.clone(),
            Pending {
                expected,
                prompt: "continue".into(),
                shown: String::new(),
            },
        );
        assert!(actor.pause_goal(&id, "User paused").await.is_err());
        assert_eq!(actor.book.goals[&id].status, GoalStatus::Paused);
        assert!(actor.goals.reviews.is_empty());
        assert!(actor.goals.pending.is_empty());
    }
}
