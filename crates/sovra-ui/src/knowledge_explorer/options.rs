//! How a search is done: the language of the files, how dated readings are
//! grouped, and rules for people who write their own.

use super::*;
use gpui_kit::component::input::Textarea;

/// What a search may find other forms of a word in.
const LANGUAGES: [(Language, &str); 8] = [
    (Language::English, "English"),
    (Language::French, "French"),
    (Language::German, "German"),
    (Language::Spanish, "Spanish"),
    (Language::Italian, "Italian"),
    (Language::Portuguese, "Portuguese"),
    (Language::Dutch, "Dutch"),
    (Language::Arabic, "Arabic"),
];

const GROUPS: [(&str, u32); 3] = [("Minute", 60), ("Hour", 3_600), ("Day", 86_400)];

/// The options of a search with the rules a person wrote, or what is wrong with
/// them in words that say where to look.
fn with_rules(
    language: Language,
    window_seconds: u32,
    rules: &str,
) -> Result<AnalysisOptions, String> {
    let chosen = AnalysisOptions {
        language,
        window_seconds,
        ..AnalysisOptions::default()
    };
    if rules.trim().is_empty() {
        return Ok(chosen);
    }
    let mut options: AnalysisOptions =
        serde_json::from_str(rules).map_err(|error| what_is_wrong(&error))?;
    // What the rules leave out is as it is chosen above them.
    let named: serde_json::Map<String, serde_json::Value> =
        serde_json::from_str(rules).map_err(|error| what_is_wrong(&error))?;
    if !named.contains_key("language") {
        options.language = language;
    }
    if !named.contains_key("window_seconds") {
        options.window_seconds = window_seconds;
    }
    options.validate().map_err(str::to_owned)?;
    Ok(options)
}

/// What the reader of the rules stumbled over, for somebody who did not write
/// that reader.
fn what_is_wrong(error: &serde_json::Error) -> String {
    use serde_json::error::Category;
    let said = error.to_string();
    let names: Vec<&str> = said.split('`').skip(1).step_by(2).collect();
    let known = |names: &[&str]| names.join(", ");
    let place = format!("line {}, character {}", error.line(), error.column());
    match error.classify() {
        Category::Eof => {
            "Something is missing at the end, such as a closing bracket } or ].".to_owned()
        }
        Category::Syntax | Category::Io => format!(
            "Something is out of place at {place}. Look for a missing comma, colon, quotation mark or bracket just before it."
        ),
        Category::Data => match names.as_slice() {
            [wrong, rest @ ..] if said.starts_with("unknown") && !rest.is_empty() => format!(
                "“{wrong}” at {place} is not known. What can stand there: {}.",
                known(rest)
            ),
            [missing, ..] if said.starts_with("missing field") => {
                format!("“{missing}” is missing before {place}.")
            }
            [twice, ..] if said.starts_with("duplicate field") => {
                format!("“{twice}” is there twice, the second time at {place}.")
            }
            _ => format!(
                "What stands at {place} is of the wrong kind. Check whether a number, words in quotation marks or a list [ ] belongs there."
            ),
        },
    }
}

impl ExplorerView {
    fn rules_read(&self, cx: &App) -> Result<AnalysisOptions, String> {
        with_rules(
            self.language,
            self.window_seconds,
            &self.rules.read(cx).value(),
        )
    }

    /// The options a search is sent with. Rules with a fault in them are left
    /// out, so that the search box works whatever stands in that other box.
    pub(super) fn options_in_use(&self, cx: &App) -> AnalysisOptions {
        self.rules_read(cx).unwrap_or_else(|_| AnalysisOptions {
            language: self.language,
            window_seconds: self.window_seconds,
            ..AnalysisOptions::default()
        })
    }
}

impl Shell {
    /// An option is another one now. What is being looked for is looked for
    /// again with it.
    fn search_differently(&mut self, cx: &mut Context<Self>) {
        self.explore_sources(cx);
        cx.notify();
    }

