import shutil,os,sys; sys.path.insert(0,'/home/shaun/.cache/wf-main')
from lib import sub
os.makedirs('crates/sovra-app/tests/workflow_runs',exist_ok=True)
shutil.copy('/home/shaun/.cache/wf-main/new/locked.rs','crates/sovra-app/tests/workflow_runs/locked.rs')
shutil.copy('/home/shaun/.cache/wf-main/new/workflow_encryption_tests.rs','crates/sovra-store-surreal/src/workflow_encryption_tests.rs')
shutil.copy('/home/shaun/.cache/wf-main/new/locked_files.rs','crates/sovra-files/src/workflow_files/tests/locked.rs')
sub('crates/sovra-store-surreal/src/lib.rs',[('''#[cfg(test)]
mod workflow_history_tests;
''','''#[cfg(test)]
mod workflow_encryption_tests;
#[cfg(test)]
mod workflow_history_tests;
''')])
sub('crates/sovra-files/src/workflow_files/tests/mod.rs',[('''mod escapes;
''','''mod escapes;
mod locked;
''')])
sub('crates/sovra-store-surreal/src/workflows_tests.rs',[
('''fn first_entry(
''','''pub(crate) fn first_entry(
'''),
('''async fn begin(
''','''pub(crate) async fn begin(
'''),
('''async fn write(
    store''','''pub(crate) async fn write(
    store'''),
('''fn one_of_every_kind(run''','''pub(crate) fn one_of_every_kind(run'''),
])
sub('crates/sovra-app/tests/workflow_runs.rs',[('''use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool''','''mod locked;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool''')])
