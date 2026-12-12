use std::collections::BTreeMap;

use chrono::NaiveDate;
use rusqlite::{OptionalExtension, params};

use crate::commands::{self, Command, CommandError, CommandRequest};
use crate::dates::{SqlDate, SqlInstant};
use crate::db::Db;
use crate::ids::new_ulid;
use crate::local_time::{self, ZoneError};
use crate::permissions::{self, Access, Original, Permission};
use crate::receipts::{self, ReverseBlock};

const ACCOUNTS_RECEIVABLE_ROLE: &str = "accounts_receivable";
const PRODUCTION_ROLE: &str = "production";
const PATIENT_CREDIT_ROLE: &str = "patient_credit";
const CLOSE_PERIOD: &str = "close_period";
const REVERSE_ENTRY: &str = "reverse_entry";
const POST_RECEIPT: &str = "post_receipt";
const REVERSIBLE_OPERATIONS: [&str; 7] = [
    "post_charge",
    "enrol_membership",
    POST_RECEIPT,
    "post_deposit",
    "post_patient_adjustment",
    "import_opening_balance",
    "import_historical_lines",
];
const CLAIM_COMMANDS: [&str; 6] = [
    "post_insurance_receipt",
    "apply_carrier_payment",
    "adjudicate_claim",
    "close_claim",
    "post_recoupment",
    "unpost_carrier_payment",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct NewLine<'a> {
    pub account_id: &'a str,
    pub office_id: &'a str,
    pub chart_id: Option<&'a str>,
    pub procedure_id: Option<&'a str>,
    pub provider_id: Option<&'a str>,
    pub claim_id: Option<&'a str>,
    pub responsible_person_id: Option<&'a str>,
    pub debit_cents: i64,
    pub credit_cents: i64,
}

impl<'a> NewLine<'a> {
    pub fn debit(account_id: &'a str, office_id: &'a str, cents: i64) -> Self {
        Self {
            account_id,
            office_id,
            debit_cents: cents,
            ..Self::default()
        }
    }

