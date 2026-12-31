//! What Sovra says first in an empty chat: one thing it can really do, in its own
//! words, and the start of a message that does it. Or, before any of that, what is
//! waiting for the person.
//!
//! The phones show the first twelve of these with the same words, except that the first one
//! there says to take a photo of the letter. Pure: which one
//! comes next and what may be offered are handed in, and nothing here reads a clock.

use std::collections::BTreeSet;

use crate::code::board::{AgentAsk, AgentBoard, AgentCard, AgentState};
use crate::models::UiLanguage;
use crate::notifications::truncate_chars;
use crate::shown_words::visible;
use crate::workflow_runs::QuestionRow;
use crate::workflows::Who;
use crate::workflows::inside_quotes;

/// One thing Sovra can do that a person may not know of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tip {
    Letter,
    Quotes,
    Research,
    Remember,
    Write,
    Schedule,
    Message,
    Budget,
    Order,
    Website,
    Differences,
    Explain,
    Screen,
    Folder,
    Team,
    Phone,
}

impl Tip {
    /// In the order they are said. The phones say the first twelve as well; the rest are
    /// done at the computer.
    pub const ALL: [Self; 16] = [
        Self::Letter,
        Self::Quotes,
        Self::Research,
        Self::Remember,
        Self::Write,
        Self::Schedule,
        Self::Message,
        Self::Budget,
        Self::Order,
        Self::Website,
        Self::Differences,
        Self::Explain,
        Self::Screen,
        Self::Folder,
        Self::Team,
        Self::Phone,
    ];

