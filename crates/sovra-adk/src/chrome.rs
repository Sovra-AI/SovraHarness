//! The visible Chrome helper. The runtime owns the connection; this tool only
//! turns a model call into one action in that window.

use std::sync::Arc;

use adk_core::{Tool, ToolContext};
use serde_json::{Value, json};
use sovra_core::chrome_helper::{
    CHROME_HELPER_ID, ChromeAction, ChromeControl, asked_click, asked_scroll, asked_search,
    clicks_before_searching, is_called, web_address,
};

impl crate::AdkHarness {
    /// Offers the visible Chrome window. A short lookup still uses web search.
    pub fn with_chrome(&self, control: Arc<dyn ChromeControl>) -> Result<Self, crate::Error> {
        let mut tools = self.base_tools.clone();
        tools.retain(|tool| tool.name() != CHROME_HELPER_ID);
        if self.tools_enabled {
            tools.push(Arc::new(ChromeTool { control }));
        }
        self.rebuild(self.base_instruction.clone(), tools)
    }
}

struct ChromeTool {
    control: Arc<dyn ChromeControl>,
}

fn action_of(args: &Value) -> Result<ChromeAction, String> {
    let action = args.get("action").and_then(Value::as_str).unwrap_or("");
    if action.is_empty() {
        if let Some(request) = args.get("request").and_then(Value::as_str)
            && let Some(url) = web_address(request).filter(|url| is_web_url(url))
        {
            return Ok(ChromeAction::Open(url));
        }
        return Ok(ChromeAction::Snapshot);
    }
    let text = |key: &str| {
        args.get(key)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned()
    };
    match action {
        "open" => {
            let given = text("url");
            let url = web_address(&given).unwrap_or(given);
            if !is_web_url(&url) {
                return Err("Sovra only opens web pages.".to_owned());
            }
            Ok(ChromeAction::Open(url))
        }
        "snapshot" => Ok(ChromeAction::Snapshot),
        "click" => {
            let field = text("ref");
            if field.is_empty() {
                return Err("Choose a link or button from the latest page.".to_owned());
            }
            Ok(ChromeAction::Click(field))
        }
        "fill" => {
            let field = text("ref");
            if field.is_empty() {
                return Err("Choose a search box from the latest page.".to_owned());
            }
            Ok(ChromeAction::Fill {
                field,
                text: text("text"),
                submit: args.get("submit").and_then(Value::as_bool) == Some(true),
            })
        }
        "scroll" => Ok(ChromeAction::Scroll(text("direction"))),
        "stop" => Ok(ChromeAction::Stop),
        _ => Err("That Chrome action is not available.".to_owned()),
    }
}

fn is_web_url(url: &str) -> bool {
    (url.starts_with("https://") || url.starts_with("http://")) && url.len() <= 2000
}

#[async_trait::async_trait]
impl Tool for ChromeTool {
    fn name(&self) -> &str {
        CHROME_HELPER_ID
    }

    fn description(&self) -> &'static str {
        "Drive the visible Google Chrome window the person is watching. Use it to open a site, read the page, type in an ordinary search box, follow a link, or scroll. Every action returns the page: its address, its words, and a ref for each link, button and box on screen. Use refs from the latest page only, and never show a ref to the person. Answer from those words, not from memory. Set submit with fill to press Enter in a search box. Sovra opens the window itself; never ask the person to press Start. Do not use it for a short fact lookup. Never type a password or a card number. action is open, snapshot, click, fill, scroll, or stop."
    }

    fn parameters_schema(&self) -> Option<Value> {
        Some(json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["open", "snapshot", "click", "fill", "scroll", "stop"],
                    "description": "What to do in the visible Chrome window."
                },
                "url": { "type": "string", "description": "http or https address for open." },
                "ref": { "type": "string", "description": "A ref from the latest page, or the exact words on the link or button." },
                "text": { "type": "string", "description": "Words for an ordinary search or text box." },
                "submit": { "type": "boolean", "description": "With fill: press Enter afterwards." },
                "direction": { "type": "string", "enum": ["up", "down"] },
                "request": { "type": "string", "description": "The person's words, when Sovra starts the task." }
            }
        }))
    }

    fn is_read_only(&self) -> bool {
        false
    }

    fn is_concurrency_safe(&self) -> bool {
        false
    }

    async fn execute(&self, _ctx: Arc<dyn ToolContext>, args: Value) -> adk_core::Result<Value> {
        Ok(self.run(&args).await)
    }
}

