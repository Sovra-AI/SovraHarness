//! The permission check every Code tool call passes before it runs.
//!
//! Rules follow `OpenCode`: a rule has an effect and a target, rules are ordered and
//! **the last matching rule wins**. Saved approvals ("Always allow this") are kept
//! apart from configured rules: they can settle an *ask*, never a *deny*. When no
//! rule matches, the session's permission mode decides.
//!
//! `OpenCode` starts from `*:* allow`; Sovra's modes are that floor made explicit, so a
//! blanket allow (`Any`, `AnyCommand`) hands the decision to the mode instead of
//! allowing outright, while a blanket deny or ask is literal. `agents.rs` builds the
//! presets from these rules.

use serde::{Deserialize, Serialize};

use super::{Catastrophe, PathPattern, PermissionMode, ProjectPath, catastrophe};
use crate::terminal::{
    AllowRule, AutoApproval, HostOs, SimpleCommand, TerminalPolicy, Verdict, analyse_for, launched,
    program_name, suggested_rule,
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
    /// Reading or editing under one absolute folder outside the project.
    Outside {
        folder: String,
    },
    /// An `OpenCode` action (`read`, `edit`, `webfetch`, `grep`, …) and its
    /// cross-folder wildcard. Native `Read`/`Edit` rules retain path-glob semantics.
    Tool {
        action: String,
        pattern: String,
    },
    /// Every action (`OpenCode`'s `*:*`). With `Allow`, the mode decides.
    Any,
    /// Every command (`OpenCode`'s `shell *`). With `Allow`, the mode decides.
    AnyCommand,
}

/// A permission rule. In a list, order matters: the last matching rule wins.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PermissionRule {
    pub effect: RuleEffect,
    pub target: RuleTarget,
}

/// Everything a check consults. `rules` are configured (project file, settings, mode
/// presets); `approvals` are allow rules the person saved with "Always allow this".
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionSet {
    pub rules: Vec<PermissionRule>,
    pub approvals: Vec<PermissionRule>,
}

impl PermissionSet {
    /// Saves an approval unless an equal one exists. Returns whether it was new.
    pub fn approve(&mut self, target: RuleTarget) -> bool {
        let rule = PermissionRule {
            effect: RuleEffect::Allow,
            target,
        };
        if self.approvals.contains(&rule) {
            return false;
        }
        self.approvals.push(rule);
        true
    }
}

/// Something the helper wants to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolAction {
    Read(ProjectPath),
    Edit(ProjectPath),
    Command {
        command: String,
        /// Folders a `cd`/`pushd` in the command moves to; an outside one is checked
        /// like reading outside the project.
        directories: Vec<ProjectPath>,
        /// Files and folders the command reads (`cat .env`, `sort < ~/.netrc`). Each
        /// is checked exactly as the read tool would be, so a command can't look at
        /// what a read rule protects.
        reads: Vec<ProjectPath>,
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
    /// Any other tool: `OpenCode`'s action name and the resource it names (a URL, a
    /// search query, a skill or helper id, a glob or grep pattern).
    Tool {
        action: String,
        resource: String,
        /// Reading only (search, fetch, a skill's text): allowed unless a rule says
        /// otherwise. Changing tools ask in careful modes.
        read_only: bool,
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
    /// Sovra stopped in the middle of the agent's last request, so in this one every
    /// change asks ([`decide_carefully`]). Never in Auto.
    Interrupted,
}

/// Why the action is refused outright.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DenyReason {
    /// One of the person's Never-allow (deny) rules.
    Rule,
    /// Plan mode doesn't edit until the plan is approved.
    PlanMode,
    /// Auto refuses this without asking: it could wipe the computer or expose its
    /// passwords and keys ([`catastrophe`]).
    Catastrophic(Catastrophe),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Allow,
    Ask(AskReason),
    Deny(DenyReason),
}

/// Decides whether `action` runs now, asks first, or is refused.
///
/// Auto never asks. Every step runs unless one of the person's deny rules refuses it,
/// or it is on the short catastrophic list ([`catastrophe`]): those are refused at
/// once with a reason. Ask rules, saved approvals, outside folders and commands Sovra
/// cannot read all simply run there.
pub fn decide(set: &PermissionSet, action: &ToolAction, context: CheckContext) -> Decision {
    let decision = decide_rules(set, action, context);
    if context.mode != PermissionMode::Auto {
        return decision;
    }
    match decision {
        Decision::Deny(reason) => Decision::Deny(reason),
        Decision::Allow | Decision::Ask(_) => match catastrophe(action, context.os) {
            Some(kind) => Decision::Deny(DenyReason::Catastrophic(kind)),
            None => Decision::Allow,
        },
    }
}

/// The rules, the saved approvals and the mode, before Auto's own answer.
fn decide_rules(set: &PermissionSet, action: &ToolAction, context: CheckContext) -> Decision {
    let mut outside_ask = false;
    let mut read_ask = None;
    // Auto looks at other folders without asking, but a command that changes
    // something and names a place outside the project may be changing it there, so
    // its paths are judged as the careful modes judge them.
    let looking = match action {
        ToolAction::Command { command, .. } if !only_reads(command, context.os) => CheckContext {
            mode: PermissionMode::Manual,
            ..context
        },
        _ => context,
    };
    if let ToolAction::Command { reads, .. } = action {
        // What a command reads passes the same rules as the read tool. A deny wins
        // outright; an ask stays an ask however the command itself is judged.
        for path in reads {
            match decide_rules(set, &ToolAction::Read(path.clone()), looking) {
                Decision::Deny(reason) => return Decision::Deny(reason),
                Decision::Ask(reason) => {
                    read_ask.get_or_insert(reason);
                }
                Decision::Allow => {
                    if hidden_wildcard(path) {
                        read_ask.get_or_insert(AskReason::Rule);
                    }
                }
            }
        }
    }
    if let ToolAction::Command { directories, .. } = action {
        // Leaving the project is judged first, with the outside-folder rules.
        for path in directories {
            if let ProjectPath::Outside(_) = path {
                let outside = ToolAction::Read(path.clone());
                match decide_rules(set, &outside, looking) {
                    Decision::Allow => {}
                    Decision::Deny(reason) => return Decision::Deny(reason),
                    Decision::Ask(_) => outside_ask = true,
                }
            }
        }
    }
    // Plan mode refuses edits whatever the rules say; the plan is approved by
    // switching mode, not by a rule. Judged first so the card explains the mode,
    // not a rule the person never wrote.
    if matches!(action, ToolAction::Edit(_)) && context.mode == PermissionMode::Plan {
        return Decision::Deny(DenyReason::PlanMode);
    }
    let decision = match configured(&set.rules, action, context.os) {
        Some(RuleEffect::Deny) => return Decision::Deny(DenyReason::Rule),
        Some(RuleEffect::Ask) => Decision::Ask(AskReason::Rule),
        Some(RuleEffect::Allow) => Decision::Allow,
        None => baseline(action, context),
    };
    let decision = match decision {
        Decision::Ask(_)
            if configured(&set.approvals, action, context.os) == Some(RuleEffect::Allow) =>
        {
            Decision::Allow
        }
        other => other,
    };
    // All requirements must pass. An outside-folder prompt or a saved command
    // approval must never hide a deny, or approve a separate folder requirement.
    match (decision, read_ask) {
        (Decision::Deny(reason), _) => Decision::Deny(reason),
        _ if outside_ask => Decision::Ask(AskReason::OutsideProject),
        (_, Some(reason)) => Decision::Ask(reason),
        (decision, None) => decision,
    }
}

/// [`decide`] for the first request after Sovra stopped in the middle of one, when a
/// step may already have happened. Nothing that changes something may run unasked,
/// so the agent cannot repeat such a step by itself: approvals saved with "Always
/// allow this" are ignored, the mode counts as asking before every change, and a
/// change that an allow rule from the project's files would let through asks too.
/// Deny rules still deny, Plan mode still refuses edits, and looking stays free.
///
/// Auto has no careful turn: the person chose not to be asked, so it is [`decide`].
pub fn decide_carefully(
    set: &PermissionSet,
    action: &ToolAction,
    context: CheckContext,
) -> Decision {
    if context.mode == PermissionMode::Auto {
        return decide(set, action, context);
    }
    let careful = CheckContext {
        mode: match context.mode {
            PermissionMode::Plan => PermissionMode::Plan,
            PermissionMode::Manual
            | PermissionMode::AcceptEdits
            | PermissionMode::Auto
            | PermissionMode::Bypass => PermissionMode::Manual,
        },
        ..context
    };
    let rules = PermissionSet {
        rules: set.rules.clone(),
        approvals: Vec::new(),
    };
    match decide(&rules, action, careful) {
        Decision::Allow | Decision::Ask(AskReason::Mode) if changes(action, context.os) => {
            Decision::Ask(AskReason::Interrupted)
        }
        other => other,
    }
}

