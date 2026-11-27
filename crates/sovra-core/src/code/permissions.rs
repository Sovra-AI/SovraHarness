//! The permission check every Code tool call passes before it runs.

use serde::{Deserialize, Serialize};

use super::{PathPattern, PermissionMode, ProjectPath};
use crate::terminal::{
    AllowRule, AutoApproval, HostOs, Risk, SimpleCommand, TerminalPolicy, Verdict, analyse,
    program_name,
};

/// What a rule does when it matches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RuleEffect {
    Allow,
    Ask,
    Deny,
}

/// What a rule applies to.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RuleTarget {
    Read(PathPattern),
    Edit(PathPattern),
    /// Commands by their first words, as the terminal's "always allow" rules match.
    Command(AllowRule),
    /// One tool of a connected service, or all of its tools when `tool` is `None`.
    Connected {
        service_id: String,
        tool: Option<String>,
    },
    /// Network access from sandboxed commands to one host.
    Network {
        host: String,
    },
}

/// A saved permission rule. Order doesn't change the outcome: deny beats ask beats allow.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PermissionRule {
    pub effect: RuleEffect,
    pub target: RuleTarget,
}

/// Something the helper wants to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolAction {
    Read(ProjectPath),
    Edit(ProjectPath),
    Command {
        command: String,
    },
    Connected {
        service_id: String,
        tool: String,
        /// From the service's tool annotations; unannotated tools count as changing.
        read_only: bool,
    },
    Network {
        host: String,
    },
}

/// The session facts a check depends on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CheckContext {
    pub mode: PermissionMode,
    /// Whether the OS sandbox is active for this session's commands.
    pub sandboxed: bool,
    pub os: HostOs,
}

/// Why the person is asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AskReason {
    /// The permission mode asks for this kind of action.
    Mode,
    /// An ask rule matched, or a command was too unclear to check against the rules.
    Rule,
    /// The path is outside the project folder.
    OutsideProject,
    /// Commands would run without the OS sandbox.
    Unsandboxed,
    /// Auto mode found a serious risk (deleting files, admin rights, …).
    Risky,
}

/// Why the action is refused outright.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DenyReason {
    Rule,
    /// Plan mode doesn't edit until the plan is approved.
    PlanMode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Allow,
    Ask(AskReason),
    Deny(DenyReason),
}

/// Decides whether `action` runs now, asks first, or is refused.
pub fn decide(rules: &[PermissionRule], action: &ToolAction, context: CheckContext) -> Decision {
    let effects = matching_effects(rules, action, context.os);
    if effects.contains(&RuleEffect::Deny) {
        return Decision::Deny(DenyReason::Rule);
    }
    if matches!(action, ToolAction::Edit(_)) && context.mode == PermissionMode::Plan {
        return Decision::Deny(DenyReason::PlanMode);
    }
    if effects.contains(&RuleEffect::Ask) {
        return Decision::Ask(AskReason::Rule);
    }
    if effects.contains(&RuleEffect::Allow) {
        return Decision::Allow;
    }
    baseline(action, context)
}

fn matching_effects(rules: &[PermissionRule], action: &ToolAction, os: HostOs) -> Vec<RuleEffect> {
    match action {
        ToolAction::Command { command } => command_effects(rules, command, os),
        ToolAction::Read(path) | ToolAction::Edit(path) => {
            let ProjectPath::Inside(relative) = path else {
                // Patterns are project-relative, so nothing outside can match.
                return Vec::new();
            };
            rules
                .iter()
                .filter(|rule| match (&rule.target, action) {
                    (RuleTarget::Read(pattern), ToolAction::Read(_))
                    | (RuleTarget::Edit(pattern), ToolAction::Edit(_)) => pattern.matches(relative),
                    _ => false,
                })
                .map(|rule| rule.effect)
                .collect()
        }
        ToolAction::Connected {
            service_id, tool, ..
        } => rules
            .iter()
            .filter(|rule| {
                matches!(&rule.target, RuleTarget::Connected { service_id: id, tool: rule_tool }
                    if id == service_id && rule_tool.as_ref().is_none_or(|name| name == tool))
            })
            .map(|rule| rule.effect)
            .collect(),
        ToolAction::Network { host } => rules
            .iter()
            .filter(|rule| matches!(&rule.target, RuleTarget::Network { host: rule_host } if rule_host == host))
            .map(|rule| rule.effect)
            .collect(),
    }
}

