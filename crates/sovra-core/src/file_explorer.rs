//! Commands for the File explorer. The UI draws the tree; the runtime reads the folder.

use crate::code::{FolderEntry, Found};

/// A request to list or open one path inside a folder the person chose.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExplorerCommand {
    /// Children of `relative` inside `root`. `relative` is empty for the folder itself.
    List {
        request_id: u64,
        root: String,
        relative: String,
    },
    /// The current text of one file inside `root`.
    Open {
        request_id: u64,
        root: String,
        relative: String,
    },
}

/// The answer to [`ExplorerCommand`]. A path outside `root` is an error, not a listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExplorerEvent {
    Listed {
        request_id: u64,
        result: Result<Found<FolderEntry>, String>,
    },
    Opened {
        request_id: u64,
        result: Result<String, String>,
    },
}
