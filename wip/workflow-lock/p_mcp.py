import sys; sys.path.insert(0,'/home/shaun/.cache/wf-main')
from lib import sub
O='crates/sovra-runtime/src/mcp/offered.rs'
sub(O,[
('''//! It is a file of its own beside the list of services. That list is written at every
//! change of a connection, and the descriptions are far larger and change far less.
''','''//! It is a file of its own beside the list of services. That list is written at every
//! change of a connection, and the descriptions are far larger and change far less. With
//! local encryption on, it is encrypted as that list is.
'''),
('''const FILE: &str = "services-offered.json";
''','''pub(crate) const FILE: &str = "services-offered.json";
'''),
('''        let Ok(bytes) = tokio::fs::read(&path).await else {
            return Offered::new();
        };
''','''        let Ok(kept) = tokio::fs::read(&path).await else {
            return Offered::new();
        };
        let bytes = match self
            .file_vault
            .decrypt_for(crate::vault::DOMAIN_MCP, FILE.as_bytes(), &kept)
        {
            Ok(bytes) => bytes,
            Err(error) => {
                tracing::warn!(%error, "could not decrypt what connected services offered last");
                return Offered::new();
            }
        };
'''),
('''        let Some(path) = self.offered_path() else {
            return;
        };
        let file = OfferedFile {''','''        let Some(path) = self.offered_path() else {
            return;
        };
        // What was not read yet is not written over.
        if self.unread {
            return;
        }
        let file = OfferedFile {'''),
('''        let written = tokio::task::spawn_blocking(move || {
            let bytes = serde_json::to_vec(&file).map_err(std::io::Error::other)?;
''','''        let vault = self.file_vault.clone();
        let written = tokio::task::spawn_blocking(move || {
            let bytes = serde_json::to_vec(&file).map_err(std::io::Error::other)?;
            let bytes = vault
                .encrypt_for(crate::vault::DOMAIN_MCP, FILE.as_bytes(), &bytes)
                .map_err(std::io::Error::other)?;
'''),
])
M='crates/sovra-runtime/src/mcp.rs'
sub(M,[
('''mod offered;
''','''mod offered;
pub(crate) use offered::FILE as OFFERED_FILE;
'''),
('''    /// Sovra started (see [`McpRuntime::begin`]).
    Begin,
''','''    /// Sovra started (see [`McpRuntime::begin`]).
    Begin,
    /// Sovra was unlocked (see [`McpRuntime::unlocked`]).
    Unlocked,
'''),
('''    /// What workflows may use, connected apps included, as it is at any moment.
''','''    /// For when Sovra is unlocked: reads the saved list if it could not be read before,
    /// so that a workflow which starts by itself has its connected apps.
    pub(crate) fn unlocked(&self) -> impl Fn() + Send + Sync + 'static {
        let inbox = self.inbox.downgrade();
        move || {
            if let Some(inbox) = inbox.upgrade() {
                let _ = inbox.try_send(Input::Unlocked);
            }
        }
    }

    /// What workflows may use, connected apps included, as it is at any moment.
'''),
('''            begun: None,
            next_rpc: 1,
''','''            begun: None,
            unread: false,
            next_rpc: 1,
'''),
('''    async fn input(&mut self, input: Input) {
        match input {
''','''    async fn input(&mut self, input: Input) {
        // Whatever this is about, it is about the saved services, and not about the
        // empty list Sovra has while it is locked.
        if self.unread && !self.file_vault.is_locked() {
            let problem = self.read_saved().await;
            self.begun = Some(Begun { problem });
        }
        match input {
            // What there was to do is done above.
            Input::Unlocked => {}
'''),
('''    async fn read_saved(&mut self) -> Option<String> {
        let (entries, problem) = self.read_catalogue().await;
''','''    async fn read_saved(&mut self) -> Option<String> {
        // While Sovra is locked nothing is known of the services, and nobody is told that
        // there are none: a workflow that uses one would be taken for a broken one.
        self.unread = self.file_vault.is_locked();
        if self.unread {
            self.services.clear();
            return None;
        }
        let (entries, problem) = self.read_catalogue().await;
'''),
('''    async fn save_catalogue(&mut self) {
''','''    async fn save_catalogue(&mut self) {
        // What was not read yet is not written over.
        if self.unread {
            return;
        }
'''),
])
import re
s=open(M).read()
m=re.search(r'\n    begun: Option<Begun>,\n',s)
assert m
s=s[:m.end()]+'''    /// The saved services are not in `services`: Sovra is, or was, locked. They are read
    /// before anything else is done once it is not (see [`Actor::input`]).
    unread: bool,
'''+s[m.end():]
open(M,'w').write(s)
