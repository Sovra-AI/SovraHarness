//! Skills catalogue: a short list of what Sovra can do, plus a plain form for your own.
//! Persistence goes through the runtime protocol. This view never opens or runs a package.

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    Disableable as _, Icon, Selectable as _, Sizable as _,
    button::ButtonVariants as _,
    checkbox::Checkbox,
    h_flex,
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
    v_flex,
};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Subscription, Task,
    TestSupportExt as _, Window, div, relative,
};
use sovra_core::{
    Command,
    group::{GroupCommand, ShareOffer, Template},
    skills::{Skill, SkillCommand, SkillEvent, SkillKind, WorkflowSkill, valid_name},
};

use crate::{
    RuntimeClient,
    design::{self, SovraStyled as _, Surface, TextRole},
    near_rows::{self, NearRows, row_key},
    shell::Shell,
};

/// A filter chip: everything, or exactly one catalogue section.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum SkillCategoryFilter {
    #[default]
    All,
    Research,
    Files,
    Computer,
    Specialists,
    Presentation,
    Workspace,
    Custom,
    Workflows,
    Plugins,
}

impl SkillCategoryFilter {
    const ALL: [Self; 10] = [
        Self::All,
        Self::Research,
        Self::Files,
        Self::Computer,
        Self::Specialists,
        Self::Presentation,
        Self::Workspace,
        Self::Custom,
        Self::Workflows,
        Self::Plugins,
    ];

    fn id(self) -> &'static str {
        match self {
            Self::All => "skill-filter-all",
            Self::Research => "skill-filter-research",
            Self::Files => "skill-filter-files",
            Self::Computer => "skill-filter-computer",
            Self::Specialists => "skill-filter-specialists",
            Self::Presentation => "skill-filter-presentation",
            Self::Workspace => "skill-filter-workspace",
            Self::Custom => "skill-filter-custom",
            Self::Workflows => "skill-filter-workflows",
            Self::Plugins => "skill-filter-plugins",
        }
    }

    /// The section this chip shows; `None` shows them all.
    fn group(self) -> Option<&'static Group> {
        let key = match self {
            Self::All => return None,
            Self::Research => "Research",
            Self::Files => "Files",
            Self::Computer => "Computer",
            Self::Specialists => "Specialists",
            Self::Presentation => "Presentation",
            Self::Workspace => "Workspace",
            Self::Custom => OWN,
            Self::Workflows => WORKFLOWS,
            Self::Plugins => "Plugins",
        };
        GROUPS.iter().find(|group| group.key == key)
    }

    fn label(self) -> &'static str {
        self.group().map_or("All skills", |group| group.heading)
    }

    fn icon(self) -> IconName {
        self.group()
            .map_or(IconName::LayoutDashboard, |group| group.icon)
    }

    fn matches(self, skill: &Skill) -> bool {
        self.group()
            .is_none_or(|group| group.key == group_key(skill))
    }

    const fn shows_workflows(self) -> bool {
        matches!(self, Self::All | Self::Workflows)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EditorExit {
    Editing,
    ConfirmDiscard,
}

/// Whether a skill was sent to the group and no answer has come back yet.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Sharing {
    Idle,
    Waiting,
}

impl SkillLibrary {
    /// The group's answer to "Share with my group".
    pub(crate) fn group_event(&mut self, event: &sovra_core::group::GroupEvent) {
        use sovra_core::group::GroupEvent;
        if self.sharing == Sharing::Idle {
            return;
        }
        match event {
            GroupEvent::Shared { group_name, .. } => {
                self.notice = format!("Shared with {group_name}.");
            }
            GroupEvent::Problem(problem) => problem.message().clone_into(&mut self.notice),
            _ => return,
        }
        self.sharing = Sharing::Idle;
    }
}

pub(crate) struct SkillLibrary {
    search: Entity<InputState>,
    category: SkillCategoryFilter,
    name: Entity<InputState>,
    title: Entity<InputState>,
    description: Entity<InputState>,
    tools: Entity<InputState>,
    body: Entity<TextareaState>,
    editing: Option<Skill>,
    creating: bool,
    exit: EditorExit,
    scroll: gpui_kit::ScrollHandle,
    rows: NearRows,
    pending_save: Option<Skill>,
    advanced_open: bool,
    /// Draft value of [`Skill::auto_apply`]; saved with the form.
    auto_apply: bool,
    deleting: Option<String>,
    /// A skill was sent to the group and the group has not answered yet.
    sharing: Sharing,
    pub(crate) notice: String,
    /// Width of the skills column, which sets how many cards fit in a row.
    width_class: design::WidthClass,
    picker: Option<Task<()>>,
    _search: Subscription,
}

impl SkillLibrary {
    pub(crate) fn observe_save(&mut self, event: &SkillEvent, cx: &Context<Shell>) {
        let Some(pending) = &self.pending_save else {
            return;
        };
        match event {
            SkillEvent::Saved(saved) if saved.as_ref() == pending => {
                let unchanged = self.title.read(cx).value().trim() == pending.title
                    && self.description.read(cx).value().trim() == pending.description
                    && self.body.read(cx).value().as_ref() == pending.instructions
                    && self
                        .tools
                        .read(cx)
                        .value()
                        .split_whitespace()
                        .eq(pending.tools.iter().map(String::as_str))
                    && self.auto_apply == pending.auto_apply;
                self.editing = self.pending_save.take();
                self.creating = false;
                self.notice = if unchanged {
                    "Saved. Your skill is available under Made by you."
                } else {
                    "The earlier version was saved. Save again to keep your latest changes."
                }
                .into();
            }
            SkillEvent::Error(message) => {
                self.pending_save = None;
                self.notice = format!("Your changes are still here. Try saving again. {message}");
            }
            SkillEvent::Loaded { .. } | SkillEvent::Saved(_) => self.notice = "Saving…".into(),
            SkillEvent::Found { .. } | SkillEvent::Workflows(_) => {}
        }
    }

