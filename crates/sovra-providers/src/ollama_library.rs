//! Dynamic reader for Ollama's public model library (`https://ollama.com/library`).

use std::collections::BTreeSet;
use std::time::Duration;

use futures::StreamExt as _;
use sovra_core::models::{ModelError, OllamaLibraryModel};

const LIBRARY_URL: &str = "https://ollama.com/library";
const MAX_LIBRARY_BYTES: usize = 4 * 1024 * 1024;
const MAX_MODELS: usize = 500;
const MAX_DESC_CHARS: usize = 240;

pub async fn fetch_ollama_library() -> Result<Vec<OllamaLibraryModel>, ModelError> {
    fetch_ollama_library_from(LIBRARY_URL).await
}

pub async fn fetch_ollama_library_from(url: &str) -> Result<Vec<OllamaLibraryModel>, ModelError> {
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(20))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent("SovraHarness/0.1")
        .build()
        .map_err(|_| ModelError("Could not initialize the Ollama library request.".into()))?;
    let response = client.get(url).send().await.map_err(|_| {
        ModelError(
            "Could not reach ollama.com/library. You can still type a model name below.".into(),
        )
    })?;
    if !response.status().is_success() {
        return Err(ModelError(format!(
            "ollama.com/library returned HTTP {}. You can still type a model name below.",
            response.status().as_u16()
        )));
    }
    let mut bytes = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| {
            ModelError("The Ollama library download was interrupted. Try refreshing again.".into())
        })?;
        if bytes.len().saturating_add(chunk.len()) > MAX_LIBRARY_BYTES {
            break;
        }
        bytes.extend_from_slice(&chunk);
    }
    let html = String::from_utf8_lossy(&bytes);
    let models = parse_ollama_library_html(&html);
    if models.is_empty() {
        return Err(ModelError(
            "Could not read the model list from ollama.com/library. You can still type a model name below."
                .into(),
        ));
    }
    Ok(models)
}

/// Parses model cards from `https://ollama.com/library` HTML without regexes.
pub fn parse_ollama_library_html(html: &str) -> Vec<OllamaLibraryModel> {
    let mut seen = BTreeSet::new();
    let mut models = Vec::new();
    for segment in html.split("<li") {
        let Some(card) = segment.split("</li>").next() else {
            continue;
        };
        let Some(after_href) = card.split("href=\"/library/").nth(1) else {
            continue;
        };
        let Some(name) = after_href.split('"').next() else {
            continue;
        };
        let name = name.trim();
        if name.is_empty()
            || name.contains('/')
            || name.contains('?')
            || name.contains(':')
            || name.contains('#')
            || name.len() > 120
        {
            continue;
        }
        if !seen.insert(name.to_owned()) {
            continue;
        }
        let description = extract_description(card);
        let capabilities = extract_span_texts(card, "bg-indigo-50");
        let sizes = extract_span_texts(card, "bg-[#ddf4ff]");
        models.push(OllamaLibraryModel {
            name: name.to_owned(),
            description,
            capabilities,
            sizes,
        });
        if models.len() >= MAX_MODELS {
            break;
        }
    }
    models
}

fn extract_description(card: &str) -> String {
    let Some(start) = card.find("<p") else {
        return String::new();
    };
    let rest = &card[start..];
    let Some(gt) = rest.find('>') else {
        return String::new();
    };
    let body = &rest[gt + 1..];
    let Some(end) = body.find("</p>") else {
        return String::new();
    };
    let raw = &body[..end];
    let plain = decode_html_entities(&strip_tags(raw));
    let collapsed = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut clipped: String = collapsed.chars().take(MAX_DESC_CHARS).collect();
    if collapsed.chars().count() > MAX_DESC_CHARS {
        clipped.push('…');
    }
    clipped
}

fn extract_span_texts(card: &str, marker: &str) -> Vec<String> {
    let mut values = Vec::new();
    let mut seen = BTreeSet::new();
    for segment in card.split("<span") {
        let Some(gt) = segment.find('>') else {
            continue;
        };
        let open_tag = &segment[..gt];
        if !open_tag.contains(marker) {
            continue;
        }
        let rest = &segment[gt + 1..];
        let Some(end) = rest.find("</span>") else {
            continue;
        };
        let text = decode_html_entities(&strip_tags(&rest[..end]))
            .trim()
            .to_owned();
        if !text.is_empty() && seen.insert(text.clone()) {
            values.push(text);
        }
    }
    values
}

fn strip_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out
}

fn decode_html_entities(input: &str) -> String {
    input
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&nbsp;", " ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_realistic_ollama_library_html_and_skips_nested_or_duplicate_entries() {
        let html = r#"
        <ul>
          <li class="py-6">
            <a href="/library/qwen3">
              <h2>qwen3</h2>
              <p class="text-md">Qwen3 is Alibaba&#39;s generation of dense &amp; MoE models.</p>
              <span class="rounded bg-indigo-50 px-2">tools</span>
              <span class="rounded bg-indigo-50 px-2">thinking</span>
              <span class="rounded bg-[#ddf4ff] px-2">4b</span>
              <span class="rounded bg-[#ddf4ff] px-2">8b</span>
              <span class="rounded bg-[#ddf4ff] px-2">30b</span>
            </a>
          </li>
          <li class="py-6">
            <a href="/library/gemma4">
              <p>Meta&#x27;s &quot;open&quot; multimodal model.</p>
              <span class="bg-indigo-50">vision</span>
              <span class="bg-indigo-50">tools</span>
              <span class="bg-[#ddf4ff]">e4b</span>
              <span class="bg-[#ddf4ff]">12b</span>
            </a>
          </li>
          <li class="py-6">
            <a href="/library/qwen3">duplicate</a>
          </li>
          <li class="py-6">
            <a href="/library/qwen3/tags">subpage ignored</a>
          </li>
          <li class="py-6">
            <a href="/library/nomic-embed-text">
              <p>Embedding helper.</p>
              <span class="bg-indigo-50">embedding</span>
            </a>
          </li>
        </ul>
        "#;
        let models = parse_ollama_library_html(html);
        assert_eq!(models.len(), 3);
        assert_eq!(models[0].name, "qwen3");
        assert_eq!(
            models[0].description,
            "Qwen3 is Alibaba's generation of dense & MoE models."
        );
        assert_eq!(models[0].capabilities, ["tools", "thinking"]);
        assert_eq!(models[0].sizes, ["4b", "8b", "30b"]);
        assert_eq!(models[1].name, "gemma4");
        assert_eq!(models[1].description, "Meta's \"open\" multimodal model.");
        assert_eq!(models[1].sizes, ["e4b", "12b"]);
        assert_eq!(models[2].name, "nomic-embed-text");
        assert!(models[2].is_embedding_only());
        assert_eq!(
            parse_ollama_library_html("<html><body>nothing</body></html>"),
            []
        );
    }
}
