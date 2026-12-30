import sys; sys.path.insert(0,'/home/shaun/.cache/wf-main')
from lib import sub
sub('crates/sovra-ui/src/shell.rs',[
('''                                    shell.unlock.pending_focus_passphrase = true;
                                    shell.close_plugin_workspace();
                                }
''','''                                    shell.unlock.pending_focus_passphrase = true;
                                    shell.close_plugin_workspace();
                                    shell.forget_workflows(cx);
                                }
'''),
('''        let _ = client.send(Command::Group(sovra_core::group::GroupCommand::Load));
    }

    fn clear_login_secrets''','''        let _ = client.send(Command::Group(sovra_core::group::GroupCommand::Load));
        // How each one's runs stand is told without being asked for, as soon as
        // workflows go on again.
        self.list_workflows(cx);
    }

    /// The next person here does not read what the last one asked for, or find
    /// that one's workflow open beside their chat.
    fn forget_workflows(&mut self, cx: &mut Context<Self>) {
        self.workflows.forget();
        self.chat.plan_edits.clear();
        self.close_workflow(cx);
        self.workflow_pane.update(cx, |pane, _| pane.forget_typed());
        self.workflow_questions
            .update(cx, |questions, _| questions.forget());
    }

    fn clear_login_secrets'''),
('''        // The next person to sign in does not read what this one asked for,
        // or find this one's workflow open beside their chat.
        self.workflows.forget();
        self.chat.plan_edits.clear();
        self.close_workflow(cx);
        self.workflow_pane.update(cx, |pane, _| pane.forget_typed());
        self.workflow_questions
            .update(cx, |questions, _| questions.forget());
''','''        self.forget_workflows(cx);
'''),
])
sub('crates/sovra-core/src/workspace.rs',[
('''        self.records = std::sync::Arc::default();
        self.background_conversations.clear();
        self.is_generating = false;
''','''        self.records = std::sync::Arc::default();
        self.workflow_desk = crate::workflow_desk::DeskState::default();
        self.workflow_beside = None;
        self.workflow_runs = crate::workflow_runs::RunsState::default();
        self.workflow_lines = WorkflowLines::default();
        self.background_conversations.clear();
        self.is_generating = false;
'''),
])
