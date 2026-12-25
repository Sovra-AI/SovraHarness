//! Resolve explicit skills before routing, model calls or attachment extraction.

use async_channel::Sender;
use sovra_core::Event;
use sovra_core::skills::{
    Skill, SkillCatalog, SkillCommand, SkillError, SkillEvent, SkillKind, SkillStore,
};
use std::collections::BTreeSet;
use std::sync::Arc;
use tokio::sync::{RwLock, watch};

use sovra_core::skills::WorkflowSkill;

/// What the skills and the workflows tell each other, so that a workflow's shortcut never
/// has a skill's name.
pub(crate) struct Shortcuts {
    /// Every name and alias of a skill. `None` until the skills were read once: a workflow
    /// is not given a name before that, because the skill it belongs to may be on its way.
    pub(crate) taken: watch::Sender<Option<BTreeSet<String>>>,
    /// The workflows that have a shortcut, as the desk last knew them.
    pub(crate) workflows: watch::Receiver<Arc<Vec<WorkflowSkill>>>,
}

enum LibraryCommand {
    Skill(SkillCommand),
    Plugin(
        sovra_core::plugins::PluginCommand,
        Option<crate::plugins::workspace::ChangeGuard>,
    ),
}

pub(crate) struct SkillsRuntime {
    pub(crate) workspaces: crate::plugins::workspace::Workspaces,
    pub(crate) resources: Option<Arc<dyn sovra_core::skills::SkillResources>>,
    pub(crate) catalog: Arc<RwLock<Arc<SkillCatalog>>>,
    commands: Sender<LibraryCommand>,
    events: Sender<Event>,
    task: tokio::task::JoinHandle<()>,
    /// Puts the workflows' shortcuts into the catalogue whenever they change.
    following: tokio::task::JoinHandle<()>,
}