    pub(crate) fn new(window: &mut Window, cx: &mut Context<Shell>) -> Self {
        let search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("What do you want help with? (e.g. letter, budget, photos, web)…")
        });
        let subscription = cx.subscribe(&search, |_, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        Self {
            search,
            category: SkillCategoryFilter::All,
            name: cx.new(|cx| InputState::new(window, cx).placeholder("e.g. weekly-check-in")),
            title: cx.new(|cx| InputState::new(window, cx).placeholder("e.g. Weekly check-in")),
            description: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("e.g. Summarize my week and suggest 3 priorities")
            }),
            tools: cx.new(|cx| {
                InputState::new(window, cx).placeholder("Optional tool names, separated by spaces")
            }),
            body: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .placeholder("Write step-by-step instructions in your own words…")
                    .auto_grow(3, 8)
            }),
            editing: None,
            creating: false,
            exit: EditorExit::Editing,
            scroll: gpui_kit::ScrollHandle::new(),
            rows: NearRows::default(),
            pending_save: None,
            advanced_open: false,
            auto_apply: true,
            deleting: None,
            sharing: Sharing::Idle,
            notice: String::new(),
            width_class: design::WidthClass::Compact,
            picker: None,
            _search: subscription,
        }
    }

    fn has_changes(&self, cx: &Context<Shell>) -> bool {
        let original = self.editing.as_ref();
        self.name.read(cx).value().trim() != original.map_or("", |skill| &skill.name)
            || self.title.read(cx).value().trim() != original.map_or("", |skill| &skill.title)
            || self.description.read(cx).value().trim()
                != original.map_or("", |skill| &skill.description)
            || self.body.read(cx).value().as_ref()
                != original.map_or("", |skill| &skill.instructions)
            || !self.tools.read(cx).value().split_whitespace().eq(original
                .into_iter()
                .flat_map(|skill| skill.tools.iter().map(String::as_str)))
            || self.auto_apply != original.is_none_or(|skill| skill.auto_apply)
    }

    fn close_editor(&mut self) {
        self.creating = false;
        self.editing = None;
        self.exit = EditorExit::Editing;
        self.notice.clear();
    }

    fn edit(&mut self, skill: Option<Skill>, window: &mut Window, cx: &mut Context<Shell>) {
        if self.pending_save.is_some() {
            return;
        }
        self.exit = EditorExit::Editing;
        self.creating = skill.is_none();
        self.advanced_open = skill.as_ref().is_some_and(|s| !s.tools.is_empty());
        self.auto_apply = skill.as_ref().is_none_or(|s| s.auto_apply);
        for (input, value) in [
            (&self.name, skill.as_ref().map_or("", |skill| &skill.name)),
            (&self.title, skill.as_ref().map_or("", |skill| &skill.title)),
            (
                &self.description,
                skill.as_ref().map_or("", |skill| &skill.description),
            ),
        ] {
            input.update(cx, |input, cx| input.set_value(value, window, cx));
        }
        let tools = skill
            .as_ref()
            .map_or_else(String::new, |skill| skill.tools.join(" "));
        self.tools
            .update(cx, |input, cx| input.set_value(tools, window, cx));
        self.body.update(cx, |input, cx| {
            input.set_value(
                skill.as_ref().map_or("", |skill| &skill.instructions),
                window,
                cx,
            );
        });
        self.editing = skill;
        self.notice.clear();
        cx.notify();
    }

    #[cfg(test)]
    pub(crate) fn confirm_save_for_test(&mut self, cx: &Context<Shell>) {
        let skill = self.pending_save.clone().expect("test submitted a skill");
        self.observe_save(&SkillEvent::Saved(Box::new(skill)), cx);
    }

    #[cfg(test)]
    pub(crate) fn set_editor_fields_for_test(
        &mut self,
        name: &str,
        title: &str,
        description: &str,
        body: &str,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) {
        self.name
            .update(cx, |input, cx| input.set_value(name, window, cx));
        self.title
            .update(cx, |input, cx| input.set_value(title, window, cx));
        self.description
            .update(cx, |input, cx| input.set_value(description, window, cx));
        self.body
            .update(cx, |input, cx| input.set_value(body, window, cx));
    }
}

impl Shell {
    fn save_skill(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let view = &self.skill_library;
        if view.pending_save.is_some() {
            return;
        }
        let mut skill = view.editing.clone().unwrap_or_else(|| Skill {
            name: String::new(),
            title: String::new(),
            description: String::new(),
            category: "Your skills".into(),
            aliases: vec![],
            kind: SkillKind::Procedure,
            instructions: String::new(),
            tools: vec![],
            argument_hint: "<request>".into(),
            requires_input: false,
            enabled: true,
            auto_apply: true,
            builtin: false,
            license: None,
            compatibility: None,
            metadata: std::collections::BTreeMap::new(),
        });
        let raw_title = view.title.read(cx).value().trim().to_owned();
        let raw_name = view.name.read(cx).value().trim().to_owned();
        skill.title = raw_title;
        skill.name = if let Some(original) = &view.editing {
            original.name.clone()
        } else if raw_name.is_empty() {
            self.skills.available_command_name(&skill.title)
        } else if valid_name(&raw_name) {
            raw_name
        } else {
            self.skill_library.notice = "Use lowercase letters, numbers and hyphens for the shortcut, or leave it blank so Sovra can make one.".into();
            cx.notify();
            return;
        };
        if view.creating && self.skills.find(&skill.name).is_some() {
            self.skill_library.notice = "That shortcut is already in use. Leave Shortcut blank to make a new one, or go back and edit the existing skill.".into();
            cx.notify();
            return;
        }
        skill.description = view.description.read(cx).value().trim().into();
        skill.tools = view
            .tools
            .read(cx)
            .value()
            .split_whitespace()
            .map(str::to_owned)
            .collect();
        skill.instructions = view.body.read(cx).value().to_string();
        skill.auto_apply = view.auto_apply;
        match skill.validate() {
            Ok(()) => {
                self.skill_library
                    .name
                    .update(cx, |input, cx| input.set_value(&skill.name, window, cx));
                if cx
                    .global::<RuntimeClient>()
                    .0
                    .send(Command::Skills(SkillCommand::Save(Box::new(skill.clone()))))
                    .is_ok()
                {
                    self.skill_library.exit = EditorExit::Editing;
                    self.skill_library.pending_save = Some(skill);
                    self.skill_library.notice = "Saving…".into();
                } else {
                    self.skill_library.notice =
                        "Sovra could not save right now. Your changes are still here; try again."
                            .into();
                }
                cx.notify();
            }
            Err(error) => {
                self.skill_library.notice = error.to_string();
                cx.notify();
            }
        }
    }

    fn skill_command(&mut self, command: SkillCommand, cx: &mut Context<Self>) {
        self.skill_library.notice = match cx
            .global::<RuntimeClient>()
            .0
            .send(Command::Skills(command))
        {
            Ok(()) => "Updating skills…".into(),
            Err(_) => "The runtime is unavailable. Your draft is still here.".into(),
        };
        cx.notify();
    }

    fn import_skill(&mut self, cx: &mut Context<Self>) {
        if crate::remote_control_view::is_remote_input(cx) {
            self.skill_library.notice = "Import a skill folder directly on this computer.".into();
            cx.notify();
            return;
        }
        let selected = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Import skill folder".into()),
        });
        self.skill_library.picker = Some(cx.spawn(async move |this, cx| {
            let result = selected.await;
            let _ = this.update(cx, |shell, cx| match result {
                Ok(Ok(Some(paths))) => {
                    if let Some(directory) = paths.into_iter().next() {
                        shell.skill_command(SkillCommand::Import { directory }, cx);
                    }
                }
                Ok(Ok(None)) => {}
                _ => {
                    shell.skill_library.notice =
                        "The skill picker could not open. Please try again.".into();
                    cx.notify();
                }
            });
        }));
    }
}

