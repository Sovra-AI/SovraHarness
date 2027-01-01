//! The whole picture: everything Sovra knows as points, and lines between what
//! belongs together. It fills the window; what a person works it with floats
//! over it.
//!
//! What a person looks at stays as it is when something changes elsewhere. They
//! are told that there is something new, and see it when they ask for it.
mod drawing;
mod floats;
mod scene;
#[cfg(test)]
mod tests;
mod words;
use crate::{
    RuntimeClient, design,
    memory_view::{Frame, Viewport},
    shell::Shell,
};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::{AppContext as _, Bounds, Context, Entity, Pixels, Point, Window};
use scene::Scene;
use sovra_core::{
    Command, Event,
    knowledge_map::{Branch, Layer, MapPage, MapRequest},
};
use std::{
    collections::{BTreeSet, VecDeque},
    rc::Rc,
};

pub(crate) use floats::render;

/// How many of the steps a person took on the map are taken again when they ask
/// for what is new.
const STEPS: usize = 60;

#[derive(Clone, Copy, Eq, PartialEq, Ord, PartialOrd)]
enum OptionKey {
    Labels,
    Membership,
    Relationships,
    Focus,
    History,
    List,
    LinkedLayout,
}

fn layer_colours(tokens: &design::SovraTokens) -> [gpui_kit::Hsla; Layer::ALL.len()] {
    let ink = tokens.graph;
    [
        ink.detail,
        ink.version,
        ink.subject,
        ink.chat,
        ink.message,
        ink.saved_from,
        ink.focus,
        tokens.accent.indigo,
    ]
}

struct Hover {
    node: usize,
    neighbours: BTreeSet<usize>,
}
impl Hover {
    fn includes(&self, i: usize) -> bool {
        i == self.node || self.neighbours.contains(&i)
    }
}

/// What the **Map** place shows of itself. It outlives the whole picture, so a
/// person who comes back from there finds the page as they left it.
pub(crate) struct MapPlace {
    pub(crate) width: design::WidthClass,
    /// **What is in your files** is open.
    pub(crate) files_open: bool,
    /// **Other things Sovra noticed** is open.
    pub(crate) noticed_open: bool,
    /// Where the page of findings that shows begins, and the pages before it.
    pub(crate) begins: Option<i64>,
    pub(crate) earlier: Vec<Option<i64>>,
}

impl MapPlace {
    /// Whether one link fits beside the list.
    pub(crate) fn has_room_beside(&self) -> bool {
        self.width.fits_detail_pane()
    }
}

/// A part of the knowledge that was asked for, and the point it hangs on.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Step {
    owner: Option<String>,
    branch: Branch,
}

impl Step {
    /// Where every map begins.
    fn overview() -> Self {
        Self {
            owner: None,
            branch: Branch::Overview,
        }
    }
}

/// What **Try again** does.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Again {
    /// Everything, from the start.
    Everything,
    /// More of every collection.
    More,
    One(Step),
}

