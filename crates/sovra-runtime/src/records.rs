//! Company record IO runs inside the auth actor, ordered with account changes, so
//! the wall around a piece of work always reads the person who is signed in now.
//! A successful event follows a committed store write; nothing is saved in passing.

use sovra_core::auth::AuthAccount;
use sovra_core::decisions::{DECISION_PAGE_SIZE, DecisionPerson};
use sovra_core::records::{
    CheckNote, CompanyRecord, LinkChoice, LinkKind, LinkLive, LinkSeen, Prepared, RECORD_PAGE_SIZE,
    RecordCommand, RecordDraft, RecordEvent, RecordKind, RecordLink, RecordSettings, RecordSummary,
    SETTINGS_KEY, Stamp, check_new_work, from_json,
};
use sovra_core::{AuthSession, LocalZone, MemoryStore, Timestamp};

/// The check reads at most this many pieces of work, and says so past it.
const MAX_CHECKED: usize = 5_000;

pub(crate) async fn run(
    command: RecordCommand,
    session: Option<&AuthSession>,
    accounts: &[AuthAccount],
    store: Option<&dyn MemoryStore>,
) -> RecordEvent {
    match execute(command, session, accounts, store).await {
        Ok(event) => event,
        Err(message) => RecordEvent::Error(message),
    }
}

struct Desk<'a> {
    store: &'a dyn MemoryStore,
    by: DecisionPerson,
    now: Timestamp,
    zone: LocalZone,
}