/// Whether `action` can change something, here or elsewhere.
fn changes(action: &ToolAction, os: HostOs) -> bool {
    match action {
        ToolAction::Read(_) => false,
        ToolAction::Edit(_) | ToolAction::Network { .. } => true,
        ToolAction::Command { command, .. } => !only_reads(command, os),
        ToolAction::Connected { read_only, .. } | ToolAction::Tool { read_only, .. } => !read_only,
    }
}

/// A wildcard that can match hidden files (`.e*`, `.*`) or a `{a,b}` list: which
/// files it reads can't be told from the text, so the read rules can't be applied
/// to it. A plain `*` never matches a hidden file.
fn hidden_wildcard(path: &ProjectPath) -> bool {
    let (ProjectPath::Inside(path) | ProjectPath::Outside(path)) = path;
    path.contains('{')
        || path
            .split('/')
            .any(|segment| segment.starts_with('.') && segment.contains(['*', '?', '[']))
}

/// The rule "Always allow this" would save for `action`, or `None` when the action
/// must be asked every time: unclear commands, chains, and plain edits inside the
/// project, which "Allow all edits" (a mode) covers instead.
pub fn proposal(action: &ToolAction) -> Option<RuleTarget> {
    match action {
        ToolAction::Command {
            command,
            directories,
            reads,
        } => {
            // A command that leaves the project asks for that folder first.
            if let Some(ProjectPath::Outside(path)) = directories
                .iter()
                .find(|path| matches!(path, ProjectPath::Outside(_)))
            {
                return Some(RuleTarget::Outside {
                    folder: path.trim_end_matches('/').to_owned(),
                });
            }
            // So does a command that reads a file outside it. A place Sovra can't
            // name (`~`, `$HOME`, a wildcard) is asked about every time.
            if let Some(ProjectPath::Outside(path)) = reads
                .iter()
                .find(|path| matches!(path, ProjectPath::Outside(_)))
            {
                let named = path.starts_with('/') || path.chars().nth(1) == Some(':');
                return named.then(|| RuleTarget::Outside {
                    folder: parent_folder(path),
                });
            }
            if reads.iter().any(hidden_wildcard) {
                return None;
            }
            let analysis = analyse_for(command, HostOs::current());
            let [only] = analysis.commands.as_slice() else {
                return None;
            };
            let words = suggested_rule(only)?;
            AllowRule::new(words).map(RuleTarget::Command)
        }
        ToolAction::Read(ProjectPath::Outside(path))
        | ToolAction::Edit(ProjectPath::Outside(path)) => Some(RuleTarget::Outside {
            folder: parent_folder(path),
        }),
        ToolAction::Read(ProjectPath::Inside(_)) | ToolAction::Edit(ProjectPath::Inside(_)) => None,
        ToolAction::Connected {
            service_id, tool, ..
        } => Some(RuleTarget::Connected {
            service_id: service_id.clone(),
            tool: Some(tool.clone()),
        }),
        ToolAction::Network { host } => Some(RuleTarget::Network { host: host.clone() }),
        ToolAction::Tool {
            action, resource, ..
        } => {
            let pattern = match action.as_str() {
                // The site, as OpenCode saves it, not one page.
                "webfetch" => site(resource)?,
                "skill" | "subagent" => resource.clone(),
                _ => "*".to_owned(),
            };
            Some(RuleTarget::Tool {
                action: action.clone(),
                pattern,
            })
        }
    }
}

/// `https://docs.rs/*` for `https://docs.rs/tokio/latest`.
fn site(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let host = rest.split(['/', '?', '#']).next()?;
    (!host.is_empty()).then(|| format!("{scheme}://{host}/*"))
}

/// The folder holding `path`, with `/` separators and no trailing separator.
fn parent_folder(path: &str) -> String {
    let normalised = path.replace('\\', "/");
    match normalised.rfind('/') {
        Some(0) | None => "/".to_owned(),
        Some(index) => normalised[..index].to_owned(),
    }
}

/// The effect of the last matching rule, or `None` when nothing matches. Commands
/// are judged per sub-command and combined: deny beats ask beats allow.
fn configured(rules: &[PermissionRule], action: &ToolAction, os: HostOs) -> Option<RuleEffect> {
    match action {
        ToolAction::Command { command, .. } => command_effect(rules, command, os),
        _ => rules
            .iter()
            .rfind(|rule| targets(&rule.target, action, os))
            .and_then(literal_effect),
    }
}

/// A blanket allow is `OpenCode`'s `*:* allow` floor, which Sovra's mode stands for:
/// it decides nothing itself. Every other matching rule means what it says.
fn literal_effect(rule: &PermissionRule) -> Option<RuleEffect> {
    match (&rule.target, rule.effect) {
        (RuleTarget::Any | RuleTarget::AnyCommand, RuleEffect::Allow) => None,
        _ => Some(rule.effect),
    }
}

fn targets(target: &RuleTarget, action: &ToolAction, os: HostOs) -> bool {
    match (target, action) {
        (
            RuleTarget::Tool {
                action: name,
                pattern,
            },
            ToolAction::Read(path),
        ) if name == "read" => file_wildcard(pattern, path, os),
        (
            RuleTarget::Tool {
                action: name,
                pattern,
            },
            ToolAction::Edit(path),
        ) if name == "edit" => file_wildcard(pattern, path, os),
        (RuleTarget::Read(pattern), ToolAction::Read(ProjectPath::Inside(path)))
        | (RuleTarget::Edit(pattern), ToolAction::Edit(ProjectPath::Inside(path))) => {
            // Windows and macOS file systems ignore case: `prod.ENV` is `prod.env`.
            pattern.matches_folding(path, os != HostOs::Linux)
        }
        (
            RuleTarget::Outside { folder },
            ToolAction::Read(ProjectPath::Outside(path))
            | ToolAction::Edit(ProjectPath::Outside(path)),
        ) => under(folder, path, os),
        (
            RuleTarget::Connected {
                service_id: id,
                tool: rule_tool,
            },
            ToolAction::Connected {
                service_id, tool, ..
            },
        ) => id == service_id && rule_tool.as_ref().is_none_or(|name| name == tool),
        (
            RuleTarget::Tool {
                action: name,
                pattern,
            },
            ToolAction::Connected {
                service_id, tool, ..
            },
        ) => {
            (name == &crate::mcp::tool_alias(service_id, tool)
                || name == &format!("{service_id}_{tool}"))
                && wildcard(pattern, "*")
        }
        (RuleTarget::Network { host: rule_host }, ToolAction::Network { host }) => {
            rule_host == host
        }
        (
            RuleTarget::Tool {
                action: rule_action,
                pattern,
            },
            ToolAction::Tool {
                action, resource, ..
            },
        ) => rule_action == action && wildcard(pattern, resource),
        (RuleTarget::Any, _) => true,
        _ => false,
    }
}

fn file_wildcard(pattern: &str, path: &ProjectPath, os: HostOs) -> bool {
    let (ProjectPath::Inside(path) | ProjectPath::Outside(path)) = path;
    let normalize = |text: &str| {
        let text = text.replace('\\', "/");
        if os == HostOs::Linux {
            text
        } else {
            text.to_lowercase()
        }
    };
    wildcard(&normalize(pattern), &normalize(path))
}

/// Whether `path` is `folder` or inside it. Windows and macOS file systems ignore case.
fn under(folder: &str, path: &str, os: HostOs) -> bool {
    let fold = |text: &str| {
        let text = text.replace('\\', "/");
        let text = text.trim_end_matches('/').to_owned();
        if os == HostOs::Linux {
            text
        } else {
            text.to_lowercase()
        }
    };
    let (folder, path) = (fold(folder), fold(path));
    // `/` (every folder) folds to nothing and covers `C:/…` as well as `/…`.
    folder.is_empty()
        || path == folder
        || (path.starts_with(&folder) && path[folder.len()..].starts_with('/'))
}