/// The one line that says what goes on.
#[derive(Debug, Default, PartialEq, Eq)]
enum Say {
    #[default]
    Nothing,
    Working,
    Told(String),
    Stopped(Again),
    Failed(String, Again),
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "independent facts about what is on the page"
)]
pub(crate) struct MapView {
    pub(crate) place: MapPlace,
    width: design::WidthClass,
    filters_open: bool,
    options: BTreeSet<OptionKey>,
    visible_nodes: usize,
    visible_edges: usize,
    /// There is nothing yet but the collections themselves.
    bare: bool,
    queue: VecDeque<Step>,
    pub(crate) open: bool,
    data: MapPage,
    scene: Rc<Scene>,
    shown: Rc<Vec<bool>>,
    query: Entity<InputState>,
    _enter: gpui_kit::Subscription,
    sequence: u64,
    pending: Option<(u64, Step)>,
    /// The steps that led to what is drawn, to take them again.
    taken: Vec<Step>,
    /// What was put together so far of a map that is drawn anew. The one on
    /// screen stays until this is whole.
    fresh: Option<MapPage>,
    /// Something changed since the map was drawn.
    newer: bool,
    /// What could not be read while more was added.
    missed: Option<(String, Step)>,
    say: Say,
    selected: Option<String>,
    hover: Option<Rc<Hover>>,
    hidden: BTreeSet<Layer>,
    page: usize,
    neighbours: usize,
    /// Where the map lies: the whole pane but for what the bars cover.
    frame: Option<Frame>,
    /// The whole pane. What is drawn goes on under the bars.
    area: Option<Bounds<Pixels>>,
    camera: Viewport,
    drag: Option<(Point<Pixels>, Point<Pixels>)>,
    roots: BTreeSet<String>,
}
impl MapView {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Shell>) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("Find a name or a word"));
        let enter = cx.subscribe_in(&query, window, |shell, _, e: &InputEvent, _, cx| {
            if matches!(e, InputEvent::PressEnter { .. }) {
                shell.search_knowledge_map(cx);
            }
        });
        Self {
            place: MapPlace {
                width: design::WidthClass::Compact,
                files_open: false,
                noticed_open: false,
                begins: None,
                earlier: Vec::new(),
            },
            width: design::WidthClass::Compact,
            filters_open: false,
            options: BTreeSet::from([
                OptionKey::Labels,
                OptionKey::Membership,
                OptionKey::Relationships,
            ]),
            visible_nodes: 0,
            visible_edges: 0,
            bare: true,
            queue: VecDeque::new(),
            open: false,
            data: MapPage::default(),
            scene: Rc::new(Scene::default()),
            shown: Rc::new(Vec::new()),
            query,
            _enter: enter,
            sequence: 0,
            pending: None,
            taken: Vec::new(),
            fresh: None,
            newer: false,
            missed: None,
            say: Say::Nothing,
            selected: None,
            hover: None,
            hidden: BTreeSet::new(),
            page: 0,
            neighbours: 0,
            frame: None,
            area: None,
            camera: Viewport::default(),
            drag: None,
            roots: BTreeSet::new(),
        }
    }
    fn selected_index(&self) -> Option<usize> {
        self.selected
            .as_ref()
            .and_then(|id| self.scene.by_id.get(id).copied())
    }
    fn select_index(&mut self, index: usize) {
        if let Some(n) = self.scene.nodes.get(index) {
            self.selected = Some(n.id.clone());
            self.no_longer_told();
            self.neighbours = 0;
            self.filter();
        }
    }
    fn deselect(&mut self) {
        self.selected = None;
        self.options.remove(&OptionKey::Focus);
        self.no_longer_told();
        self.filter();
    }
    /// What was told goes with the next press. What is wrong stays until it is
    /// put right.
    fn no_longer_told(&mut self) {
        if matches!(self.say, Say::Told(_)) {
            self.say = Say::Nothing;
        }
    }
    fn on(&self, option: OptionKey) -> bool {
        self.options.contains(&option)
    }
    /// Moves the map so that the point `i` is in the middle of it.
    fn centre_on(&mut self, i: usize) {
        if let (Some(frame), Some(dot)) = (self.frame, self.scene.nodes.get(i)) {
            let spot = frame.to_screen(self.camera, dot.x, dot.y);
            self.camera.pan += frame.bounds.center() - spot;
        }
    }
    /// Opens the point at the other end of a line, and moves the map only when
    /// that point is out of sight.
    fn follow_to(&mut self, i: usize) {
        self.select_index(i);
        let out_of_sight = self
            .frame
            .zip(self.scene.nodes.get(i))
            .is_some_and(|(frame, dot)| {
                !frame
                    .bounds
                    .contains(&frame.to_screen(self.camera, dot.x, dot.y))
            });
        if out_of_sight {
            self.centre_on(i);
        }
    }
    fn set_hover(&mut self, node: Option<usize>) -> bool {
        if self.hover.as_ref().map(|h| h.node) == node {
            return false;
        }
        self.hover = node.map(|i| {
            Rc::new(Hover {
                node: i,
                neighbours: self
                    .scene
                    .neighbours(
                        i,
                        self.on(OptionKey::Membership),
                        self.on(OptionKey::Relationships),
                    )
                    .filter(|&j| self.shown[j] && j != i)
                    .collect(),
            })
        });
        true
    }
    fn filter(&mut self) {
        self.hover = None;
        self.shown = Rc::new(self.scene.visible(
            &self.hidden,
            self.selected_index().filter(|_| self.on(OptionKey::Focus)),
            self.on(OptionKey::Membership),
            self.on(OptionKey::Relationships),
        ));
        self.visible_nodes = self.shown.iter().filter(|v| **v).count();
        self.visible_edges = self
            .scene
            .edges
            .iter()
            .filter(|e| {
                self.shown[e.from]
                    && self.shown[e.to]
                    && if e.membership {
                        self.on(OptionKey::Membership)
                    } else {
                        self.on(OptionKey::Relationships)
                    }
            })
            .count();
    }
    fn rebuild(&mut self) {
        self.scene = Rc::new(Scene::build(&self.data, self.on(OptionKey::LinkedLayout)));
        // These are always there, also while nothing was ever saved.
        self.bare = !self.data.nodes.values().any(|node| {
            node.id != node.layer.hub()
                && !matches!(
                    node.id.as_str(),
                    "quotes" | "summaries" | "facts" | "sources"
                )
        });
        self.filter();
    }
    /// Nothing of this collection, or all of it again.
    fn toggle_collection(&mut self, layer: Layer) {
        if !self.hidden.remove(&layer) {
            self.hidden.insert(layer);
        }
        if self
            .selected_index()
            .is_some_and(|i| self.hidden.contains(&self.scene.nodes[i].layer))
        {
            self.selected = None;
            self.options.remove(&OptionKey::Focus);
        }
        self.no_longer_told();
        self.page = 0;
        self.neighbours = 0;
        self.filter();
    }
    pub(crate) fn close(&mut self) {
        if self.open {
            self.open = false;
            self.clear();
        }
    }
    fn clear(&mut self) {
        self.pending = None;
        self.queue.clear();
        self.taken.clear();
        self.fresh = None;
        self.newer = false;
        self.missed = None;
        self.say = Say::Nothing;
        self.data = MapPage::default();
        self.selected = None;
        self.options.remove(&OptionKey::Focus);
        self.page = 0;
        self.camera = Viewport::default();
        self.neighbours = 0;
        self.rebuild();
    }
    /// Adds what was read to the map, or to the one that is drawn anew.
    fn take_in(&mut self, step: &Step, mut incoming: MapPage) {
        let target = self.fresh.as_mut().unwrap_or(&mut self.data);
        if let Some(key) = &step.owner {
            // A leaf read is exhausted unless the adapter supplied a continuation.
            incoming.branches.entry(key.clone()).or_insert(None);
            target.branches.remove(key);
        }
        // Rediscovering an entity from a different branch must preserve its cursor.
        incoming
            .branches
            .retain(|id, _| !target.branches.contains_key(id));
        target.merge(incoming);
        if step.branch != Branch::Overview && !self.taken.contains(step) {
            if self.taken.len() == STEPS {
                self.taken.remove(0);
            }
            self.taken.push(step.clone());
        }
    }
    /// The next step that still has a point to hang on.
    fn next_step(&mut self) -> Option<Step> {
        while let Some(step) = self.queue.pop_front() {
            let target = self.fresh.as_ref().unwrap_or(&self.data);
            if step
                .owner
                .as_ref()
                .is_none_or(|owner| target.nodes.contains_key(owner))
            {
                return Some(step);
            }
            self.taken.retain(|one| *one != step);
        }
        None
    }
    /// Gives up on the new map. What it would have shown is still to be seen.
    fn drop_fresh(&mut self) -> bool {
        let dropped = self.fresh.take().is_some();
        self.newer |= dropped;
        dropped
    }
    /// Puts the new map in the place of the one on screen. The camera stays, and
    /// so does what is open, if it is still there.
    fn show_fresh(&mut self) {
        let Some(fresh) = self.fresh.take() else {
            return;
        };
        self.data = fresh;
        if let Some(id) = &self.selected
            && !self.data.nodes.contains_key(id)
        {
            self.selected = None;
            self.options.remove(&OptionKey::Focus);
            self.say = Say::Told("What you had open is not there any more.".into());
        }
        self.rebuild();
    }
}
impl Shell {
    pub(crate) fn open_knowledge_map(&mut self, cx: &mut Context<Self>) {
        let map = &mut self.knowledge_map;
        map.open = true;
        map.clear();
        map.roots = self
            .file_index
            .state
            .roots
            .iter()
            .map(|r| r.id.clone())
            .collect();
        self.load_map(Step::overview(), cx);
    }
    /// Draws the map anew behind the one on screen, with every step a person
    /// took on it, and shows it once it is whole.
    fn show_what_is_new(&mut self, cx: &mut Context<Self>) {
        let map = &mut self.knowledge_map;
        if map.data.nodes.is_empty() {
            self.open_knowledge_map(cx);
            return;
        }
        let history = map.on(OptionKey::History);
        // What was still on its way is asked for again after the rest.
        let mut steps = map.taken.clone();
        for step in map
            .pending
            .take()
            .map(|(_, step)| step)
            .into_iter()
            .chain(map.queue.drain(..))
        {
            if step.branch != Branch::Overview && !steps.contains(&step) {
                steps.push(step);
            }
        }
        steps.retain(|step| {
            history || !matches!(step.branch, Branch::Observations(_) | Branch::Historical(_))
        });
        map.queue = steps.into();
        map.fresh = Some(MapPage::default());
        map.missed = None;
        // What changes from here on is new again.
        map.newer = false;
        self.load_map(Step::overview(), cx);
    }
    fn find_on_map(&mut self, cx: &mut Context<Self>) {
        let s = &mut self.knowledge_map;
        let query = s.query.read(cx).value().trim().to_lowercase();
        if query.is_empty() {
            s.say = Say::Told("Type a name or a word to find.".into());
            cx.notify();
            return;
        }
        let len = s.scene.nodes.len();
        let start = s.selected_index().map_or(0, |i| i + 1);
        if let Some(i) = (0..len).map(|offset| (start + offset) % len).find(|i| {
            let n = &s.scene.nodes[*i];
            !s.hidden.contains(&n.layer)
                && s.data.nodes.get(&n.id).is_some_and(|source| {
                    source.label.to_lowercase().contains(&query)
                        || source.detail.to_lowercase().contains(&query)
                })
        }) {
            s.select_index(i);
            s.centre_on(i);
            s.say = Say::Told(format!(
                "Found “{}”. Press Find on the map again for the next one.",
                s.scene.nodes[i].label
            ));
        } else {
            s.say = Say::Told(
                "Nothing on the map matches. Look everywhere adds what Sovra finds in your files and in what it remembers."
                    .into(),
            );
        }
        cx.notify();
    }
    fn search_knowledge_map(&mut self, cx: &mut Context<Self>) {
        let query = self.knowledge_map.query.read(cx).value().trim().to_owned();
        if query.is_empty() {
            self.knowledge_map.say = Say::Told("Type a name or a word to find.".into());
            cx.notify();
            return;
        }
        let step = Step {
            owner: None,
            branch: Branch::Search(query),
        };
        // What is on its way comes first, then this.
        let map = &mut self.knowledge_map;
        if map.pending.is_some() {
            if !map.queue.contains(&step) {
                map.queue.push_back(step);
            }
            return;
        }
        self.load_map(step, cx);
    }
    fn draw_more_collections(&mut self, cx: &mut Context<Self>) {
        let state = &mut self.knowledge_map;
        state.missed = None;
        state.queue = state
            .data
            .branches
            .iter()
            .filter_map(|(key, branch)| {
                let branch = branch.as_ref()?;
                if !matches!(
                    branch,
                    Branch::Files { .. }
                        | Branch::Findings(..)
                        | Branch::Relations(None, _)
                        | Branch::Quotes(_)
                        | Branch::Summaries(_)
                        | Branch::Facts(_)
                        | Branch::Sources(_)
                        | Branch::Artifacts(_)
                        | Branch::GroupRecords(..)
                        | Branch::ProjectRecords { .. }
                ) {
                    return None;
                }
                let index = *state.scene.by_id.get(key)?;
                state.shown[index].then(|| Step {
                    owner: Some(key.clone()),
                    branch: branch.clone(),
                })
            })
            .collect();
        if let Some(step) = state.next_step() {
            self.load_map(step, cx);
        } else {
            state.say = Say::Told(
                "Everything in the collections that are switched on is drawn. Choose a point to see what it comes from."
                    .into(),
            );
            cx.notify();
        }
    }
    /// Stops what is on its way. What is drawn stays.
    fn stop_map(&mut self, cx: &mut Context<Self>) {
        let state = &mut self.knowledge_map;
        let more = !state.queue.is_empty();
        let Some((_, step)) = state.pending.take() else {
            return;
        };
        state.queue.clear();
        let again = if state.drop_fresh() || step.branch == Branch::Overview {
            Again::Everything
        } else if more {
            Again::More
        } else {
            Again::One(step)
        };
        state.say = Say::Stopped(again);
        cx.notify();
    }
    fn try_map_again(&mut self, cx: &mut Context<Self>) {
        match std::mem::take(&mut self.knowledge_map.say) {
            Say::Stopped(again) | Say::Failed(_, again) => match again {
                Again::Everything => self.show_what_is_new(cx),
                Again::More => self.draw_more_collections(cx),
                Again::One(step) => self.load_map(step, cx),
            },
            other => self.knowledge_map.say = other,
        }
    }
    fn load_map(&mut self, step: Step, cx: &mut Context<Self>) {
        let state = &mut self.knowledge_map;
        state.sequence = state.sequence.wrapping_add(1);
        let id = state.sequence;
        let cmd = Command::KnowledgeMap(MapRequest {
            id,
            branch: step.branch.clone(),
            history: state.on(OptionKey::History),
        });
        if cx.global::<RuntimeClient>().0.send(cmd).is_ok() {
            state.pending = Some((id, step));
            state.say = Say::Working;
        } else {
            state.pending = None;
            state.queue.clear();
            let again = if state.drop_fresh() || step.branch == Branch::Overview {
                Again::Everything
            } else {
                Again::One(step)
            };
            state.say = Say::Failed("Sovra could not look this up just now.".into(), again);
        }
        cx.notify();
    }
    /// Takes in an answer for the map, and goes on with what is left to do.
    fn map_answered(
        &mut self,
        step: &Step,
        result: &Result<std::sync::Arc<MapPage>, String>,
        cx: &mut Context<Self>,
    ) {
        let s = &mut self.knowledge_map;
        let mut told = String::new();
        match result {
            Ok(page) => {
                let mut incoming = (**page).clone();
                words::say_plainly(&mut incoming);
                told = std::mem::take(&mut incoming.notices).join("  ");
                if s.fresh.as_ref().unwrap_or(&s.data).nodes.is_empty() {
                    incoming.people(
                        &self.state.connections.people,
                        &self.state.connections.groups,
                    );
                }
                if incoming
                    .nodes
                    .values()
                    .any(|node| node.layer == Layer::Projects && node.id.starts_with("chat:"))
                {
                    for thread in self
                        .state
                        .threads
                        .iter()
                        .filter(|thread| thread.is_active())
                    {
                        if let Some(node) = incoming.nodes.get_mut(&format!("chat:{}", thread.id))
                            && node.layer == Layer::Projects
                        {
                            node.label.clone_from(&thread.title);
                        }
                    }
                }
                s.take_in(step, incoming);
                if s.fresh.is_none() {
                    s.rebuild();
                }
            }
            Err(error) if step.branch == Branch::Overview => {
                // Without its beginning there is no new map. The old one stays.
                s.drop_fresh();
                s.queue.clear();
                s.say = Say::Failed(error.clone(), Again::Everything);
                cx.notify();
                return;
            }
            Err(error) => {
                s.taken.retain(|one| one != step);
                s.missed = Some((error.clone(), step.clone()));
            }
        }
        if let Some(next) = s.next_step() {
            self.load_map(next, cx);
            return;
        }
        s.say = if told.is_empty() {
            Say::Nothing
        } else {
            Say::Told(told)
        };
        s.show_fresh();
        if let Some((error, step)) = s.missed.take() {
            s.say = Say::Failed(error, Again::One(step));
        }
        cx.notify();
    }
    pub(crate) fn observe_knowledge_map(&mut self, event: &Event, cx: &mut Context<Self>) {
        use sovra_core::{
            MemoryEvent, MemoryReviewResult, artifacts::ArtifactEvent,
            connections::ConnectionEvent, file_index::IndexEvent, group::GroupEvent,
        };
        if let Event::FileIndex(event) = event {
            self.file_index.keep_links_through(event);
        }
        let s = &mut self.knowledge_map;
        if !s.open {
            return;
        }
        if let Event::KnowledgeMapped { request_id, result } = event {
            if s.pending.as_ref().map(|v| v.0) == Some(*request_id)
                && let Some((_, step)) = s.pending.take()
            {
                self.map_answered(&step, result, cx);
            }
            return;
        }
        let changed = match event {
            Event::FileIndex(IndexEvent::Roots(roots)) => {
                let ids = roots.iter().map(|r| r.id.clone()).collect();
                let changed = s.roots != ids;
                s.roots = ids;
                changed
            }
            Event::Memory(MemoryEvent::Review(r)) => matches!(
                r.result,
                Ok(MemoryReviewResult::Changed(_) | MemoryReviewResult::SourceStopped(_))
            ),
            Event::Projects(
                sovra_core::projects::ProjectEvent::Changed(_)
                | sovra_core::projects::ProjectEvent::Loaded(_),
            )
            | Event::Artifacts(ArtifactEvent::Deleted { .. } | ArtifactEvent::Saved(_))
            | Event::Connections(
                ConnectionEvent::PeopleChanged(_)
                | ConnectionEvent::GroupsChanged(_)
                | ConnectionEvent::Loaded(_),
            ) => true,
            Event::Group(g) => matches!(
                g.as_ref(),
                GroupEvent::Knowledge(_)
                    | GroupEvent::Artifacts(_)
                    | GroupEvent::Templates(_)
                    | GroupEvent::LeftGroup
                    | GroupEvent::Changed(_)
                    | GroupEvent::Memberships(_)
            ),
            _ => false,
        };
        if !changed {
            return;
        }
        if s.bare && !matches!(s.say, Say::Stopped(_)) {
            // Nobody is looking at a point yet, so there is nothing to keep.
            self.show_what_is_new(cx);
        } else if !s.newer {
            s.newer = true;
            cx.notify();
        }
    }
}