impl Desk<'_> {
    async fn settings(&self) -> Result<RecordSettings, String> {
        match self
            .store
            .record(SETTINGS_KEY, SETTINGS_KEY)
            .await
            .map_err(|error| error.to_string())?
        {
            Some(json) => from_json(&json).map_err(|error| error.to_string()),
            None => Ok(RecordSettings::default()),
        }
    }

    async fn get(&self, kind: RecordKind, id: &str) -> Result<CompanyRecord, String> {
        let json = self
            .store
            .record(kind.spec().slug, id)
            .await
            .map_err(|error| error.to_string())?
            .ok_or_else(|| {
                format!(
                    "This {} could not be found. Reopen the list and try again.",
                    kind.spec().one
                )
            })?;
        from_json(&json).map_err(|error| error.to_string())
    }

    /// One page of summaries plus the look-ahead row, exactly as saved.
    async fn page(&self, kind: RecordKind, offset: usize) -> Result<Vec<RecordSummary>, String> {
        self.store
            .list_records(kind.spec().slug, offset, RECORD_PAGE_SIZE + 1)
            .await
            .map_err(|error| error.to_string())?
            .iter()
            .map(|json| from_json(json).map_err(|error| error.to_string()))
            .collect()
    }

    /// Every piece of work, for the check. The wall is applied to what is said
    /// about them, not to what the check may read.
    async fn all_work(&self) -> Result<Vec<RecordSummary>, String> {
        let mut works = Vec::new();
        loop {
            let mut page = self.page(RecordKind::Work, works.len()).await?;
            let more = page.len() > RECORD_PAGE_SIZE;
            page.truncate(RECORD_PAGE_SIZE);
            works.append(&mut page);
            if !more {
                return Ok(works);
            }
            if works.len() >= MAX_CHECKED {
                return Err(format!(
                    "There are more than {MAX_CHECKED} pieces of work, which is more than the check reads. Close finished work first."
                ));
            }
        }
    }

    /// How each tied record stands right now. A record that cannot be read is
    /// reported as missing; it never fails the page that names it.
    async fn live(&self, links: &[RecordLink]) -> Vec<LinkLive> {
        let mut live = Vec::with_capacity(links.len());
        for link in links {
            let now = match link.to {
                LinkKind::Decision => self
                    .store
                    .decision(&link.id)
                    .await
                    .ok()
                    .flatten()
                    .and_then(|record| LinkSeen::of_decision(&record, self.now, &self.zone).ok()),
                LinkKind::Party => self
                    .get(RecordKind::Party, &link.id)
                    .await
                    .ok()
                    .and_then(|record| LinkSeen::of_party(&record, self.now, &self.zone).ok()),
            };
            live.push(LinkLive {
                to: link.to,
                id: link.id.clone(),
                now,
            });
        }
        live
    }

    async fn choices(&self, kind: RecordKind) -> Result<Vec<LinkChoice>, String> {
        let mut choices = Vec::new();
        for to in kind.spec().links {
            match to {
                LinkKind::Decision => {
                    let mut decisions = self
                        .store
                        .list_decisions(0)
                        .await
                        .map_err(|error| error.to_string())?;
                    decisions.truncate(DECISION_PAGE_SIZE);
                    choices.extend(decisions.into_iter().map(|decision| LinkChoice {
                        to: LinkKind::Decision,
                        status: decision.status(self.now, &self.zone).label().to_owned(),
                        id: decision.id,
                        title: decision.question,
                    }));
                }
                LinkKind::Party => {
                    let mut parties = self.page(RecordKind::Party, 0).await?;
                    parties.truncate(RECORD_PAGE_SIZE);
                    choices.extend(parties.into_iter().map(|party| {
                        LinkChoice {
                            to: LinkKind::Party,
                            status: party
                                .status(self.now, &self.zone)
                                .label(RecordKind::Party)
                                .to_owned(),
                            id: party.id,
                            title: party.title,
                        }
                    }));
                }
            }
        }
        Ok(choices)
    }

    async fn commit(
        &self,
        record: CompanyRecord,
        expected: u64,
        live: Vec<LinkLive>,
    ) -> Result<RecordEvent, String> {
        let row = record.row().map_err(|error| error.to_string())?;
        self.store
            .save_record(&row, expected)
            .await
            .map_err(|error| format!("The {} was not saved: {error}", record.kind.spec().one))?;
        Ok(RecordEvent::Saved {
            record: Box::new(record),
            live,
        })
    }

    async fn save(
        &self,
        kind: RecordKind,
        id: Option<String>,
        expected: u64,
        mut draft: RecordDraft,
        acknowledged: bool,
        accounts: &[AuthAccount],
    ) -> Result<RecordEvent, String> {
        let spec = kind.spec();
        let settings = self.settings().await?;
        if spec.headings.is_empty()
            && !draft
                .sections
                .iter()
                .map(|section| &section.heading)
                .eq(settings.headings().iter())
        {
            return Err(
                "Your company's pack headings changed. Go back and open the form again.".into(),
            );
        }
        // The wall names real accounts on this computer, under their saved names.
        draft.members = people(accounts, |account| {
            draft
                .members
                .iter()
                .any(|member| member.account_id == account.id)
        });
        let live = self.live(&draft.links).await;
        for (link, live) in draft.links.iter_mut().zip(&live) {
            link.seen.clone_from(&live.now);
        }
        let mut check = None;
        if spec.walled {
            draft.validate(kind).map_err(|error| error.to_string())?;
            let works = self.all_work().await?;
            let findings = check_new_work(&draft, id.as_deref(), &works, &self.by);
            let others = works
                .iter()
                .filter(|work| !work.closed && id.as_deref() != Some(work.id.as_str()))
                .count();
            if !findings.is_empty() && !acknowledged {
                return Ok(RecordEvent::Checked {
                    findings,
                    works: others,
                    held: true,
                });
            }
            check = Some(CheckNote::of(&findings, others, self.now));
        }
        let stamp = Stamp {
            languages: settings.languages(),
            computer: settings.computer,
            check,
        };
        let record = if let Some(id) = id {
            self.get(kind, &id)
                .await?
                .edit(expected, draft, self.by.clone(), self.now, stamp)
        } else {
            if expected != 0 {
                return Err(format!(
                    "A new {} must start without a saved revision.",
                    spec.one
                ));
            }
            // Random IDs avoid collisions across restarts or clocks moving backwards.
            let id = format!("{}-{}", spec.slug, crate::private_storage::random_secret()?);
            CompanyRecord::create(kind, id, draft, self.by.clone(), self.now, stamp)
        }
        .map_err(|error| error.to_string())?;
        self.commit(record, expected, live).await
    }
}

/// The named accounts on this computer that `keep` picks, never a guest visit.
fn people(accounts: &[AuthAccount], keep: impl Fn(&AuthAccount) -> bool) -> Vec<DecisionPerson> {
    accounts
        .iter()
        .filter(|account| {
            !account.id.is_empty()
                && account.id != sovra_core::auth::GUEST_ACCOUNT_ID
                && !account.full_name.trim().is_empty()
                && keep(account)
        })
        .map(|account| DecisionPerson {
            account_id: account.id.clone(),
            name: account.full_name.clone(),
        })
        .collect()
}

