import sys; sys.path.insert(0,'/home/shaun/.cache/wf-main')
from lib import sub
sub('crates/sovra-ui/src/artifacts_view.rs',[('''/// What a card shows under its caption. Source stays text; nothing is run.
''','''/// The first words of a workflow's steps, on one line.
///
/// Reads only as far as it needs: the rest of a long text is never touched.
fn snippet(content: &str) -> String {
    const LIMIT: usize = 160;
    let mut out = String::new();
    let mut taken = 0;
    'words: for word in content.split_whitespace() {
        if !out.is_empty() {
            if taken == LIMIT {
                break;
            }
            out.push(' ');
            taken += 1;
        }
        for c in word.chars() {
            if taken == LIMIT {
                break 'words;
            }
            out.push(c);
            taken += 1;
        }
    }
    out
}

/// What a card shows under its caption. Source stays text; nothing is run.
''')])
sub('crates/sovra-ui/src/artifacts_view/projects.rs',[('''                &sovra_core::LocalZone::utc(),
''','''                &LocalZone::utc(),
''')])
sub('crates/sovra-ui/src/design/styles.rs',[(''') -> gpui_kit::Stateful<Div> {''',''') -> Stateful<Div> {''')])
sub('crates/sovra-ui/src/widgets/media_card.rs',[('''    let info = artifact.kind.info();
    let preview_source = if artifact.kind == ArtifactKind::Screen {
        sovra_core::screens::summary_of(&artifact.content)
    } else {
        artifact.content.clone()
    };
''','''    let info = artifact.kind.info();
    // A workflow is read as its steps. The runtime writes those, with the
    // names of the connected apps, when the card or the viewer asks for them.
    let read_as_steps = artifact.kind == ArtifactKind::Workflow;
    let preview_source = if artifact.kind == ArtifactKind::Screen {
        sovra_core::screens::summary_of(&artifact.content)
    } else if read_as_steps {
        String::new()
    } else {
        artifact.content.clone()
    };
'''),('''        slugify_title(&artifact.title, info.label),
        info.extension
    );
    ChatMediaItem {
        id: artifact.id.clone(),
        title: artifact.title.clone(),
        file_name,
        mime_type: info.mime.to_owned(),
        media_kind: ChatMediaKind::from_artifact_kind(artifact.kind),
        size_bytes: Some(u64::try_from(artifact.content.len()).unwrap_or(u64::MAX)),
''','''        slugify_title(&artifact.title, info.label),
        if read_as_steps { "md" } else { info.extension }
    );
    ChatMediaItem {
        id: artifact.id.clone(),
        title: artifact.title.clone(),
        file_name,
        mime_type: if read_as_steps {
            "text/markdown"
        } else {
            info.mime
        }
        .to_owned(),
        media_kind: ChatMediaKind::from_artifact_kind(artifact.kind),
        size_bytes: (!read_as_steps)
            .then(|| u64::try_from(artifact.content.len()).unwrap_or(u64::MAX)),
''')])
