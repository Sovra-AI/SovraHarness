use super::super::{Skill, SkillCatalog, SkillEvent, SkillKind, builtin_skills, valid_name};
use super::*;
use crate::workflows::Definition;

fn id(name: &str) -> WorkflowId {
    WorkflowId::new(name)
}

/// A workflow as the desk remembers it from one time to the next.
#[derive(Clone)]
struct Kept {
    id: WorkflowId,
    title: String,
    created_at: Timestamp,
    shortcuts: Shortcuts,
}

struct Desk {
    workflows: Vec<Kept>,
    taken: BTreeSet<String>,
}

impl Desk {
    fn new() -> Self {
        Self {
            workflows: Vec::new(),
            taken: SkillCatalog::default().taken_names(),
        }
    }

    fn add(&mut self, name: &str, title: &str) {
        self.workflows.push(Kept {
            id: id(name),
            title: title.to_owned(),
            created_at: Timestamp(i64::try_from(self.workflows.len()).unwrap()),
            shortcuts: Shortcuts::default(),
        });
        self.settle();
    }

    fn call(&mut self, name: &str, title: &str) {
        let at = self
            .workflows
            .iter()
            .position(|w| w.id == id(name))
            .unwrap();
        self.workflows[at].title = title.to_owned();
        self.settle();
    }

    /// Names them until nothing changes, which is after one time.
    fn settle(&mut self) {
        for round in 0..2 {
            let naming: Vec<_> = self
                .workflows
                .iter()
                .map(|kept| Naming {
                    id: &kept.id,
                    title: &kept.title,
                    created_at: kept.created_at,
                    shortcuts: &kept.shortcuts,
                })
                .collect();
            let changed = name_workflows(&naming, &self.taken);
            assert!(round == 0 || changed.is_empty(), "{changed:?}");
            for (id, shortcuts) in changed {
                // As a record that was written down and read again.
                let json = serde_json::to_string(&shortcuts).unwrap();
                let read = serde_json::from_str(&json).unwrap();
                assert_eq!(shortcuts, read);
                self.workflows
                    .iter_mut()
                    .find(|kept| kept.id == id)
                    .unwrap()
                    .shortcuts = read;
            }
        }
        let names: BTreeSet<_> = self.workflows.iter().map(|w| self.of(&w.id)).collect();
        assert_eq!(names.len(), self.workflows.len(), "{names:?}");
        for name in names {
            assert!(valid_name(name) && !self.taken.contains(name), "{name}");
        }
    }

    fn of(&self, id: &WorkflowId) -> &str {
        let kept = self.workflows.iter().find(|w| w.id == *id).unwrap();
        &kept.shortcuts.now.as_ref().unwrap().name
    }

    fn name(&self, name: &str) -> &str {
        self.of(&id(name))
    }

    fn catalogue(&self) -> SkillCatalog {
        let mut catalogue = SkillCatalog::default();
        catalogue.set_workflows(
            self.workflows
                .iter()
                .map(|kept| WorkflowSkill {
                    id: kept.id.clone(),
                    name: self.of(&kept.id).to_owned(),
                    former: kept
                        .shortcuts
                        .before
                        .iter()
                        .map(|before| before.name.clone())
                        .collect(),
                    title: kept.title.clone(),
                    version: Definition::draft(kept.id.clone(), kept.title.clone()).hash(),
                    standing: Standing::On,
                    by_itself: false,
                    does: vec!["It starts when you press Run.".into()],
                    more: 0,
                })
                .collect(),
        );
        catalogue
    }
}

fn refusal(catalogue: &SkillCatalog, text: &str) -> String {
    catalogue
        .workflow_call(text)
        .expect("a workflow's name")
        .expect_err("it does not start")
        .reason
}