impl SkillsRuntime {
    pub(crate) fn start(
        store: Option<Arc<dyn SkillStore>>,
        plugin_services: crate::plugins::PluginServices,
        shortcuts: Shortcuts,
        events: Sender<Event>,
        host_commands: Sender<sovra_core::Command>,
        handle: &tokio::runtime::Handle,
    ) -> Self {
        let crate::plugins::PluginServices {
            store: plugins,
            hosts,
            github,
            engine,
            code,
        } = plugin_services;
        let workspaces = crate::plugins::workspace::Workspaces::start(
            plugins.clone(),
            Arc::clone(&code),
            events.clone(),
            host_commands,
            handle,
        );
        let resources = (store.is_some() || plugins.is_some()).then(|| {
            Arc::new(ResourceReader {
                skills: store.clone(),
                plugins: plugins.clone(),
            }) as Arc<dyn sovra_core::skills::SkillResources>
        });
        let (commands, receiver) = async_channel::bounded(32);
        let catalog = Arc::new(RwLock::new(Arc::new(SkillCatalog::default())));
        let Shortcuts { taken, workflows } = shortcuts;
        if resources.is_none() {
            // Nothing is read from anywhere: the built-in skills are all there are.
            taken.send_replace(Some(SkillCatalog::default().taken_names()));
        }
        let following = handle.spawn(follow_workflows(
            workflows,
            Arc::clone(&catalog),
            events.clone(),
        ));
        let current = catalog.clone();
        let output = events.clone();
        let task = handle.spawn(async move {
            let mut session = crate::plugins::PluginSession::new(hosts, github);
            while let Ok(mut command) = receiver.recv().await {
                let confirm_name = match &command {
                    LibraryCommand::Skill(SkillCommand::ConfirmHelper { name }) => {
                        Some(name.clone())
                    }
                    _ => None,
                };
                if let Some(name) = confirm_name {
                    let mining = Arc::clone(&code);
                    match tokio::task::spawn_blocking(move || mining.confirm_helper(&name)).await {
                        Ok(Ok(skill)) => {
                            command = LibraryCommand::Skill(SkillCommand::Save(Box::new(skill)));
                        }
                        Ok(Err(message)) => {
                            let _ = output
                                .send(Event::Skills(SkillEvent::Found {
                                    message,
                                    offer: None,
                                }))
                                .await;
                            continue;
                        }
                        Err(_) => {
                            let _ = output
                                .send(Event::Skills(SkillEvent::Found {
                                    message: sovra_core::mining::COULD_NOT_LOOK.into(),
                                    offer: None,
                                }))
                                .await;
                            continue;
                        }
                    }
                }
                if let LibraryCommand::Skill(SkillCommand::RecommendHelper) = &command {
                    let mining = Arc::clone(&code);
                    let helpers = helper_names(&current).await;
                    let report =
                        tokio::task::spawn_blocking(move || mining.recommend_for_person(&helpers))
                            .await
                            .unwrap_or_else(|_| missed_look());
                    let _ = output
                        .send(Event::Skills(SkillEvent::Found {
                            message: report.message,
                            offer: None,
                        }))
                        .await;
                    continue;
                }
                if let LibraryCommand::Skill(SkillCommand::LabelTeaching) = &command {
                    let mining = Arc::clone(&code);
                    let report = tokio::task::spawn_blocking(move || mining.teaching_for_person())
                        .await
                        .unwrap_or_else(|_| missed_look());
                    let _ = output
                        .send(Event::Skills(SkillEvent::Found {
                            message: report.message,
                            offer: None,
                        }))
                        .await;
                    continue;
                }
                if let LibraryCommand::Skill(SkillCommand::Discover { query }) = &command {
                    let query = query.clone();
                    let mining = Arc::clone(&code);
                    let helpers = helper_names(&current).await;
                    let report = match tokio::task::spawn_blocking(move || {
                        mining.discover_for_person(&query, &helpers)
                    })
                    .await
                    {
                        Ok(report) => report,
                        Err(_) => sovra_core::mining::DiscoveryReport {
                            message: sovra_core::mining::COULD_NOT_LOOK.into(),
                            starts_training: false,
                            leaves_computer: false,
                            insight_count: 0,
                            offer: None,
                        },
                    };
                    // Discovery only reports measures. It does not start training
                    // or send the history anywhere.
                    let _ = output
                        .send(Event::Skills(SkillEvent::Found {
                            message: report.message,
                            offer: report.offer,
                        }))
                        .await;
                    continue;
                }
                let _change = match &mut command {
                    LibraryCommand::Plugin(_, change) => change.take(),
                    LibraryCommand::Skill(_) => None,
                };
                let plugin_command = matches!(&command, LibraryCommand::Plugin(..));
                let refresh = matches!(&command, LibraryCommand::Skill(SkillCommand::Refresh));
                let saved = match &command {
                    LibraryCommand::Skill(SkillCommand::Save(skill)) => Some(skill.clone()),
                    LibraryCommand::Skill(_) | LibraryCommand::Plugin(..) => None,
                };
                let mut discovered = None;
                let result = match command {
                    LibraryCommand::Plugin(command, _) => {
                        let _ = output
                            .send(Event::Plugins(sovra_core::plugins::PluginEvent::Busy))
                            .await;
                        if let Some(plugins) = plugins.clone() {
                            crate::plugins::handle(command, plugins, store.clone(), &mut session)
                                .await
                                .map(|(_, found)| {
                                    discovered = found;
                                })
                        } else {
                            Err(SkillError(
                                "Plugin storage is unavailable in this session.".into(),
                            ))
                        }
                    }
                    LibraryCommand::Skill(command) => {
                        let store = store.clone();
                        let plugins = plugins.clone();
                        tokio::task::spawn_blocking(move || {
                            update_skill(command, store.as_deref(), plugins.as_deref())
                        })
                        .await
                        .map_err(|_| {
                            SkillError("The skill storage worker stopped unexpectedly.".into())
                        })
                        .and_then(|result| result)
                    }
                };
                let result = match result {
                    Ok(()) => {
                        let store = store.clone();
                        let plugins = plugins.clone();
                        let engine = engine.clone();
                        let code = Arc::clone(&code);
                        tokio::task::spawn_blocking(move || {
                            let library = plugins
                                .as_ref()
                                .map(|store| store.load())
                                .transpose()?
                                .unwrap_or_default();
                            let mut listing = crate::plugins::listing(
                                store.as_deref(),
                                &library,
                                plugins.as_deref(),
                                crate::plugins::Admission::Recover,
                            )?;
                            // Switched-on code plugins follow the same library, so
                            // their tools appear and disappear with the plugin.
                            if let Some(plugins) = plugins.as_deref() {
                                listing.issues.extend(code.refresh(
                                    &library,
                                    plugins,
                                    engine.as_deref(),
                                ));
                            }
                            if refresh
                                && let Some(store) = &plugins
                                && let Err(error) = store.remove_unused(&library)
                            {
                                listing.issues.push(format!(
                                    "Could not clean up unused plugin packages: {error}"
                                ));
                            }
                            Ok::<_, SkillError>((listing, library))
                        })
                        .await
                        .map_err(|_| {
                            SkillError("The skill library worker stopped unexpectedly.".into())
                        })
                        .and_then(|result| result)
                    }
                    Err(error) => Err(error),
                };
                match result {
                    Ok((listing, library)) => {
                        let mut all = sovra_core::skills::builtin_skills();
                        all.extend(listing.skills);
                        match SkillCatalog::new(all.clone()) {
                            Ok(mut catalog) => {
                                {
                                    // The skills were read again; the workflows are as they
                                    // were.
                                    let mut shown = current.write().await;
                                    catalog.set_workflows(shown.workflows().to_vec());
                                    *shown = Arc::new(catalog);
                                }
                                let _ = output
                                    .send(Event::Skills(SkillEvent::Loaded {
                                        skills: all,
                                        issues: listing.issues,
                                    }))
                                    .await;
                                if plugins.is_some() {
                                    let _ = output
                                        .send(Event::Plugins(
                                            sovra_core::plugins::PluginEvent::Loaded(library),
                                        ))
                                        .await;
                                }
                                if let Some(event) = discovered {
                                    let _ = output.send(Event::Plugins(event)).await;
                                }
                                if let Some(skill) = saved {
                                    let _ =
                                        output.send(Event::Skills(SkillEvent::Saved(skill))).await;
                                }
                            }
                            Err(error) => {
                                let _ = output
                                    .send(Event::Skills(SkillEvent::Error(error.to_string())))
                                    .await;
                            }
                        }
                        say_taken(&taken, &current).await;
                    }
                    Err(error) => {
                        // The skills that are here are all there will be for now, and the
                        // workflows do not wait for others.
                        say_taken(&taken, &current).await;
                        let event = if plugin_command {
                            Event::Plugins(sovra_core::plugins::PluginEvent::Error(
                                error.to_string(),
                            ))
                        } else {
                            Event::Skills(SkillEvent::Error(error.to_string()))
                        };
                        let _ = output.send(event).await;
                    }
                }
            }
        });
        Self {
            workspaces,
            resources,
            catalog,
            commands,
            events,
            task,
            following,
        }
    }

