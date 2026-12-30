
/// Why no workflow goes on just now, although nothing is wrong with any.
///
/// Sovra keeps its hands off everything of a workflow then: none starts, goes
/// on, is answered, changed or shown. What waits goes on from where it was
/// once the reason is gone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhyWaiting {
    /// The person's data is locked, and the key to it is not in memory.
    Locked,
    SignedOut,
    /// Local encryption is being turned on or off, or was a moment ago.
    MovingData,
    /// The saved sign-in has not been read yet.
    StartingUp,
}

impl WhyWaiting {
    /// What a person who asks for something is told, on a page, on a phone and
    /// by the helper in a chat.
    pub const fn words(self) -> &'static str {
        match self {
            Self::Locked => {
                "Sovra is locked, so workflows wait. Unlock Sovra, then try again."
            }
            Self::SignedOut => {
                "Nobody is signed in to Sovra, so workflows wait. Sign in, then try again."
            }
            Self::MovingData => {
                "Sovra is turning local encryption on or off, so workflows wait. Try again in a \
                 moment."
            }
            Self::StartingUp => STARTING_UP,
        }
    }
}
