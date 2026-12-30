import sys; sys.path.insert(0,'/home/shaun/.cache/wf-main')
from lib import sub
import shutil
sub('crates/sovra-runtime/src/mcp/tests.rs',[
('''#[cfg(unix)]
mod program_steps;
''','''#[cfg(unix)]
mod locked;
#[cfg(unix)]
mod program_steps;
'''),
])
sub('crates/sovra-runtime/src/mcp/tests/program_steps.rs',[
('''fn notes_program() -> String {''','''pub(super) fn notes_program() -> String {'''),
('''fn step(service: &str,''','''pub(super) fn step(service: &str,'''),
('''fn not_done(outcome''','''pub(super) fn not_done(outcome'''),
])
shutil.copy('/home/shaun/.cache/wf-main/new/mcp_locked.rs','crates/sovra-runtime/src/mcp/tests/locked.rs')