pub(crate) fn render(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let view = &shell.skill_library;
    let query = view.search.read(cx).value().to_string();
    let editing = view.creating || view.editing.is_some();

    v_flex()
        .id("sovra-skills-view")
        .test_support()
        .role(gpui_kit::Role::ScrollView)
        .aria_label("Skills")
        .flex_1()
        .min_w_0()
        .min_h_0()
        .h_full()
        .overflow_y_scroll()
        .track_scroll(&view.scroll)
        .items_center()
        .p(t.space.medium)
        .child(
            v_flex()
                .id("skills-column")
                .test_support()
                .relative()
                .w_full()
                .max_w(t.layout.page_width)
                .min_w_0()
                .mx_auto()
                .flex_shrink_0()
                .gap(t.space.large)
                // The grid follows this column, not the window, so it also fits
                // beside the sidebar and at large text sizes.
                .child(design::width_probe(cx, |shell: &mut Shell| {
                    &mut shell.skill_library.width_class
                }))
                .child(render_header(
                    shell,
                    view,
                    editing,
                    view.pending_save.is_some() || editing,
                    cx,
                ))
                .children((!view.notice.is_empty()).then(|| {
                    div()
                        .id("skill-library-notice")
                        .test_support()
                        .aria_label(view.notice.clone())
                        .w_full()
                        .p(t.space.small)
                        .sovra_surface(Surface::Subtle, cx)
                        .sovra_text(TextRole::Caption, cx)
                        .child(view.notice.clone())
                }))
                .children(
                    (view.exit == EditorExit::ConfirmDiscard).then(|| discard_confirmation(cx)),
                )
                .children(editing.then(|| editor(view, cx)))
                .children((!editing).then(|| render_categories(shell, view, &query, cx)))
                .children((!editing).then(|| render_skills_catalog(shell, view, &query, cx))),
        )
}

/// Page title, the search box and the page's own actions in one welcoming band.
fn render_header(
    shell: &Shell,
    view: &SkillLibrary,
    editing: bool,
    saving: bool,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    // The same number as **All skills** says before anything is searched for.
    let total = shell.skills.skills().len() + shell.workflows_on_skills("").len();
    let tip = format!(
        "{total} skills ready to use. In chat, type / to pick one, or /help to come back here."
    );
    let actions = h_flex()
        .flex_wrap()
        .items_center()
        .gap(t.space.small)
        .child(
            design::primary_button("skill-create", "Add your own", cx)
                .disabled(saving)
                .icon(IconName::Plus)
                .tooltip("Teach Sovra a reusable step-by-step recipe in your own words")
                .on_click(cx.listener(|shell, _, window, cx| {
                    shell.skill_library.edit(None, window, cx);
                })),
        )
        .child(
            design::button("skill-import", "Import", cx)
                .disabled(saving)
                .ghost()
                .icon(IconName::FolderOpen)
                .tooltip("Add a saved skill folder from your computer")
                .on_click(cx.listener(|shell, _, _, cx| shell.import_skill(cx))),
        )
        .child(
            design::button("skill-refresh", "Refresh", cx)
                .disabled(saving)
                .ghost()
                .tooltip("Reload skills from disk")
                .on_click(cx.listener(|shell, _, _, cx| {
                    shell.skill_command(SkillCommand::Refresh, cx);
                })),
        );

    let mut band = v_flex()
        .id("skills-hero")
        .test_support()
        .w_full()
        .min_w_0()
        .gap(t.space.medium)
        .p(t.space.large)
        .sovra_surface(Surface::HeroBanner, cx)
        .rounded(t.radius.panel)
        .child(design::page_header(
            "Skills",
            "Everything Sovra can help with. Pick one and it fills in the chat for you — nothing is sent until you press Send.",
            cx,
        ));
    if !editing {
        band = band.child(
            div().w_full().max_w(t.layout.reading_width).child(
                Input::new(&view.search)
                    .id("skill-search")
                    .aria_label("Search skills")
                    .prefix(
                        Icon::new(IconName::Search)
                            .small()
                            .text_color(t.text_secondary),
                    )
                    .cleanable(true),
            ),
        );
    }
    band.child(
        h_flex()
            .w_full()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(t.space.small)
            .child(actions)
            .child(
                div()
                    .id("skills-tip")
                    .test_support()
                    .aria_label(tip.clone())
                    .min_w_0()
                    .sovra_text(TextRole::Caption, cx)
                    .text_color(t.text_secondary)
                    .child(design::text_with_slash_pills("skills", &tip, cx)),
            ),
    )
}

fn render_categories(
    shell: &Shell,
    view: &SkillLibrary,
    query: &str,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let all_matches = shell.skills.search_all(query);
    let workflows = shell.workflows_on_skills(query).len();

    h_flex()
        .id("skill-category-filters")
        .test_support()
        .w_full()
        .flex_wrap()
        .gap(t.space.compact)
        .children(SkillCategoryFilter::ALL.into_iter().filter_map(|cat| {
            let mut count = all_matches.iter().filter(|s| cat.matches(s)).count();
            if cat.shows_workflows() {
                count += workflows;
            }
            // A group that is only there for some people.
            let own = matches!(
                cat,
                SkillCategoryFilter::Custom | SkillCategoryFilter::Workflows
            );
            if own && count == 0 && view.category != cat {
                return None;
            }
            let selected = view.category == cat;
            let chip = design::button(cat.id(), format!("{} · {count}", cat.label()), cx)
                .small()
                .icon(cat.icon())
                .rounded(t.radius.pill)
                .px(t.space.small)
                .selected(selected)
                .toggled(selected)
                .accessibility_label(if cat == SkillCategoryFilter::Workflows {
                    format!("{}, {count}", cat.label())
                } else {
                    format!("{}, {count} skills", cat.label())
                });
            let chip = if selected {
                chip.primary()
            } else {
                chip.ghost().border_1().border_color(t.material_border)
            };
            Some(chip.on_click(cx.listener(move |shell, _, _, cx| {
                shell.skill_library.category = cat;
                cx.notify();
            })))
        }))
}

/// One catalogue section: which skills it holds and how it introduces itself.
struct Group {
    /// The skill category it gathers; [`OWN`] for skills people made, [`OTHER`]
    /// for built-in categories this page does not know yet.
    key: &'static str,
    heading: &'static str,
    blurb: &'static str,
    icon: IconName,
    tone: fn(&design::TileTokens) -> design::TileTone,
}

const OWN: &str = "Your skills";
/// The group of the workflows that are on. No skill has it, whatever it says of itself.
const WORKFLOWS: &str = "Your workflows";
const OTHER: &str = "";