async fn execute(
    command: RecordCommand,
    session: Option<&AuthSession>,
    accounts: &[AuthAccount],
    store: Option<&dyn MemoryStore>,
) -> Result<RecordEvent, String> {
    let desk = Desk {
        by: DecisionPerson::from(
            session.ok_or("Sign in before opening or changing company records.")?,
        ),
        store: store.ok_or("Record storage is unavailable. Nothing has been saved.")?,
        now: crate::now(),
        zone: crate::user_zone(),
    };
    match command {
        RecordCommand::Load { kind, offset } => {
            let mut records = desk.page(kind, offset).await?;
            let more = records.len() > RECORD_PAGE_SIZE;
            records.truncate(RECORD_PAGE_SIZE);
            Ok(RecordEvent::Listed {
                kind,
                records: records
                    .into_iter()
                    .map(|record| record.seen_by(&desk.by))
                    .collect(),
                offset,
                more,
            })
        }
        RecordCommand::Open { kind, id } => {
            let record = desk.get(kind, &id).await?;
            record
                .can_open(&desk.by)
                .map_err(|error| error.to_string())?;
            let live = desk
                .live(
                    &record
                        .current()
                        .map_err(|error| error.to_string())?
                        .draft
                        .links,
                )
                .await;
            Ok(RecordEvent::Opened {
                record: Box::new(record),
                live,
            })
        }
        RecordCommand::Prepare { kind } => Ok(RecordEvent::Prepared(Box::new(Prepared {
            kind,
            settings: desk.settings().await?,
            choices: desk.choices(kind).await?,
            people: if kind.spec().walled {
                people(accounts, |_| true)
            } else {
                Vec::new()
            },
        }))),
        RecordCommand::Save {
            kind,
            id,
            expected_revision,
            draft,
            acknowledged,
        } => {
            desk.save(kind, id, expected_revision, *draft, acknowledged, accounts)
                .await
        }
        RecordCommand::Check { id, draft } => {
            draft
                .validate(RecordKind::Work)
                .map_err(|error| error.to_string())?;
            let works = desk.all_work().await?;
            Ok(RecordEvent::Checked {
                findings: check_new_work(&draft, id.as_deref(), &works, &desk.by),
                works: works
                    .iter()
                    .filter(|work| !work.closed && id.as_deref() != Some(work.id.as_str()))
                    .count(),
                held: false,
            })
        }
        RecordCommand::Accept {
            kind,
            id,
            expected_revision,
        } => {
            let record = desk.get(kind, &id).await?;
            let live = desk
                .live(
                    &record
                        .current()
                        .map_err(|error| error.to_string())?
                        .draft
                        .links,
                )
                .await;
            let accepted = record
                .accept(
                    expected_revision,
                    desk.by.clone(),
                    desk.now,
                    &desk.zone,
                    &live,
                )
                .map_err(|error| error.to_string())?;
            desk.commit(accepted, expected_revision, live).await
        }
        RecordCommand::Close {
            kind,
            id,
            expected_revision,
            reason,
        } => {
            let record = desk.get(kind, &id).await?;
            let live = desk
                .live(
                    &record
                        .current()
                        .map_err(|error| error.to_string())?
                        .draft
                        .links,
                )
                .await;
            let closed = record
                .close(expected_revision, reason, desk.by.clone(), desk.now)
                .map_err(|error| error.to_string())?;
            desk.commit(closed, expected_revision, live).await
        }
        RecordCommand::LoadSettings => Ok(RecordEvent::Settings(Box::new(desk.settings().await?))),
        RecordCommand::SaveSettings {
            expected_revision,
            settings,
        } => {
            let next = desk
                .settings()
                .await?
                .save(expected_revision, *settings, desk.by.clone(), desk.now)
                .map_err(|error| error.to_string())?;
            desk.store
                .save_record(
                    &next.row().map_err(|error| error.to_string())?,
                    expected_revision,
                )
                .await
                .map_err(|error| format!("Your record settings were not saved: {error}"))?;
            Ok(RecordEvent::Settings(Box::new(next)))
        }
    }
}