    pub fn credit(account_id: &'a str, office_id: &'a str, cents: i64) -> Self {
        Self {
            account_id,
            office_id,
            credit_cents: cents,
            ..Self::default()
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewEntry<'a> {
    pub practice_id: &'a str,
    pub occurred_on: NaiveDate,
    pub command_id: &'a str,
    pub lines: &'a [NewLine<'a>],
}

#[derive(Debug)]
pub enum JournalError {
    Unbalanced { debit_cents: i64, credit_cents: i64 },
    UnknownPractice,
    PeriodClosed { closed_through: NaiveDate },
    BeforeCutover,
    ClosedThroughMovesBackward,
    ClosedThroughInTheFuture,
    UnknownEntry,
    NotPosted,
    AlreadyPosted,
    AlreadyReversed,
    ReversalIsTerminal,
    EntryHasItsOwnState,
    ReceiptRefunded,
    ClaimEntryBelongsToClaims,
    UnknownAccount,
    UnknownOffice,
    UnknownChart,
    ResponsiblePersonRequired,
    Zone(ZoneError),
    Database(rusqlite::Error),
}

crate::commands::command_error_impl!(JournalError => Journal, zone: zone, into: [Zone]);

pub use prakari_rules::journal_lifecycle::{
    EntryCtx, EntryEvent, EntryRefusal, EntryState, allowed_actions, transition,
};

impl From<EntryRefusal> for JournalError {
    fn from(refusal: EntryRefusal) -> Self {
        match refusal {
            EntryRefusal::NotPosted => JournalError::NotPosted,
            EntryRefusal::AlreadyPosted => JournalError::AlreadyPosted,
            EntryRefusal::AlreadyReversed => JournalError::AlreadyReversed,
            EntryRefusal::ReversalIsTerminal => JournalError::ReversalIsTerminal,
        }
    }
}

pub(crate) fn entry_allowed_actions(
    db: &Db,
    entry_id: &str,
    state: EntryState,
) -> Result<Vec<EntryEvent>, JournalError> {
    match reverse_refusal_for_state(db, entry_id, state) {
        Ok(()) => Ok(vec![EntryEvent::Reverse]),
        Err(JournalError::Database(failure)) => Err(JournalError::Database(failure)),
        Err(_) => Ok(Vec::new()),
    }
}

fn reverse_refusal(db: &Db, entry_id: &str) -> Result<(), JournalError> {
    let state = entry_state(db, entry_id)?;
    reverse_refusal_for_state(db, entry_id, state)
}

fn reverse_refusal_for_state(
    db: &Db,
    entry_id: &str,
    state: EntryState,
) -> Result<(), JournalError> {
    transition(
        Some(state),
        EntryEvent::Reverse,
        EntryCtx { reverses: false },
    )?;
    let operation = posting_operation(db, entry_id)?;
    if CLAIM_COMMANDS.contains(&operation.as_str()) {
        return Err(JournalError::ClaimEntryBelongsToClaims);
    }
    if !REVERSIBLE_OPERATIONS.contains(&operation.as_str()) && is_registered_command(&operation) {
        return Err(JournalError::EntryHasItsOwnState);
    }
    if operation == POST_RECEIPT {
        match receipts::receipt_reverse_block(db, entry_id)? {
            None => {}
            Some(ReverseBlock::Voided) => return Err(JournalError::AlreadyReversed),
            Some(ReverseBlock::Refunded) => return Err(JournalError::ReceiptRefunded),
            Some(ReverseBlock::AppliedLater) => return Err(JournalError::EntryHasItsOwnState),
        }
    }
    Ok(())
}

fn is_registered_command(operation: &str) -> bool {
    permissions::PERMISSION_MAP
        .iter()
        .any(|(registered, _)| *registered == operation)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StandingMoney {
    pub posted: bool,
    pub receivable_cents: i64,
    pub production_credit_cents: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoricalLineKind {
    Charge,
    ContractualWriteOff,
    Adjustment,
    PatientPayment,
    InsurancePayment,
    PatientRefund,
    InsuranceRecoupment,
    BalanceTransfer,
}

impl HistoricalLineKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Charge => "charge",
            Self::ContractualWriteOff => "contractual_write_off",
            Self::Adjustment => "adjustment",
            Self::PatientPayment => "patient_payment",
            Self::InsurancePayment => "insurance_payment",
            Self::PatientRefund => "patient_refund",
            Self::InsuranceRecoupment => "insurance_recoupment",
            Self::BalanceTransfer => "balance_transfer",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "charge" => Some(Self::Charge),
            "contractual_write_off" => Some(Self::ContractualWriteOff),
            "adjustment" => Some(Self::Adjustment),
            "patient_payment" => Some(Self::PatientPayment),
            "insurance_payment" => Some(Self::InsurancePayment),
            "patient_refund" => Some(Self::PatientRefund),
            "insurance_recoupment" => Some(Self::InsuranceRecoupment),
            "balance_transfer" => Some(Self::BalanceTransfer),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct Origin<'a> {
    reverses_id: Option<&'a str>,
    source: Option<&'a str>,
    cutoff_on: Option<NaiveDate>,
    historical_kind: Option<HistoricalLineKind>,
}

struct OriginalLine {
    account_id: String,
    office_id: String,
    chart_id: Option<String>,
    procedure_id: Option<String>,
    provider_id: Option<String>,
    claim_id: Option<String>,
    responsible_person_id: Option<String>,
    debit_cents: i64,
    credit_cents: i64,
}

impl OriginalLine {
    fn negated(&self) -> NewLine<'_> {
        NewLine {
            account_id: &self.account_id,
            office_id: &self.office_id,
            chart_id: self.chart_id.as_deref(),
            procedure_id: self.procedure_id.as_deref(),
            provider_id: self.provider_id.as_deref(),
            claim_id: self.claim_id.as_deref(),
            responsible_person_id: self.responsible_person_id.as_deref(),
            debit_cents: self.credit_cents,
            credit_cents: self.debit_cents,
        }
    }
}

pub fn close_period(
    db: &Db,
    request: &CommandRequest,
    practice_id: &str,
    through: NaiveDate,
) -> Result<String, CommandError> {
    let access = Access {
        permission: Permission::MoneyClosePeriod,
        office_id: None,
    };
    commands::run_refusable(db, CLOSE_PERIOD, request, access, None, |db, command| {
        close_through(db, practice_id, through, command)
    })
}

pub fn close_the_books(
    db: &Db,
    request: &CommandRequest,
    through: NaiveDate,
) -> Result<String, CommandError> {
    let practice_id = local_time::the_practice_id(db).map_err(CommandError::from)?;
    close_period(db, request, &practice_id, through)
}

pub fn reverse_entry_today(
    db: &Db,
    request: &CommandRequest,
    entry_id: &str,
) -> Result<String, CommandError> {
    let today = match first_line_office(db, entry_id)? {
        Some(office_id) => local_time::local_today(db, &office_id),
        None => {
            let practice_id = local_time::the_practice_id(db)?;
            local_time::practice_today(db, &practice_id)
        }
    }
    .map_err(CommandError::from)?;
    reverse_entry(db, request, entry_id, today)
}

fn first_line_office(db: &Db, entry_id: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT office_id FROM journal_line WHERE entry_id = ?1 ORDER BY id LIMIT 1",
            [entry_id],
            |row| row.get(0),
        )
        .optional()
}