/// Page order: your own first, everyday helpers next, shortcuts to Sovra's pages last.
const GROUPS: [Group; 10] = [
    Group {
        key: OWN,
        heading: "Made by you",
        blurb: "Recipes you taught Sovra in your own words.",
        icon: IconName::BookOpen,
        tone: |tiles| tiles.categories[4],
    },
    Group {
        key: WORKFLOWS,
        heading: WORKFLOWS,
        blurb: "Tasks from Workflows that you ran or switched on. Run starts one at once, with the same steps every time.",
        icon: IconName::Workflow,
        tone: |tiles| tiles.neutral,
    },
    Group {
        key: "Plugins",
        heading: "From plugins",
        blurb: "Skills from plugins you have turned on.",
        icon: IconName::BookOpen,
        tone: |tiles| tiles.categories[4],
    },
    Group {
        key: "Research",
        heading: "Web search",
        blurb: "Look things up online, with sources you can check.",
        icon: IconName::Globe,
        tone: |tiles| tiles.categories[1],
    },
    Group {
        key: "Files",
        heading: "Files & folders",
        blurb: "Read, find, save and organise your documents.",
        icon: IconName::FileText,
        tone: |tiles| tiles.categories[3],
    },
    Group {
        key: "Computer",
        heading: "Your computer",
        blurb: "Get things done on this computer. Sovra asks before changing anything.",
        icon: IconName::SquareTerminal,
        tone: |tiles| tiles.categories[5],
    },
    Group {
        key: "Specialists",
        heading: "AI helpers",
        blurb: "Experts Sovra calls on for a particular kind of job.",
        icon: IconName::Users,
        tone: |tiles| tiles.categories[2],
    },
    Group {
        key: "Presentation",
        heading: "Tables & cards",
        blurb: "Turn answers into tidy tables and cards.",
        icon: IconName::Table,
        tone: |tiles| tiles.neutral,
    },
    Group {
        key: "Workspace",
        heading: "Quick actions",
        blurb: "Shortcuts that jump straight to a part of Sovra.",
        icon: IconName::Sparkles,
        tone: |tiles| tiles.categories[0],
    },
    Group {
        key: OTHER,
        heading: "More skills",
        blurb: "Other things Sovra can help with.",
        icon: IconName::Sparkles,
        tone: |tiles| tiles.categories[0],
    },
];

fn group_key(skill: &Skill) -> &'static str {
    if skill
        .metadata
        .contains_key(sovra_core::plugins::PLUGIN_METADATA_KEY)
    {
        return "Plugins";
    }
    if !skill.builtin || skill.category == OWN {
        return OWN;
    }
    GROUPS
        .iter()
        .find(|group| ![OTHER, WORKFLOWS].contains(&group.key) && group.key == skill.category)
        .map_or(OTHER, |group| group.key)
}

pub(crate) fn skill_icon(skill: &Skill) -> IconName {
    match skill.name.as_str() {
        "files" | "read-files" | "document-reader" | "document-author" | "documentation" => {
            IconName::FileText
        }
        "index-folder" | "search-files" | "file-catalog" | "file-history" | "map-files"
        | "file-knowledge" => IconName::Database,
        "web-search" | "connections" | "google-workspace" | "microsoft-workspace" => {
            IconName::Globe
        }
        "new" | "team" => IconName::MessageCircle,
        "projects" => IconName::Folder,
        "schedules" | "scheduler" | "todos" => IconName::Calendar,
        "workflows" => IconName::Workflow,
        "table" | "spreadsheet" => IconName::Table,
        "coding" | "execution" | "github" => IconName::Code,
        "notebooklm" => IconName::BookOpen,
        "terminal" => IconName::SquareTerminal,
        "deploy-website" => IconName::Globe,
        "stock-market" | "progress" => IconName::TrendingUp,
        "housing-market" | "housing-advisor" => IconName::House,
        "image-search" | "image-generation" => IconName::Image,
        "artifacts" | "save-artifact" => IconName::LibraryBig,
        "settings" => IconName::Settings,
        "lock" | "encryption" => IconName::Lock,
        "models" => IconName::Box,
        "storage" => IconName::Cloud,
        _ => GROUPS
            .iter()
            .find(|group| group.key == group_key(skill))
            .map_or(IconName::BookOpen, |group| group.icon),
    }
}

/// A rounded coloured square holding an icon; the colour says which group it is in.
pub(crate) fn tile(icon: IconName, tone: design::TileTone, cx: &App) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    div()
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .size(t.layout.icon_tile)
        .rounded(t.radius.button)
        .bg(tone.background)
        .child(
            Icon::new(icon)
                .size(t.layout.icon_small)
                .text_color(tone.foreground),
        )
}

pub(crate) fn columns(width: design::WidthClass) -> usize {
    match width {
        design::WidthClass::Compact => 1,
        design::WidthClass::Medium => 2,
        design::WidthClass::Expanded
        | design::WidthClass::Large
        | design::WidthClass::ExtraLarge => 3,
    }
}

/// Equal-width rows, so a short last row keeps the same card width as the rest.
pub(crate) fn grid(cells: Vec<AnyElement>, columns: usize, cx: &App) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let mut rows = Vec::new();
    let mut cells = cells.into_iter().peekable();
    while cells.peek().is_some() {
        rows.push(grid_row(cells.by_ref(), columns, cx));
    }
    v_flex()
        .w_full()
        .min_w_0()
        .gap(t.space.medium)
        .children(rows)
}

/// The next row of a [`grid`]: as many of `cells` as fit in it.
fn grid_row(cells: impl Iterator<Item = AnyElement>, columns: usize, cx: &App) -> gpui_kit::Div {
    let t = design::tokens(cx);
    let mut cells = cells.take(columns);
    h_flex()
        .w_full()
        .min_w_0()
        .items_stretch()
        .gap(t.space.medium)
        .children((0..columns).map(|_| {
            div()
                .flex()
                .flex_1()
                .flex_basis(relative(0.))
                .min_w_0()
                .children(cells.next())
        }))
}

