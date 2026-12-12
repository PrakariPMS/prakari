use std::cmp::Ordering;

use chrono::{Days, NaiveDate};
use rusqlite::{OptionalExtension, params};

use crate::chart_events::{self, COPIED_FROM_IMPORT_EVENT};
use crate::commands::{self, Command, CommandError, CommandRequest};
use crate::dates::{SqlDate, instant_text};
use crate::db::Db;
use crate::history::{self, EntryDetails, EntryStart, HistoryKind};
use crate::ids::new_ulid;
use crate::journal::{self, JournalError, NewEntry, NewLine};
use crate::permissions::{Access, Permission};
use crate::visit_state::VisitAction;

const IMPORT_OPENING_BALANCE: &str = "import_opening_balance";
pub(crate) const IMPORT_HISTORICAL_LINES: &str = "import_historical_lines";
const IMPORT_EXTERNAL_CHART: &str = "import_external_chart";
const IMPORT_HISTORICAL_CLAIM: &str = "import_historical_claim";
const COPY_IMPORTED_FACT: &str = "copy_imported_fact";
const JOURNAL_ENTRY_TABLE: &str = "journal_entry";
const CHART_TABLE: &str = "chart";
const IMPORTED_CLAIM_TABLE: &str = "imported_claim";
const OFFICE_CHART_ROLE: &str = "office";
const IMPORTED_CHART_ROLE: &str = "imported";
const ENTERED_IN_ERROR_RECORD_STATE: &str = "entered_in_error";
const CHART_ENTITY: &str = "chart";
const IMPORTED_CLAIM_ENTITY: &str = "imported_claim";
const RECORDED_EVENT: &str = "recorded";
const ACCOUNTS_RECEIVABLE: &str = "accounts_receivable";
const PATIENT_CREDIT: &str = "patient_credit";
const OPENING_BALANCE_EQUITY: &str = "opening_balance_equity";
const OPENING_BALANCE_ENTITY: &str = "opening_balance";
const HISTORICAL_LINE_ENTITY: &str = "historical_line";
const RUN_IMPORTS: Access = Access {
    permission: Permission::ImportRun,
    office_id: None,
};
const RECORD_CHART: Access = Access {
    permission: Permission::ChartRecord,
    office_id: None,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpeningBalance<'a> {
    pub chart_id: &'a str,
    pub source: &'a str,
    pub external_id: &'a str,
    pub cutoff_on: NaiveDate,
    pub balance_cents: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HistoricalLine<'a> {
    pub external_id: &'a str,
    pub occurred_on: NaiveDate,
    pub debit_cents: i64,
    pub credit_cents: i64,
    pub kind: Option<crate::journal::HistoricalLineKind>,
    pub provider_id: Option<&'a str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HistoricalLines<'a> {
    pub chart_id: &'a str,
    pub source: &'a str,
    pub cutoff_on: NaiveDate,
    pub lines: &'a [HistoricalLine<'a>],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImportedFact<'a> {
    pub kind: HistoryKind,
    pub external_id: &'a str,
    pub details: EntryDetails<'a>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExternalChart<'a> {
    pub patient_id: &'a str,
    pub source: &'a str,
    pub external_id: &'a str,
    pub name: &'a str,
    pub facts: &'a [ImportedFact<'a>],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HistoricalClaim<'a> {
    pub chart_id: &'a str,
    pub source_system: &'a str,
    pub source_claim_id: &'a str,
    pub carrier_name: &'a str,
    pub service_date: NaiveDate,
    pub submitted_on: Option<NaiveDate>,
    pub status: &'a str,
    pub billed_cents: i64,
    pub paid_cents: i64,
    pub patient_cents: i64,
    pub note: Option<&'a str>,
}