pub fn reverse_entry(
    db: &Db,
    request: &CommandRequest,
    entry_id: &str,
    occurred_on: NaiveDate,
) -> Result<String, CommandError> {
    let office_ids = reversal_offices(db, request.user_id, entry_id)?;
    commands::run_on_original(
        db,
        REVERSE_ENTRY,
        request,
        &commands::accesses_at(Permission::MoneyReverseOwn, &office_ids),
        Original::JournalEntry(entry_id),
        None,
        |db, command_id| reverse(db, entry_id, occurred_on, command_id),
    )
}

fn reversal_offices(db: &Db, user_id: &str, entry_id: &str) -> rusqlite::Result<Vec<String>> {
    let named = entry_offices(db, entry_id)?;
    if !named.is_empty() {
        return Ok(named);
    }
    let mut missing_own = Vec::new();
    let mut holding_own = Vec::new();
    for office_id in every_office(db)? {
        if permits_reverse_own(db, user_id, &office_id)? {
            holding_own.push(office_id);
        } else {
            missing_own.push(office_id);
        }
    }
    missing_own.extend(holding_own);
    Ok(missing_own)
}

fn permits_reverse_own(db: &Db, user_id: &str, office_id: &str) -> rusqlite::Result<bool> {
    permissions::permits(
        db,
        user_id,
        &Access {
            permission: Permission::MoneyReverseOwn,
            office_id: Some(office_id),
        },
    )
}

fn entry_offices(db: &Db, entry_id: &str) -> rusqlite::Result<Vec<String>> {
    let mut statement = db.conn().prepare(
        "SELECT DISTINCT office_id FROM journal_line WHERE entry_id = ?1 ORDER BY office_id",
    )?;
    statement.query_map([entry_id], |row| row.get(0))?.collect()
}

pub(crate) fn every_office(db: &Db) -> rusqlite::Result<Vec<String>> {
    let mut statement = db.conn().prepare("SELECT id FROM office ORDER BY id")?;
    statement.query_map([], |row| row.get(0))?.collect()
}

fn close_through(
    db: &Db,
    practice_id: &str,
    through: NaiveDate,
    command: &Command,
) -> Result<String, JournalError> {
    let current = closing_from(db, practice_id, through)?;
    record_close(db, practice_id, through, current, None, command)?;
    Ok(through.to_string())
}