    pub(crate) fn send(&self, command: SkillCommand) {
        if self
            .commands
            .try_send(LibraryCommand::Skill(command))
            .is_err()
        {
            let _ = self.events.try_send(Event::Skills(SkillEvent::Error(
                "Too many skill updates are pending. Wait briefly and try again.".into(),
            )));
        }
    }

    pub(crate) fn send_plugin(&self, command: sovra_core::plugins::PluginCommand) {
        if let sovra_core::plugins::PluginCommand::Workspace(command) = command {
            self.workspaces.send(command);
            return;
        }
        let change = self.workspaces.before_plugin_change(&command);
        if self
            .commands
            .try_send(LibraryCommand::Plugin(command, change))
            .is_err()
        {
            let _ = self
                .events
                .try_send(Event::Plugins(sovra_core::plugins::PluginEvent::Error(
                    "Too many plugin updates are pending. Wait briefly and try again.".into(),
                )));
        }
    }
}

/// Tells the workflows which names are the skills', when that has changed.
async fn say_taken(
    taken: &watch::Sender<Option<BTreeSet<String>>>,
    catalog: &RwLock<Arc<SkillCatalog>>,
) {
    let names = Some(catalog.read().await.taken_names());
    taken.send_if_modified(|told| {
        let news = *told != names;
        if news {
            *told = names;
        }
        news
    });
}

/// Keeps the workflows' shortcuts in the catalogue as the desk names them, and says so.
async fn follow_workflows(
    mut workflows: watch::Receiver<Arc<Vec<WorkflowSkill>>>,
    catalog: Arc<RwLock<Arc<SkillCatalog>>>,
    events: Sender<Event>,
) {
    while workflows.changed().await.is_ok() {
        let now = Arc::clone(&workflows.borrow_and_update());
        {
            let mut shown = catalog.write().await;
            let mut next = SkillCatalog::clone(&shown);
            next.set_workflows(now.to_vec());
            *shown = Arc::new(next);
        }
        let told = Event::Skills(SkillEvent::Workflows(now.to_vec()));
        if events.send(told).await.is_err() {
            return;
        }
    }
}

async fn helper_names(catalog: &Arc<RwLock<Arc<SkillCatalog>>>) -> Vec<String> {
    catalog
        .read()
        .await
        .skills()
        .iter()
        .filter(|skill| skill.enabled)
        .map(|skill| skill.name.clone())
        .collect()
}