    /// The skills that do it, the main one first. With one of them off, it can't be done.
    #[must_use]
    pub fn skills(self) -> &'static [&'static str] {
        match self {
            Self::Letter => &["read-files"],
            Self::Quotes => &["table"],
            Self::Research => &[crate::DEEP_RESEARCH_SKILL],
            Self::Remember => &["knowledge"],
            Self::Write => &["document-author"],
            Self::Schedule => &["scheduler"],
            Self::Message => &["communications", "scheduler"],
            Self::Budget => &["spreadsheet"],
            Self::Order => &["todos"],
            Self::Website => &["coding"],
            Self::Differences => &["document-reader"],
            Self::Explain => &[],
            Self::Screen => &["build-ui"],
            Self::Folder => &["index-folder"],
            Self::Team => &["team"],
            Self::Phone => &["remote-control"],
        }
    }

    /// What Sovra says, and what **Try it** puts in the message box. It is never sent
    /// for the person: most of them end where their own words go on.
    #[must_use]
    pub fn words(self, language: &UiLanguage) -> Option<(&'static str, &'static str)> {
        match language.primary() {
            "en" => Some(self.english()),
            "ar" => Some(self.arabic()),
            _ => None,
        }
    }

    fn english(self) -> (&'static str, &'static str) {
        match self {
            Self::Letter => (
                "Give me a letter or a contract and I’ll tell you what it says in plain words.",
                "Explain this letter in plain words: ",
            ),
            Self::Quotes => (
                "Give me a few quotes and I’ll read them all, then put them side by side.",
                "Compare these quotes in a table: ",
            ),
            Self::Research => (
                "Ask a hard question. I’ll look into it and bring back a report with its sources.",
                // These words start the research team. "Research this" is an ordinary question.
                "Do deep research on ",
            ),
            Self::Remember => (
                "Tell me something once, like a birthday, and I’ll remember it.",
                "Remember that ",
            ),
            Self::Write => (
                "I can write the letter you keep putting off. Tell me who it’s to and what you want.",
                "Write a polite letter to ",
            ),
            Self::Schedule => (
                "I can do a job on my own every week, at a time you choose.",
                "Every Monday at 9, remind me to ",
            ),
            Self::Message => (
                "Once WhatsApp or Telegram is linked, I can text someone for you at a set time.",
                "Every Sunday at 10, text Mum good morning",
            ),
            Self::Budget => (
                "Tell me what comes in and what goes out, and I’ll lay out your month.",
                "Make a simple monthly budget from this: ",
            ),
            Self::Order => (
                "Too much on? Tell me everything and I’ll put it in order.",
                "Put these in order for tomorrow: ",
            ),
            Self::Website => (
                "Describe a website and I’ll build it.",
                "Build a website for ",
            ),
            Self::Differences => (
                "Got two contracts? I’ll list every difference between them.",
                "List every difference between these two documents: ",
            ),
            Self::Explain => (
                "Stuck on something? I’ll explain it simply, as if it’s new to you.",
                "Explain this to me simply, like I'm new to it: ",
            ),
            Self::Screen => (
                "I can make you a small page of your own, like a packing list to tick off.",
                "/build-ui A packing list for my trip, with boxes to tick and how many are left.",
            ),
            Self::Folder => (
                "Show me a folder. I’ll read it and list what’s inside: bills, letters, photos.",
                "/index-folder ",
            ),
            Self::Team => (
                "Give me a few jobs at once. I’ll share them out between helpers.",
                "/team Write a letter. Plan the budget. Pack for the trip.",
            ),
            Self::Phone => (
                "You can carry on this chat from your phone. I’ll show you how.",
                "/remote-control ",
            ),
        }
    }

    fn arabic(self) -> (&'static str, &'static str) {
        match self {
            Self::Letter => (
                "أعطني رسالة أو عقداً وسأخبرك بما فيه بكلمات بسيطة.",
                "اشرح لي هذه الرسالة بكلمات بسيطة: ",
            ),
            Self::Quotes => (
                "أعطني بضعة عروض أسعار وسأقرؤها كلها ثم أضعها جنباً إلى جنب.",
                "قارن بين عروض الأسعار هذه في جدول: ",
            ),
            Self::Research => (
                "اسأل سؤالاً صعباً. سأبحث فيه وأعود إليك بتقرير مع مصادره.",
                "/deep-research ",
            ),
            Self::Remember => ("أخبرني بشيء مرة واحدة، مثل عيد ميلاد، وسأتذكره.", "تذكّر أن "),
            Self::Write => (
                "أستطيع كتابة الرسالة التي تؤجلها. أخبرني لمن هي وماذا تريد.",
                "اكتب رسالة مهذبة إلى ",
            ),
            Self::Schedule => (
                "أستطيع القيام بمهمة وحدي كل أسبوع في الوقت الذي تختاره.",
                "كل يوم اثنين الساعة 9، ذكّرني بأن ",
            ),
            Self::Message => (
                "بعد ربط WhatsApp أو Telegram، أستطيع مراسلة شخص نيابة عنك في وقت محدد.",
                "كل يوم أحد الساعة 10، أرسل إلى أمي صباح الخير",
            ),
            Self::Budget => (
                "أخبرني بما يدخل وما يخرج من المال، وسأرتب لك شهرك.",
                "أنشئ ميزانية شهرية بسيطة من هذا: ",
            ),
            Self::Order => (
                "لديك الكثير؟ أخبرني بكل شيء وسأرتبه لك.",
                "رتّب هذه المهام ليوم غد: ",
            ),
            Self::Website => ("صِف موقعاً إلكترونياً وسأبنيه لك.", "أنشئ موقعاً إلكترونياً لـ "),
            Self::Differences => (
                "لديك عقدان؟ سأذكر كل اختلاف بينهما.",
                "اذكر كل اختلاف بين هذين المستندين: ",
            ),
            Self::Explain => (
                "هل يصعب عليك شيء؟ سأشرحه ببساطة، كأنه جديد عليك.",
                "اشرح لي هذا ببساطة، كأنني جديد عليه: ",
            ),
            Self::Screen => (
                "أستطيع أن أصنع لك صفحة صغيرة خاصة بك، مثل قائمة أمتعة تضع عليها علامات.",
                "/build-ui قائمة أمتعة لرحلتي، مع مربعات للتأشير وعدد ما تبقى.",
            ),
            Self::Folder => (
                "دلّني على مجلد وسأقرؤه وأخبرك بما فيه: فواتير ورسائل وصور.",
                "/index-folder ",
            ),
            Self::Team => (
                "أعطني عدة مهام دفعة واحدة وسأوزعها على المساعدين.",
                "/team اكتب رسالة. خطط للميزانية. جهّز أمتعة الرحلة.",
            ),
            Self::Phone => (
                "يمكنك متابعة هذه المحادثة من هاتفك. سأريك كيف.",
                "/remote-control ",
            ),
        }
    }
}

/// What to say at this place in the order: the tip that stands there or, when it can't be
/// offered, the next one that can. So a skill switched off somewhere else changes what is
/// being read only when it is about that very skill.
#[must_use]
pub fn tip(place: usize, offered: impl Fn(Tip) -> bool) -> Option<Tip> {
    let from = place % Tip::ALL.len();
    let (before, after) = Tip::ALL.split_at(from);
    after
        .iter()
        .chain(before)
        .copied()
        .find(|tip| offered(*tip))
}