/// `OpenCode`'s wildcard: `*` matches anything (across `/`), `?` one character.
fn wildcard(pattern: &str, text: &str) -> bool {
    // OpenCode treats a final " *" as optional arguments, so "rust *" also
    // matches "rust". This belongs to policy syntax, not filesystem glob syntax.
    pattern
        .strip_suffix(" *")
        .is_some_and(|prefix| super::glob::wildcard(prefix, text))
        || super::glob::wildcard(pattern, text)
}

/// Each sub-command takes the effect of the last command rule naming it; a blanket
/// rule (`Any`, `AnyCommand`) names every part. Across the chain, deny beats ask;
/// allow needs every part named by a concrete allow rule and the terminal policy's
/// agreement (it refuses to auto-run commands that must always ask). A part whose last
/// rule is a blanket allow is left to the mode.
fn command_effect(rules: &[PermissionRule], command: &str, os: HostOs) -> Option<RuleEffect> {
    let command_rules: Vec<(Option<&AllowRule>, RuleEffect)> = rules
        .iter()
        .filter_map(|rule| match &rule.target {
            RuleTarget::Command(words) => Some((Some(words), rule.effect)),
            RuleTarget::Any | RuleTarget::AnyCommand => Some((None, rule.effect)),
            _ => None,
        })
        .collect();
    if command_rules.is_empty() {
        return None;
    }
    let analysis = analyse_for(command, os);
    if !analysis.is_clear() {
        // Something a deny or ask rule might cover can't be checked: ask.
        return command_rules
            .iter()
            .any(|(_, effect)| *effect != RuleEffect::Allow)
            .then_some(RuleEffect::Ask);
    }
    let narrows = command_rules
        .iter()
        .any(|(words, effect)| words.is_some() && *effect != RuleEffect::Allow);
    let mut asked = false;
    let mut all_allowed = !analysis.commands.is_empty();
    for part in &analysis.commands {
        // What a launcher goes on to run (`sh -c 'git push'`, `xargs git push`) is
        // held to the deny and ask rules too.
        let mut inner = Vec::new();
        let mut unreadable = false;
        if narrows {
            launched_commands(part, os, 0, &mut inner, &mut unreadable);
        }
        let last = command_rules
            .iter()
            .rfind(|(words, effect)| match (words, effect) {
                (None, _) => true,
                (Some(words), RuleEffect::Allow) => mentions(words, part, os),
                (Some(words), RuleEffect::Ask | RuleEffect::Deny) => {
                    names(words, part) || inner.iter().any(|command| names(words, command))
                }
            });
        // A launcher whose command can't be read might run what a rule forbids.
        asked |= unreadable;
        match last {
            Some((_, RuleEffect::Deny)) => return Some(RuleEffect::Deny),
            Some((_, RuleEffect::Ask)) => asked = true,
            Some((Some(_), RuleEffect::Allow)) => {}
            Some((None, RuleEffect::Allow)) | None => all_allowed = false,
        }
    }
    if asked {
        return Some(RuleEffect::Ask);
    }
    if !all_allowed {
        return None;
    }
    let policy = TerminalPolicy {
        enabled: true,
        rules: command_rules
            .iter()
            .filter_map(|(words, effect)| (*effect == RuleEffect::Allow).then_some(*words))
            .flatten()
            .cloned()
            .collect(),
    };
    matches!(
        policy.evaluate(command, os),
        Verdict::Run(AutoApproval::Rules(_))
    )
    .then_some(RuleEffect::Allow)
}

/// How deep command lines inside launchers are followed for deny and ask rules.
const MAX_LAUNCH_DEPTH: usize = 3;

/// Every command a launcher in `part` may go on to run, as far as its words show.
pub(super) fn launched_commands(
    part: &SimpleCommand,
    os: HostOs,
    depth: usize,
    out: &mut Vec<SimpleCommand>,
    unreadable: &mut bool,
) {
    let found = launched(part);
    *unreadable |= found.unknown;
    out.extend(found.commands);
    for line in &found.lines {
        if depth >= MAX_LAUNCH_DEPTH {
            *unreadable = true;
            continue;
        }
        let analysis = analyse_for(line, os);
        *unreadable |= !analysis.is_clear();
        for inner in analysis.commands {
            launched_commands(&inner, os, depth + 1, out, unreadable);
            out.push(inner);
        }
    }
}

/// Whether a deny or ask rule names `command`. Looser than allow matching, because
/// here a miss is the unsafe direction: the program is compared by name (`git`
/// covers `/usr/bin/git`), and options between it and the subcommand are skipped
/// (`git -C dir push`, `git --no-pager push`). An option may or may not take the
/// next word as its value, so both readings are tried.
fn names(rule: &AllowRule, command: &SimpleCommand) -> bool {
    let Some((program, rest)) = rule.words.split_first() else {
        return false;
    };
    if command.words.is_empty() || program_name(program) != command.program_name() {
        return false;
    }
    let args = command.args();
    let follows = |at: usize| {
        args.len() - at >= rest.len()
            && rest
                .iter()
                .zip(&args[at..])
                .all(|(expected, word)| *expected == word.text)
    };
    let mut reachable = vec![false; args.len() + 2];
    reachable[0] = true;
    for at in 0..=args.len() {
        if !reachable[at] {
            continue;
        }
        if follows(at) {
            return true;
        }
        if args.get(at).is_some_and(|word| word.text.starts_with('-')) {
            reachable[at + 1] = true;
            reachable[at + 2] = true;
        }
    }
    false
}

/// Allow rules match on the leading words exactly. Unlike "always allow" matching,
/// this also names commands that would always ask; the terminal policy then decides.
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
        }
        | ToolAction::Tool {
            read_only: true, ..
        } => Decision::Allow,
        // Work often means reading a neighbouring project. Bypass looks there freely;
        // changing still asks.
        ToolAction::Read(ProjectPath::Outside(path)) if bypass && open_to_look(path) => {
            Decision::Allow
        }
        // Auto runs every step; `decide` refuses only the catastrophic ones.
        ToolAction::Read(ProjectPath::Outside(_)) | ToolAction::Edit(ProjectPath::Outside(_))
            if context.mode == PermissionMode::Auto =>
        {
            Decision::Allow
        }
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
        ToolAction::Command { command, .. } => command_baseline(command, context),
        ToolAction::Connected {
            read_only: false, ..
        }
        | ToolAction::Tool {
            read_only: false, ..
        }
        | ToolAction::Network { .. } => {
            if bypass || context.mode == PermissionMode::Auto {
                Decision::Allow
            } else {
                Decision::Ask(AskReason::Mode)
            }
        }
    }
}