fn missed_look() -> sovra_core::mining::DiscoveryReport {
    sovra_core::mining::DiscoveryReport {
        message: sovra_core::mining::COULD_NOT_LOOK.into(),
        starts_training: false,
        leaves_computer: false,
        insight_count: 0,
        offer: None,
    }
}

fn update_skill(
    command: SkillCommand,
    store: Option<&dyn SkillStore>,
    plugins: Option<&dyn sovra_core::plugins::PluginStore>,
) -> Result<(), SkillError> {
    if matches!(command, SkillCommand::Refresh) {
        return Ok(());
    }
    let store = store
        .ok_or_else(|| SkillError("User skill storage is unavailable in this session.".into()))?;
    let library = plugins
        .map(sovra_core::plugins::PluginStore::load)
        .transpose()?
        .unwrap_or_default();
    let owned: Vec<_> =
        crate::plugins::listing(None, &library, plugins, crate::plugins::Admission::Recover)?
            .skills;
    let name = match &command {
        SkillCommand::Save(skill) => Some(skill.name.as_str()),
        SkillCommand::Remove { name } | SkillCommand::SetEnabled { name, .. } => {
            Some(name.as_str())
        }
        SkillCommand::Refresh
        | SkillCommand::Import { .. }
        | SkillCommand::Discover { .. }
        | SkillCommand::RecommendHelper
        | SkillCommand::LabelTeaching
        | SkillCommand::ConfirmHelper { .. } => None,
    };
    if name.is_some_and(|name| owned.iter().any(|skill| skill.name == name)) {
        return Err(SkillError(
            "Manage this skill through its plugin on the Skills page.".into(),
        ));
    }
    match command {
        SkillCommand::Refresh => {}
        SkillCommand::Save(skill) => {
            let mut candidates = sovra_core::skills::builtin_skills();
            candidates.extend(
                store
                    .list()?
                    .skills
                    .into_iter()
                    .filter(|old| old.name != skill.name),
            );
            candidates.extend(owned);
            candidates.push(*skill.clone());
            SkillCatalog::new(candidates)?;
            store.save(&skill)?;
        }
        SkillCommand::Import { directory } => {
            let skill = store.import(&directory)?;
            if let Err(error) = crate::plugins::listing(
                Some(store),
                &library,
                plugins,
                crate::plugins::Admission::ValidateAll,
            ) {
                store.remove(&skill.name)?;
                return Err(error);
            }
        }
        SkillCommand::Remove { name } => store.remove(&name)?,
        SkillCommand::Discover { .. }
        | SkillCommand::RecommendHelper
        | SkillCommand::LabelTeaching
        | SkillCommand::ConfirmHelper { .. } => {
            return Err(SkillError(
                "Pattern discovery does not change saved skills.".into(),
            ));
        }
        SkillCommand::SetEnabled { name, enabled } => {
            let mut skill = store
                .list()?
                .skills
                .into_iter()
                .find(|skill| skill.name == name)
                .ok_or_else(|| SkillError("This user skill is no longer installed.".into()))?;
            skill.enabled = enabled;
            store.save(&skill)?;
        }
    }
    Ok(())
}

impl Drop for SkillsRuntime {
    fn drop(&mut self) {
        self.task.abort();
        self.following.abort();
    }
}

#[derive(Debug)]
struct ResourceReader {
    skills: Option<Arc<dyn SkillStore>>,
    plugins: Option<Arc<dyn sovra_core::plugins::PluginStore>>,
}

impl sovra_core::skills::SkillResources for ResourceReader {
    fn read(&self, name: String, path: String) -> sovra_core::skills::SkillResourceFuture {
        let skills = self.skills.clone();
        let plugins = self.plugins.clone();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || {
                // Plugin skills are never folders in the personal skills directory;
                // their files live inside the verified package of a switched-on plugin.
                if name.starts_with("plugin-") {
                    let plugins = plugins.ok_or_else(|| {
                        SkillError("Plugin storage is unavailable in this session.".into())
                    })?;
                    return plugin_resource(plugins.as_ref(), &name, &path);
                }
                skills
                    .ok_or_else(|| SkillError("Skill storage is unavailable.".into()))?
                    .resource(&name, &path)
            })
            .await
            .map_err(|_| SkillError("The skill resource reader stopped unexpectedly.".into()))?
        })
    }
}