fn render_skills_catalog(
    shell: &Shell,
    view: &SkillLibrary,
    query: &str,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let offer = shell.groups(cx).share_offer();
    let matches: Vec<(usize, &Skill)> = shell
        .skills
        .search_all(query)
        .into_iter()
        .enumerate()
        .filter(|(_, skill)| view.category.matches(skill))
        .collect();

    let workflows = if view.category.shows_workflows() {
        shell.workflows_on_skills(query)
    } else {
        Vec::new()
    };

    if matches.is_empty() && workflows.is_empty() {
        return v_flex()
            .id("skills-empty-state")
            .test_support()
            .w_full()
            .items_center()
            .p(t.space.section)
            .gap(t.space.small)
            .sovra_surface(Surface::Subtle, cx)
            .child(tile(IconName::Search, t.tiles.neutral, cx))
            .child(
                div()
                    .sovra_text(TextRole::SectionTitle, cx)
                    .child("No matching skills"),
            )
            .child(
                div()
                    .text_center()
                    .sovra_text(TextRole::Body, cx)
                    .text_color(t.text_secondary)
                    .child(
                        "Try a simpler word like “letter”, “photos” or “budget”, or choose “All skills” above.",
                    ),
            )
            .into_any_element();
    }

    let columns = columns(view.width_class);
    let has_own = matches
        .iter()
        .any(|(_, skill)| group_key(skill) == "Your skills");
    let offer_own =
        view.category == SkillCategoryFilter::All && query.trim().is_empty() && !has_own;
    let mut rows = Vec::new();
    for group in &GROUPS {
        let cards: Vec<Cell<'_>> = if group.key == WORKFLOWS {
            workflows
                .iter()
                .copied()
                .enumerate()
                .map(Cell::Workflow)
                .collect()
        } else {
            (matches.iter().copied())
                .filter(|(_, skill)| group_key(skill) == group.key)
                .map(Cell::Skill)
                .collect()
        };
        if cards.is_empty() {
            continue;
        }
        rows.push(CatalogRow::Heading(group, cards.len()));
        rows.extend(
            cards
                .chunks(columns)
                .map(|cells| CatalogRow::Cards(group, cells.to_vec())),
        );
    }
    if offer_own {
        rows.push(CatalogRow::MakeYourOwn);
    }
    let keys: Vec<_> = rows.iter().map(|row| row.key(view)).collect();
    let page = near_rows::Page {
        scroll: &view.scroll,
        read_aloud: shell.read_aloud,
        stays: None,
    };
    view.rows
        .list(&keys, page, cx, |index| {
            let above = match &rows[index] {
                _ if index == 0 => gpui_kit::Rems::default(),
                CatalogRow::Cards(..) => t.space.medium,
                CatalogRow::Heading(..) | CatalogRow::MakeYourOwn => t.space.section,
            };
            let row = match &rows[index] {
                CatalogRow::Heading(group, count) => {
                    section_heading(group, (group.tone)(&t.tiles), *count, cx).into_any_element()
                }
                CatalogRow::Cards(group, cells) => {
                    let tone = (group.tone)(&t.tiles);
                    let cards = cells.iter().map(|cell| match cell {
                        Cell::Skill((index, skill)) => {
                            card(skill, *index, tone, view, offer, cx).into_any_element()
                        }
                        Cell::Workflow((index, workflow)) => {
                            crate::workflow_shortcuts::card(workflow, *index, tone, cx)
                        }
                    });
                    grid_row(cards, columns, cx).into_any_element()
                }
                CatalogRow::MakeYourOwn => render_make_your_own(cx).into_any_element(),
            };
            div()
                .w_full()
                .min_w_0()
                .pt(above)
                .child(row)
                .into_any_element()
        })
        .into_any_element()
}