fn command_effects(rules: &[PermissionRule], command: &str, os: HostOs) -> Vec<RuleEffect> {
    let analysis = analyse(command);
    let mut effects = Vec::new();
    let mut allow = Vec::new();
    for rule in rules {
        let RuleTarget::Command(words) = &rule.target else {
            continue;
        };
        match rule.effect {
            RuleEffect::Allow => allow.push(words.clone()),
            RuleEffect::Ask | RuleEffect::Deny if !analysis.is_clear() => {
                effects.push(RuleEffect::Ask);
            }
            effect @ (RuleEffect::Ask | RuleEffect::Deny) => {
                if analysis
                    .commands
                    .iter()
                    .any(|part| mentions(words, part, os))
                {
                    effects.push(effect);
                }
            }
        }
    }
    if !allow.is_empty() {
        let policy = TerminalPolicy {
            enabled: true,
            rules: allow,
        };
        if matches!(
            policy.evaluate(command, os),
            Verdict::Run(AutoApproval::Rules(_))
        ) {
            effects.push(RuleEffect::Allow);
        }
    }
    effects
}

/// Deny and ask rules match on words alone. Unlike "always allow" matching, they also
/// catch commands that would always ask, so `git push` can't slip past a deny rule.
fn mentions(rule: &AllowRule, command: &SimpleCommand, os: HostOs) -> bool {
    command.words.len() >= rule.words.len()
        && rule
            .words
            .iter()
            .zip(&command.words)
            .enumerate()
            .all(|(index, (expected, word))| {
                if index == 0 && os == HostOs::Windows {
                    program_name(expected) == program_name(&word.text)
                } else {
                    *expected == word.text
                }
            })
}

fn baseline(action: &ToolAction, context: CheckContext) -> Decision {
    let bypass = context.mode == PermissionMode::Bypass && context.sandboxed;
    match action {
        ToolAction::Read(ProjectPath::Inside(_))
        | ToolAction::Connected {
            read_only: true, ..
        } => Decision::Allow,
        ToolAction::Read(ProjectPath::Outside(_)) | ToolAction::Edit(ProjectPath::Outside(_)) => {
            Decision::Ask(AskReason::OutsideProject)
        }
        ToolAction::Edit(ProjectPath::Inside(_)) => match context.mode {
            PermissionMode::Manual => Decision::Ask(AskReason::Mode),
            PermissionMode::Plan => Decision::Deny(DenyReason::PlanMode),
            PermissionMode::AcceptEdits | PermissionMode::Auto | PermissionMode::Bypass => {
                Decision::Allow
            }
        },
        ToolAction::Command { command } => command_baseline(command, context),
        ToolAction::Connected {
            read_only: false, ..
        }
        | ToolAction::Network { .. } => {
            if bypass {
                Decision::Allow
            } else {
                Decision::Ask(AskReason::Mode)
            }
        }
    }
}