#[test]
fn a_name_is_made_of_the_title() {
    for (title, name) in [
        ("Morning summary", "morning-summary"),
        ("  Sam's  list: 3 things! ", "sams-list-3-things"),
        ("Résumé für Müller & Søn", "resume-fur-muller-son"),
        ("Re\u{301}sume\u{301}", "resume"),
        ("ŁÓDŹ straße", "lodz-strasse"),
        ("ملخص الصباح", "my-workflow"),
        ("每天早上的摘要", "my-workflow"),
        ("***", "my-workflow"),
        ("24/7", "my-workflow"),
        ("تقرير PDF", "pdf"),
        // The names of skills are theirs, and so are their other names.
        ("Workflows", "workflows-2"),
        ("Automate", "automate-2"),
        ("Table", "table-2"),
        ("Say", "say-2"),
    ] {
        let mut desk = Desk::new();
        desk.add("w", title);
        assert_eq!(desk.name("w"), name, "{title}");
    }
    let mut desk = Desk::new();
    for number in 0..12 {
        desk.add(&format!("w{number}"), &"long words ".repeat(12));
    }
    assert_eq!(desk.name("w0").len(), 64);
    assert!(desk.name("w11").ends_with("-12"), "{}", desk.name("w11"));
}

#[test]
fn a_name_stays_while_its_title_does() {
    let mut desk = Desk::new();
    desk.add("first", "Morning summary");
    desk.add("second", "Morning summary");
    desk.add("third", "Morning summary");
    assert_eq!(desk.name("first"), "morning-summary");
    assert_eq!(desk.name("second"), "morning-summary-2");
    // The first is deleted: the others keep theirs, and the free one goes to the next.
    desk.workflows.remove(0);
    desk.settle();
    assert_eq!(desk.name("second"), "morning-summary-2");
    assert_eq!(desk.name("third"), "morning-summary-3");
    desk.add("fourth", "Morning summary");
    assert_eq!(desk.name("fourth"), "morning-summary");
    // Another way to write the same words is the same name.
    desk.call("second", "Morning Summary!");
    assert_eq!(desk.name("second"), "morning-summary-2");
    // One made earlier that comes back does not take a name in use.
    desk.workflows.insert(
        0,
        Kept {
            id: id("old"),
            title: "Morning summary".into(),
            created_at: Timestamp(-5),
            shortcuts: Shortcuts::default(),
        },
    );
    desk.settle();
    assert_eq!(desk.name("fourth"), "morning-summary");
    assert_eq!(desk.name("old"), "morning-summary-4");
}

#[test]
fn a_new_title_gives_a_new_name_and_the_old_one_is_nobody_elses() {
    let mut desk = Desk::new();
    desk.add("mine", "Morning summary");
    desk.call("mine", "Evening summary");
    assert_eq!(desk.name("mine"), "evening-summary");
    desk.add("other", "Morning summary");
    assert_eq!(desk.name("other"), "morning-summary-2");
    let catalogue = desk.catalogue();
    let said = catalogue
        .workflow_call("/Morning-Summary")
        .unwrap()
        .unwrap_err();
    assert_eq!(
        said.reason,
        "Nothing was started. That workflow is now called \"Evening summary\" and runs with \
         /evening-summary."
    );
    assert_eq!(said.workflow, Some(id("mine")));
    // Back to the old title, back to the old name.
    desk.call("mine", "Morning summary");
    assert_eq!(desk.name("mine"), "morning-summary");
    assert_eq!(
        refusal(&desk.catalogue(), "/evening-summary"),
        "Nothing was started. That workflow is now called \"Morning summary\" and runs with \
         /morning-summary."
    );
    // Once it is gone its names are free.
    desk.workflows.remove(0);
    desk.add("new", "Evening summary");
    assert_eq!(desk.name("new"), "evening-summary");
}

#[test]
fn a_skill_takes_the_name_and_keeps_it() {
    let mut desk = Desk::new();
    desk.add("mine", "Weekly plan");
    let mut catalogue = desk.catalogue();
    let mut skills = builtin_skills();
    let mut own = skills
        .iter()
        .find(|skill| skill.kind == SkillKind::Procedure)
        .unwrap()
        .clone();
    own.name = "weekly-plan".into();
    own.aliases.clear();
    own.builtin = false;
    own.enabled = false;
    skills.push(own);
    catalogue
        .apply(&SkillEvent::Loaded {
            skills,
            issues: Vec::new(),
        })
        .unwrap();
    // At once, before the workflow has another name: the skill is asked, also when it is
    // off, and nothing of the workflow starts or is offered under that name.
    assert_eq!(catalogue.workflows().len(), 1);
    assert!(catalogue.workflow_call("/weekly-plan").is_none());
    assert_eq!(catalogue.search_workflows(""), [] as [&WorkflowSkill; 0]);
    assert!(
        catalogue
            .resolve("/weekly-plan")
            .unwrap_err()
            .0
            .contains("disabled")
    );
    desk.taken = catalogue.taken_names();
    desk.settle();
    assert_eq!(desk.name("mine"), "weekly-plan-2");
    // The skill goes again. The workflow keeps its name, and the old one names it.
    desk.taken = SkillCatalog::default().taken_names();
    desk.settle();
    assert_eq!(desk.name("mine"), "weekly-plan-2");
    assert!(refusal(&desk.catalogue(), "/weekly-plan").contains("runs with /weekly-plan-2"));
}

