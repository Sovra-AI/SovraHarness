p='crates/sovra-app/src/main.rs'
s=open(p).read()
def cut(a,b,new):
    global s
    i=s.index(a); j=s.index(b,i)
    assert s.count(a)==1,a
    s=s[:i]+new+s[j:]
cut('''    let encrypted_memory_slot: Arc<''','''    // What carries out a workflow's file actions''','''    // One opening of the database serves both memory and workflow runs: a
    // folder has one owner at a time.
    let database = memory::in_folder(data_dir.as_path().join("memory"), &vault_cipher);
''')
cut('''    let workflow_files: Arc<dyn sovra_core::workflow_files::WorkflowFiles> =''','''    let model_repository =''','''    let workflow_files = Arc::new(
        sovra_files::LocalWorkflowFiles::new(
            data_dir.as_path().join("workflow-records"),
            data_of_every_profile(&dirs, &data_dir),
            directories::BaseDirs::new().map(|dirs| dirs.home_dir().to_path_buf()),
            started_at(),
        )
        .with_vault(vault_cipher.clone()),
    );
''')
cut('''        let open_dir = memory_dir.clone();''','''        let migrate_models = ''','')
def one(a,b):
    global s
    assert s.count(a)==1,(s.count(a),a)
    s=s.replace(a,b)
one('''        let migrate_groups = Arc::clone(&groups.migrate);
''','''        let migrate_groups = Arc::clone(&groups.migrate);
        let migrate_workflow_files = Arc::clone(&workflow_files);
''')
one('''            migrate_groups(encrypt)?;
            Ok(())
''','''            migrate_workflow_files
                .migrate_vault(encrypt)
                .map_err(|error| error.to_string())?;
            migrate_groups(encrypt)?;
            Ok(())
''')
one('''            open_encrypted_memory,
            migrate_memory_to_encrypted,
            migrate_memory_to_plaintext,
            flush_encrypted_memory,
''','''            open_encrypted_memory: database.open_encrypted,
            migrate_memory_to_encrypted: database.to_encrypted,
            migrate_memory_to_plaintext: database.to_plaintext,
            flush_encrypted_memory: database.flush_encrypted,
''')
one('''                take_runs_store,
''','''                database.runs,
''')
one('''mod logging;
''','''mod logging;
mod memory;
''')
one('''            memory: Some(memory),
''','''            memory: Some(database.open_plain),
''')
one('''use sovra_core::{AgentConfig, MemoryStore};
use sovra_store_surreal::{StoreConfig, SurrealStore};
''','''use sovra_core::AgentConfig;
''')
import re
print([l for l in s.splitlines() if re.search(r'\bmemory\b',l)][:20])
open(p,'w').write(s)
m=open('/home/shaun/.cache/wf-main/memory.rs').read()
m=m.replace('`tests/workflow_lock.rs` starts','`tests/workflow_runs/locked.rs` starts')
open('crates/sovra-app/src/memory.rs','w').write(m)
t='crates/sovra-app/tests/integration.rs'
s=open(t).read()
one('''mod http;

''','''mod http;
// How the app opens its database, so that the tests of a Sovra that is locked
// start one that is wired as the real one is.
#[path = "../src/memory.rs"]
mod memory;
// And how it writes its log.
#[path = "../src/logging.rs"]
mod logging;

''')
open(t,'w').write(s)