/// One card of the catalogue, with its place among those that were found.
#[derive(Clone, Copy)]
enum Cell<'a> {
    Skill((usize, &'a Skill)),
    Workflow((usize, &'a WorkflowSkill)),
}

/// What is below each other in the catalogue.
enum CatalogRow<'a> {
    Heading(&'static Group, usize),
    Cards(&'static Group, Vec<Cell<'a>>),
    MakeYourOwn,
}

impl CatalogRow<'_> {
    /// Names the row by what is in it, so that a search finds rows it measured before.
    fn key(&self, view: &SkillLibrary) -> u64 {
        match self {
            Self::Heading(group, _) => row_key(("heading", group.key)),
            Self::Cards(group, cells) => {
                let cells: Vec<_> = cells
                    .iter()
                    .map(|cell| match cell {
                        Cell::Skill((_, skill)) => (
                            skill.name.as_str(),
                            skill.description.as_str(),
                            skill.enabled,
                            view.deleting.as_ref() == Some(&skill.name),
                        ),
                        Cell::Workflow((_, workflow)) => {
                            (workflow.name.as_str(), workflow.title.as_str(), true, false)
                        }
                    })
                    .collect();
                row_key((group.key, cells))
            }
            Self::MakeYourOwn => row_key("own"),
        }
    }
}

fn section_heading(
    group: &Group,
    tone: design::TileTone,
    count: usize,
    cx: &App,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    h_flex()
        .w_full()
        .min_w_0()
        .items_center()
        .gap(t.space.small)
        .child(tile(group.icon, tone, cx))
        .child(
            v_flex()
                .min_w_0()
                .flex_1()
                .child(
                    h_flex()
                        .min_w_0()
                        .items_center()
                        .gap(t.space.small)
                        .child(
                            div()
                                .sovra_text(TextRole::SectionTitle, cx)
                                .child(group.heading),
                        )
                        .child(
                            div()
                                .px(t.space.small)
                                .rounded(t.radius.pill)
                                .bg(tone.background)
                                .sovra_text(TextRole::Caption, cx)
                                .text_color(tone.foreground)
                                .child(count.to_string()),
                        ),
                )
                .child(
                    div()
                        .min_w_0()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .child(group.blurb),
                ),
        )
}

/// Shown until someone saves their first skill, so the editor is easy to find.
fn render_make_your_own(cx: &Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    h_flex()
        .id("skills-make-your-own")
        .test_support()
        .w_full()
        .min_w_0()
        .flex_wrap()
        .items_center()
        .gap(t.space.medium)
        .p(t.space.large)
        .rounded(t.radius.card)
        .border_1()
        .border_dashed()
        .border_color(t.material_border_strong)
        .child(tile(IconName::Plus, t.tiles.categories[4], cx))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(t.space.hair)
                .child(
                    div()
                        .sovra_text(TextRole::SectionTitle, cx)
                        .child("Teach Sovra something new"),
                )
                .child(
                    div()
                        .sovra_text(TextRole::Body, cx)
                        .text_color(t.text_secondary)
                        .child("Write the steps once, like you would for a friend, and Sovra follows them whenever you ask."),
                ),
        )
        .child(
            design::button("skills-make-your-own-start", "Add your own", cx)
                .icon(IconName::Plus)
                .on_click(cx.listener(|shell, _, window, cx| {
                    shell.skill_library.edit(None, window, cx);
                })),
        )
}

fn editor(view: &SkillLibrary, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let field =
        |label: &'static str, hint: &'static str, control: AnyElement, cx: &Context<Shell>| {
            v_flex()
                .w_full()
                .min_w_0()
                .gap(t.space.hair)
                .child(div().sovra_text(TextRole::SectionTitle, cx).child(label))
                .child(
                    div()
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .child(hint),
                )
                .child(control)
        };

    let mut form = v_flex()
        .id("skill-editor")
        .test_support()
        .w_full()
        .max_w(t.layout.reading_width)
        .min_w_0()
        .p(t.space.medium)
        .gap(t.space.small)
        .sovra_surface(Surface::Elevated, cx)
        .child(
            div()
                .sovra_text(TextRole::SectionTitle, cx)
                .child(if view.creating {
                    "Add your own"
                } else {
                    "Edit"
                }),
        )
        .child(field(
            "Name",
            "For example, Weekly family meal planner.",
            Input::new(&view.title)
                .aria_label("Skill title")
                .into_any_element(),
            cx,
        ))
        .child(field(
            "What it does",
            "One sentence about when it helps. Sovra reads this to decide when to use it.",
            Input::new(&view.description)
                .aria_label("When to use this skill")
                .into_any_element(),
            cx,
        ))
        .child(field(
            "Steps",
            "Explain it the way you would to a friend.",
            Textarea::new(&view.body)
                .aria_label("Skill instructions")
                .into_any_element(),
            cx,
        ))
        .child(
            v_flex()
                .gap(t.space.hair)
                .child(
                    Checkbox::new("skill-editor-auto-apply")
                        .cursor_pointer()
                        .label("Use it on its own when a request fits")
                        .checked(view.auto_apply)
                        .on_click(cx.listener(|shell, checked, _, cx| {
                            shell.skill_library.auto_apply = *checked;
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .id("skill-editor-slash-hint")
                        .test_support()
                        .aria_label(
                            "Turn this off to use it only when you pick it from the / menu.",
                        )
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.text_secondary)
                        .child(design::text_with_slash_pills(
                            "skill-editor",
                            "Turn this off to use it only when you pick it from the / menu.",
                            cx,
                        )),
                ),
        )
        .child(
            h_flex().child(
                design::button(
                    "skill-editor-advanced-toggle",
                    if view.advanced_open {
                        "Hide extra options"
                    } else {
                        "Extra options"
                    },
                    cx,
                )
                .small()
                .ghost()
                .on_click(cx.listener(|shell, _, _, cx| {
                    shell.skill_library.advanced_open = !shell.skill_library.advanced_open;
                    cx.notify();
                })),
            ),
        );

    if view.advanced_open {
        form = form
            .child(field(
                "Shortcut",
                "Leave this blank and Sovra makes one from the name.",
                Input::new(&view.name)
                    .aria_label("Skill command name")
                    .readonly(!view.creating || view.pending_save.is_some())
                    .into_any_element(),
                cx,
            ))
            .child(field(
                "Tools",
                "Leave this blank unless a setup note named a tool. Keep passwords out.",
                Input::new(&view.tools)
                    .aria_label("Required tools")
                    .into_any_element(),
                cx,
            ));
    }

    form.child(
        div()
            .sovra_text(TextRole::Caption, cx)
            .text_color(t.text_secondary)
            .child("Keep passwords out. Importing a skill does not run anything on your computer."),
    )
    .child(
        h_flex()
            .flex_wrap()
            .gap(t.space.small)
            .child(
                design::primary_button(
                    "skill-save",
                    if view.pending_save.is_some() {
                        "Saving…"
                    } else {
                        "Save"
                    },
                    cx,
                )
                .disabled(view.pending_save.is_some())
                .on_click(cx.listener(|shell, _, window, cx| shell.save_skill(window, cx))),
            )
            .child(
                design::button("skill-editor-back", "Back", cx)
                    .disabled(view.pending_save.is_some())
                    .ghost()
                    .on_click(cx.listener(|shell, _, _, cx| {
                        if shell.skill_library.has_changes(cx) {
                            shell.skill_library.exit = EditorExit::ConfirmDiscard;
                            shell
                                .skill_library
                                .scroll
                                .set_offset(gpui_kit::Point::default());
                        } else {
                            shell.skill_library.close_editor();
                        }
                        cx.notify();
                    })),
            ),
    )
}

fn discard_confirmation(cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let prompt = "Leave without saving your changes?";
    v_flex()
        .id("skill-discard-confirm")
        .test_support()
        .gap(t.space.small)
        .child(
            design::paragraph(prompt)
                .id("skill-discard-prompt")
                .test_support()
                .role(gpui_kit::Role::Alert)
                .aria_label(prompt)
                .sovra_text(TextRole::Body, cx),
        )
        .child(
            h_flex()
                .flex_wrap()
                .gap(t.space.small)
                .child(
                    design::primary_button("skill-keep-editing", "Keep editing", cx).on_click(
                        cx.listener(|shell, _, _, cx| {
                            shell.skill_library.exit = EditorExit::Editing;
                            cx.notify();
                        }),
                    ),
                )
                .child(
                    design::button("skill-discard", "Discard changes", cx)
                        .danger()
                        .on_click(cx.listener(|shell, _, _, cx| {
                            shell.skill_library.close_editor();
                            cx.notify();
                        })),
                ),
        )
}

/// What a group gets of a skill. Only the words travel; any tools it asks for stay behind.
fn as_template(skill: &Skill) -> Template {
    Template::Skill {
        name: skill.title.clone(),
        description: skill.description.clone(),
        instructions: skill.instructions.clone(),
    }
}

fn card(
    skill: &Skill,
    index: usize,
    tone: design::TileTone,
    view: &SkillLibrary,
    offer: ShareOffer,
    cx: &Context<Shell>,
) -> impl IntoElement + use<> {
    #[cfg(test)]
    crate::page_costs::built("skill");
    let t = design::tokens(cx);
    let name = skill.name.clone();
    let help_name = name.clone();
    let run_name = name.clone();
    let example_name = name.clone();
    let toggle_name = name.clone();
    let delete_name = name.clone();
    let confirm_name = name.clone();
    // Looked up when clicked: a skill's full text is not copied per card per frame.
    let edit_name = name.clone();
    let enabled = skill.enabled;
    let builtin = skill.builtin;
    let copy = skill.friendly_card_copy();
    let example_arguments = copy
        .sample_draft
        .split_once(char::is_whitespace)
        .map_or("", |(_, args)| args)
        .to_owned();
    let browse_example = example_arguments.clone();
    let chat_query = example_arguments.clone();
    let coding_draft = (skill.name == sovra_core::CODING_SKILL).then(|| skill.composer_draft());
    let install_phone = match skill.kind {
        SkillKind::Action(sovra_core::skills::SkillAction::InstallPhone(platform)) => {
            Some(platform)
        }
        _ => None,
    };
    let show_example = coding_draft.is_none()
        && (install_phone.is_some()
            || !example_arguments.trim().is_empty()
            || matches!(
                skill.kind,
                SkillKind::Action(
                    sovra_core::skills::SkillAction::Plugins
                        | sovra_core::skills::SkillAction::LocalSupabase
                        | sovra_core::skills::SkillAction::InstallChromePlugin
                )
            ));
    let mut visible = format!(
        "{}\n{}\n{}",
        copy.friendly_title, copy.summary, copy.example_display
    );
    if !enabled {
        visible.push_str("\nOff");
    }

    let primary_cta_label = if matches!(skill.kind, SkillKind::Workspace { .. }) {
        "Open workspace"
    } else if matches!(
        skill.kind,
        SkillKind::Action(sovra_core::skills::SkillAction::SaySettings)
    ) {
        "Open settings"
    } else if skill.name == "local-storage" {
        "Manage databases"
    } else if skill.name == "start-supabase" {
        "Start Supabase"
    } else if skill.name == "raspberry-pi" {
        "Open now"
    } else if skill.name == "browse-the-web" {
        "Try in chat"
    } else if skill.name == "install-chrome-plugin" {
        "Install Chrome"
    } else {
        "Try in chat"
    };
    let help_label = format!("Help and examples for {}", copy.friendly_title);
    let primary_accessible_label = format!("{primary_cta_label}: {}", copy.friendly_title);

    let mut card = v_flex()
        .id(("skill-card", index))
        .test_support()
        .w_full()
        .min_w_0()
        .gap(t.space.small)
        .p(t.space.medium)
        .sovra_surface(Surface::Matte, cx)
        .hover(|style| style.border_color(t.material_border_strong))
        .child(
            h_flex()
                .id(("skill-card-text", index))
                .test_support()
                .role(gpui_kit::Role::Note)
                .aria_label(visible)
                .w_full()
                .min_w_0()
                .items_center()
                .gap(t.space.small)
                .child(tile(skill_icon(skill), tone, cx))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .sovra_text(TextRole::SectionTitle, cx)
                        .child(copy.friendly_title),
                )
                .children((!enabled).then(|| {
                    div()
                        .flex_shrink_0()
                        .px(t.space.small)
                        .rounded(t.radius.pill)
                        .bg(t.tiles.neutral.background)
                        .sovra_text(TextRole::Caption, cx)
                        .text_color(t.tiles.neutral.foreground)
                        .child("Off")
                })),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .sovra_text(TextRole::Body, cx)
                .text_color(t.text_secondary)
                .child(copy.summary),
        )
        .child(
            div()
                .id(("skill-example", index))
                .test_support()
                .w_full()
                .min_w_0()
                .max_w_full()
                .overflow_hidden()
                .whitespace_normal()
                .py(t.space.compact)
                .px(t.space.small)
                .rounded(t.radius.input)
                .border_l_2()
                .border_color(tone.foreground)
                .bg(t.subtle)
                .sovra_text(TextRole::Caption, cx)
                .text_color(t.text_secondary)
                .child(
                    design::paragraph(copy.example_display)
                        .id(("skill-example-copy", index))
                        .whitespace_normal(),
                ),
        )
        // Pushes the buttons to the bottom so cards in a row line up.
        .child(div().flex_1());

    let mut actions = h_flex()
        .flex_wrap()
        .items_center()
        .gap(t.space.small)
        .pt(t.space.compact)
        .child(
            design::primary_button(("skill-use", index), primary_cta_label, cx)
                .small()
                .icon(IconName::MessageCircle)
                .disabled(!enabled)
                .accessibility_label(primary_accessible_label)
                .on_click(cx.listener(move |shell, _, window, cx| {
                    if let Some(platform) = install_phone {
                        shell.check_phone_release(platform, cx);
                        return;
                    }
                    if let Some(draft) = &coding_draft {
                        shell.open_regular_chat(window, cx);
                        shell.offer_words_to_sovra(draft, window, cx);
                        return;
                    }
                    if run_name == "say-settings"
                        && shell.skills.find(&run_name).is_some_and(|skill| {
                            skill.kind
                                == SkillKind::Action(sovra_core::skills::SkillAction::SaySettings)
                        })
                    {
                        shell.say_skill(None, window, cx);
                        return;
                    }
                    if run_name == "local-storage" {
                        shell.press_skill_action(
                            sovra_core::skills::SkillAction::LocalStorage,
                            "",
                            window,
                            cx,
                        );
                        return;
                    }
                    if run_name == "start-supabase" {
                        shell.press_skill_action(
                            sovra_core::skills::SkillAction::LocalSupabase,
                            "",
                            window,
                            cx,
                        );
                        return;
                    }
                    if run_name == "raspberry-pi" {
                        shell.press_skill_action(
                            sovra_core::skills::SkillAction::RaspberryPi,
                            "",
                            window,
                            cx,
                        );
                        return;
                    }
                    if run_name == "browse-the-web" {
                        shell.press_skill_action(
                            sovra_core::skills::SkillAction::BrowseWeb,
                            &browse_example,
                            window,
                            cx,
                        );
                        return;
                    }
                    if run_name == "install-chrome-plugin" {
                        shell.press_skill_action(
                            sovra_core::skills::SkillAction::InstallChromePlugin,
                            "",
                            window,
                            cx,
                        );
                        return;
                    }
                    if run_name == "find-patterns" {
                        shell.press_skill_action(
                            sovra_core::skills::SkillAction::DiscoverPatterns,
                            &chat_query,
                            window,
                            cx,
                        );
                        return;
                    }
                    if let Some(action) = pattern_action(&run_name) {
                        shell.press_skill_action(action, &chat_query, window, cx);
                        return;
                    }
                    let draft = shell.composer_input.read(cx).value();
                    let arguments =
                        crate::widgets::skill_pill::leading_skill(&shell.skills, &draft)
                            .map_or(draft.as_ref(), |(_, range)| draft[range.end..].trim_start());
                    if let Some(action) = code_action(&run_name) {
                        shell.press_skill_action(action, arguments, window, cx);
                    } else {
                        shell.stage_skill(&run_name, arguments, window, cx);
                    }
                })),
        )
        .child(
            design::button(("skill-help", index), "Help & examples", cx)
                .small()
                .accessibility_label(help_label)
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.show_skill_help(help_name.clone(), cx);
                })),
        )
        .children(show_example.then(|| {
            design::button(("skill-try-example", index), "Try the example", cx)
                .small()
                .ghost()
                .disabled(!enabled)
                .on_click(cx.listener(move |shell, _, window, cx| {
                    if let Some(platform) = install_phone {
                        shell.check_phone_release(platform, cx);
                    } else if example_name == "plugins" {
                        shell.press_skill_action(
                            sovra_core::skills::SkillAction::Plugins,
                            "",
                            window,
                            cx,
                        );
                    } else if example_name == "local-storage" {
                        shell.press_skill_action(
                            sovra_core::skills::SkillAction::LocalStorage,
                            &example_arguments,
                            window,
                            cx,
                        );
                    } else if example_name == "start-supabase" {
                        shell.press_skill_action(
                            sovra_core::skills::SkillAction::LocalSupabase,
                            "",
                            window,
                            cx,
                        );
                    } else if example_name == "browse-the-web" {
                        shell.press_skill_action(
                            sovra_core::skills::SkillAction::BrowseWeb,
                            &example_arguments,
                            window,
                            cx,
                        );
                    } else if example_name == "install-chrome-plugin" {
                        shell.press_skill_action(
                            sovra_core::skills::SkillAction::InstallChromePlugin,
                            "",
                            window,
                            cx,
                        );
                    } else if example_name == "find-patterns" {
                        shell.press_skill_action(
                            sovra_core::skills::SkillAction::DiscoverPatterns,
                            &example_arguments,
                            window,
                            cx,
                        );
                    } else if let Some(action) = pattern_action(&example_name) {
                        shell.press_skill_action(action, &example_arguments, window, cx);
                    } else if let Some(action) = code_action(&example_name) {
                        shell.press_skill_action(action, &example_arguments, window, cx);
                    } else if builtin {
                        shell.stage_skill(&example_name, &example_arguments, window, cx);
                    } else {
                        // Whoever made the skill wrote it: the AI, or somebody else.
                        let example = sovra_core::skills::without_shortcuts(&example_arguments);
                        shell.stage_skill(&example_name, &example, window, cx);
                        shell.put_not_typed(vec![example]);
                    }
                }))
        }));

    if !skill.builtin
        && let ShareOffer::OnePress(group) = offer
    {
        let share_name = name.clone();
        actions = actions.child(
            design::button(
                ("skill-share", index),
                if view.sharing == Sharing::Waiting {
                    "Sharing…"
                } else {
                    "Share with my group"
                },
                cx,
            )
            .small()
            .ghost()
            .disabled(view.sharing == Sharing::Waiting)
            .on_click(cx.listener(move |shell, _, _, cx| {
                // One share at a time: a second click must not publish a copy.
                if shell.skill_library.sharing == Sharing::Waiting {
                    return;
                }
                let Some(skill) = shell.skills.find(&share_name) else {
                    return;
                };
                let share = GroupCommand::ShareTemplate {
                    template: as_template(skill),
                    with: None,
                    space: None,
                    request_id: None,
                };
                let sent =
                    (cx.global::<RuntimeClient>().0).send(Command::Group(GroupCommand::In {
                        group,
                        command: Box::new(share),
                    }));
                shell.skill_library.sharing = if sent.is_ok() {
                    Sharing::Waiting
                } else {
                    Sharing::Idle
                };
                shell.skill_library.notice = if sent.is_ok() {
                    "Sharing with your group…".into()
                } else {
                    "Sovra could not share this skill. Try again.".into()
                };
                cx.notify();
            })),
        );
    }
    if !skill.builtin && offer != ShareOffer::Nothing {
        let sheet_name = name.clone();
        actions = actions.child(
            design::button(("skill-share-sheet", index), "Share…", cx)
                .small()
                .ghost()
                .accessibility_label("Choose group, circle, or person to share this skill with")
                .on_click(cx.listener(move |shell, _, window, cx| {
                    let Some(skill) = shell.skills.find(&sheet_name) else {
                        return;
                    };
                    let item = crate::group_share_sheet::ShareItem::Template {
                        label: skill.title.clone(),
                        template: as_template(skill),
                    };
                    shell.open_share_sheet(item, window, cx);
                })),
        );
    }
    if !skill.builtin
        && !skill
            .metadata
            .contains_key(sovra_core::plugins::PLUGIN_METADATA_KEY)
    {
        actions = actions
            .child(
                design::button(("skill-edit", index), "Edit", cx)
                    .small()
                    .ghost()
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        if let Some(skill) = shell.skills.find(&edit_name).cloned() {
                            shell.skill_library.edit(Some(skill), window, cx);
                        }
                    })),
            )
            .child(
                design::button(
                    ("skill-toggle", index),
                    if enabled { "Turn off" } else { "Turn on" },
                    cx,
                )
                .small()
                .ghost()
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.skill_command(
                        SkillCommand::SetEnabled {
                            name: toggle_name.clone(),
                            enabled: !enabled,
                        },
                        cx,
                    );
                })),
            )
            .child(
                design::button(("skill-remove", index), "Remove", cx)
                    .small()
                    .ghost()
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        shell.skill_library.deleting = Some(delete_name.clone());
                        cx.notify();
                    })),
            );
    }

    // The list of cards learns from this which one the keyboard is at.
    card = card.child(design::group_in_sight(actions));

    if view.deleting.as_ref() == Some(&name) {
        let prompt = "Remove this skill from Sovra?";
        card = card
            .child(
                div()
                    .id(("skill-remove-prompt", index))
                    .test_support()
                    .role(gpui_kit::Role::Alert)
                    .aria_label(prompt)
                    .sovra_text(TextRole::Body, cx)
                    .child(prompt),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(t.space.small)
                    .child(
                        design::button("skill-confirm-remove", "Remove skill", cx)
                            .danger()
                            .small()
                            .on_click(cx.listener(move |shell, _, _, cx| {
                                shell.skill_command(
                                    SkillCommand::Remove {
                                        name: confirm_name.clone(),
                                    },
                                    cx,
                                );
                                shell.skill_library.deleting = None;
                            })),
                    )
                    .child(
                        design::button("skill-cancel-remove", "Keep skill", cx)
                            .small()
                            .on_click(cx.listener(|shell, _, _, cx| {
                                shell.skill_library.deleting = None;
                                cx.notify();
                            })),
                    ),
            );
    }
    card
}

