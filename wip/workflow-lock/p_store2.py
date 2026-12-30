import sys; sys.path.insert(0,'/home/shaun/.cache/wf-main')
from lib import sub
E='crates/sovra-store-surreal/src/encrypted.rs'
sub(E,[
('''        let ended = enc.unkept_ended.swap(0, Ordering::SeqCst);
        let written = async {
            let exported = export_surrealql(&self.db).await?;
            let ciphertext = enc
                .vault
                .encrypt_for(VAULT_DOMAIN, VAULT_AAD, &exported)
                .map_err(vault_error)?;
            drop(exported);
            write_encrypted_snapshot(&enc.dir, &ciphertext)
        }
        .await;
        match written {
            Ok(()) => {
                enc.kept.store(made, Ordering::SeqCst);
                enc.unkept.fetch_sub(ended, Ordering::SeqCst);
                Ok(())
            }
            Err(error) => {
                enc.unkept_ended.fetch_add(ended, Ordering::SeqCst);
                Err(error)
            }
        }
    }
''','''        let ended = enc.unkept_ended.load(Ordering::SeqCst);
        let exported = export_surrealql(&self.db).await?;
        let ciphertext = enc
            .vault
            .encrypt_for(VAULT_DOMAIN, VAULT_AAD, &exported)
            .map_err(vault_error)?;
        drop(exported);
        write_encrypted_snapshot(&enc.dir, &ciphertext)?;
        enc.kept.store(made, Ordering::SeqCst);
        // Counted down only here, under the lock, and only once it is written:
        // a flush that fails or is given up leaves everything counted.
        enc.unkept_ended.fetch_sub(ended, Ordering::SeqCst);
        enc.unkept.fetch_sub(ended, Ordering::SeqCst);
        Ok(())
    }
'''),
('''            let plain_db =
                surrealdb::engine::any::connect(format!("surrealkv://{}", dir.display()))
                    .await
                    .map_err(|e| unavailable(&e))?;
''','''            let plain_db = surrealdb::engine::any::connect(StoreConfig::on_disk(dir).address())
                .await
                .map_err(|e| unavailable(&e))?;
'''),
('''            let db = surrealdb::engine::any::connect(format!("surrealkv://{}", dir.display()))
                .await
                .map_err(|e| unavailable(&e))?;
''','''            // Opened as any later start opens it: what is written waits for the
            // disk, and a workflow's journal goes on in this very database.
            let settings =
                surrealdb::opt::Config::new().node_membership_refresh_interval(crate::HEARTBEAT);
            let db = surrealdb::engine::any::connect((defaults.address(), settings))
                .await
                .map_err(|e| unavailable(&e))?;
'''),
('''    /// Migrates an existing plaintext `SurrealKV` store in `dir` to an encrypted
''','''    /// Opens the encrypted store in `dir`, and first finishes what a Sovra that
    /// stopped while it was turning encryption on or off left there.
    ///
    /// The snapshot is written whole or not at all, and the plain files are
    /// removed only after it. So where there is a snapshot it has everything, and
    /// plain files beside it are only a readable copy: they are removed. Where
    /// there is none, the plain files are still all there is, and are encrypted
    /// now. Without this, what they hold would be taken for nothing.
    pub async fn open_encrypted(
        dir: &Path,
        vault: &SharedVaultCipher,
    ) -> Result<Self, MemoryError> {
        let config = StoreConfig::encrypted_on_disk(dir, vault.clone());
        if !vault.is_unlocked() || !has_plaintext_entries(dir)? {
            return Self::open(config).await;
        }
        if read_encrypted_snapshot(dir)?.is_none() {
            tracing::warn!("encrypting saved memory that an earlier start left unencrypted");
            return Self::migrate_plaintext_to_encrypted(dir, vault).await;
        }
        let store = Self::open(config).await?;
        store.health().await?;
        tracing::warn!("removing an unencrypted copy of memory that an earlier start left");
        remove_non_snapshot_entries(dir)?;
        Ok(store)
    }

    /// Migrates an existing plaintext `SurrealKV` store in `dir` to an encrypted
'''),
])
sub('crates/sovra-store-surreal/src/workflows.rs',[
('''    ) -> Result<Result<IndexedResults, Refusal>, WorkflowError> {
        let bindings = surrealdb::types::Object::from(''','''    ) -> Result<Result<IndexedResults, Refusal>, WorkflowError> {
        // With local encryption the database is in memory, and stays readable
        // there for a moment after Sovra was locked.
        self.ensure_unlocked()
            .map_err(|error| not_kept(doing, &error))?;
        let bindings = surrealdb::types::Object::from('''),
('''    /// One write of the port: the entry, the head and the index together.
''','''    /// Runs statements that change something, and returns once the change is on
    /// the disk. A plain database syncs every commit. An encrypted one is in
    /// memory, so it is written down before anyone may rely on the change: a
    /// step is carried out only after the entry that announces it is kept.
    async fn workflow_change(
        &self,
        doing: &str,
        statements: &str,
        bindings: impl IntoVariables,
    ) -> Result<Result<IndexedResults, Refusal>, WorkflowError> {
        self.change_and_keep(
            self.workflow_query(doing, statements, bindings),
            Result::is_ok,
            |error| not_kept(doing, error),
        )
        .await
    }

    /// Returns once what was just read is on the disk: see
    /// [`Self::nothing_unkept`].
    async fn only_what_is_kept(&self, doing: &str) -> Result<(), WorkflowError> {
        self.nothing_unkept()
            .await
            .map_err(|error| not_kept(doing, &error))
    }

    /// One write of the port: the entry, the head and the index together.
'''),
('''        Ok(self
            .workflow_query(doing, statements, bindings)
            .await?
            .map(|_| sealed))
''','''        Ok(self
            .workflow_change(doing, statements, bindings)
            .await?
            .map(|_| sealed))
'''),
('''            .workflow_query(
                DOING,
                "UPSERT workflow_counter:owner''','''            .workflow_change(
                DOING,
                "UPSERT workflow_counter:owner'''),
('''                    .ok_or_else(|| failed(DOING, &"the run this event started is not recorded"))?;
''','''                    .ok_or_else(|| failed(DOING, &"the run this event started is not recorded"))?;
                self.only_what_is_kept(DOING).await?;
'''),
('''    async fn load(&self, run: &RunId) -> Result<StoredJournal, WorkflowError> {
        self.read_rows("reading a run", run)
            .await?
            .ok_or_else(|| WorkflowError::NotFound(run.to_string()))?
            .journal()
    }
''','''    async fn load(&self, run: &RunId) -> Result<StoredJournal, WorkflowError> {
        const DOING: &str = "reading a run";
        let rows = self.read_rows(DOING, run).await?;
        self.only_what_is_kept(DOING).await?;
        rows.ok_or_else(|| WorkflowError::NotFound(run.to_string()))?
            .journal()
    }
'''),
('''        Self::rows_of(DOING, response)?
            .ok_or_else(|| WorkflowError::NotFound(run.to_string()))?
            .journal()
''','''        let rows = Self::rows_of(DOING, response)?;
        self.only_what_is_kept(DOING).await?;
        rows.ok_or_else(|| WorkflowError::NotFound(run.to_string()))?
            .journal()
'''),
('''        let removed = self
            .workflow_query(
                DOING,
                FORGET_RUN,''','''        let removed = self
            .workflow_change(
                DOING,
                FORGET_RUN,'''),
('''/// A refusal that this statement can never throw.''','''/// What a database that could not be reached or written down means to a run.
fn not_kept(doing: &str, error: &MemoryError) -> WorkflowError {
    match error {
        MemoryError::Unavailable(why) => unavailable(&format!("{doing}: {why}")),
        MemoryError::InvalidInput(_)
        | MemoryError::Backend(_)
        | MemoryError::NotFound(_)
        | MemoryError::EmbeddingMismatch { .. } => failed(doing, error),
    }
}

/// A refusal that this statement can never throw.'''),
])