pub(crate) fn closing_from(
    db: &Db,
    practice_id: &str,
    through: NaiveDate,
) -> Result<Option<NaiveDate>, JournalError> {
    let current = closed_through(db, practice_id)?;
    if through > local_time::practice_today(db, practice_id)? {
        return Err(JournalError::ClosedThroughInTheFuture);
    }
    if current.is_some_and(|current| through < current) {
        return Err(JournalError::ClosedThroughMovesBackward);
    }
    Ok(current)
}

pub(crate) fn closed_through(
    db: &Db,
    practice_id: &str,
) -> Result<Option<NaiveDate>, JournalError> {
    db.conn()
        .query_row(
            "SELECT closed_through FROM practice WHERE id = ?1",
            [practice_id],
            |row| Ok(row.get::<_, Option<SqlDate>>(0)?.map(|date| date.0)),
        )
        .optional()?
        .ok_or(JournalError::UnknownPractice)
}

pub(crate) fn record_close(
    db: &Db,
    practice_id: &str,
    through: NaiveDate,
    previous: Option<NaiveDate>,
    reason: Option<&str>,
    command: &Command,
) -> rusqlite::Result<String> {
    db.conn().execute(
        "UPDATE practice SET closed_through = ?1 WHERE id = ?2",
        params![SqlDate(through), practice_id],
    )?;
    let close_id = new_ulid(db)?;
    db.conn().execute(
        "INSERT INTO period_close \
         (id, position, kind, closed_through, previous_through, reason, occurred_at, user_id, command_id) \
         VALUES (?1, (SELECT COALESCE(MAX(position), 0) + 1 FROM period_close), 'close', ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            close_id,
            SqlDate(through),
            previous.map(SqlDate),
            reason,
            SqlInstant(db.now_utc()),
            command.user_id(),
            command.id(),
        ],
    )?;
    Ok(close_id)
}

fn reverse(
    db: &Db,
    entry_id: &str,
    occurred_on: NaiveDate,
    command_id: &str,
) -> Result<String, JournalError> {
    let practice_id: String = db
        .conn()
        .query_row(
            "SELECT practice_id FROM journal_entry WHERE id = ?1",
            [entry_id],
            |row| row.get(0),
        )
        .optional()?
        .ok_or(JournalError::UnknownEntry)?;
    reverse_refusal(db, entry_id)?;
    let reversal_id = post_reversal(db, &practice_id, entry_id, occurred_on, command_id)?;
    for unapply_entry_id in receipts::receipt_time_unapply_entries(db, entry_id)? {
        post_reversal(db, &practice_id, &unapply_entry_id, occurred_on, command_id)?;
    }
    Ok(reversal_id)
}

fn post_reversal(
    db: &Db,
    practice_id: &str,
    entry_id: &str,
    occurred_on: NaiveDate,
    command_id: &str,
) -> Result<String, JournalError> {
    let historical_kind = entry_historical_kind(db, entry_id)?;
    let originals = original_lines(db, entry_id)?;
    let lines: Vec<NewLine> = originals.iter().map(OriginalLine::negated).collect();
    post_checked(
        db,
        &NewEntry {
            practice_id,
            occurred_on,
            command_id,
            lines: &lines,
        },
        &Origin {
            reverses_id: Some(entry_id),
            historical_kind,
            ..Origin::default()
        },
    )
}

fn entry_historical_kind(
    db: &Db,
    entry_id: &str,
) -> rusqlite::Result<Option<HistoricalLineKind>> {
    let raw: Option<String> = db.conn().query_row(
        "SELECT historical_kind FROM journal_entry WHERE id = ?1",
        [entry_id],
        |row| row.get(0),
    )?;
    Ok(raw.as_deref().and_then(HistoricalLineKind::parse))
}