impl ChromeTool {
    async fn run(&self, args: &Value) -> Value {
        let action = match action_of(args) {
            Ok(action) => action,
            Err(message) => return json!({ "guide": message }),
        };
        let spoken = args.get("action").and_then(Value::as_str).is_none();
        let opened_before = spoken && action == ChromeAction::Snapshot;
        let request = args
            .get("request")
            .and_then(Value::as_str)
            .filter(|_| spoken)
            .unwrap_or_default();
        match self.control.perform(action.clone()).await {
            Ok(result) => {
                let (page, moved) = self.follow(page_of(result), request).await;
                let next = next_step(opened_before && !moved, &page);
                told(&page, &next)
            }
            Err(message) => self.recover(&action, message).await,
        }
    }

    /// Takes the steps the request spells out. "Go to this site and search for
    /// that" needs no model between the two. Small ones often stop after the
    /// first, and then answer from the wrong page.
    async fn follow(&self, mut page: Value, request: &str) -> (Value, bool) {
        let click_first = clicks_before_searching(request);
        let mut moved = false;
        for click in [click_first, !click_first] {
            let step = if click {
                asked_click(request)
                    .and_then(|name| named_control(&page, &name).map(str::to_owned))
                    .map(ChromeAction::Click)
            } else {
                asked_search(request).and_then(|text| {
                    Some(ChromeAction::Fill {
                        field: search_box(&page)?.to_owned(),
                        text,
                        submit: true,
                    })
                })
            };
            let Some(step) = step else { continue };
            match self.control.perform(step).await {
                Ok(result) => {
                    page = page_of(result);
                    moved = true;
                }
                Err(message) => {
                    page["note"] = json!(message);
                    return (page, moved);
                }
            }
        }
        if let Some(direction) = asked_scroll(request) {
            match self
                .control
                .perform(ChromeAction::Scroll(direction.to_owned()))
                .await
            {
                Ok(result) => {
                    page = page_of(result);
                    moved = true;
                }
                Err(message) => page["note"] = json!(message),
            }
        }
        (page, moved)
    }

    /// A model that names a link by its words, or by a ref from an older page,
    /// gets the link or the page that is open now, not only an error.
    async fn recover(&self, action: &ChromeAction, message: String) -> Value {
        let (ChromeAction::Click(field) | ChromeAction::Fill { field, .. }) = action else {
            return json!({ "guide": message });
        };
        let Ok(result) = self.control.perform(ChromeAction::Snapshot).await else {
            return json!({ "guide": message });
        };
        let mut page = page_of(result);
        if matches!(action, ChromeAction::Click(_))
            && let Some(found) = named_control(&page, field)
        {
            let click = ChromeAction::Click(found.to_owned());
            if let Ok(result) = self.control.perform(click).await {
                let page = page_of(result);
                return told(&page, &next_step(false, &page));
            }
        }
        page["note"] = json!(message);
        told(&page, &next_step(true, &page))
    }
}

/// The one link or button with that name. Two with the same name are for the
/// model to tell apart.
fn named_control<'a>(page: &'a Value, name: &str) -> Option<&'a str> {
    let mut found = page
        .get("controls")?
        .as_array()?
        .iter()
        .filter(|row| row["kind"] == "link" || row["kind"] == "button")
        .filter(|row| {
            row["label"]
                .as_str()
                .is_some_and(|label| is_called(label, name))
        });
    let only = found.next()?;
    found
        .next()
        .is_none()
        .then(|| only["ref"].as_str())
        .flatten()
}

/// The page as data, not as a string of escaped quotes.
fn page_of(result: String) -> Value {
    serde_json::from_str(&result).unwrap_or(Value::String(result))
}