#[test]
fn names_that_were_tampered_with_or_stand_twice_are_put_right() {
    let mut desk = Desk::new();
    for (name, stored) in [
        ("a", "help"),
        ("b", "Not A Name"),
        ("c", "same"),
        ("d", "same"),
    ] {
        desk.workflows.push(Kept {
            id: id(name),
            title: "Same".into(),
            created_at: Timestamp(0),
            shortcuts: Shortcuts {
                now: Some(Shortcut {
                    name: stored.into(),
                    title: "Same".into(),
                }),
                before: Vec::new(),
            },
        });
    }
    desk.settle();
    assert_eq!(desk.name("c"), "same");
    assert_eq!(desk.name("a"), "same-2");
    // Only so many earlier names are kept.
    let mut desk = Desk::new();
    desk.add("mine", "Plan");
    for number in 0..MAX_FORMER_NAMES + 5 {
        desk.call("mine", &format!("Plan for {number} people"));
    }
    assert_eq!(desk.workflows[0].shortcuts.before.len(), MAX_FORMER_NAMES);
}

#[test]
fn only_a_workflow_that_can_run_is_called_and_it_takes_no_words() {
    let mut desk = Desk::new();
    desk.add("mine", "Morning \"summary\"");
    let mut catalogue = desk.catalogue();
    assert_eq!(
        catalogue
            .workflow_call(" /Morning-Summary ")
            .unwrap()
            .unwrap()
            .id,
        id("mine")
    );
    assert_eq!(
        refusal(&catalogue, "/morning-summary for Sam"),
        "Nothing was started. The workflow \"Morning 'summary'\" takes no words after its \
         name. Send /morning-summary alone to run it."
    );
    for ordinary in [
        "morning-summary",
        "Try /morning-summary",
        "/home/sam",
        "/",
        "/no-such",
    ] {
        assert!(catalogue.workflow_call(ordinary).is_none(), "{ordinary}");
    }
    let mut workflow = catalogue.workflows()[0].clone();
    for (standing, said, stands) in [
        (
            Standing::Off,
            "This workflow is off. Turn it on before you run it. Open Workflows and choose \
             \"Morning 'summary'\".",
            true,
        ),
        (Standing::Deleted, "That workflow is no longer here.", false),
        (
            Standing::CannotRun("Turn it on again.".into()),
            "Turn it on again.",
            true,
        ),
    ] {
        workflow.standing = standing;
        catalogue.set_workflows(vec![workflow.clone()]);
        for text in ["/morning-summary", "/morning-summary for Sam"] {
            let refused = catalogue.workflow_call(text).unwrap().unwrap_err();
            assert_eq!(refused.reason, said);
            assert_eq!(refused.workflow.is_some(), stands);
        }
    }
}

#[test]
fn nothing_that_looks_for_a_skill_finds_a_workflow() {
    let mut desk = Desk::new();
    desk.add("mine", "Morning summary");
    desk.add("mine too", "Old name");
    desk.call("mine too", "New name");
    let catalogue = desk.catalogue();
    assert_eq!(catalogue.skills(), SkillCatalog::default().skills());
    assert!(catalogue.find("morning-summary").is_none());
    assert_eq!(catalogue.search_all("morning summary"), [] as [&Skill; 0]);
    assert!(catalogue.help_for("/morning-summary").is_none());
    let tools: Vec<String> = catalogue
        .skills()
        .iter()
        .flat_map(|skill| skill.tools.clone())
        .collect();
    let guide = catalogue.auto_apply_guide(&tools).unwrap();
    assert!(!guide.contains("orning"), "{guide}");
    for name in ["morning-summary", "old-name", "new-name"] {
        let refused = catalogue.resolve(&format!("/{name} now")).unwrap_err().0;
        assert_eq!(
            refused,
            format!(
                "/{name} is a workflow. Only a person starts one, in Sovra on the computer or on \
                 a paired phone."
            )
        );
        assert!(catalogue.names_workflow(&format!("/{name}")));
    }
}