fn pattern_action(name: &str) -> Option<sovra_core::skills::SkillAction> {
    use sovra_core::skills::SkillAction;
    match name {
        "confirm-helper" => Some(SkillAction::ConfirmHelper),
        "try-first" => Some(SkillAction::TryHelperFirst),
        "what-to-teach" => Some(SkillAction::LabelTeaching),
        _ => None,
    }
}

/// The Skills-page entries that open Code with one of its commands ready instead of
/// staging a chat skill.
fn code_action(name: &str) -> Option<sovra_core::skills::SkillAction> {
    use sovra_core::skills::SkillAction;
    match name {
        "goal" => Some(SkillAction::CodeGoal),
        "code-init" => Some(SkillAction::CodeInit),
        "code-review" => Some(SkillAction::CodeReview),
        "code-agent" => Some(SkillAction::CodeAgent),
        "project-git" => Some(SkillAction::CodeGit),
        "coding-sessions" => Some(SkillAction::CodeAgents),
        "cockpit" => Some(SkillAction::CodeCockpit),
        "code-terminal" => Some(SkillAction::CodeTerminal),
        "see-it-running" => Some(SkillAction::CodeLive),
        "new-session" => Some(SkillAction::CodeNewAgent),
        "tell-sessions" => Some(SkillAction::CodeTellAgents),
        "code-fork" => Some(SkillAction::CodeFork),
        "code-save" => Some(SkillAction::CodeSave),
        "carry-on" => Some(SkillAction::CodeCarryOn),
        "bring-in" => Some(SkillAction::CodeBringIn),
        "update-copy" => Some(SkillAction::CodeUpdateCopy),
        _ => None,
    }
}