fn command_baseline(command: &str, context: CheckContext) -> Decision {
    let policy = TerminalPolicy {
        enabled: true,
        rules: Vec::new(),
    };
    let prompt = match policy.evaluate(command, context.os) {
        Verdict::Run(_) => return Decision::Allow,
        Verdict::Ask(prompt) => prompt,
    };
    match context.mode {
        PermissionMode::Manual | PermissionMode::AcceptEdits | PermissionMode::Plan => {
            Decision::Ask(AskReason::Mode)
        }
        PermissionMode::Auto | PermissionMode::Bypass if !context.sandboxed => {
            Decision::Ask(AskReason::Unsandboxed)
        }
        PermissionMode::Auto if prompt.risks.iter().copied().any(Risk::is_serious) => {
            Decision::Ask(AskReason::Risky)
        }
        PermissionMode::Auto | PermissionMode::Bypass => Decision::Allow,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AskReason, CheckContext, Decision, DenyReason, PermissionRule, RuleEffect, RuleTarget,
        ToolAction, decide,
    };
    use crate::code::{PathPattern, PermissionMode, ProjectPath};
    use crate::terminal::{AllowRule, HostOs, MAX_ANALYSED_COMMAND_BYTES};

    fn context(mode: PermissionMode) -> CheckContext {
        CheckContext {
            mode,
            sandboxed: true,
            os: HostOs::Linux,
        }
    }

    fn unsandboxed(mode: PermissionMode) -> CheckContext {
        CheckContext {
            sandboxed: false,
            ..context(mode)
        }
    }

    fn inside(path: &str) -> ProjectPath {
        ProjectPath::Inside(path.to_owned())
    }

    fn edit_rule(effect: RuleEffect, pattern: &str) -> PermissionRule {
        PermissionRule {
            effect,
            target: RuleTarget::Edit(PathPattern::new(pattern).expect("valid pattern")),
        }
    }

    fn command_rule(effect: RuleEffect, words: &[&str]) -> PermissionRule {
        let words = words.iter().map(|word| (*word).to_owned()).collect();
        PermissionRule {
            effect,
            target: RuleTarget::Command(AllowRule::new(words).expect("words")),
        }
    }

    fn command(text: &str) -> ToolAction {
        ToolAction::Command {
            command: text.to_owned(),
        }
    }

    fn connected(tool: &str, read_only: bool) -> ToolAction {
        ToolAction::Connected {
            service_id: "pi-kitchen".to_owned(),
            tool: tool.to_owned(),
            read_only,
        }
    }

    #[test]
    fn reading_inside_the_project_never_asks() {
        for mode in PermissionMode::ALL {
            let action = ToolAction::Read(inside("src/lib.rs"));
            assert_eq!(
                decide(&[], &action, context(mode)),
                Decision::Allow,
                "{mode:?}"
            );
        }
    }

    #[test]
    fn anything_outside_the_project_asks_in_every_mode() {
        let outside = || ProjectPath::Outside("/etc/hosts".to_owned());
        for mode in PermissionMode::ALL {
            assert_eq!(
                decide(&[], &ToolAction::Read(outside()), context(mode)),
                Decision::Ask(AskReason::OutsideProject),
                "{mode:?}"
            );
        }
        for mode in [
            PermissionMode::Manual,
            PermissionMode::AcceptEdits,
            PermissionMode::Auto,
            PermissionMode::Bypass,
        ] {
            assert_eq!(
                decide(&[], &ToolAction::Edit(outside()), context(mode)),
                Decision::Ask(AskReason::OutsideProject),
                "{mode:?}"
            );
        }
    }

    #[test]
    fn edits_follow_the_mode() {
        let action = ToolAction::Edit(inside("src/lib.rs"));
        let decision = |mode| decide(&[], &action, context(mode));
        assert_eq!(
            decision(PermissionMode::Manual),
            Decision::Ask(AskReason::Mode)
        );
        assert_eq!(decision(PermissionMode::AcceptEdits), Decision::Allow);
        assert_eq!(
            decision(PermissionMode::Plan),
            Decision::Deny(DenyReason::PlanMode)
        );
        assert_eq!(decision(PermissionMode::Auto), Decision::Allow);
        assert_eq!(decision(PermissionMode::Bypass), Decision::Allow);
    }

    #[test]
    fn deny_rules_win_in_every_mode() {
        let rules = [
            edit_rule(RuleEffect::Allow, "**"),
            edit_rule(RuleEffect::Deny, "**/.env"),
        ];
        for mode in PermissionMode::ALL {
            let action = ToolAction::Edit(inside("config/.env"));
            assert_eq!(
                decide(&rules, &action, context(mode)),
                Decision::Deny(DenyReason::Rule),
                "{mode:?}"
            );
        }
    }

    #[test]
    fn ask_rules_beat_allow_rules_and_allow_rules_beat_the_mode() {
        let rules = [
            edit_rule(RuleEffect::Allow, "**"),
            edit_rule(RuleEffect::Ask, "Cargo.toml"),
        ];
        assert_eq!(
            decide(
                &rules,
                &ToolAction::Edit(inside("Cargo.toml")),
                context(PermissionMode::Bypass)
            ),
            Decision::Ask(AskReason::Rule)
        );
        assert_eq!(
            decide(
                &rules,
                &ToolAction::Edit(inside("src/lib.rs")),
                context(PermissionMode::Manual)
            ),
            Decision::Allow
        );
    }

    #[test]
    fn read_only_commands_run_without_asking() {
        for mode in PermissionMode::ALL {
            assert_eq!(
                decide(&[], &command("ls -la"), unsandboxed(mode)),
                Decision::Allow
            );
        }
    }

    #[test]
    fn changing_commands_ask_in_careful_modes() {
        for mode in [
            PermissionMode::Manual,
            PermissionMode::AcceptEdits,
            PermissionMode::Plan,
        ] {
            assert_eq!(
                decide(&[], &command("npm install"), context(mode)),
                Decision::Ask(AskReason::Mode),
                "{mode:?}"
            );
        }
    }

    #[test]
    fn auto_runs_sandboxed_commands_but_asks_when_unsandboxed_or_risky() {
        assert_eq!(
            decide(&[], &command("npm install"), context(PermissionMode::Auto)),
            Decision::Allow
        );
        assert_eq!(
            decide(
                &[],
                &command("npm install"),
                unsandboxed(PermissionMode::Auto)
            ),
            Decision::Ask(AskReason::Unsandboxed)
        );
        assert_eq!(
            decide(&[], &command("rm -rf build"), context(PermissionMode::Auto)),
            Decision::Ask(AskReason::Risky)
        );
        assert_eq!(
            decide(
                &[],
                &command("rm -rf build"),
                context(PermissionMode::Bypass)
            ),
            Decision::Allow
        );
    }

    #[test]
    fn command_allow_rules_cover_longer_commands_with_the_same_first_words() {
        let rules = [command_rule(RuleEffect::Allow, &["npm", "test"])];
        assert_eq!(
            decide(
                &rules,
                &command("npm test --watch"),
                context(PermissionMode::Manual)
            ),
            Decision::Allow
        );
        assert_eq!(
            decide(
                &rules,
                &command("npm install"),
                context(PermissionMode::Manual)
            ),
            Decision::Ask(AskReason::Mode)
        );
    }

    #[test]
    fn a_denied_command_anywhere_in_a_chain_is_denied() {
        let rules = [command_rule(RuleEffect::Deny, &["git", "push"])];
        assert_eq!(
            decide(
                &rules,
                &command("git add . && git push origin main"),
                context(PermissionMode::Bypass)
            ),
            Decision::Deny(DenyReason::Rule)
        );
    }

    #[test]
    fn unreadable_commands_ask_when_deny_rules_exist() {
        let rules = [command_rule(RuleEffect::Deny, &["git", "push"])];
        let long = "x".repeat(MAX_ANALYSED_COMMAND_BYTES + 1);
        assert_eq!(
            decide(&rules, &command(&long), context(PermissionMode::Bypass)),
            Decision::Ask(AskReason::Rule)
        );
    }

    #[test]
    fn connected_tools_read_freely_and_ask_to_act() {
        assert_eq!(
            decide(
                &[],
                &connected("read_pin", true),
                context(PermissionMode::Manual)
            ),
            Decision::Allow
        );
        assert_eq!(
            decide(
                &[],
                &connected("set_pin", false),
                context(PermissionMode::Auto)
            ),
            Decision::Ask(AskReason::Mode)
        );
        assert_eq!(
            decide(
                &[],
                &connected("set_pin", false),
                context(PermissionMode::Bypass)
            ),
            Decision::Allow
        );
        let allow_one = [PermissionRule {
            effect: RuleEffect::Allow,
            target: RuleTarget::Connected {
                service_id: "pi-kitchen".to_owned(),
                tool: Some("set_pin".to_owned()),
            },
        }];
        assert_eq!(
            decide(
                &allow_one,
                &connected("set_pin", false),
                context(PermissionMode::Manual)
            ),
            Decision::Allow
        );
        let deny_service = [PermissionRule {
            effect: RuleEffect::Deny,
            target: RuleTarget::Connected {
                service_id: "pi-kitchen".to_owned(),
                tool: None,
            },
        }];
        assert_eq!(
            decide(
                &deny_service,
                &connected("read_pin", true),
                context(PermissionMode::Manual)
            ),
            Decision::Deny(DenyReason::Rule)
        );
    }

    #[test]
    fn network_asks_unless_bypassed_or_allowed_per_host() {
        let action = ToolAction::Network {
            host: "crates.io".to_owned(),
        };
        assert_eq!(
            decide(&[], &action, context(PermissionMode::Auto)),
            Decision::Ask(AskReason::Mode)
        );
        assert_eq!(
            decide(&[], &action, context(PermissionMode::Bypass)),
            Decision::Allow
        );
        let rules = [PermissionRule {
            effect: RuleEffect::Allow,
            target: RuleTarget::Network {
                host: "crates.io".to_owned(),
            },
        }];
        assert_eq!(
            decide(&rules, &action, context(PermissionMode::Manual)),
            Decision::Allow
        );
    }
}