/// The place after this tip, where the next one is looked for.
#[must_use]
pub fn place_after(said: Tip) -> usize {
    said as usize + 1
}

/// "Good morning", with the person's first name when it is known. `hour` is the hour on
/// their clock. `None` in a language the tips are not written in.
pub fn greeting(language: &UiLanguage, hour: Option<u8>, name: Option<&str>) -> Option<String> {
    let arabic = match language.primary() {
        "en" => false,
        "ar" => true,
        _ => return None,
    };
    let words = match (hour, arabic) {
        (Some(5..=11), false) => "Good morning",
        (Some(12..=17), false) => "Good afternoon",
        (Some(_), false) => "Good evening",
        (None, false) => "Hello",
        (Some(5..=11), true) => "صباح الخير",
        (Some(_), true) => "مساء الخير",
        (None, true) => "مرحباً",
    };
    Some(match (name, arabic) {
        (Some(name), false) => format!("{words}, {name}"),
        (Some(name), true) => format!("{words}، {name}"),
        (None, _) => words.to_owned(),
    })
}

/// Something that cannot go on without the person, which is said before any tip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Waiting {
    /// One coding session, by its id, and what to call it.
    Session {
        id: String,
        name: Option<String>,
        asks: bool,
    },
    /// Several of them.
    Sessions(usize),
    /// A workflow's question, by [`QuestionRow::key`], and the workflow's name.
    Question { key: String, workflow: String },
}

/// What the person said **Later** to. What comes to wait after that is not in it, also when
/// the same session asks again.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PutOff {
    sessions: BTreeSet<(String, crate::Timestamp)>,
    questions: BTreeSet<String>,
}

impl PutOff {
    /// Everything that waits now.
    #[must_use]
    pub fn all(board: &AgentBoard, questions: &[QuestionRow]) -> Self {
        Self {
            sessions: sessions(board)
                .map(|card| (card.id.clone(), card.since))
                .collect(),
            questions: for_me(questions).map(QuestionRow::key).collect(),
        }
    }
}

/// In the board's own order: whoever has waited longest comes first.
fn sessions(board: &AgentBoard) -> impl Iterator<Item = &AgentCard> {
    board
        .cards()
        .into_iter()
        .filter(|card| card.state == AgentState::NeedsYou)
}

/// A card has answer buttons only for a question this person may answer.
fn for_me(questions: &[QuestionRow]) -> impl Iterator<Item = &QuestionRow> {
    questions
        .iter()
        .filter(|question| !question.trial && question.who.contains(&Who::Me))
}

/// What waits for the person now and was not put off: their coding sessions first, then the
/// oldest question a workflow has. A question asked only to try a workflow out waits for
/// nobody.
pub fn waiting(board: &AgentBoard, questions: &[QuestionRow], put_off: &PutOff) -> Option<Waiting> {
    let mut sessions =
        sessions(board).filter(|card| !put_off.sessions.contains(&(card.id.clone(), card.since)));
    if let Some(card) = sessions.next() {
        let more = sessions.count();
        return Some(if more > 0 {
            Waiting::Sessions(more + 1)
        } else {
            Waiting::Session {
                id: card.id.clone(),
                name: name(card),
                asks: matches!(card.asks.first(), Some(AgentAsk::Question { .. })),
            }
        });
    }
    let question =
        for_me(questions).find(|question| !put_off.questions.contains(&question.key()))?;
    // The name may come from a shared file, and stands inside the quotes of either language.
    let workflow = inside_quotes(question.title.trim()).replace(['«', '»'], "'");
    Some(Waiting::Question {
        key: question.key(),
        workflow: truncate_chars(&workflow, 60),
    })
}

fn name(card: &AgentCard) -> Option<String> {
    let title = card.title.trim();
    (!title.is_empty()).then(|| truncate_chars(&visible(title), 60))
}