/// The page in plain lines, its words last. Small models repeat nested JSON
/// back instead of reading it.
fn told(page: &Value, next: &str) -> Value {
    let Some(words) = page.get("text").and_then(Value::as_str) else {
        return json!({ "result": page, "next": next });
    };
    let line = |key: &str| page.get(key).and_then(Value::as_str).unwrap_or_default();
    let controls: Vec<String> = page
        .get("controls")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let kind = row["kind"].as_str()?;
            Some(match row["reason"].as_str() {
                Some(reason) => format!("{reason} box: only the person may fill it"),
                None => format!(
                    "{} {kind}: {}",
                    row["ref"].as_str()?,
                    row["label"].as_str()?
                ),
            })
        })
        .collect();
    let more = if page["more"] == true {
        "\n(There is more below. Scroll down to read it.)"
    } else {
        ""
    };
    let note = match line("note") {
        "" => String::new(),
        note => format!("Note: {note}\n"),
    };
    json!({
        "controls": controls.join("\n"),
        "next": next,
        "page": format!(
            "{note}Title: {}\nAddress: {}\nWords on the page: {words}{more}",
            line("title"),
            line("url"),
        ),
    })
}

/// The box named for searching, or the only box on the page.
fn search_box(page: &Value) -> Option<&str> {
    let boxes: Vec<&Value> = page
        .get("controls")?
        .as_array()?
        .iter()
        .filter(|row| row["kind"] == "field")
        .collect();
    boxes
        .iter()
        .find(|row| {
            row["label"]
                .as_str()
                .is_some_and(|label| label.to_lowercase().contains("search"))
        })
        .or_else(|| boxes.first().filter(|_| boxes.len() == 1))
        .and_then(|row| row["ref"].as_str())
}

