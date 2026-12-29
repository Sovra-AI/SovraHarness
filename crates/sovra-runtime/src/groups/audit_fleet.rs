//! Group-scoped fleet audit tracking.
//!
//! `sovra_core::swarm::audit::FleetAudit::{merge_known, witness}` currently check
//! only the legacy global `origin_for(&author)` origin string. Wrapping per-peer
//! `AuditLedger` instances here allows group-scoped `origin_for_group(&group, &author)`
//! ledgers (preventing cross-group forks on one device) while continuing to restore
//! and sync legacy `origin_for(&author)` histories until `sovra-core`'s `FleetAudit`
//! adds group-aware methods.

use std::collections::{BTreeMap, BTreeSet};

use sovra_core::group::{DeviceId, GroupId, SignatureVerifier};
use sovra_core::swarm::audit::{
    self, AuditSummary, MAX_AUDIT_ENTRIES_PER_COMPUTER, MAX_AUDIT_REPLY_ENTRIES,
    RECENT_AUDIT_LINES, WitnessMark, Witnessing,
};
use sovra_core::swarm::ledger::{
    Appended, AuditEvent, AuditLedger, ItemKind, LedgerEntry, SignedCheckpoint,
};

#[derive(Debug, Clone, Default)]
pub(super) struct GroupFleetAudit {
    group: Option<GroupId>,
    ledgers: BTreeMap<DeviceId, AuditLedger>,
    forked: BTreeSet<DeviceId>,
    evidence: BTreeMap<DeviceId, LedgerEntry>,
}

impl GroupFleetAudit {
    pub(super) fn origin_accepted(&self, author: &DeviceId, origin: &str) -> bool {
        if let Some(group) = &self.group
            && origin == audit::origin_for_group(group, author)
        {
            return true;
        }
        origin == audit::origin_for(author)
    }

    pub(super) fn restore_known(
        group: Option<GroupId>,
        me: &DeviceId,
        entries: Vec<LedgerEntry>,
        verifier: &dyn SignatureVerifier,
        known: &dyn Fn(&DeviceId) -> bool,
        forked: impl IntoIterator<Item = DeviceId>,
    ) -> Self {
        let mut fleet = Self {
            group,
            ..Self::default()
        };
        fleet.merge_known(me, entries, verifier, known);
        fleet.forked.extend(
            forked
                .into_iter()
                .filter(|device| device != me && known(device)),
        );
        fleet
    }

    pub(super) fn set_group(&mut self, group: Option<GroupId>) {
        self.group = group;
    }

    pub(super) fn heads(&self) -> BTreeMap<DeviceId, u64> {
        self.ledgers
            .iter()
            .map(|(device, ledger)| (*device, ledger.len()))
            .collect()
    }

    pub(super) fn entries_after(
        &self,
        own: &AuditLedger,
        own_device: &DeviceId,
        have: &BTreeMap<DeviceId, u64>,
    ) -> Vec<LedgerEntry> {
        let skip = |device: &DeviceId| {
            have.get(device)
                .and_then(|n| usize::try_from(*n).ok())
                .unwrap_or(0)
        };
        std::iter::once((own_device, own))
            .chain(self.ledgers.iter())
            .flat_map(|(device, ledger)| ledger.entries().iter().skip(skip(device)))
            .take(MAX_AUDIT_REPLY_ENTRIES)
            .cloned()
            .collect()
    }

    pub(super) fn merge_known(
        &mut self,
        me: &DeviceId,
        entries: Vec<LedgerEntry>,
        verifier: &dyn SignatureVerifier,
        known: &dyn Fn(&DeviceId) -> bool,
    ) -> usize {
        let mut added = 0;
        for entry in entries {
            let author = entry.body.author;
            if author == *me
                || !self.origin_accepted(&author, &entry.body.origin)
                || !known(&author)
            {
                continue;
            }
            let ledger = self
                .ledgers
                .entry(author)
                .or_insert_with(|| AuditLedger::new(entry.body.origin.clone()));
            if ledger.origin != entry.body.origin {
                if !ledger.is_empty()
                    && verifier.verify(&author, &entry.body.signing_bytes(), &entry.signature)
                {
                    // Same device presented two different origins inside one group.
                    self.forked.insert(author);
                    self.evidence.entry(author).or_insert(entry);
                }
                continue;
            }
            let position = entry
                .body
                .seq
                .checked_sub(1)
                .and_then(|n| usize::try_from(n).ok());
            if let Some(existing) = position.and_then(|p| ledger.entries().get(p)) {
                if existing.hash() != entry.hash()
                    && verifier.verify(&author, &entry.body.signing_bytes(), &entry.signature)
                {
                    self.forked.insert(author);
                    self.evidence.entry(author).or_insert(entry);
                }
                continue;
            }
            if ledger.entries().len() < MAX_AUDIT_ENTRIES_PER_COMPUTER
                && matches!(ledger.append(entry, verifier), Ok(Appended::New(_)))
            {
                added += 1;
            }
        }
        self.ledgers.retain(|_, ledger| !ledger.is_empty());
        added
    }