impl Waiting {
    /// What Sovra says about it. `None` in a language the tips are not written in.
    pub fn words(&self, language: &UiLanguage) -> Option<String> {
        Some(match (language.primary(), self) {
            ("en", Self::Session { name, asks, .. }) => {
                let who = name.as_deref().unwrap_or("One of your sessions");
                if *asks {
                    format!("{who} has a question for you.")
                } else {
                    format!("{who} needs your OK to go on.")
                }
            }
            ("en", Self::Sessions(count)) => {
                format!("{count} sessions need an answer from you.")
            }
            ("en", Self::Question { workflow, .. }) if workflow.is_empty() => {
                "One of your workflows has a question for you.".to_owned()
            }
            ("en", Self::Question { workflow, .. }) => {
                format!("Your “{workflow}” workflow has a question for you.")
            }
            ("ar", Self::Session { name, asks, .. }) => {
                let who = name.as_deref().unwrap_or("إحدى جلساتك");
                if *asks {
                    format!("هناك سؤال لك من {who}.")
                } else {
                    format!("هناك طلب موافقة لك من {who}.")
                }
            }
            ("ar", Self::Sessions(count)) => format!("عدد الجلسات التي تنتظر ردك: {count}."),
            ("ar", Self::Question { workflow, .. }) if workflow.is_empty() => {
                "لديك سؤال من أحد مسارات العمل.".to_owned()
            }
            ("ar", Self::Question { workflow, .. }) => {
                format!("لديك سؤال من مسار العمل «{workflow}».")
            }
            _ => return None,
        })
    }
}

/// The words on the buttons in the bubble.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TipButton {
    TryIt,
    SomethingElse,
    Answer,
    SeeThem,
    Later,
}