#[test]
fn a_title_is_found_in_its_own_script() {
    let mut desk = Desk::new();
    desk.add("ar", "ملخص الصباح");
    desk.add("zh", "每天早上的摘要");
    desk.add("en", "Morning summary");
    desk.add("help", "Help Sam pay");
    let catalogue = desk.catalogue();
    let found = |typed: &str| -> Vec<&str> {
        catalogue
            .workflow_query(typed, typed.len())
            .map(|query| {
                catalogue
                    .search_workflows(query)
                    .into_iter()
                    .map(|workflow| workflow.id.as_str())
                    .collect()
            })
            .unwrap_or_default()
    };
    assert_eq!(found("/"), ["help", "en", "ar", "zh"]);
    for typed in [
        "/م",
        "/ملخص",
        "/ملخص ",
        "/ملخص الصب",
        "/ملخص الصباح",
        "/الصباح",
    ] {
        assert_eq!(found(typed), ["ar"], "{typed}");
    }
    for typed in ["/每", "/每天早上的摘要", "/摘要"] {
        assert_eq!(found(typed), ["zh"], "{typed}");
    }
    for typed in ["/morn", "/Morning summ", "/summary"] {
        assert_eq!(found(typed), ["en"], "{typed}");
    }
    // It runs with a name anybody can type.
    assert!(desk.name("ar").starts_with("my-workflow"));
    // A shortcut with words after it is a shortcut, whatever a workflow is called.
    assert_eq!(catalogue.workflow_query("/help sam", 9), None);
    // And ordinary text after a slash is ordinary text.
    for typed in [
        "/home/sam",
        "/ملخص اليوم",
        "/摘要 今天",
        "/morning\nsummary",
    ] {
        assert_eq!(
            catalogue.workflow_query(typed, typed.len()),
            None,
            "{typed}"
        );
    }
}

#[test]
fn the_menu_shows_a_workflow_as_one_and_skills_that_are_called_so_first() {
    let mut desk = Desk::new();
    desk.add("table", "Table of invoices");
    desk.add("morning", "Morning summary");
    desk.add("ar", "ملخص الصباح");
    let catalogue = desk.catalogue();
    let menu = |typed: &str| -> Vec<String> {
        catalogue
            .menu(typed, typed.len())
            .unwrap_or_default()
            .into_iter()
            .map(|offered| match offered {
                Offered::Skill(skill) => format!("skill {}", skill.name),
                Offered::Workflow(workflow) => format!("workflow {}", workflow.name),
            })
            .collect()
    };
    // Everything, with the workflows after the skills.
    let all = menu("/");
    assert_eq!(all.len(), catalogue.search("").len() + 3);
    assert!(
        all[all.len() - 3..]
            .iter()
            .all(|line| line.starts_with("workflow"))
    );
    // The skill that is called so comes first, so Enter still means what it did.
    let table = menu("/tab");
    assert_eq!(table[0], "skill table");
    assert!(table.contains(&"workflow table-of-invoices".to_owned()));
    assert_eq!(menu("/table")[0], "skill table");
    // A workflow that is called so comes before a skill that only mentions the word.
    assert_eq!(menu("/morning")[0], "workflow morning-summary");
    // Its whole name is it, whatever else fits.
    assert_eq!(menu("/table-of-invoices")[0], "workflow table-of-invoices");
    // Its own title, in its own script and with its spaces, offers nothing else.
    assert_eq!(menu("/ملخص الص"), ["workflow my-workflow"]);
    assert_eq!(catalogue.menu("/table of", 9), None);
    assert_eq!(catalogue.menu("What is a table?", 16), None);
}