    pub(super) fn witness(
        &mut self,
        me: &DeviceId,
        signed: &SignedCheckpoint,
        verifier: &dyn SignatureVerifier,
    ) -> Witnessing {
        let author = signed.signer;
        if author == *me
            || !self.origin_accepted(&author, &signed.checkpoint.origin)
            || !signed.verify(&author, &BTreeSet::new(), 0, verifier)
        {
            return Witnessing::Ignore;
        }
        let Some(local) = self
            .ledgers
            .get(&author)
            .and_then(|ledger| ledger.checkpoint_at(signed.checkpoint.size))
        else {
            return Witnessing::Behind;
        };
        if local == signed.checkpoint {
            Witnessing::Cosign(signed.checkpoint.cosigning_bytes())
        } else {
            self.forked.insert(author);
            Witnessing::Fork
        }
    }

    pub(super) fn all_entries(&self) -> Vec<LedgerEntry> {
        self.ledgers
            .values()
            .flat_map(|ledger| ledger.entries().iter())
            .chain(
                self.evidence
                    .iter()
                    .filter(|(author, _)| self.ledgers.contains_key(*author))
                    .map(|(_, entry)| entry),
            )
            .cloned()
            .collect()
    }

    pub(super) fn computers(&self) -> u64 {
        self.ledgers.len() as u64
    }

    pub(super) fn records(&self) -> u64 {
        self.ledgers.values().map(AuditLedger::len).sum()
    }

    pub(super) fn forked(&self) -> &BTreeSet<DeviceId> {
        &self.forked
    }

    pub(super) fn summarize(
        &self,
        ledger: &AuditLedger,
        checked: bool,
        marks: &[WitnessMark],
    ) -> AuditSummary {
        let entries = ledger.entries();
        let count =
            |f: fn(&AuditEvent) -> bool| entries.iter().filter(|e| f(&e.body.event)).count() as u64;
        AuditSummary {
            records: ledger.len(),
            checked,
            fingerprint: ledger.checkpoint().root.to_hex()[..8].to_owned(),
            shared: count(|e| matches!(e, AuditEvent::Stored { .. })),
            given_out: count(|e| matches!(e, AuditEvent::Read { .. })),
            recent: entries
                .iter()
                .rev()
                .take(RECENT_AUDIT_LINES)
                .map(|e| audit::AuditLine {
                    at: e.body.at,
                    words: audit_words(&e.body.event),
                })
                .collect(),
            other_computers: self.computers(),
            other_records: self.records(),
            forked: self.forked().iter().map(DeviceId::fingerprint).collect(),
            witnesses: marks.len() as u64,
            witnessed_records: marks.iter().map(|m| m.size).max().unwrap_or(0),
        }
    }
}

fn audit_words(event: &AuditEvent) -> String {
    match event {
        AuditEvent::Stored { kind, .. } => match kind {
            ItemKind::Memory => "Shared a detail with the group".into(),
            ItemKind::Document => "Shared a document, helper or schedule".into(),
            ItemKind::VectorIndex => "Saved a search index".into(),
            ItemKind::Model => "Saved a model".into(),
        },
        AuditEvent::Replicated { to, .. } => format!("Copied to computer {}", to.fingerprint()),
        AuditEvent::Purged { .. } => "Erased the words (the record stays)".into(),
        AuditEvent::Read { .. } => "A memory was read by a group member".into(),
        AuditEvent::EgressApproved { destination, .. } => {
            format!("Approved sending to {destination}")
        }
        AuditEvent::ModelRound {
            round,
            contributors,
            ..
        } => format!("Training round {round} with {contributors} computers"),
        AuditEvent::ModelPromoted { .. } => "A new model was put into use".into(),
        AuditEvent::ModelRolledBack { .. } => "Switched back to an earlier model".into(),
    }
}