fn posting_operation(db: &Db, entry_id: &str) -> rusqlite::Result<String> {
    db.conn().query_row(
        "SELECT command.operation FROM journal_entry \
         JOIN command ON command.id = journal_entry.command_id WHERE journal_entry.id = ?1",
        [entry_id],
        |row| row.get(0),
    )
}

fn original_lines(db: &Db, entry_id: &str) -> rusqlite::Result<Vec<OriginalLine>> {
    let mut statement = db.conn().prepare(
        "SELECT account_id, office_id, chart_id, procedure_id, provider_id, claim_id, \
                responsible_person_id, debit_cents, credit_cents \
         FROM journal_line WHERE entry_id = ?1 ORDER BY id",
    )?;
    statement
        .query_map([entry_id], |row| {
            Ok(OriginalLine {
                account_id: row.get(0)?,
                office_id: row.get(1)?,
                chart_id: row.get(2)?,
                procedure_id: row.get(3)?,
                provider_id: row.get(4)?,
                claim_id: row.get(5)?,
                responsible_person_id: row.get(6)?,
                debit_cents: row.get(7)?,
                credit_cents: row.get(8)?,
            })
        })?
        .collect()
}

pub fn post_entry(db: &Db, entry: &NewEntry) -> Result<String, JournalError> {
    post_checked(db, entry, &Origin::default())
}

pub fn post_imported_entry(
    db: &Db,
    entry: &NewEntry,
    source: &str,
    cutoff_on: Option<NaiveDate>,
    historical_kind: Option<HistoricalLineKind>,
) -> Result<String, JournalError> {
    post_checked(
        db,
        entry,
        &Origin {
            source: Some(source),
            cutoff_on,
            historical_kind,
            ..Origin::default()
        },
    )
}

fn post_checked(db: &Db, entry: &NewEntry, origin: &Origin) -> Result<String, JournalError> {
    let ctx = EntryCtx {
        reverses: origin.reverses_id.is_some(),
    };
    transition(None, EntryEvent::Post, ctx)?;
    check_balanced(entry.lines)?;
    db.in_transaction(|db| {
        check_period_is_open(db, entry)?;
        if origin.source.is_none() {
            check_not_before_cutover(db, entry)?;
        }
        for line in entry.lines {
            check_line(db, line)?;
        }
        if let Some(original_id) = origin.reverses_id {
            project_reverse(db, original_id)?;
        }
        let entry_id = new_ulid(db)?;
        let state = transition(None, EntryEvent::Post, ctx)?;
        insert_header(db, &entry_id, entry, origin, state)?;
        for line in entry.lines {
            insert_line(db, &entry_id, line)?;
        }
        Ok(entry_id)
    })
}

fn project_reverse(db: &Db, entry_id: &str) -> Result<(), JournalError> {
    let state = entry_state(db, entry_id)?;
    let next = transition(
        Some(state),
        EntryEvent::Reverse,
        EntryCtx { reverses: false },
    )?;
    db.conn().execute(
        "UPDATE journal_entry SET state = ?1 WHERE id = ?2",
        params![next.as_str(), entry_id],
    )?;
    Ok(())
}

fn check_balanced(lines: &[NewLine]) -> Result<(), JournalError> {
    let debit_cents: i64 = lines.iter().map(|line| line.debit_cents).sum();
    let credit_cents: i64 = lines.iter().map(|line| line.credit_cents).sum();
    if debit_cents == credit_cents {
        return Ok(());
    }
    Err(JournalError::Unbalanced {
        debit_cents,
        credit_cents,
    })
}

fn check_period_is_open(db: &Db, entry: &NewEntry) -> Result<(), JournalError> {
    let closed_through: Option<NaiveDate> = db
        .conn()
        .prepare_cached("SELECT closed_through FROM practice WHERE id = ?1")?
        .query_row(params![entry.practice_id], |row| {
            Ok(row.get::<_, Option<SqlDate>>(0)?.map(|date| date.0))
        })
        .optional()?
        .ok_or(JournalError::UnknownPractice)?;
    match closed_through {
        Some(closed_through) if entry.occurred_on <= closed_through => {
            Err(JournalError::PeriodClosed { closed_through })
        }
        _ => Ok(()),
    }
}