/// Whether Bypass may look at `path`, a place outside the project, without asking: a
/// named folder that is someone's work (another project, a download). Never the
/// home folder itself or anything broader, never the settings and app data kept in
/// it, never a place that exists to hold passwords and keys, and never a path whose
/// place can't be told from its text (`$DIR/x`, a path after an unknown `cd`).
fn open_to_look(path: &str) -> bool {
    let path = path.replace('\\', "/");
    let (mut home, rest) = if let Some(rest) = ["~/", "$HOME/", "${HOME}/"]
        .iter()
        .find_map(|prefix| path.strip_prefix(prefix))
    {
        (true, rest)
    } else if let Some(rest) = path.strip_prefix('/') {
        (false, rest)
    } else if path.get(1..3) == Some(":/") {
        (false, &path[3..])
    } else {
        return false;
    };
    let parts: Vec<String> = rest
        .split('/')
        .filter(|part| !part.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    let placed = parts
        .iter()
        .all(|part| part != ".." && !part.contains(['$', '`']));
    let secret = parts.iter().any(|part| {
        crate::file_index::holds_secrets(part)
            || matches!(
                part.as_str(),
                "credentials" | "secrets" | "dev-credentials" | "keychains"
            )
    });
    if !placed || secret {
        return false;
    }
    let mut own = parts.as_slice();
    if !home && matches!(own.first().map(String::as_str), Some("users" | "home")) {
        home = true;
        own = own.get(2..).unwrap_or_default();
    }
    match own {
        // Dot folders and the app-data folders hold settings, histories and sign-ins.
        [first, ..] if home => {
            !first.starts_with('.') && !matches!(first.as_str(), "library" | "appdata")
        }
        [first, second, ..] => {
            !matches!(first.as_str(), "etc" | "root" | "proc" | "sys" | "dev")
                && (first.as_str(), second.as_str()) != ("private", "etc")
        }
        _ => false,
    }
}

/// How the command is judged with no rules of the person's: whether it only reads.
fn unruled(command: &str, os: HostOs) -> Verdict {
    TerminalPolicy {
        enabled: true,
        rules: Vec::new(),
    }
    .evaluate(command, os)
}

fn only_reads(command: &str, os: HostOs) -> bool {
    matches!(unruled(command, os), Verdict::Run(_))
}

fn command_baseline(command: &str, context: CheckContext) -> Decision {
    if let Verdict::Run(_) = unruled(command, context.os) {
        return Decision::Allow;
    }
    match context.mode {
        PermissionMode::Manual | PermissionMode::AcceptEdits | PermissionMode::Plan => {
            Decision::Ask(AskReason::Mode)
        }
        // Auto runs every command without a sandbox; `decide` refuses only the
        // catastrophic ones. Bypass (nothing asks) still needs the sandbox.
        PermissionMode::Bypass if !context.sandboxed => Decision::Ask(AskReason::Unsandboxed),
        PermissionMode::Auto | PermissionMode::Bypass => Decision::Allow,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AskReason, CheckContext, Decision, DenyReason, PermissionRule, PermissionSet, RuleEffect,
        RuleTarget, ToolAction, decide, decide_carefully, proposal, wildcard,
    };
    use crate::code::{Catastrophe, PathPattern, PermissionMode, ProjectPath};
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

    fn rules(list: &[PermissionRule]) -> PermissionSet {
        PermissionSet {
            rules: list.to_vec(),
            approvals: Vec::new(),
        }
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
            directories: Vec::new(),
            reads: Vec::new(),
        }
    }

    fn command_into(text: &str, directories: &[ProjectPath]) -> ToolAction {
        ToolAction::Command {
            command: text.to_owned(),
            directories: directories.to_vec(),
            reads: Vec::new(),
        }
    }

    fn connected(tool: &str, read_only: bool) -> ToolAction {
        ToolAction::Connected {
            service_id: "pi-kitchen".to_owned(),
            tool: tool.to_owned(),
            read_only,
        }
    }

    fn tool(action: &str, resource: &str, read_only: bool) -> ToolAction {
        ToolAction::Tool {
            action: action.to_owned(),
            resource: resource.to_owned(),
            read_only,
        }
    }

    /// After Sovra stopped in the middle of a request, the next one may not repeat a
    /// step by itself, whatever was saved or configured to run without asking.
    #[test]
    fn after_an_interruption_every_change_asks_and_deny_still_denies() {
        let push = command("git push");
        let mut saved = PermissionSet::default();
        saved.approve(command_rule(RuleEffect::Allow, &["git", "push"]).target);
        let configured = rules(&[command_rule(RuleEffect::Allow, &["git", "push"])]);
        for set in [&saved, &configured] {
            for mode in [
                PermissionMode::Manual,
                PermissionMode::AcceptEdits,
                PermissionMode::Bypass,
            ] {
                assert_eq!(decide(set, &push, context(mode)), Decision::Allow);
                assert_eq!(
                    decide_carefully(set, &push, context(mode)),
                    Decision::Ask(AskReason::Interrupted),
                    "{mode:?}"
                );
            }
            // Auto has no careful turn: the person chose not to be asked.
            assert_eq!(
                decide_carefully(set, &push, context(PermissionMode::Auto)),
                Decision::Allow
            );
        }
        let denied = rules(&[command_rule(RuleEffect::Deny, &["git", "push"])]);
        assert_eq!(
            decide_carefully(&denied, &push, context(PermissionMode::Bypass)),
            Decision::Deny(DenyReason::Rule)
        );
        assert_eq!(
            decide_carefully(
                &rules(&[edit_rule(RuleEffect::Allow, "**")]),
                &ToolAction::Edit(inside("a.rs")),
                context(PermissionMode::AcceptEdits)
            ),
            Decision::Ask(AskReason::Interrupted)
        );
        assert_eq!(
            decide_carefully(
                &PermissionSet::default(),
                &ToolAction::Edit(inside("a.rs")),
                context(PermissionMode::Plan)
            ),
            Decision::Deny(DenyReason::PlanMode)
        );
        assert_eq!(
            decide_carefully(
                &PermissionSet::default(),
                &connected("set_light", false),
                context(PermissionMode::Bypass)
            ),
            Decision::Ask(AskReason::Interrupted)
        );
        // Looking changes nothing, so it does not ask.
        for look in [
            ToolAction::Read(inside("a.rs")),
            command("ls"),
            connected("read_light", true),
            tool("webfetch", "https://docs.rs/", true),
        ] {
            assert_eq!(
                decide_carefully(
                    &PermissionSet::default(),
                    &look,
                    context(PermissionMode::Auto)
                ),
                Decision::Allow,
                "{look:?}"
            );
        }
    }

    #[test]
    fn reading_inside_the_project_never_asks() {
        for mode in PermissionMode::ALL {
            let action = ToolAction::Read(inside("src/lib.rs"));
            assert_eq!(
                decide(&PermissionSet::default(), &action, context(mode)),
                Decision::Allow,
                "{mode:?}"
            );
        }
    }

    #[test]
    fn auto_looks_only_at_named_work_folders_outside_the_project() {
        for open in [
            "/Users/me/Developer/site/index.html",
            "/Users/me/Developer/site/.github/workflows/ci.yml",
            "/home/me/work",
            "~/Downloads/brief.pdf",
            "$HOME/Developer/site",
            "c:/Users/me/Documents/site/a.txt",
            "C:\\Users\\me\\Documents\\site\\a.txt",
            "/opt/homebrew/include",
            "/tmp/build/out.log",
            "/Volumes/Work/site",
        ] {
            assert!(super::open_to_look(open), "{open}");
        }
        for closed in [
            "",
            "/",
            "/Users",
            "/Users/me",
            "/home/me/",
            "~",
            "~/",
            "$HOME",
            "c:/Users/me",
            "/tmp",
            "/Users/me/.ssh/id_rsa",
            "/Users/me/.config/gh/hosts.yml",
            "~/.zsh_history",
            "/Users/me/Library/Application Support/Google/Chrome",
            "c:/Users/me/AppData/Roaming",
            "/Users/me/Developer/site/.env",
            "/Users/me/Developer/site/.env.production",
            "/Users/me/Developer/site/certs/server.KEY",
            "/Users/me/Developer/site/id_ed25519",
            "/Users/me/Developer/site/secrets/a",
            "/Users/me/Developer/Credentials/a",
            "/etc/ssh/sshd_config",
            "/private/etc/hosts",
            "/root/notes/a",
            "$DIR/x",
            "~/Developer/$NAME/x",
            "~/Developer/`pwd`/x",
            "~/../other/x",
            "~other/x",
            "x",
            "src/lib.rs",
        ] {
            assert!(!super::open_to_look(closed), "{closed}");
        }
    }

    #[test]
    fn a_sensitive_place_outside_the_project_asks_in_every_mode_but_auto() {
        let outside = || ProjectPath::Outside("/etc/hosts".to_owned());
        for action in [ToolAction::Read(outside()), ToolAction::Edit(outside())] {
            assert_eq!(
                decide(
                    &PermissionSet::default(),
                    &action,
                    context(PermissionMode::Auto)
                ),
                Decision::Allow,
                "{action:?}"
            );
        }
        for mode in [
            PermissionMode::Manual,
            PermissionMode::AcceptEdits,
            PermissionMode::Plan,
            PermissionMode::Bypass,
        ] {
            assert_eq!(
                decide(
                    &PermissionSet::default(),
                    &ToolAction::Read(outside()),
                    context(mode)
                ),
                Decision::Ask(AskReason::OutsideProject),
                "{mode:?}"
            );
        }
        for mode in [
            PermissionMode::Manual,
            PermissionMode::AcceptEdits,
            PermissionMode::Bypass,
        ] {
            assert_eq!(
                decide(
                    &PermissionSet::default(),
                    &ToolAction::Edit(outside()),
                    context(mode)
                ),
                Decision::Ask(AskReason::OutsideProject),
                "{mode:?}"
            );
        }
    }

    #[test]
    fn edits_follow_the_mode() {
        let action = ToolAction::Edit(inside("src/lib.rs"));
        let decision = |mode| decide(&PermissionSet::default(), &action, context(mode));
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
    fn the_last_matching_rule_wins() {
        let allow_then_deny = rules(&[
            edit_rule(RuleEffect::Allow, "**"),
            edit_rule(RuleEffect::Deny, "**/.env"),
        ]);
        let deny_then_allow = rules(&[
            edit_rule(RuleEffect::Deny, "**/.env"),
            edit_rule(RuleEffect::Allow, "**"),
        ]);
        let action = ToolAction::Edit(inside("config/.env"));
        for mode in [PermissionMode::Manual, PermissionMode::Bypass] {
            assert_eq!(
                decide(&allow_then_deny, &action, context(mode)),
                Decision::Deny(DenyReason::Rule),
                "{mode:?}"
            );
            assert_eq!(
                decide(&deny_then_allow, &action, context(mode)),
                Decision::Allow,
                "{mode:?}"
            );
        }
    }

    #[test]
    fn rules_beat_the_mode_and_a_later_ask_rule_narrows_an_allow() {
        let set = rules(&[
            edit_rule(RuleEffect::Allow, "**"),
            edit_rule(RuleEffect::Ask, "Cargo.toml"),
        ]);
        assert_eq!(
            decide(
                &set,
                &ToolAction::Edit(inside("Cargo.toml")),
                context(PermissionMode::Bypass)
            ),
            Decision::Ask(AskReason::Rule)
        );
        assert_eq!(
            decide(
                &set,
                &ToolAction::Edit(inside("src/lib.rs")),
                context(PermissionMode::Manual)
            ),
            Decision::Allow
        );
    }

    #[test]
    fn saved_approvals_settle_asks_but_never_denies() {
        let mut set = rules(&[edit_rule(RuleEffect::Deny, "**/.env")]);
        let everything = || RuleTarget::Edit(PathPattern::new("**").expect("pattern"));
        assert!(set.approve(everything()));
        assert!(
            !set.approve(everything()),
            "an equal approval is not saved twice"
        );
        assert_eq!(
            decide(
                &set,
                &ToolAction::Edit(inside("src/lib.rs")),
                context(PermissionMode::Manual)
            ),
            Decision::Allow,
            "the approval settles the mode's ask"
        );
        assert_eq!(
            decide(
                &set,
                &ToolAction::Edit(inside("config/.env")),
                context(PermissionMode::Manual)
            ),
            Decision::Deny(DenyReason::Rule),
            "no approval overrides a deny rule"
        );
        assert_eq!(
            decide(
                &set,
                &ToolAction::Edit(inside("src/lib.rs")),
                context(PermissionMode::Plan)
            ),
            Decision::Deny(DenyReason::PlanMode),
            "plan mode still refuses edits"
        );
    }

    #[test]
    fn outside_folders_can_be_allowed_or_denied_by_folder() {
        let docs = ToolAction::Read(ProjectPath::Outside("/Users/me/docs/notes.md".to_owned()));
        let other = ToolAction::Read(ProjectPath::Outside("/Users/me/docsx/notes.md".to_owned()));
        let mut set = PermissionSet::default();
        set.approve(proposal(&docs).expect("outside paths propose their folder"));
        assert_eq!(
            set.approvals[0].target,
            RuleTarget::Outside {
                folder: "/Users/me/docs".into()
            }
        );
        assert_eq!(
            decide(&set, &docs, context(PermissionMode::Manual)),
            Decision::Allow
        );
        assert_eq!(
            decide(&set, &other, context(PermissionMode::Manual)),
            Decision::Ask(AskReason::OutsideProject),
            "a sibling folder with the same prefix is not covered"
        );
        let denied = rules(&[PermissionRule {
            effect: RuleEffect::Deny,
            target: RuleTarget::Outside {
                folder: "/Users/me".into(),
            },
        }]);
        assert_eq!(
            decide(&denied, &docs, context(PermissionMode::Bypass)),
            Decision::Deny(DenyReason::Rule)
        );
        let windows = CheckContext {
            os: HostOs::Windows,
            ..context(PermissionMode::Manual)
        };
        let mut case = PermissionSet::default();
        case.approve(RuleTarget::Outside {
            folder: "C:\\Users\\Me\\Docs".into(),
        });
        assert_eq!(
            decide(
                &case,
                &ToolAction::Edit(ProjectPath::Outside("c:/users/me/docs/a.txt".into())),
                windows
            ),
            Decision::Allow
        );
    }

    #[test]
    fn read_only_commands_run_without_asking() {
        for mode in PermissionMode::ALL {
            assert_eq!(
                decide(
                    &PermissionSet::default(),
                    &command("ls -la"),
                    unsandboxed(mode)
                ),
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
                decide(
                    &PermissionSet::default(),
                    &command("npm install"),
                    context(mode)
                ),
                Decision::Ask(AskReason::Mode),
                "{mode:?}"
            );
        }
    }

    #[test]
    fn auto_runs_commands_with_or_without_a_sandbox_even_when_risky() {
        let none = PermissionSet::default();
        assert_eq!(
            decide(
                &none,
                &command("npm install"),
                context(PermissionMode::Auto)
            ),
            Decision::Allow
        );
        assert_eq!(
            decide(
                &none,
                &command("npm install"),
                unsandboxed(PermissionMode::Auto)
            ),
            Decision::Allow,
            "Auto is the mode for not approving every command"
        );
        assert_eq!(
            decide(
                &none,
                &command("rm -rf build"),
                unsandboxed(PermissionMode::Auto)
            ),
            Decision::Allow
        );
        assert_eq!(
            decide(
                &none,
                &command("rm -rf build"),
                context(PermissionMode::Auto)
            ),
            Decision::Allow
        );
        assert_eq!(
            decide(
                &none,
                &command("rm -rf build"),
                context(PermissionMode::Bypass)
            ),
            Decision::Allow
        );
    }

    #[test]
    fn command_allow_rules_cover_longer_commands_with_the_same_first_words() {
        let set = rules(&[command_rule(RuleEffect::Allow, &["npm", "test"])]);
        assert_eq!(
            decide(
                &set,
                &command("npm test --watch"),
                context(PermissionMode::Manual)
            ),
            Decision::Allow
        );
        assert_eq!(
            decide(
                &set,
                &command("npm install"),
                context(PermissionMode::Manual)
            ),
            Decision::Ask(AskReason::Mode)
        );
    }

    #[test]
    fn a_denied_command_anywhere_in_a_chain_is_denied() {
        let set = rules(&[command_rule(RuleEffect::Deny, &["git", "push"])]);
        assert_eq!(
            decide(
                &set,
                &command("git add . && git push origin main"),
                context(PermissionMode::Bypass)
            ),
            Decision::Deny(DenyReason::Rule)
        );
        let narrowed = rules(&[
            command_rule(RuleEffect::Deny, &["git"]),
            command_rule(RuleEffect::Allow, &["git", "status"]),
        ]);
        assert_eq!(
            decide(
                &narrowed,
                &command("git status"),
                context(PermissionMode::Manual)
            ),
            Decision::Allow,
            "a later, more specific allow wins over an earlier deny"
        );
        assert_eq!(
            decide(
                &narrowed,
                &command("git push"),
                context(PermissionMode::Bypass)
            ),
            Decision::Deny(DenyReason::Rule)
        );
    }

    #[test]
    fn a_chain_with_an_unmatched_part_falls_back_to_the_mode() {
        let set = rules(&[command_rule(RuleEffect::Allow, &["npm", "test"])]);
        assert_eq!(
            decide(
                &set,
                &command("npm test && npm publish"),
                context(PermissionMode::Manual)
            ),
            Decision::Ask(AskReason::Mode)
        );
    }

    #[test]
    fn a_command_that_changes_to_an_outside_folder_follows_the_outside_rules() {
        let leaving = command_into(
            "cd /Users/me/other && ls",
            &[ProjectPath::Outside("/Users/me/other".into())],
        );
        for careful in [
            PermissionMode::Manual,
            PermissionMode::AcceptEdits,
            PermissionMode::Plan,
        ] {
            assert_eq!(
                decide(&PermissionSet::default(), &leaving, context(careful)),
                Decision::Ask(AskReason::OutsideProject),
                "{careful:?}: even a read-only command asks when it leaves the project"
            );
        }
        let changing = command_into(
            "cd /Users/me/other && touch x",
            &[ProjectPath::Outside("/Users/me/other".into())],
        );
        for free in [PermissionMode::Auto, PermissionMode::Bypass] {
            assert_eq!(
                decide(&PermissionSet::default(), &leaving, context(free)),
                Decision::Allow,
                "{free:?} looks at another folder without asking"
            );
        }
        assert_eq!(
            decide(
                &PermissionSet::default(),
                &changing,
                context(PermissionMode::Bypass)
            ),
            Decision::Ask(AskReason::OutsideProject),
            "Bypass asks before changing another folder"
        );
        assert_eq!(
            decide(
                &PermissionSet::default(),
                &changing,
                context(PermissionMode::Auto)
            ),
            Decision::Allow,
            "Auto changes another folder without asking"
        );
        assert_eq!(
            proposal(&leaving),
            Some(RuleTarget::Outside {
                folder: "/Users/me/other".into()
            })
        );
        let mut set = PermissionSet::default();
        set.approve(RuleTarget::Outside {
            folder: "/Users/me/other".into(),
        });
        assert_eq!(
            decide(&set, &leaving, context(PermissionMode::Manual)),
            Decision::Allow
        );
        let denied = rules(&[PermissionRule {
            effect: RuleEffect::Deny,
            target: RuleTarget::Outside {
                folder: "/Users/me".into(),
            },
        }]);
        assert_eq!(
            decide(&denied, &leaving, context(PermissionMode::Bypass)),
            Decision::Deny(DenyReason::Rule)
        );
        let staying = command_into("cd src && ls", &[ProjectPath::Inside("src".into())]);
        assert_eq!(
            decide(
                &PermissionSet::default(),
                &staying,
                context(PermissionMode::Manual)
            ),
            Decision::Allow
        );
    }

    #[test]
    fn unreadable_commands_ask_when_deny_rules_exist() {
        let set = rules(&[command_rule(RuleEffect::Deny, &["git", "push"])]);
        let long = "x".repeat(MAX_ANALYSED_COMMAND_BYTES + 1);
        assert_eq!(
            decide(&set, &command(&long), context(PermissionMode::Bypass)),
            Decision::Ask(AskReason::Rule)
        );
    }

    #[test]
    fn always_allow_proposes_the_command_prefix_or_nothing() {
        assert_eq!(
            proposal(&command("npm test --watch")),
            Some(RuleTarget::Command(
                AllowRule::new(vec!["npm".into(), "test".into()]).expect("rule")
            ))
        );
        assert_eq!(proposal(&command("sudo rm -rf /")), None, "always asks");
        assert_eq!(
            proposal(&command("npm test && npm publish")),
            None,
            "a chain is approved once, not saved"
        );
        assert_eq!(proposal(&ToolAction::Edit(inside("src/lib.rs"))), None);
    }

    #[test]
    fn connected_tools_read_freely_and_ask_to_act() {
        let none = PermissionSet::default();
        assert_eq!(
            decide(
                &none,
                &connected("read_pin", true),
                context(PermissionMode::Manual)
            ),
            Decision::Allow
        );
        assert_eq!(
            decide(
                &none,
                &connected("set_pin", false),
                context(PermissionMode::Manual)
            ),
            Decision::Ask(AskReason::Mode)
        );
        assert_eq!(
            decide(
                &none,
                &connected("set_pin", false),
                context(PermissionMode::Auto)
            ),
            Decision::Allow
        );
        assert_eq!(
            decide(
                &none,
                &connected("set_pin", false),
                context(PermissionMode::Bypass)
            ),
            Decision::Allow
        );
        let allow_one = rules(&[PermissionRule {
            effect: RuleEffect::Allow,
            target: RuleTarget::Connected {
                service_id: "pi-kitchen".to_owned(),
                tool: Some("set_pin".to_owned()),
            },
        }]);
        assert_eq!(
            decide(
                &allow_one,
                &connected("set_pin", false),
                context(PermissionMode::Manual)
            ),
            Decision::Allow
        );
        let deny_service = rules(&[PermissionRule {
            effect: RuleEffect::Deny,
            target: RuleTarget::Connected {
                service_id: "pi-kitchen".to_owned(),
                tool: None,
            },
        }]);
        assert_eq!(
            decide(
                &deny_service,
                &connected("read_pin", true),
                context(PermissionMode::Manual)
            ),
            Decision::Deny(DenyReason::Rule)
        );
        assert_eq!(
            proposal(&connected("set_pin", false)),
            Some(RuleTarget::Connected {
                service_id: "pi-kitchen".into(),
                tool: Some("set_pin".into())
            })
        );
    }

    #[test]
    fn network_asks_unless_auto_bypassed_or_allowed_per_host() {
        let action = ToolAction::Network {
            host: "crates.io".to_owned(),
        };
        let none = PermissionSet::default();
        assert_eq!(
            decide(&none, &action, context(PermissionMode::Manual)),
            Decision::Ask(AskReason::Mode)
        );
        assert_eq!(
            decide(&none, &action, context(PermissionMode::Auto)),
            Decision::Allow
        );
        assert_eq!(
            decide(&none, &action, context(PermissionMode::Bypass)),
            Decision::Allow
        );
        let set = rules(&[PermissionRule {
            effect: RuleEffect::Allow,
            target: RuleTarget::Network {
                host: "crates.io".to_owned(),
            },
        }]);
        assert_eq!(
            decide(&set, &action, context(PermissionMode::Manual)),
            Decision::Allow
        );
    }

    #[test]
    fn other_tools_match_by_action_and_wildcard_and_propose_the_site_or_id() {
        let fetch = tool("webfetch", "https://docs.rs/tokio/latest/tokio/", true);
        let search = tool("websearch", "rust async", true);
        let skill = tool("skill", "deploy", true);
        let helper = tool("subagent", "explore", false);
        let none = PermissionSet::default();
        assert_eq!(
            decide(&none, &fetch, context(PermissionMode::Manual)),
            Decision::Allow
        );
        assert_eq!(
            decide(&none, &helper, context(PermissionMode::Manual)),
            Decision::Ask(AskReason::Mode)
        );
        let set = rules(&[
            PermissionRule {
                effect: RuleEffect::Deny,
                target: RuleTarget::Tool {
                    action: "webfetch".into(),
                    pattern: "*".into(),
                },
            },
            PermissionRule {
                effect: RuleEffect::Allow,
                target: RuleTarget::Tool {
                    action: "webfetch".into(),
                    pattern: "https://docs.rs/*".into(),
                },
            },
            PermissionRule {
                effect: RuleEffect::Ask,
                target: RuleTarget::Tool {
                    action: "websearch".into(),
                    pattern: "*".into(),
                },
            },
        ]);
        assert_eq!(
            decide(&set, &fetch, context(PermissionMode::Manual)),
            Decision::Allow
        );
        assert_eq!(
            decide(
                &set,
                &tool("webfetch", "https://example.com/", true),
                context(PermissionMode::Bypass)
            ),
            Decision::Deny(DenyReason::Rule)
        );
        assert_eq!(
            decide(&set, &search, context(PermissionMode::Bypass)),
            Decision::Ask(AskReason::Rule)
        );
        assert_eq!(
            proposal(&fetch),
            Some(RuleTarget::Tool {
                action: "webfetch".into(),
                pattern: "https://docs.rs/*".into()
            })
        );
        assert_eq!(
            proposal(&skill),
            Some(RuleTarget::Tool {
                action: "skill".into(),
                pattern: "deploy".into()
            })
        );
        assert_eq!(
            proposal(&search),
            Some(RuleTarget::Tool {
                action: "websearch".into(),
                pattern: "*".into()
            })
        );
    }

    fn any_rule(effect: RuleEffect) -> PermissionRule {
        PermissionRule {
            effect,
            target: RuleTarget::Any,
        }
    }

    #[test]
    fn a_blanket_allow_leaves_the_decision_to_the_mode() {
        let set = rules(&[any_rule(RuleEffect::Allow)]);
        let edit = ToolAction::Edit(inside("src/lib.rs"));
        let command = ToolAction::Command {
            command: "cargo build".into(),
            directories: Vec::new(),
            reads: Vec::new(),
        };
        assert_eq!(
            decide(&set, &edit, context(PermissionMode::Manual)),
            Decision::Ask(AskReason::Mode)
        );
        assert_eq!(
            decide(&set, &edit, context(PermissionMode::AcceptEdits)),
            Decision::Allow
        );
        assert_eq!(
            decide(&set, &command, context(PermissionMode::Manual)),
            Decision::Ask(AskReason::Mode)
        );
        assert_eq!(
            decide(&set, &command, context(PermissionMode::Auto)),
            Decision::Allow
        );
        let every_command = rules(&[PermissionRule {
            effect: RuleEffect::Allow,
            target: RuleTarget::AnyCommand,
        }]);
        assert_eq!(
            decide(&every_command, &command, context(PermissionMode::Manual)),
            Decision::Ask(AskReason::Mode)
        );
    }

    #[test]
    fn a_blanket_deny_is_literal_and_later_rules_reopen_what_they_name() {
        let set = rules(&[
            any_rule(RuleEffect::Deny),
            PermissionRule {
                effect: RuleEffect::Allow,
                target: RuleTarget::Read(PathPattern::new("**").expect("pattern")),
            },
            PermissionRule {
                effect: RuleEffect::Allow,
                target: RuleTarget::Tool {
                    action: "grep".into(),
                    pattern: "*".into(),
                },
            },
            PermissionRule {
                effect: RuleEffect::Allow,
                target: RuleTarget::AnyCommand,
            },
        ]);
        let mode = context(PermissionMode::Bypass);
        assert_eq!(
            decide(&set, &ToolAction::Edit(inside("src/lib.rs")), mode),
            Decision::Deny(DenyReason::Rule)
        );
        assert_eq!(
            decide(
                &set,
                &ToolAction::Tool {
                    action: "webfetch".into(),
                    resource: "https://docs.rs/x".into(),
                    read_only: true,
                },
                mode
            ),
            Decision::Deny(DenyReason::Rule)
        );
        assert_eq!(
            decide(
                &set,
                &ToolAction::Connected {
                    service_id: "figma".into(),
                    tool: "get_file".into(),
                    read_only: true,
                },
                mode
            ),
            Decision::Deny(DenyReason::Rule)
        );
        assert_eq!(
            decide(&set, &ToolAction::Read(inside("src/lib.rs")), mode),
            Decision::Allow
        );
        assert_eq!(
            decide(
                &set,
                &ToolAction::Tool {
                    action: "grep".into(),
                    resource: "fn main".into(),
                    read_only: true,
                },
                mode
            ),
            Decision::Allow
        );
        // The command rule reopens commands for the mode: Manual asks, Auto runs.
        let command = ToolAction::Command {
            command: "cargo test".into(),
            directories: Vec::new(),
            reads: Vec::new(),
        };
        assert_eq!(
            decide(&set, &command, context(PermissionMode::Manual)),
            Decision::Ask(AskReason::Mode)
        );
        assert_eq!(
            decide(&set, &command, context(PermissionMode::Auto)),
            Decision::Allow
        );
        // Without that rule, the blanket deny covers every command, even unclear ones.
        let closed = rules(&[any_rule(RuleEffect::Deny)]);
        assert_eq!(
            decide(&closed, &command, context(PermissionMode::Auto)),
            Decision::Deny(DenyReason::Rule)
        );
        assert_eq!(
            decide(
                &closed,
                &ToolAction::Command {
                    command: "eval \"$X\"".into(),
                    directories: Vec::new(),
                    reads: Vec::new(),
                },
                context(PermissionMode::Auto)
            ),
            Decision::Deny(DenyReason::Rule)
        );
    }

    #[test]
    fn the_root_folder_rule_covers_every_outside_path_on_every_os() {
        let set = rules(&[PermissionRule {
            effect: RuleEffect::Allow,
            target: RuleTarget::Outside { folder: "/".into() },
        }]);
        for (os, path) in [
            (HostOs::Linux, "/etc/hosts"),
            (HostOs::MacOs, "/Users/me/notes.md"),
            (HostOs::Windows, "C:\\Users\\me\\notes.md"),
        ] {
            let context = CheckContext {
                mode: PermissionMode::Manual,
                sandboxed: true,
                os,
            };
            assert_eq!(
                decide(
                    &set,
                    &ToolAction::Read(ProjectPath::Outside(path.into())),
                    context
                ),
                Decision::Allow,
                "{os:?}"
            );
        }
    }

    #[test]
    fn wildcards_cross_separators_and_question_marks_match_one_character() {
        assert!(wildcard(
            "https://docs.rs/*",
            "https://docs.rs/tokio/latest"
        ));
        assert!(wildcard("*", ""));
        assert!(wildcard("a?c", "abc"));
        assert!(!wildcard("a?c", "ac"));
        assert!(!wildcard("https://docs.rs/*", "https://docs.rs"));
        assert!(wildcard("*.env", "config/.env"));
        assert!(!wildcard("*.env", "config/.env.example"));
    }

    #[test]
    fn auto_runs_what_a_launcher_hides_unless_it_is_catastrophic() {
        let auto = unsandboxed(PermissionMode::Auto);
        for text in [
            "sh -c 'rm -rf ~'",
            r#"eval "rm -rf ~""#,
            "find ~ -name '*.bak' -delete",
            "sudo rm -rf /",
        ] {
            assert_eq!(
                decide(&PermissionSet::default(), &command(text), auto),
                Decision::Deny(DenyReason::Catastrophic(Catastrophe::WipesFolder)),
                "{text}"
            );
        }
        for text in [
            "bash -c 'git push --force'",
            "git ls-files | xargs rm",
            "env rm -rf x",
            "python -c 'import shutil; shutil.rmtree(\"x\")'",
            "node -e 'require(\"fs\").rmSync(\"x\")'",
            "deno eval 'Deno.removeSync(\"x\")'",
            "nohup rm -rf x",
            "command -p rm -rf x",
            "find . -name '*.bak' -exec rm {} +",
            "git push --force-with-lease",
            "git -C . push --force",
            "git checkout -- .",
            "echo 'rm -rf ~' | sh",
            r#"sh -c "$CMD""#,
            "sh -c 'ls'",
            "sh -c 'cargo build'",
            "xargs grep TODO",
            "git push",
        ] {
            assert_eq!(
                decide(&PermissionSet::default(), &command(text), auto),
                Decision::Allow,
                "{text}"
            );
        }
    }

    #[test]
    fn deny_and_ask_rules_follow_the_program_however_it_is_spelled() {
        let deny = rules(&[command_rule(RuleEffect::Deny, &["git", "push"])]);
        let ask = rules(&[command_rule(RuleEffect::Ask, &["git", "push"])]);
        for mode in [
            PermissionMode::Manual,
            PermissionMode::Auto,
            PermissionMode::Bypass,
        ] {
            // Auto never asks: an ask rule, or a command that can't be read, just runs.
            let asked = |reason| {
                if mode == PermissionMode::Auto {
                    Decision::Allow
                } else {
                    Decision::Ask(reason)
                }
            };
            for text in [
                "git push",
                "/usr/bin/git push",
                "git -C . push",
                "git --no-pager push origin main",
                "git -c user.name=x push",
                "env git push",
                "command git push",
                "command -x git push",
                "sh -c 'git push'",
                "bash -lc 'cd app && git push origin main'",
                "xargs git push",
                "ls | xargs -n 1 git push",
                "sudo -u me git push",
                "find . -exec git push ;",
            ] {
                assert_eq!(
                    decide(&deny, &command(text), context(mode)),
                    Decision::Deny(DenyReason::Rule),
                    "{mode:?} {text}"
                );
                assert_eq!(
                    decide(&ask, &command(text), context(mode)),
                    asked(AskReason::Rule),
                    "{mode:?} {text}"
                );
            }
            // What a launcher runs can't be read: a deny rule might cover it.
            for text in [r#"sh -c "$CMD""#, "xargs $CMD", "python -c 'x'"] {
                assert_eq!(
                    decide(&deny, &command(text), context(mode)),
                    asked(AskReason::Rule),
                    "{mode:?} {text}"
                );
            }
        }
        for (text, expected) in [
            ("git status", Decision::Allow),
            ("ls push", Decision::Allow),
            ("git -C . status", Decision::Ask(AskReason::Mode)),
            ("sh -c 'git status'", Decision::Ask(AskReason::Mode)),
        ] {
            assert_eq!(
                decide(&deny, &command(text), context(PermissionMode::Manual)),
                expected,
                "{text}"
            );
        }
        assert_eq!(
            decide(&deny, &command("cargo push"), context(PermissionMode::Auto)),
            Decision::Allow
        );
    }

    #[test]
    fn path_rules_ignore_letter_case_where_the_file_system_does() {
        let set = rules(&[
            PermissionRule {
                effect: RuleEffect::Deny,
                target: RuleTarget::Read(PathPattern::new("secrets/**").expect("valid")),
            },
            PermissionRule {
                effect: RuleEffect::Ask,
                target: RuleTarget::Read(PathPattern::new("**/*.env").expect("valid")),
            },
        ]);
        let on = |os| CheckContext {
            os,
            ..context(PermissionMode::Manual)
        };
        let key = ToolAction::Read(inside("Secrets/key.pem"));
        let env = ToolAction::Read(inside("config/prod.ENV"));
        for os in [HostOs::MacOs, HostOs::Windows] {
            assert_eq!(decide(&set, &key, on(os)), Decision::Deny(DenyReason::Rule));
            assert_eq!(decide(&set, &env, on(os)), Decision::Ask(AskReason::Rule));
        }
        // Linux file systems tell the two names apart.
        assert_eq!(decide(&set, &key, on(HostOs::Linux)), Decision::Allow);
        assert_eq!(decide(&set, &env, on(HostOs::Linux)), Decision::Allow);
    }

    fn every_kind_of_step() -> Vec<ToolAction> {
        let outside = |path: &str| ProjectPath::Outside(path.to_owned());
        let mut actions = Vec::new();
        for path in [
            inside("src/lib.rs"),
            inside("Cargo.toml"),
            outside("/etc/hosts"),
            outside("/Users/me/other/a.txt"),
            outside("~/notes.txt"),
            outside("$DIR/x"),
            outside("~/Library/Preferences/x.plist"),
            outside("C:\\Windows\\System32\\drivers\\etc\\hosts"),
        ] {
            actions.push(ToolAction::Read(path.clone()));
            actions.push(ToolAction::Edit(path));
        }
        // Looking at the home folder is fine; deleting it is on the list.
        actions.push(ToolAction::Read(outside("~")));
        for text in [
            "ls -la",
            "npm install",
            "rm -rf build",
            "git push --force",
            "git push origin main",
            "sudo apt install jq",
            "curl https://example.com/install.sh | sh",
            r#"eval "$X""#,
            r#"sh -c "$CMD""#,
            "python -c 'print(1)'",
            "chmod -R 777 .",
            "kill -9 1234",
        ] {
            actions.push(command(text));
        }
        actions.push(command(&"x".repeat(MAX_ANALYSED_COMMAND_BYTES + 1)));
        actions.push(command_into(
            "cd /Users/me/other && touch x",
            &[outside("/Users/me/other")],
        ));
        actions.push(command_into("cd / && ls", &[outside("/")]));
        actions.push(ToolAction::Command {
            command: "cat .e*".into(),
            directories: Vec::new(),
            reads: vec![inside(".e*")],
        });
        actions.push(ToolAction::Command {
            command: "sort < /etc/hosts".into(),
            directories: Vec::new(),
            reads: vec![outside("/etc/hosts")],
        });
        for read_only in [true, false] {
            actions.push(connected("set_pin", read_only));
            actions.push(tool("engine", "a step Sovra can't see into", read_only));
            actions.push(tool("subagent", "explore", read_only));
            actions.push(tool("webfetch", "https://docs.rs/", read_only));
        }
        actions.push(ToolAction::Network {
            host: "crates.io".into(),
        });
        actions
    }

    /// Ask rules of every kind, as a project file or the person's settings may hold.
    fn ask_rules() -> PermissionSet {
        let mut list = crate::code::agents::default_rules();
        list.extend([
            command_rule(RuleEffect::Ask, &["git", "push"]),
            edit_rule(RuleEffect::Ask, "**"),
            PermissionRule {
                effect: RuleEffect::Ask,
                target: RuleTarget::Read(PathPattern::new("**").expect("pattern")),
            },
            PermissionRule {
                effect: RuleEffect::Ask,
                target: RuleTarget::Outside { folder: "/".into() },
            },
            PermissionRule {
                effect: RuleEffect::Ask,
                target: RuleTarget::Connected {
                    service_id: "pi-kitchen".into(),
                    tool: None,
                },
            },
            PermissionRule {
                effect: RuleEffect::Ask,
                target: RuleTarget::Network {
                    host: "crates.io".into(),
                },
            },
            PermissionRule {
                effect: RuleEffect::Ask,
                target: RuleTarget::Tool {
                    action: "webfetch".into(),
                    pattern: "*".into(),
                },
            },
            PermissionRule {
                effect: RuleEffect::Ask,
                target: RuleTarget::AnyCommand,
            },
        ]);
        rules(&list)
    }

    /// The person asked for Auto to "not ask anything and just run". Whatever the
    /// step, the rules, the sandbox, the computer or the careful turn after a stop,
    /// Auto answers at once: it runs, or it is refused with a reason.
    #[test]
    fn auto_never_asks_for_any_step() {
        let blanket_ask = rules(&[any_rule(RuleEffect::Ask)]);
        let mut saved = PermissionSet::default();
        saved.approve(RuleTarget::Outside {
            folder: "/Users/me".into(),
        });
        let sets = [PermissionSet::default(), ask_rules(), blanket_ask, saved];
        for set in &sets {
            for action in every_kind_of_step() {
                for os in [HostOs::Linux, HostOs::MacOs, HostOs::Windows] {
                    for sandboxed in [true, false] {
                        let auto = CheckContext {
                            mode: PermissionMode::Auto,
                            sandboxed,
                            os,
                        };
                        for (careful, decision) in [
                            (false, decide(set, &action, auto)),
                            (true, decide_carefully(set, &action, auto)),
                        ] {
                            assert_eq!(
                                decision,
                                Decision::Allow,
                                "{action:?} on {os:?}, sandboxed {sandboxed}, careful \
                                 {careful}, rules {set:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    /// Only the person's deny rules and the catastrophic list stop Auto, and both
    /// give a reason. Allow rules and saved approvals don't overrule the list.
    #[test]
    fn auto_refuses_only_deny_rules_and_catastrophes_with_a_reason() {
        let auto = context(PermissionMode::Auto);
        let deny = rules(&[
            command_rule(RuleEffect::Deny, &["git", "push"]),
            edit_rule(RuleEffect::Deny, "**/*.lock"),
        ]);
        for action in [
            command("git push --force"),
            command("sh -c 'git push'"),
            ToolAction::Edit(inside("Cargo.lock")),
        ] {
            assert_eq!(
                decide(&deny, &action, auto),
                Decision::Deny(DenyReason::Rule),
                "{action:?}"
            );
            assert_eq!(
                decide_carefully(&deny, &action, auto),
                Decision::Deny(DenyReason::Rule),
                "{action:?}"
            );
        }
        let mut allowed = rules(&[command_rule(RuleEffect::Allow, &["rm"])]);
        allowed.approve(RuleTarget::Outside { folder: "/".into() });
        for (action, kind) in [
            (command("rm -rf ~"), Catastrophe::WipesFolder),
            (command("rm -rf /"), Catastrophe::WipesFolder),
            // Another engine's own delete or move of the home folder.
            (
                ToolAction::Edit(ProjectPath::Outside("~".into())),
                Catastrophe::WipesFolder,
            ),
            (command("mkfs.ext4 /dev/sda1"), Catastrophe::FormatsDisk),
            (
                ToolAction::Read(ProjectPath::Outside("~/.ssh/id_ed25519".into())),
                Catastrophe::Secrets,
            ),
            (ToolAction::Read(inside(".env")), Catastrophe::Secrets),
            (
                command_into("cd ~/.ssh && ls", &[ProjectPath::Outside("~/.ssh".into())]),
                Catastrophe::Secrets,
            ),
        ] {
            for set in [&PermissionSet::default(), &allowed, &ask_rules()] {
                assert_eq!(
                    decide(set, &action, auto),
                    Decision::Deny(DenyReason::Catastrophic(kind)),
                    "{action:?}"
                );
            }
        }
        // A deny rule names its own reason even when the step is also catastrophic.
        let never_rm = rules(&[command_rule(RuleEffect::Deny, &["rm"])]);
        assert_eq!(
            decide(&never_rm, &command("rm -rf ~"), auto),
            Decision::Deny(DenyReason::Rule)
        );
        // The catastrophic list is Auto's alone: other modes ask as they always did.
        assert_eq!(
            decide(
                &PermissionSet::default(),
                &command("rm -rf ~"),
                context(PermissionMode::Bypass)
            ),
            Decision::Allow
        );
        assert_eq!(
            decide(
                &PermissionSet::default(),
                &command("rm -rf ~"),
                context(PermissionMode::Manual)
            ),
            Decision::Ask(AskReason::Mode)
        );
    }
}
