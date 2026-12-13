### Added

- Start Supabase on this computer directly from its plugin card or `/start-supabase`: prepare its local Docker service, keep its project in Sovra's data folder, and connect automatically without a separate connection form. Downloads are version-pinned and checksum-verified; failures offer a retry and preserve existing data.

### Fixed

- Keep the local Supabase installer buildable on all platforms by using the runtime’s existing checksum encoder.