fn check_not_before_cutover(db: &Db, entry: &NewEntry) -> Result<(), JournalError> {
    let is_before: bool = db
        .conn()
        .prepare_cached("SELECT COALESCE(?2 < cutover_on, 0) FROM practice WHERE id = ?1")?
        .query_row(params![entry.practice_id, SqlDate(entry.occurred_on)], |row| {
            row.get(0)
        })?;
    if is_before {
        return Err(JournalError::BeforeCutover);
    }
    Ok(())
}

fn check_line(db: &Db, line: &NewLine) -> Result<(), JournalError> {
    let role = account_role(db, line.account_id)?;
    check_office(db, line.office_id)?;
    if let Some(chart_id) = line.chart_id {
        check_chart(db, chart_id)?;
    }
    let needs_responsible_person = role == ACCOUNTS_RECEIVABLE_ROLE || role == PATIENT_CREDIT_ROLE;
    if needs_responsible_person && line.responsible_person_id.is_none() {
        return Err(JournalError::ResponsiblePersonRequired);
    }
    Ok(())
}

fn account_role(db: &Db, account_id: &str) -> Result<String, JournalError> {
    db.conn()
        .prepare_cached("SELECT role FROM account WHERE id = ?1")?
        .query_row([account_id], |row| row.get(0))
        .optional()?
        .ok_or(JournalError::UnknownAccount)
}

fn check_office(db: &Db, office_id: &str) -> Result<(), JournalError> {
    db.conn()
        .prepare_cached("SELECT 1 FROM office WHERE id = ?1")?
        .query_row([office_id], |_| Ok(()))
        .optional()?
        .ok_or(JournalError::UnknownOffice)
}

fn check_chart(db: &Db, chart_id: &str) -> Result<(), JournalError> {
    db.conn()
        .prepare_cached("SELECT 1 FROM chart WHERE id = ?1")?
        .query_row([chart_id], |_| Ok(()))
        .optional()?
        .ok_or(JournalError::UnknownChart)
}

fn insert_header(
    db: &Db,
    entry_id: &str,
    entry: &NewEntry,
    origin: &Origin,
    state: EntryState,
) -> rusqlite::Result<()> {
    db.conn()
        .prepare_cached(
            "INSERT INTO journal_entry \
             (id, practice_id, occurred_on, entered_at, entered_by, line_count, command_id, reverses_id, \
              source, cutoff_on, historical_kind, state) \
             VALUES (?1, ?2, ?3, ?4, (SELECT user_id FROM command WHERE id = ?5), ?6, ?5, ?7, ?8, ?9, ?10, ?11)",
        )?
        .execute(params![
            entry_id,
            entry.practice_id,
            SqlDate(entry.occurred_on),
            SqlInstant(db.now_utc()),
            entry.command_id,
            entry.lines.len() as i64,
            origin.reverses_id,
            origin.source,
            origin.cutoff_on.map(SqlDate),
            origin.historical_kind.map(HistoricalLineKind::as_str),
            state.as_str(),
        ])?;
    Ok(())
}

pub fn entry_state(db: &Db, entry_id: &str) -> Result<EntryState, JournalError> {
    let text: String = db
        .conn()
        .query_row(
            "SELECT state FROM journal_entry WHERE id = ?1",
            [entry_id],
            |row| row.get(0),
        )
        .optional()?
        .ok_or(JournalError::UnknownEntry)?;
    known_state(text)
}