    /// A letter was typed into the rules. They are looked at each time, and used
    /// once they can be read and nothing has been typed for a moment.
    pub(super) fn search_rules_changed(&mut self, cx: &mut Context<Self>) {
        if self.explorer.rules_read(cx).is_ok() && !self.explorer.words(cx).is_empty() {
            self.explorer.pending = None;
            self.search_soon(cx);
        }
        cx.notify();
    }
}

/// The options, open at the top of the home page or of the results.
pub(crate) fn options_panel(shell: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
    let view = &shell.explorer;
    if view.options == Options::Closed {
        return None;
    }
    let t = design::tokens(cx);
    let language = LANGUAGES
        .iter()
        .find(|(one, _)| *one == view.language)
        .map_or("English", |(_, name)| name);
    let group = GROUPS
        .iter()
        .find(|(_, seconds)| *seconds == view.window_seconds)
        .map_or("Day", |(name, _)| name);
    let languages = LANGUAGES
        .into_iter()
        .enumerate()
        .map(|(i, (language, name))| {
            design::in_sight(
                design::library::tab(
                    ("explorer-language", i),
                    name,
                    view.language == language,
                    cx,
                )
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.explorer.language = language;
                    shell.search_differently(cx);
                })),
            )
            .into_any_element()
        })
        .collect::<Vec<_>>();
    let groups = GROUPS
        .into_iter()
        .enumerate()
        .map(|(i, (name, seconds))| {
            design::in_sight(
                design::library::tab(
                    ("explorer-window", i),
                    name,
                    view.window_seconds == seconds,
                    cx,
                )
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.explorer.window_seconds = seconds;
                    shell.search_differently(cx);
                })),
            )
            .into_any_element()
        })
        .collect::<Vec<_>>();
    let expert = view.options == Options::Expert;
    let panel = v_flex()
        .id("explore-options")
        .test_support()
        .role(Role::Group)
        .aria_label("Search options")
        .w_full()
        .min_w_0()
        .items_start()
        .gap(t.space.medium)
        .p(t.space.medium)
        .sovra_surface(Surface::Matte, cx)
        // The page around it would close a result first.
        .on_key_down(
            cx.listener(|shell, event: &gpui_kit::KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    shell.explorer.options = Options::Closed;
                    shell
                        .explorer
                        .query
                        .update(cx, |query, cx| query.focus(window, cx));
                    cx.stop_propagation();
                    cx.notify();
                }
            }),
        )
        .child(choice(
            (
                "explore-selected-language",
                format!("Language of your files: {language}"),
            ),
            (
                "explore-language-help",
                "Sovra then finds other forms of a word too, such as “houses” for “house”.",
            ),
            languages,
            cx,
        ))
        .child(choice(
            (
                "explore-selected-window",
                format!("Count readings with a date together by: {}", group.to_lowercase()),
            ),
            (
                "explore-window-help",
                "For lists of measurements, such as temperatures. Seen under “Where the matches agree”.",
            ),
            groups,
            cx,
        ))
        .child(design::in_sight(
            design::text_button("explore-expert", "Rules for experts", cx)
                .icon(if expert {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                })
                .toggled(expert)
                .on_click(cx.listener(|shell, _, _, cx| {
                    shell.explorer.options = match shell.explorer.options {
                        Options::Expert => Options::Open,
                        Options::Closed | Options::Open => Options::Expert,
                    };
                    cx.notify();
                })),
        ))
        .when(expert, |panel| panel.child(rules(view, cx)));
    Some(panel.into_any_element())
}

/// One thing to choose: what it is and what is chosen, what it is good for, and
/// the choices.
fn choice(
    (title_id, title): (&'static str, String),
    (help_id, help): (&'static str, &'static str),
    choices: Vec<AnyElement>,
    cx: &App,
) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    v_flex()
        .w_full()
        .min_w_0()
        .gap(t.space.compact)
        .child(
            div()
                .id(title_id)
                .test_support()
                .role(Role::Heading)
                .aria_label(title.clone())
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Item, cx)
                .child(design::paragraph(title)),
        )
        .child(parts::caption(help_id, help, cx))
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .flex_wrap()
                .gap(t.space.compact)
                .children(choices),
        )
}