#[derive(Debug)]
pub enum ImportError {
    UnknownChart,
    UnknownPatient,
    ChartNameRequired,
    ClaimFieldRequired,
    ClaimAmountNegative,
    UnknownImportedFact,
    FactNotImported,
    ImportedChartEnteredInError,
    FactAlreadyCopied,
    ImportedChartPostsNoMoney,
    NoOpenResponsibleParty,
    MissingAccount {
        role: &'static str,
    },
    AmountZero,
    AmountOutOfRange,
    CutoffOutOfRange,
    NoHistoricalLines,
    LineNotOneSided,
    ChartHasOpeningBalance,
    ChartHasHistoricalLines,
    AlreadyImported {
        entity_type: &'static str,
        raw_value: String,
    },
    CutoverDateDiffers,
    HumanUserExists,
    LedgerEntriesBeforeCutover,
    AppointmentTransitionRefused {
        appointment: String,
        action: VisitAction,
    },
    Journal(JournalError),
    Database(rusqlite::Error),
}

crate::commands::command_error_impl!(ImportError => Import, into: [Journal]);

impl From<JournalError> for ImportError {
    fn from(failure: JournalError) -> Self {
        ImportError::Journal(failure)
    }
}

struct ImportTarget {
    chart_id: String,
    patient_id: String,
    practice_id: String,
    office_id: String,
    responsible_person_id: String,
    receivable: String,
    equity: String,
}

impl ImportTarget {
    fn lines(&self, receivable_debit_cents: i64, receivable_credit_cents: i64) -> [NewLine<'_>; 2] {
        self.lines_with_provider(receivable_debit_cents, receivable_credit_cents, None)
    }

    fn lines_with_provider<'a>(
        &'a self,
        receivable_debit_cents: i64,
        receivable_credit_cents: i64,
        provider_id: Option<&'a str>,
    ) -> [NewLine<'a>; 2] {
        let on_chart = NewLine {
            office_id: &self.office_id,
            chart_id: Some(&self.chart_id),
            ..NewLine::default()
        };
        [
            NewLine {
                account_id: &self.receivable,
                responsible_person_id: Some(&self.responsible_person_id),
                provider_id,
                debit_cents: receivable_debit_cents,
                credit_cents: receivable_credit_cents,
                ..on_chart
            },
            NewLine {
                account_id: &self.equity,
                debit_cents: receivable_credit_cents,
                credit_cents: receivable_debit_cents,
                ..on_chart
            },
        ]
    }

    fn credit_lines<'a>(&'a self, patient_credit: &'a str, credit_cents: i64) -> [NewLine<'a>; 2] {
        let on_chart = NewLine {
            office_id: &self.office_id,
            chart_id: Some(&self.chart_id),
            ..NewLine::default()
        };
        [
            NewLine {
                account_id: &self.equity,
                debit_cents: credit_cents,
                credit_cents: 0,
                ..on_chart
            },
            NewLine {
                account_id: patient_credit,
                responsible_person_id: Some(&self.responsible_person_id),
                debit_cents: 0,
                credit_cents,
                ..on_chart
            },
        ]
    }
}

enum OpeningBalanceKind {
    Receivable(i64),
    Credit(i64),
}

pub fn import_opening_balance(
    db: &Db,
    request: &CommandRequest,
    balance: &OpeningBalance,
) -> Result<String, CommandError> {
    let patient_id = patient_of_chart(db, balance.chart_id)?;
    commands::run_refusable(
        db,
        IMPORT_OPENING_BALANCE,
        request,
        RUN_IMPORTS,
        patient_id.as_deref(),
        |db, command_id| post_opening_balance(db, request, balance, command_id),
    )
}

pub fn import_historical_lines(
    db: &Db,
    request: &CommandRequest,
    import: &HistoricalLines,
) -> Result<String, CommandError> {
    let patient_id = patient_of_chart(db, import.chart_id)?;
    commands::run_refusable(
        db,
        IMPORT_HISTORICAL_LINES,
        request,
        RUN_IMPORTS,
        patient_id.as_deref(),
        |db, command_id| post_historical_lines(db, request, import, command_id),
    )
}

pub fn import_external_chart(
    db: &Db,
    request: &CommandRequest,
    chart: &ExternalChart,
) -> Result<String, CommandError> {
    commands::run_refusable(
        db,
        IMPORT_EXTERNAL_CHART,
        request,
        RUN_IMPORTS,
        Some(chart.patient_id),
        |db, command_id| write_external_chart(db, request, chart, command_id),
    )
}