pub(crate) fn entry_states_and_reversals(
    db: &Db,
    entry_ids: &[String],
) -> Result<BTreeMap<String, (Option<String>, EntryState)>, JournalError> {
    if entry_ids.is_empty() {
        return Ok(BTreeMap::new());
    }
    let ids_json = crate::db::to_json(entry_ids)?;
    let rows = db.query_cached_all(
        "SELECT id, reverses_id, state FROM journal_entry \
         WHERE id IN (SELECT value FROM json_each(?1))",
        [ids_json],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, String>(2)?,
            ))
        },
    )?;
    let mut by_id = BTreeMap::new();
    for (id, reverses_id, state_text) in rows {
        let state = known_state(state_text)?;
        by_id.entry(id).or_insert((reverses_id, state));
    }
    Ok(by_id)
}

pub fn replayed_state(db: &Db, entry_id: &str) -> Result<EntryState, JournalError> {
    let reverses_id: Option<String> = db
        .conn()
        .query_row(
            "SELECT reverses_id FROM journal_entry WHERE id = ?1",
            [entry_id],
            |row| row.get(0),
        )
        .optional()?
        .ok_or(JournalError::UnknownEntry)?;
    let reversed_later: bool = db.conn().query_row(
        "SELECT EXISTS (SELECT 1 FROM journal_entry WHERE reverses_id = ?1)",
        [entry_id],
        |row| row.get(0),
    )?;
    let posted = transition(
        None,
        EntryEvent::Post,
        EntryCtx {
            reverses: reverses_id.is_some(),
        },
    )?;
    if !reversed_later {
        return Ok(posted);
    }
    Ok(transition(
        Some(posted),
        EntryEvent::Reverse,
        EntryCtx { reverses: false },
    )?)
}

pub fn standing_money_on_procedure(db: &Db, procedure_id: &str) -> rusqlite::Result<StandingMoney> {
    db.conn().query_row(
        "SELECT \
           EXISTS ( \
             SELECT 1 FROM journal_line line \
             JOIN journal_entry entry ON entry.id = line.entry_id \
             WHERE line.procedure_id = ?1 AND entry.state = ?2), \
           COALESCE(( \
             SELECT SUM(line.debit_cents) - SUM(line.credit_cents) \
             FROM journal_line line \
             JOIN journal_entry entry ON entry.id = line.entry_id \
             JOIN account ON account.id = line.account_id AND account.role = ?3 \
             WHERE line.procedure_id = ?1 AND entry.state = ?2), 0), \
           COALESCE(( \
             SELECT SUM(line.credit_cents) \
             FROM journal_line line \
             JOIN journal_entry entry ON entry.id = line.entry_id \
             JOIN account ON account.id = line.account_id AND account.role = ?4 \
             WHERE line.procedure_id = ?1 AND entry.state = ?2), 0)",
        params![
            procedure_id,
            EntryState::Standing.as_str(),
            ACCOUNTS_RECEIVABLE_ROLE,
            PRODUCTION_ROLE
        ],
        |row| {
            Ok(StandingMoney {
                posted: row.get(0)?,
                receivable_cents: row.get(1)?,
                production_credit_cents: row.get(2)?,
            })
        },
    )
}

fn known_state(text: String) -> Result<EntryState, JournalError> {
    EntryState::parse(&text).ok_or_else(|| {
        JournalError::Database(rusqlite::Error::InvalidColumnType(
            0,
            text,
            rusqlite::types::Type::Text,
        ))
    })
}

fn insert_line(db: &Db, entry_id: &str, line: &NewLine) -> rusqlite::Result<()> {
    db.conn()
        .prepare_cached(
            "INSERT INTO journal_line \
             (entry_id, account_id, office_id, chart_id, procedure_id, provider_id, claim_id, \
              responsible_person_id, debit_cents, credit_cents) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        )?
        .execute(params![
            entry_id,
            line.account_id,
            line.office_id,
            line.chart_id,
            line.procedure_id,
            line.provider_id,
            line.claim_id,
            line.responsible_person_id,
            line.debit_cents,
            line.credit_cents,
        ])?;
    Ok(())
}