fn plugin_resource(
    plugins: &dyn sovra_core::plugins::PluginStore,
    name: &str,
    path: &str,
) -> Result<String, SkillError> {
    for plugin in plugins.load()?.installed.iter().filter(|plugin| {
        // Only the plugin the name points to is opened; each package is
        // verified and parsed on read, and can be a few megabytes.
        plugin.enabled
            && name.starts_with(&sovra_core::plugins::skill_command_prefix(&plugin.entry.id))
    }) {
        let package = plugins.package(&plugin.entry)?;
        if package
            .skills
            .iter()
            .any(|skill| package.skill_command(skill) == name)
        {
            return package
                .resource(name, path)
                .map(str::to_owned)
                .ok_or_else(|| {
                    SkillError(
                        "This skill has no file at that path. Use a path from its file list."
                            .into(),
                    )
                });
        }
    }
    Err(SkillError(
        "This plugin skill is not switched on or no longer installed.".into(),
    ))
}

pub(crate) fn resolve(
    catalog: &SkillCatalog,
    prompt: &str,
) -> Result<(Option<Skill>, String), SkillError> {
    let Some(invocation) = catalog.resolve(prompt)? else {
        return Ok((None, prompt.into()));
    };
    match invocation.skill.kind {
        SkillKind::Action(_) | SkillKind::Workspace { .. } => Err(SkillError(format!(
            "/{} is a workspace action. Choose it from the composer / menu.",
            invocation.skill.name
        ))),
        SkillKind::Procedure => Ok((
            Some(invocation.skill),
            if invocation.arguments.is_empty() {
                "Run the selected skill.".into()
            } else {
                invocation.arguments.into()
            },
        )),
    }
}

pub(crate) fn web_requested(catalog: &SkillCatalog, prompt: &str) -> bool {
    match catalog.resolve(prompt) {
        Ok(Some(invocation)) => {
            sovra_core::is_deep_research_skill(&invocation.skill.name)
                || sovra_core::skill_requests_deep_research(&invocation.skill.tools)
                || invocation
                    .skill
                    .tools
                    .iter()
                    .any(|tool| tool == "web_search" || tool == sovra_core::WEB_SEARCH_AGENT_ID)
        }
        Ok(None) => sovra_core::is_explicit_web_search(prompt),
        Err(_) => false,
    }
}