/// The box for a person's own rules, and whether they can be read.
fn rules(view: &ExplorerView, cx: &App) -> impl IntoElement + use<> {
    let t = design::tokens(cx);
    let written = !view.rules.read(cx).value().trim().is_empty();
    let (words, wrong) = match view.rules_read(cx) {
        Err(why) => (
            format!("These rules are not used yet. {why}"),
            true,
        ),
        Ok(_) if written => ("These rules are used in every search.".to_owned(), false),
        Ok(_) => (
            "Your own rules for tables, pictures and links, written as JSON, such as {\"mask_radius\": 2}. Leave it empty if this means nothing to you.".to_owned(),
            false,
        ),
    };
    v_flex()
        .w_full()
        .min_w_0()
        .gap(t.space.small)
        .child(
            div()
                .id("explore-rules-told")
                .test_support()
                .role(Role::Note)
                .aria_label(words.clone())
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .sovra_text(TextRole::Detail, cx)
                .text_color(if wrong {
                    t.board.failed
                } else {
                    t.text_secondary
                })
                .child(design::paragraph(words)),
        )
        .child(
            div()
                .id("explore-settings-json")
                .test_support()
                .w_full()
                .min_w_0()
                .child(Textarea::new(&view.rules).aria_label("Rules for experts")),
        )
}

/// Rules with a fault in them that are folded away would be left out of every
/// search without a word.
pub(super) fn rules_left_out(shell: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
    let view = &shell.explorer;
    if view.options == Options::Expert || view.rules_read(cx).is_ok() {
        return None;
    }
    let look = design::in_sight(
        design::text_button("explore-rules-open", "Have a look", cx).on_click(cx.listener(
            |shell, _, _, cx| {
                shell.explorer.options = Options::Expert;
                shell.back_to_top_of(KnowledgePlace::Home);
                cx.notify();
            },
        )),
    );
    Some(parts::quiet(
        "explore-rules-left-out",
        "Your rules for experts are not used: something in them is wrong.",
        Some(look.into_any_element()),
        cx,
    ))
}

#[cfg(test)]
mod reading {
    use super::*;

    fn read(rules: &str) -> Result<AnalysisOptions, String> {
        with_rules(Language::French, 3_600, rules)
    }

    #[test]
    fn rules_add_to_what_is_chosen_and_come_before_it() {
        let options = read("").expect("no rules are fine");
        assert_eq!(
            (options.language, options.window_seconds),
            (Language::French, 3_600)
        );
        let options = read("{\"mask_radius\": 2}").expect("one rule");
        assert_eq!(options.mask_radius, 2);
        assert_eq!(
            (options.language, options.window_seconds),
            (Language::French, 3_600)
        );
        let options = read("{\"language\": \"german\", \"window_seconds\": 60}").expect("both");
        assert_eq!(
            (options.language, options.window_seconds),
            (Language::German, 60)
        );
    }

    #[test]
    fn what_is_wrong_with_rules_is_said_in_plain_words() {
        let why = |rules: &str| read(rules).expect_err(rules);
        assert!(why("{\"mask_radius\": 2").contains("closing bracket"));
        assert!(why("{\"mask_radius\" 2}").contains("line 1, character"));
        let unknown = why("{\"mask\": 2}");
        assert!(unknown.starts_with("“mask” at line 1"), "{unknown}");
        assert!(unknown.contains("mask_radius"), "{unknown}");
        let missing = why("{\"profiles\": [{\"name\": \"Scale\"}]}");
        assert!(
            missing.starts_with("“required_columns” is missing"),
            "{missing}"
        );
        assert!(why("{\"mask_radius\": \"two\"}").contains("wrong kind"));
        assert!(why("{\"language\": \"klingon\"}").contains("english"));
        assert!(why("{\"mask_radius\": 200}").contains("64"));
        for rules in ["{\"mask_radius\": 2", "{\"mask\": 2}", "[]"] {
            let words = why(rules);
            for inside in ["serde", "u32", "expected", "struct", "EOF"] {
                assert!(!words.contains(inside), "{words}");
            }
        }
    }
}
