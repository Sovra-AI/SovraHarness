//! Keep project shortcuts on the same confirmation, storage and error paths
//! as commands typed directly into the project chat.
use super::*;
use sovra_core::skills::Skill;

pub(super) fn shortcut(skill: &Skill) -> bool {
    skill.enabled
        && matches!(
            skill.kind,
            SkillKind::Action(
                SkillAction::ProjectNote
                    | SkillAction::ProjectTask
                    | SkillAction::ProjectMeeting
                    | SkillAction::ProjectGuide
                    | SkillAction::ProjectRecord
            )
        )
}

impl Shell {
    /// The picker replaces only the mention. Keep a preceding shortcut and
    /// the message after the cursor, even for multi-line notes.
    pub(super) fn project_mention<'a>(
        &self,
        text: &'a str,
        cursor: usize,
    ) -> Option<(&'a str, &'a str, &'a str)> {
        let (before, after) = text.split_at_checked(cursor)?;
        if !after.is_empty() && !after.starts_with(char::is_whitespace) {
            return None;
        }
        let before = before.trim_start();
        let (shortcut, mention) = if before.starts_with('/') {
            let (word, args) = before.split_once(char::is_whitespace)?;
            let skill = self.skills.find(word.strip_prefix('/')?)?;
            if !shortcut(skill) {
                return None;
            }
            let mention = args.trim_start();
            (&before[..before.len() - mention.len()], mention)
        } else {
            ("", before)
        };
        mention
            .starts_with('@')
            .then_some((shortcut, mention, after.trim_start()))
    }

    fn project_shortcut_text(
        &self,
        action: SkillAction,
        arguments: &str,
    ) -> Result<String, &'static str> {
        if self.state.active_tab == NavTab::Code {
            return Err("Open Chat and choose a project with @ to use this shortcut.");
        }
        if self
            .state
            .file_drafts
            .get(&self.state.session_id)
            .is_some_and(|draft| !draft.files.is_empty())
        {
            return Err("Send or remove your attachments before using a project shortcut.");
        }
        if !arguments.starts_with('@') {
            let command = action.project_command(arguments)?;
            return Ok(if self.state.chat_project().is_some() {
                command
            } else {
                format!("@ {command}")
            });
        }
        let (id, args) = self.project_reference(arguments)
            .ok_or("Choose a project with @. If its name matches a helper, use @project Name: before your shortcut.")??;
        if self.state.chat_project().is_some_and(|p| p.id != id) {
            return Err(
                "This chat belongs to another project. In Chat, put @ and the project name before the shortcut to switch.",
            );
        }
        let project = self
            .state
            .projects
            .book
            .get(&id)
            .ok_or("Choose a project with @.")?;
        let command = action.project_command(args)?;
        let draft = format!("@project {}: {command}", project.name);
        // Project names can contain colons. A rewritten command must still
        // resolve to exactly the same destination and message.
        if !matches!(self.project_reference(&draft), Some(Ok((target, text))) if target == id && text.trim_end() == command.trim_end())
        {
            return Err(
                "I couldn’t identify that project safely. Open it in Projects and use the shortcut there.",
            );
        }
        Ok(draft)
    }

    pub(super) fn run_project_shortcut(
        &mut self,
        action: SkillAction,
        arguments: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let draft = match self.project_shortcut_text(action, arguments) {
            Ok(draft) => draft,
            Err(message) => {
                self.skill_menu.notice = Some(message.into());
                cx.notify();
                return;
            }
        };
        if self.box_is_left_alone() {
            // Pressed, not typed: what waits in the box is something else.
            self.offer_words(&draft, window, cx);
            return;
        }
        let from = self.state.mark_of_sent(arguments);
        let typed = self.is_typed(arguments);
        self.rewrite_words(&draft, window, cx);
        if !typed {
            self.put_marked(&draft, from);
        }
        if draft.starts_with("@ ") {
            self.composer_input.update(cx, |input, cx| {
                input.set_selected_range(1..1, cx);
            });
            self.return_to_message_box(window, cx);
            self.project_draft_notice(
                "Choose a project, then review and send your message.",
                window,
                cx,
            );
            return;
        }
        self.submit_composer(window, cx);
    }
}