impl TipButton {
    /// Other languages read English; the bubble is only shown where the tips are written.
    pub fn label(self, language: &UiLanguage) -> &'static str {
        let arabic = language.primary() == "ar";
        match (self, arabic) {
            (Self::TryIt, false) => "Try it",
            (Self::TryIt, true) => "جرّبها",
            (Self::SomethingElse, false) => "Something else",
            (Self::SomethingElse, true) => "شيء آخر",
            (Self::Answer, false) => "Answer",
            (Self::Answer, true) => "أجب",
            (Self::SeeThem, false) => "See them",
            (Self::SeeThem, true) => "اعرضها",
            (Self::Later, false) => "Later",
            (Self::Later, true) => "لاحقاً",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skills::SkillCatalog;

    #[test]
    fn every_tip_is_something_a_skill_does() {
        let skills = SkillCatalog::default();
        for tip in Tip::ALL {
            for name in tip.skills() {
                let skill = skills
                    .find(name)
                    .unwrap_or_else(|| panic!("{tip:?} is about a skill that is gone: {name}"));
                assert!(skill.builtin, "{tip:?}");
            }
        }
    }

    #[test]
    fn what_try_it_writes_reaches_the_skill_it_names() {
        let skills = SkillCatalog::default();
        for language in [UiLanguage::english(), UiLanguage::arabic()] {
            for tip in Tip::ALL {
                let (_, draft) = tip.words(&language).unwrap();
                // The research team starts only for the words it knows, and those need a
                // subject.
                let asked = if tip == Tip::Research {
                    format!("{draft}owls")
                } else {
                    draft.to_owned()
                };
                if draft.starts_with('/') || tip == Tip::Research {
                    let found = skills.resolve(&asked).unwrap().unwrap();
                    assert_eq!(
                        Some(&found.skill.name.as_str()),
                        tip.skills().first(),
                        "{tip:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_tip_is_short_says_something_new_and_has_no_shortcut_to_learn() {
        for language in [UiLanguage::english(), UiLanguage::arabic()] {
            let mut said = BTreeSet::new();
            for tip in Tip::ALL {
                let (says, draft) = tip.words(&language).unwrap();
                assert!(says.chars().count() <= 90, "{tip:?} is too long: {says}");
                assert!(!says.contains('/'), "{tip:?} shows a shortcut");
                assert!(!draft.trim().is_empty(), "{tip:?}");
                assert!(said.insert(says), "{tip:?} is said twice");
            }
        }
        let french = UiLanguage::from_tag("fr");
        assert_eq!(Tip::Letter.words(&french), None);
        assert_eq!(greeting(&french, Some(9), None), None);
    }

    #[test]
    fn all_that_may_be_offered_are_said_before_one_comes_again() {
        let without_phone = |tip: Tip| tip != Tip::Phone;
        let mut place = 7;
        let mut said = Vec::new();
        for _ in 0..Tip::ALL.len() {
            let now = tip(place, without_phone).unwrap();
            place = place_after(now);
            said.push(now);
        }
        let last = said.pop();
        let different: BTreeSet<_> = said.iter().map(|tip| format!("{tip:?}")).collect();
        assert_eq!(different.len(), 15);
        assert!(!said.contains(&Tip::Phone));
        assert_eq!(last, said.first().copied(), "then it starts over");
        assert_eq!(tip(3, |_| false), None);
    }

    #[test]
    fn what_is_being_read_stays_when_something_else_is_switched_off() {
        for (place, now) in Tip::ALL.into_iter().enumerate() {
            assert_eq!(tip(place, |_| true), Some(now));
            assert_eq!(
                place_after(now),
                place + 1,
                "ALL is in the order of the list"
            );
            for off in Tip::ALL.into_iter().filter(|off| *off != now) {
                assert_eq!(tip(place, |tip| tip != off), Some(now), "{off:?} is off");
            }
        }
    }

    #[test]
    fn the_greeting_follows_the_clock_on_the_wall() {
        let english = UiLanguage::english();
        let at = |hour, name| greeting(&english, hour, name).unwrap();
        assert_eq!(at(Some(5), Some("Ada")), "Good morning, Ada");
        assert_eq!(at(Some(11), None), "Good morning");
        assert_eq!(at(Some(12), None), "Good afternoon");
        assert_eq!(at(Some(17), None), "Good afternoon");
        assert_eq!(at(Some(18), None), "Good evening");
        assert_eq!(at(Some(4), None), "Good evening");
        // Before this computer's time zone is known nothing is guessed.
        assert_eq!(at(None, Some("Ada")), "Hello, Ada");
    }

    #[test]
    fn what_waits_is_said_with_the_names_that_are_there() {
        let english = UiLanguage::english();
        let session = |name: Option<&str>, asks| Waiting::Session {
            id: "a".into(),
            name: name.map(str::to_owned),
            asks,
        };
        for (waiting, words) in [
            (
                session(Some("Kitchen refit"), true),
                "Kitchen refit has a question for you.",
            ),
            (
                session(None, false),
                "One of your sessions needs your OK to go on.",
            ),
            (Waiting::Sessions(3), "3 sessions need an answer from you."),
            (
                Waiting::Question {
                    key: "q".into(),
                    workflow: "Morning note".into(),
                },
                "Your “Morning note” workflow has a question for you.",
            ),
        ] {
            assert_eq!(waiting.words(&english).as_deref(), Some(words));
            assert!(waiting.words(&UiLanguage::arabic()).is_some());
        }
        assert_eq!(
            waiting(&AgentBoard::default(), &[], &PutOff::default()),
            None
        );
    }

    #[test]
    fn a_question_is_only_said_to_someone_who_may_answer_it() {
        use crate::workflows::{RunId, StepId, WaitId, WorkflowId};
        let asks = |run: &str, who: Who, trial| QuestionRow {
            run: RunId::from(run),
            workflow: WorkflowId::from("w"),
            title: format!("Workflow {run}"),
            wait: WaitId::question(&StepId::from("ask"), 1),
            words: "Send it?".into(),
            kind: crate::workflow_runs::QuestionKind::YesOrNo,
            covers: None,
            expires_at: None,
            when_expired: None,
            answer_goes_to: None,
            who: vec![who],
            asked_next: Vec::new(),
            content: crate::group::ContentHash([7; 32]),
            trial,
            chat: None,
        };
        let sam = Who::Person { name: "Sam".into() };
        let not_mine = [asks("1", sam, false), asks("2", Who::Me, true)];
        let nobody_yet = AgentBoard::default();
        let nothing = PutOff::default();
        assert_eq!(waiting(&nobody_yet, &not_mine, &nothing), None);
        let mine = asks("3", Who::Me, false);
        let key = mine.key();
        let rows = [not_mine[0].clone(), not_mine[1].clone(), mine];
        let workflow = "Workflow 3".into();
        assert_eq!(
            waiting(&nobody_yet, &rows, &nothing),
            Some(Waiting::Question { key, workflow })
        );
        // Later is about what waits now. What comes after it is said.
        let later = PutOff::all(&nobody_yet, &rows);
        assert_eq!(waiting(&nobody_yet, &rows, &later), None);
        let mut next = asks("4", Who::Me, false);
        next.title = "A” workflow is done. “».".into();
        let rows = [rows[2].clone(), next];
        let said = waiting(&nobody_yet, &rows, &later).unwrap();
        assert_eq!(
            said.words(&UiLanguage::english()).as_deref(),
            Some("Your “A' workflow is done. ''.” workflow has a question for you.")
        );
    }
}