pub fn import_historical_claim(
    db: &Db,
    request: &CommandRequest,
    claim: &HistoricalClaim,
) -> Result<String, CommandError> {
    let patient_id = patient_of_chart(db, claim.chart_id)?;
    commands::run_refusable(
        db,
        IMPORT_HISTORICAL_CLAIM,
        request,
        RUN_IMPORTS,
        patient_id.as_deref(),
        |db, command_id| write_historical_claim(db, request, claim, command_id),
    )
}

pub fn copy_imported_fact(
    db: &Db,
    request: &CommandRequest,
    kind: HistoryKind,
    imported_id: &str,
) -> Result<String, CommandError> {
    let patient_id = match history::load_entry(db, kind, imported_id)? {
        Some(entry) => patient_of_chart(db, &entry.chart_id)?,
        None => None,
    };
    commands::run_refusable(
        db,
        COPY_IMPORTED_FACT,
        request,
        RECORD_CHART,
        patient_id.as_deref(),
        |db, command_id| write_copy(db, request, kind, imported_id, command_id),
    )
}

fn write_external_chart(
    db: &Db,
    request: &CommandRequest,
    chart: &ExternalChart,
    command_id: &Command,
) -> Result<String, ImportError> {
    if chart.name.trim().is_empty() {
        return Err(ImportError::ChartNameRequired);
    }
    let patient_exists: bool = db.conn().query_row(
        "SELECT EXISTS (SELECT 1 FROM patient WHERE id = ?1)",
        [chart.patient_id],
        |row| row.get(0),
    )?;
    if !patient_exists {
        return Err(ImportError::UnknownPatient);
    }
    check_not_imported(db, chart.source, CHART_ENTITY, chart.external_id)?;
    let chart_id = new_ulid(db)?;
    db.conn().execute(
        "INSERT INTO chart (id, patient_id, name, role, document_folder) VALUES (?1, ?2, ?3, ?4, ?1)",
        params![chart_id, chart.patient_id, chart.name, IMPORTED_CHART_ROLE],
    )?;
    record_external_identifier(db, chart.source, CHART_ENTITY, chart.external_id, &chart_id)?;
    for fact in chart.facts {
        let entity_type = fact.kind.table();
        check_not_imported(db, chart.source, entity_type, fact.external_id)?;
        let fact_id = history::start_entry(
            db,
            fact.kind,
            command_id,
            &EntryStart {
                chart_id: &chart_id,
                event_type: RECORDED_EVENT,
                details: fact.details,
                source_event_id: None,
            },
        )?;
        record_external_identifier(db, chart.source, entity_type, fact.external_id, &fact_id)?;
    }
    commands::audit_success(
        db,
        request,
        IMPORT_EXTERNAL_CHART,
        CHART_TABLE,
        &chart_id,
        Some(chart.patient_id),
        command_id,
    )?;
    Ok(chart_id)
}

fn write_historical_claim(
    db: &Db,
    request: &CommandRequest,
    claim: &HistoricalClaim,
    command_id: &Command,
) -> Result<String, ImportError> {
    let source_system = claim.source_system.trim();
    let source_claim_id = claim.source_claim_id.trim();
    let carrier_name = claim.carrier_name.trim();
    let status = claim.status.trim();
    if source_system.is_empty()
        || source_claim_id.is_empty()
        || carrier_name.is_empty()
        || status.is_empty()
    {
        return Err(ImportError::ClaimFieldRequired);
    }
    if claim.billed_cents < 0 || claim.paid_cents < 0 || claim.patient_cents < 0 {
        return Err(ImportError::ClaimAmountNegative);
    }
    let patient_id: String = db
        .conn()
        .query_row(
            "SELECT patient_id FROM chart WHERE id = ?1",
            [claim.chart_id],
            |row| row.get(0),
        )
        .optional()?
        .ok_or(ImportError::UnknownChart)?;
    check_not_imported(db, source_system, IMPORTED_CLAIM_ENTITY, source_claim_id)?;
    let note = claim.note.map(str::trim).filter(|text| !text.is_empty());
    let claim_id = new_ulid(db)?;
    let imported_at = instant_text(db.now_utc());
    db.conn().execute(
        "INSERT INTO imported_claim \
         (id, chart_id, patient_id, source_system, source_claim_id, carrier_name, \
          service_date, submitted_on, status, billed_cents, paid_cents, patient_cents, \
          note, imported_at, command_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
        params![
            claim_id,
            claim.chart_id,
            patient_id,
            source_system,
            source_claim_id,
            carrier_name,
            SqlDate(claim.service_date),
            claim.submitted_on.map(SqlDate),
            status,
            claim.billed_cents,
            claim.paid_cents,
            claim.patient_cents,
            note,
            imported_at,
            command_id.id(),
        ],
    )?;
    record_external_identifier(
        db,
        source_system,
        IMPORTED_CLAIM_ENTITY,
        source_claim_id,
        &claim_id,
    )?;
    commands::audit_success(
        db,
        request,
        IMPORT_HISTORICAL_CLAIM,
        IMPORTED_CLAIM_TABLE,
        &claim_id,
        Some(&patient_id),
        command_id,
    )?;
    Ok(claim_id)
}