/// Keep attachments when an explicit procedure needs both sources. Ordinary web
/// turns retain their existing route without loading unrelated session files.
pub(crate) fn web_without_files(catalog: &SkillCatalog, prompt: &str) -> bool {
    web_requested(catalog, prompt)
        && !catalog
            .resolve(prompt)
            .ok()
            .flatten()
            .is_some_and(|invocation| {
                invocation
                    .skill
                    .tools
                    .iter()
                    .any(|tool| tool == "read_attachment")
            })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_skills_override_keyword_routing_and_keep_arguments_separate() {
        assert!(web_requested(
            &SkillCatalog::default(),
            "/search Rust release"
        ));
        assert!(!web_requested(
            &SkillCatalog::default(),
            "/read-files search the web for this phrase"
        ));
        assert!(!web_requested(
            &SkillCatalog::default(),
            "/bogus search the web"
        ));
        let (skill, prompt) =
            resolve(&SkillCatalog::default(), "/table a comparison of A and B").unwrap();
        assert_eq!(skill.unwrap().tools, ["render_table"]);
        assert_eq!(prompt, "a comparison of A and B");
        assert!(resolve(&SkillCatalog::default(), "/models").is_err());
        assert!(resolve(&SkillCatalog::default(), "/web").is_err());
        assert_eq!(
            resolve(&SkillCatalog::default(), "/Users/me/document.txt").unwrap(),
            (None, "/Users/me/document.txt".into())
        );
    }

    #[test]
    fn research_runs_even_after_a_chat_has_files() {
        let catalog = SkillCatalog::default();
        for prompt in [
            "/deep-research home batteries",
            "Please do deep research on home batteries",
        ] {
            assert!(web_without_files(&catalog, prompt));
            let (skill, question) = resolve(&catalog, prompt).unwrap();
            assert_eq!(skill.unwrap().name, "deep-research");
            assert_eq!(question, "home batteries");
        }
        assert!(resolve(&catalog, "/deep-research").is_err());
        assert!(
            resolve(&catalog, "Explain deep research")
                .unwrap()
                .0
                .is_none()
        );
    }

    #[test]
    fn mixed_file_and_web_skills_keep_attachments_on_the_turn() {
        let mut skill = SkillCatalog::default().find("read-files").unwrap().clone();
        skill.name = "compare-sources".into();
        skill.aliases.clear();
        skill.builtin = false;
        skill.tools.push("WebSearchAgent".into());
        let catalog = SkillCatalog::new(vec![skill]).unwrap();
        assert!(web_requested(&catalog, "/compare-sources findings"));
        assert!(!web_without_files(&catalog, "/compare-sources findings"));
        assert!(web_without_files(&SkillCatalog::default(), "/web news"));
        assert!(web_without_files(
            &SkillCatalog::default(),
            "search the web for news"
        ));
    }

    #[derive(Debug)]
    struct OnePlugin {
        library: sovra_core::plugins::PluginLibrary,
        bytes: Vec<u8>,
        opened: std::sync::atomic::AtomicUsize,
    }

    impl sovra_core::plugins::PluginStore for OnePlugin {
        fn workspace_data(
            &self,
            _: &str,
            _: u32,
        ) -> Result<sovra_core::plugins::WorkspaceData, SkillError> {
            Err(SkillError("This fixture has no workspace data.".into()))
        }
        fn save_workspace_data(
            &self,
            _: &str,
            _: u32,
            _: u64,
            _: serde_json::Value,
        ) -> Result<sovra_core::plugins::WorkspaceData, SkillError> {
            Err(SkillError("This fixture has no workspace data.".into()))
        }

        fn load(&self) -> Result<sovra_core::plugins::PluginLibrary, SkillError> {
            Ok(self.library.clone())
        }
        fn save(&self, _: &sovra_core::plugins::PluginLibrary) -> Result<(), SkillError> {
            Ok(())
        }
        fn package(
            &self,
            entry: &sovra_core::plugins::PluginEntry,
        ) -> Result<sovra_core::plugins::PluginPackage, SkillError> {
            self.opened
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            entry.verify_package(&self.bytes)
        }
        fn cache(&self, _: &sovra_core::plugins::PluginEntry, _: &[u8]) -> Result<(), SkillError> {
            Ok(())
        }
        fn remove_unused(
            &self,
            _: &sovra_core::plugins::PluginLibrary,
        ) -> Result<usize, SkillError> {
            Ok(0)
        }
        fn read_skill_file(
            &self,
            _: Option<&str>,
            _: &str,
        ) -> Result<sovra_core::plugins::PluginSkill, SkillError> {
            Err(SkillError("unused".into()))
        }
    }

    fn github_store(enabled: bool) -> (OnePlugin, String) {
        let mut skill = sovra_core::plugins::repository_skill(
            "pdf".into(),
            "PDF",
            "Work with PDF files.",
            "Read reference.md.".into(),
        )
        .expect("valid skill");
        skill
            .resources
            .insert("reference.md".into(), "Page sizes.".into());
        let snapshot = sovra_core::plugins::RepositorySnapshot {
            repository: sovra_core::plugins::GitHubRepository::parse("owner/pdf")
                .expect("valid repository"),
            commit: "0123456789abcdef0123456789abcdef01234567".into(),
            description: None,
            skills: vec![skill],
            manifests: Vec::new(),
            module: None,
            workspace_assets: std::collections::BTreeMap::default(),
            left_out: Vec::new(),
        };
        let (entry, bytes, pin) = snapshot.package().expect("package");
        let command = entry.verify_package(&bytes).expect("verified").skills(true)[0]
            .name
            .clone();
        let library = sovra_core::plugins::PluginLibrary {
            catalog_url: None,
            installed: vec![sovra_core::plugins::InstalledPlugin {
                entry,
                catalog_url: snapshot.repository.web_url(),
                enabled,
                github: Some(pin),
            }],
        };
        let opened = std::sync::atomic::AtomicUsize::new(0);
        (
            OnePlugin {
                library,
                bytes,
                opened,
            },
            command,
        )
    }

    #[test]
    fn plugin_skill_files_are_readable_only_while_the_plugin_is_on() {
        let (store, command) = github_store(true);
        assert_eq!(
            plugin_resource(&store, &command, "reference.md").expect("file"),
            "Page sizes."
        );
        assert!(plugin_resource(&store, &command, "missing.md").is_err());
        let opened = store.opened.load(std::sync::atomic::Ordering::Relaxed);
        assert!(plugin_resource(&store, "plugin-0000000000000000-pdf", "reference.md").is_err());
        assert_eq!(
            store.opened.load(std::sync::atomic::Ordering::Relaxed),
            opened,
            "a skill from another plugin opens no package"
        );
        let (off, command) = github_store(false);
        assert!(plugin_resource(&off, &command, "reference.md").is_err());
    }
}