/// What a model must not miss about this page. A small model once answered a
/// question about one site from the page of another that was still open, and
/// another described the next step without taking it.
fn next_step(opened_before: bool, page: &Value) -> String {
    if opened_before {
        return "This is the page that is open now. If the person asked to choose something on it, call ChromeHelper now with action click and its ref, then answer from the page that comes back. If they asked about another site, call ChromeHelper with action open and its full address.".to_owned();
    }
    let search = search_box(page)
        .map(|field| {
            format!(
                " To search this site, call ChromeHelper with {{\"action\":\"fill\",\"ref\":\"{field}\",\"text\":\"<words>\",\"submit\":true}}."
            )
        })
        .unwrap_or_default();
    format!(
        "If this page holds the answer, give it using only these words. If not, call ChromeHelper again now; do not describe the step.{search}"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_web_address_in_the_request_opens_that_page() {
        let action = action_of(&json!({
            "request": "Open https://library.example/search and read the first result."
        }))
        .expect("url");
        assert_eq!(
            action,
            ChromeAction::Open("https://library.example/search".to_owned())
        );
    }

    #[test]
    fn a_site_without_https_opens_and_an_open_page_is_named_as_such() {
        let request = json!({ "request": "go to en.wikipedia.org, search for botany" });
        assert_eq!(
            action_of(&request),
            Ok(ChromeAction::Open("https://en.wikipedia.org".to_owned()))
        );
        let given = json!({ "action": "open", "url": "bbc.co.uk" });
        assert_eq!(
            action_of(&given),
            Ok(ChromeAction::Open("https://bbc.co.uk".to_owned()))
        );
        let unnamed = json!({ "request": "open the museum website" });
        let action = action_of(&unnamed).expect("action");
        assert_eq!(action, ChromeAction::Snapshot);
        let page = json!({ "controls": [{ "kind": "link", "ref": "a-1" }, { "kind": "field", "ref": "a-2" }] });
        assert!(next_step(true, &page).contains("open now"));
        assert!(next_step(false, &page).contains(r#""ref":"a-2""#));
        assert!(!next_step(false, &json!({})).contains("fill"));
    }

    /// Records what reached Chrome, and answers with a page that has a search
    /// box. A ref it did not give out is refused, as in Chrome.
    #[derive(Debug, Default)]
    struct Recorder(std::sync::Mutex<Vec<ChromeAction>>);

    impl ChromeControl for Recorder {
        fn perform(&self, action: ChromeAction) -> sovra_core::chrome_helper::ChromeFuture {
            let known = !matches!(&action, ChromeAction::Click(field) if !field.starts_with("a-"));
            self.0.lock().expect("actions").push(action);
            Box::pin(async move {
                if !known {
                    return Err("That control is gone.".to_owned());
                }
                Ok(json!({ "text": "Books", "controls": [
                    { "kind": "field", "ref": "a-1", "label": "Your town" },
                    { "kind": "field", "ref": "a-2", "label": "Search Wikipedia" },
                    { "kind": "link", "ref": "a-3", "label": "Travel" },
                    { "kind": "link", "ref": "a-4", "label": "Read more" },
                    { "kind": "link", "ref": "a-5", "label": "Read more" },
                ]})
                .to_string())
            })
        }
    }

    fn done(args: &Value) -> (Vec<ChromeAction>, Value) {
        let control = Arc::new(Recorder::default());
        let tool = ChromeTool {
            control: control.clone(),
        };
        let answer = futures::executor::block_on(tool.run(args));
        let actions = control.0.lock().expect("actions").clone();
        (actions, answer)
    }

    #[test]
    fn the_steps_a_request_spells_out_are_taken_in_order() {
        let open = || ChromeAction::Open("https://en.wikipedia.org".to_owned());
        let click = || ChromeAction::Click("a-3".to_owned());
        let search = || ChromeAction::Fill {
            field: "a-2".to_owned(),
            text: "Burj Khalifa".to_owned(),
            submit: true,
        };
        for (request, steps) in [
            (
                "go to en.wikipedia.org, search for Burj Khalifa in the search box",
                vec![open(), search()],
            ),
            (
                "open en.wikipedia.org, click the Travel category, and tell me the first book",
                vec![open(), click()],
            ),
            (
                "open en.wikipedia.org, click Travel and search for Burj Khalifa",
                vec![open(), click(), search()],
            ),
            (
                "open en.wikipedia.org, search for Burj Khalifa then click Travel",
                vec![open(), search(), click()],
            ),
            ("now click Travel", vec![ChromeAction::Snapshot, click()]),
            (
                "scroll down the page and tell me one thing you can read there",
                vec![
                    ChromeAction::Snapshot,
                    ChromeAction::Scroll("down".to_owned()),
                ],
            ),
            // Two links have this name, and no link has the other.
            ("click Read more", vec![ChromeAction::Snapshot]),
            ("click the first book", vec![ChromeAction::Snapshot]),
        ] {
            assert_eq!(done(&json!({ "request": request })).0, steps, "{request}");
        }
    }

    #[test]
    fn a_wrong_ref_finds_the_link_or_gives_the_page() {
        let (actions, _) = done(&json!({ "action": "click", "ref": "travel" }));
        assert_eq!(actions.last(), Some(&ChromeAction::Click("a-3".to_owned())));
        let (actions, answer) = done(&json!({ "action": "click", "ref": "old-1" }));
        assert_eq!(actions.last(), Some(&ChromeAction::Snapshot));
        assert!(answer["controls"].to_string().contains("a-3 link: Travel"));
        assert!(answer["page"].to_string().contains("That control is gone."));
    }

    #[test]
    fn a_page_is_told_in_plain_lines() {
        let page = json!({
            "title": "Library", "url": "https://library.example/", "text": "Open nine to five",
            "more": true,
            "controls": [
                { "kind": "link", "ref": "a-1", "label": "Hours" },
                { "kind": "blocked", "ref": "a-2", "reason": "password" },
            ],
        });
        let told = told(&page, "Answer.");
        assert_eq!(
            told["controls"],
            "a-1 link: Hours\npassword box: only the person may fill it"
        );
        let words = told["page"].as_str().expect("page");
        assert!(words.contains("Title: Library"));
        assert!(words.contains("Open nine to five"));
        assert!(words.contains("Scroll down"));
    }

    #[test]
    fn password_pages_are_not_opened_by_a_script_address() {
        let error = action_of(&json!({ "action": "open", "url": "javascript:alert(1)" }));
        assert!(error.is_err());
    }
}