fn write_copy(
    db: &Db,
    request: &CommandRequest,
    kind: HistoryKind,
    imported_id: &str,
    command_id: &Command,
) -> Result<String, ImportError> {
    let imported =
        history::load_entry(db, kind, imported_id)?.ok_or(ImportError::UnknownImportedFact)?;
    let (role, patient_id, record_state): (String, String, String) = db.conn().query_row(
        "SELECT role, patient_id, record_state FROM chart WHERE id = ?1",
        [&imported.chart_id],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    if role != IMPORTED_CHART_ROLE {
        return Err(ImportError::FactNotImported);
    }
    if record_state == ENTERED_IN_ERROR_RECORD_STATE {
        return Err(ImportError::ImportedChartEnteredInError);
    }
    let office_chart_id: String = db.conn().query_row(
        "SELECT id FROM chart WHERE patient_id = ?1 AND role = ?2",
        [&patient_id, OFFICE_CHART_ROLE],
        |row| row.get(0),
    )?;
    let existing_copy = chart_events::copy_of(
        db,
        &office_chart_id,
        kind.stream_type().as_str(),
        imported_id,
    )?;
    if existing_copy.is_some() {
        return Err(ImportError::FactAlreadyCopied);
    }
    let copy_id = history::start_entry(
        db,
        kind,
        command_id,
        &EntryStart {
            chart_id: &office_chart_id,
            event_type: COPIED_FROM_IMPORT_EVENT,
            details: EntryDetails {
                name: &imported.name,
                detail: imported.detail.as_deref(),
                source: imported.source.as_deref(),
            },
            source_event_id: Some(&imported.last_event_id),
        },
    )?;
    commands::audit_success(
        db,
        request,
        COPY_IMPORTED_FACT,
        kind.table(),
        &copy_id,
        Some(&patient_id),
        command_id,
    )?;
    Ok(copy_id)
}

fn post_opening_balance(
    db: &Db,
    request: &CommandRequest,
    balance: &OpeningBalance,
    command_id: &str,
) -> Result<String, ImportError> {
    let kind = match balance.balance_cents.cmp(&0) {
        Ordering::Equal => return Err(ImportError::AmountZero),
        Ordering::Greater => OpeningBalanceKind::Receivable(balance.balance_cents),
        Ordering::Less => OpeningBalanceKind::Credit(
            balance
                .balance_cents
                .checked_neg()
                .ok_or(ImportError::AmountOutOfRange)?,
        ),
    };
    let target = import_target(db, balance.chart_id)?;
    let credit_account = match kind {
        OpeningBalanceKind::Receivable(_) => String::new(),
        OpeningBalanceKind::Credit(_) => account_id(db, &target.practice_id, PATIENT_CREDIT)?,
    };
    if chart_has_imported_entries(db, &target.chart_id, true)? {
        return Err(ImportError::ChartHasOpeningBalance);
    }
    if chart_has_imported_entries(db, &target.chart_id, false)? {
        return Err(ImportError::ChartHasHistoricalLines);
    }
    check_not_imported(
        db,
        balance.source,
        OPENING_BALANCE_ENTITY,
        balance.external_id,
    )?;
    let cutover_on = cutover_after(balance.cutoff_on)?;
    set_cutover(db, &target.practice_id, cutover_on)?;
    let lines = match kind {
        OpeningBalanceKind::Receivable(cents) => target.lines(cents, 0),
        OpeningBalanceKind::Credit(cents) => target.credit_lines(&credit_account, cents),
    };
    let entry_id = journal::post_imported_entry(
        db,
        &NewEntry {
            practice_id: &target.practice_id,
            occurred_on: balance.cutoff_on,
            command_id,
            lines: &lines,
        },
        balance.source,
        Some(balance.cutoff_on),
        None,
    )?;
    record_external_identifier(
        db,
        balance.source,
        OPENING_BALANCE_ENTITY,
        balance.external_id,
        &entry_id,
    )?;
    commands::audit_success(
        db,
        request,
        IMPORT_OPENING_BALANCE,
        JOURNAL_ENTRY_TABLE,
        &entry_id,
        Some(&target.patient_id),
        command_id,
    )?;
    Ok(entry_id)
}

pub(crate) fn post_historical_lines(
    db: &Db,
    request: &CommandRequest,
    import: &HistoricalLines,
    command_id: &str,
) -> Result<String, ImportError> {
    if import.lines.is_empty() {
        return Err(ImportError::NoHistoricalLines);
    }
    if !import.lines.iter().all(is_one_sided) {
        return Err(ImportError::LineNotOneSided);
    }
    let target = import_target(db, import.chart_id)?;
    if chart_has_imported_entries(db, &target.chart_id, true)? {
        return Err(ImportError::ChartHasOpeningBalance);
    }
    let cutover_on = cutover_after(import.cutoff_on)?;
    set_cutover(db, &target.practice_id, cutover_on)?;
    for line in import.lines {
        check_not_imported(db, import.source, HISTORICAL_LINE_ENTITY, line.external_id)?;
        let entry_id = journal::post_imported_entry(
            db,
            &NewEntry {
                practice_id: &target.practice_id,
                occurred_on: line.occurred_on,
                command_id,
                lines: &target.lines_with_provider(
                    line.debit_cents,
                    line.credit_cents,
                    line.provider_id,
                ),
            },
            import.source,
            None,
            line.kind,
        )?;
        record_external_identifier(
            db,
            import.source,
            HISTORICAL_LINE_ENTITY,
            line.external_id,
            &entry_id,
        )?;
        commands::audit_success(
            db,
            request,
            IMPORT_HISTORICAL_LINES,
            JOURNAL_ENTRY_TABLE,
            &entry_id,
            Some(&target.patient_id),
            command_id,
        )?;
    }
    Ok(command_id.to_string())
}

fn cutover_after(cutoff_on: NaiveDate) -> Result<NaiveDate, ImportError> {
    cutoff_on
        .checked_add_days(Days::new(1))
        .ok_or(ImportError::CutoffOutOfRange)
}

fn is_one_sided(line: &HistoricalLine) -> bool {
    (line.debit_cents > 0 && line.credit_cents == 0)
        || (line.credit_cents > 0 && line.debit_cents == 0)
}

fn patient_of_chart(db: &Db, chart_id: &str) -> rusqlite::Result<Option<String>> {
    db.conn()
        .query_row(
            "SELECT patient_id FROM chart WHERE id = ?1",
            [chart_id],
            |row| row.get(0),
        )
        .optional()
}

fn import_target(db: &Db, chart_id: &str) -> Result<ImportTarget, ImportError> {
    let mut stmt = db.conn().prepare_cached(
        "SELECT chart.role, patient.id, patient.practice_id, patient.home_office_id \
         FROM chart JOIN patient ON patient.id = chart.patient_id WHERE chart.id = ?1",
    )?;
    let (role, patient_id, practice_id, office_id): (String, String, String, String) = stmt
        .query_row([chart_id], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .optional()?
        .ok_or(ImportError::UnknownChart)?;
    if role != OFFICE_CHART_ROLE {
        return Err(ImportError::ImportedChartPostsNoMoney);
    }
    let responsible_person_id = open_responsible_person(db, &patient_id)?;
    let receivable = account_id(db, &practice_id, ACCOUNTS_RECEIVABLE)?;
    let equity = account_id(db, &practice_id, OPENING_BALANCE_EQUITY)?;
    Ok(ImportTarget {
        chart_id: chart_id.to_string(),
        patient_id,
        practice_id,
        office_id,
        responsible_person_id,
        receivable,
        equity,
    })
}

fn open_responsible_person(db: &Db, patient_id: &str) -> Result<String, ImportError> {
    db.conn()
        .prepare_cached(
            "SELECT person_id FROM responsible_party WHERE patient_id = ?1 AND effective_to IS NULL",
        )?
        .query_row([patient_id], |row| row.get(0))
        .optional()?
        .ok_or(ImportError::NoOpenResponsibleParty)
}

fn account_id(db: &Db, practice_id: &str, role: &'static str) -> Result<String, ImportError> {
    db.conn()
        .prepare_cached("SELECT id FROM account WHERE practice_id = ?1 AND role = ?2")?
        .query_row([practice_id, role], |row| row.get(0))
        .optional()?
        .ok_or(ImportError::MissingAccount { role })
}

fn chart_has_imported_entries(
    db: &Db,
    chart_id: &str,
    opening_balance: bool,
) -> rusqlite::Result<bool> {
    db.conn()
        .prepare_cached(
            "SELECT EXISTS ( \
               SELECT 1 FROM journal_entry entry \
               JOIN journal_line line ON line.entry_id = entry.id \
               WHERE line.chart_id = ?1 AND entry.source IS NOT NULL \
                 AND (entry.cutoff_on IS NOT NULL) = ?2)",
        )?
        .query_row(params![chart_id, opening_balance], |row| row.get(0))
}

fn check_not_imported(
    db: &Db,
    source: &str,
    entity_type: &'static str,
    raw_value: &str,
) -> Result<(), ImportError> {
    let exists: bool = db
        .conn()
        .prepare_cached(
            "SELECT EXISTS (SELECT 1 FROM external_identifier \
                            WHERE source = ?1 AND entity_type = ?2 AND raw_value = ?3)",
        )?
        .query_row([source, entity_type, raw_value], |row| row.get(0))?;
    if exists {
        return Err(ImportError::AlreadyImported {
            entity_type,
            raw_value: raw_value.to_string(),
        });
    }
    Ok(())
}

pub(crate) fn record_external_identifier(
    db: &Db,
    source: &str,
    entity_type: &str,
    raw_value: &str,
    target_id: &str,
) -> rusqlite::Result<()> {
    db.conn()
        .prepare_cached(
            "INSERT INTO external_identifier (source, entity_type, raw_value, target_id) \
             VALUES (?1, ?2, ?3, ?4)",
        )?
        .execute([source, entity_type, raw_value, target_id])?;
    Ok(())
}

fn set_cutover(db: &Db, practice_id: &str, cutover_on: NaiveDate) -> Result<(), ImportError> {
    let current: Option<NaiveDate> = db
        .conn()
        .prepare_cached("SELECT cutover_on FROM practice WHERE id = ?1")?
        .query_row([practice_id], |row| {
            Ok(row.get::<_, Option<SqlDate>>(0)?.map(|date| date.0))
        })?;
    match current {
        Some(current) if current == cutover_on => return Ok(()),
        Some(_) => return Err(ImportError::CutoverDateDiffers),
        None => {}
    }
    let ledger_precedes_cutover: bool = db
        .conn()
        .prepare_cached(
            "SELECT EXISTS (SELECT 1 FROM journal_entry \
                            WHERE practice_id = ?1 AND source IS NULL AND occurred_on < ?2)",
        )?
        .query_row(params![practice_id, SqlDate(cutover_on)], |row| row.get(0))?;
    if ledger_precedes_cutover {
        return Err(ImportError::LedgerEntriesBeforeCutover);
    }
    db.conn()
        .prepare_cached("UPDATE practice SET cutover_on = ?1 WHERE id = ?2")?
        .execute(params![SqlDate(cutover_on), practice_id])?;
    Ok(())
}
