use std::collections::BTreeMap;

use chrono::NaiveDate;
use chrono_tz::Tz;
use rusqlite::{OptionalExtension, params};

use crate::chart_events::{self, StreamType};
use crate::claims;
use crate::clinical::ClinicalError;
use crate::commands::{self, CommandError, PatientSight, ReadTarget, Reader};
use crate::coverage::{self, Basis, Limit, PayerAmounts};
use crate::dates::{SqlDate, SqlInstant, date_text};
use crate::day_book::{self, ChartVisit};
use crate::db::Db;
use crate::documents;
use crate::fee_catalog;
use crate::forms;
use crate::history::ACTIVE_STATUS;
use crate::lists::{self, ChartRecall, NextVisit, ScheduleSight};
use crate::local_time;
use crate::patients::{self, ProviderOfRecord};
pub use crate::perio::PerioCoverage;
use crate::perio::exam_lifecycle::ExamState;
use crate::perio::{self, PerioGrade, PerioSite};
use crate::permissions::{Access, Permission};
use crate::plans::{
    ACCEPTED_STATUS, PlanItemAction, PlanItemContext, PlanItemState, allowed_actions,
};
use crate::predeterminations::{self, ChartPredetermination, ChartPredeterminationRequest};
use crate::procedure_codes;
use crate::receipts::{self, PatientMoney};
use crate::referrals::{self, OutgoingReferralView};
use crate::registration::{self, CoverageOrdinal, PlanKind, ResponsibleView};
use crate::reports::reactivation;
use crate::schedule::AppointmentStatus;

const CHART_SUMMARY: &str = "chart_summary";
const BOOKABLE_PLAN_ITEMS: &str = "bookable_plan_items";
const BOOKING_HISTORY: &str = "booking_history";
const HYGIENIST_ROLE: &str = "hygienist";
const RADIOGRAPH_KIND: &str = "radiograph";
const CURRENT_PLAN_VERSION: &str = "current";
const PERIO_EXAM_LIMIT: i64 = 5;
const VIEW_CHART: Access = Access {
    permission: Permission::ChartView,
    office_id: None,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SummaryIdentity {
    pub birth_date: Option<NaiveDate>,
    pub preferred_name: Option<String>,
    pub sex: Option<String>,
    pub language: Option<String>,
    pub interpreter_needed: bool,
    pub provider_of_record: Option<ProviderOfRecord>,
    pub responsible_party: Option<ResponsibleView>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SummaryCoverage {
    pub plan_name: String,
    pub carrier: String,
    pub ordinal: CoverageOrdinal,
    pub plan_kind: PlanKind,
    pub monthly_capitation_cents: Option<i64>,
    pub annual_max: Limit,
    pub deductible: Limit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorstSite {
    pub tooth: u8,
    pub site: PerioSite,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SummaryPerioExam {
    pub id: String,
    pub exam_on: String,
    pub worst_depth_mm: Option<u8>,
    pub worst_site: Option<WorstSite>,
    pub worst_cal_mm: Option<i16>,
    pub worst_cal_site: Option<WorstSite>,
    pub bleeding_pct_tenths: Option<u32>,
    pub bleeding_sites: u32,
    pub plaque_pct_tenths: Option<u32>,
    pub plaque_sites: u32,
    pub calculus_pct_tenths: Option<u32>,
    pub calculus_sites: u32,
    pub sites_assessed: u32,
    pub sites_eligible: u32,
    pub coverage: PerioCoverage,
    pub worst_mobility: Option<u8>,
    pub mobility_teeth: Vec<u8>,
    pub worst_furcation: Option<u8>,
    pub furcation_sites: Vec<WorstSite>,
    pub stage: Option<u8>,
    pub grade: Option<PerioGrade>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SummaryDecision {
    pub decision: String,
    pub reason: Option<String>,
    pub follow_up_on: Option<NaiveDate>,
    pub decided_on: NaiveDate,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SummaryPlanItem {
    pub plan_item_id: String,
    pub code: String,
    pub label: String,
    pub phase: i64,
    pub fee_cents: Option<i64>,
    pub allowed_cents: Option<i64>,
    pub status: String,
    pub decision: Option<SummaryDecision>,
    pub estimate: Option<PayerAmounts>,
    pub estimate_basis: Option<Basis>,
    pub allowed_actions: Vec<PlanItemAction>,
    pub completed_on: Option<NaiveDate>,
    pub specialist_completed_on: Option<NaiveDate>,
    pub specialist_completed_by: Option<String>,
    pub referred: bool,
    pub target: Option<String>,
    pub alternative_to: Option<String>,
    pub longevity_note: Option<String>,
    pub counted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookablePlanItem {
    pub plan_item_id: String,
    pub code: String,
    pub label: String,
    pub phase: i64,
    pub target: Option<String>,
    pub appointment_type_id: Option<String>,
    pub sent_lab_due_on: Option<NaiveDate>,
    pub expired_predetermination_on: Option<NaiveDate>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookingHistory {
    pub last_visit_on: Option<NaiveDate>,
    pub last_hygienist: Option<String>,
    pub last_radiograph_on: Option<NaiveDate>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SummaryPlanPhase {
    pub phase: i64,
    pub fee_cents: i64,
    pub target_on: Option<NaiveDate>,
    pub writeoff_cents: Option<i64>,
    pub insurer_cents: Option<i64>,
    pub patient_cents: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SummaryPlan {
    pub version_id: String,
    pub items: Vec<SummaryPlanItem>,
    pub fee_cents: i64,
    pub phases: Vec<SummaryPlanPhase>,
    pub max_note: Option<String>,
    pub unaccepted_cents: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SummaryLabCaseItem {
    pub plan_item_id: String,
    pub item_text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SummaryLabCase {
    pub id: String,
    pub items: Vec<SummaryLabCaseItem>,
    pub lab_id: String,
    pub lab_name: String,
    pub provider_name: String,
    pub material: String,
    pub shade: Option<String>,
    pub impression_on: NaiveDate,
    pub impression_method: crate::lab_cases::ImpressionMethod,
    pub stage: String,
    pub due_on: NaiveDate,
    pub sent_on: NaiveDate,
    pub at_lab_on: Option<NaiveDate>,
    pub shipped_on: Option<NaiveDate>,
    pub received_on: Option<NaiveDate>,
    pub cost_cents: Option<i64>,
    pub invoice_number: Option<String>,
    pub invoiced_on: Option<NaiveDate>,
    pub fee_cents: Option<i64>,
    pub margin_cents: Option<i64>,
    pub visit_date: Option<NaiveDate>,
    pub visit_date_withheld: bool,
    pub seat_visits: Vec<NextVisit>,
    pub overdue: bool,
    pub allowed_actions: Vec<crate::lab_cases::LabCaseAction>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SummaryCondition {
    pub name: String,
    pub recorded_on: NaiveDate,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChartSummary {
    pub identity: SummaryIdentity,
    pub visit: Option<ChartVisit>,
    pub visit_withheld: bool,
    pub coverage: Vec<SummaryCoverage>,
    pub money: Option<PatientMoney>,
    pub recall: Option<ChartRecall>,
    pub next_visit: Option<NextVisit>,
    pub next_visit_withheld: bool,
    pub perio_exams: Vec<SummaryPerioExam>,
    pub plan: Option<SummaryPlan>,
    pub lab_cases: Vec<SummaryLabCase>,
    pub outgoing_referrals: Vec<OutgoingReferralView>,
    pub predeterminations: Vec<ChartPredetermination>,
    pub predetermination_requests: Vec<ChartPredeterminationRequest>,
    pub conditions: Vec<SummaryCondition>,
    pub missing_forms_count: Option<u8>,
    pub perio_maintenance_status: perio::PerioMaintenanceStatus,
}

pub(crate) struct Subject {
    pub(crate) patient_id: String,
    person_id: String,
    pub(crate) office_id: String,
    birth_date: Option<NaiveDate>,
    pub(crate) today: NaiveDate,
}

pub fn chart_summary(
    db: &Db,
    reader: &Reader,
    chart_id: &str,
) -> Result<ChartSummary, CommandError> {
    chart_summary_deciding(db, reader, chart_id, &[])
}

pub fn chart_summary_deciding(
    db: &Db,
    reader: &Reader,
    chart_id: &str,
    deciding: &[&str],
) -> Result<ChartSummary, CommandError> {
    commands::read(
        db,
        reader,
        CHART_SUMMARY,
        VIEW_CHART,
        ReadTarget::Chart(chart_id),
        |db| summarize(db, reader.user_id, chart_id, deciding),
    )
}

pub fn bookable_plan_items(
    db: &Db,
    reader: &Reader,
    chart_id: &str,
    office_id: &str,
) -> Result<Vec<BookablePlanItem>, CommandError> {
    commands::read(
        db,
        reader,
        BOOKABLE_PLAN_ITEMS,
        Access {
            permission: Permission::ScheduleBook,
            office_id: Some(office_id),
        },
        ReadTarget::Chart(chart_id),
        |db| load_bookable_plan_items(db, chart_id),
    )
}

fn load_bookable_plan_items(
    db: &Db,
    chart_id: &str,
) -> Result<Vec<BookablePlanItem>, CommandError> {
    let subject = subject_of(db, chart_id)?;
    let Some(plan) = current_plan(db, chart_id, &subject, false, &[])? else {
        return Ok(Vec::new());
    };
    let practice_id: String = db
        .conn()
        .prepare_cached("SELECT practice_id FROM office WHERE id = ?1")?
        .query_row([&subject.office_id], |row| row.get(0))?;
    let codes: BTreeMap<String, String> = chart_events::plan::version_items(db, &plan.version_id)?
        .into_iter()
        .map(|item| (item.id, item.procedure_code_id))
        .collect();
    let sent_lab_due = sent_lab_due_dates(db, chart_id)?;
    let expired_predetermination = expired_predetermination_dates(db, chart_id, subject.today)?;
    plan.items
        .into_iter()
        .filter(open_accepted)
        .map(|item| {
            let appointment_type_id = match codes.get(&item.plan_item_id) {
                Some(code_id) => appointment_type_for_code(db, &practice_id, code_id)?,
                None => None,
            };
            let sent_lab_due_on = sent_lab_due.get(&item.plan_item_id).copied();
            let expired_predetermination_on =
                expired_predetermination.get(&item.plan_item_id).copied();
            Ok(BookablePlanItem {
                plan_item_id: item.plan_item_id,
                code: item.code,
                label: item.label,
                phase: item.phase,
                target: item.target,
                appointment_type_id,
                sent_lab_due_on,
                expired_predetermination_on,
            })
        })
        .collect()
}

fn sent_lab_due_dates(db: &Db, chart_id: &str) -> rusqlite::Result<BTreeMap<String, NaiveDate>> {
    let mut statement = db.conn().prepare_cached(
        "SELECT item.plan_item_id, MAX(lab_case.due_on) \
         FROM lab_case \
         JOIN lab_case_item item ON item.lab_case_id = lab_case.id \
         WHERE lab_case.chart_id = ?1 AND lab_case.stage <> ?2 \
         GROUP BY item.plan_item_id",
    )?;
    statement
        .query_map(params![chart_id, crate::lab_cases::RECEIVED_STAGE], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, SqlDate>(1)?.0))
        })?
        .collect()
}

fn expired_predetermination_dates(
    db: &Db,
    chart_id: &str,
    today: NaiveDate,
) -> rusqlite::Result<BTreeMap<String, NaiveDate>> {
    let mut statement = db.conn().prepare_cached(
        "SELECT item.plan_item_id, MAX(predetermination.expires_on) \
         FROM predetermination_item item \
         JOIN predetermination ON predetermination.id = item.predetermination_id \
         WHERE predetermination.chart_id = ?1 \
         GROUP BY item.plan_item_id \
         HAVING MAX(predetermination.expires_on) < ?2",
    )?;
    statement
        .query_map(params![chart_id, SqlDate(today)], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, SqlDate>(1)?.0))
        })?
        .collect()
}

fn appointment_type_for_code(
    db: &Db,
    practice_id: &str,
    procedure_code_id: &str,
) -> rusqlite::Result<Option<String>> {
    db.conn()
        .prepare_cached(
            "SELECT id \
             FROM appointment_type \
             WHERE procedure_code_id = ?1 \
               AND practice_id = ?2 \
               AND is_hidden = 0 \
             ORDER BY name, id \
             LIMIT 1",
        )?
        .query_row(params![procedure_code_id, practice_id], |row| row.get(0))
        .optional()
}

pub fn booking_history(
    db: &Db,
    reader: &Reader,
    chart_id: &str,
    office_id: &str,
) -> Result<BookingHistory, CommandError> {
    commands::read(
        db,
        reader,
        BOOKING_HISTORY,
        Access {
            permission: Permission::ScheduleBook,
            office_id: Some(office_id),
        },
        ReadTarget::Chart(chart_id),
        |db| load_booking_history(db, chart_id),
    )
}

fn load_booking_history(db: &Db, chart_id: &str) -> Result<BookingHistory, CommandError> {
    let _subject = subject_of(db, chart_id)?;
    let last_visit_on = reactivation::latest_completed(db, chart_id)?.map(|(_, day)| day);
    let last_hygienist = last_hygienist_on_chart(db, chart_id)?;
    let last_radiograph_on = last_radiograph_on_chart(db, chart_id)?;
    Ok(BookingHistory {
        last_visit_on,
        last_hygienist,
        last_radiograph_on,
    })
}

fn last_hygienist_on_chart(db: &Db, chart_id: &str) -> rusqlite::Result<Option<String>> {
    let mut statement = db.conn().prepare_cached(
        "SELECT id FROM appointment \
         WHERE chart_id = ?1 AND status = ?2 \
         ORDER BY starts_local DESC, id DESC",
    )?;
    let ids: Vec<String> = statement
        .query_map(
            params![chart_id, AppointmentStatus::Completed.as_str()],
            |row| row.get(0),
        )?
        .collect::<rusqlite::Result<_>>()?;
    for appointment_id in ids {
        if let Some(name) = reactivation::reserved_name(db, &appointment_id, HYGIENIST_ROLE)? {
            return Ok(Some(name));
        }
    }
    Ok(None)
}

fn last_radiograph_on_chart(db: &Db, chart_id: &str) -> Result<Option<NaiveDate>, CommandError> {
    let created = chart_events::creating_event_join("created", StreamType::Document, "document.id");
    let mut statement = db.conn().prepare_cached(&format!(
        "SELECT document.acquired_on, created.recorded_at \
         FROM document {created} \
         WHERE document.chart_id = ?1 \
           AND document.kind = ?2 \
           AND document.status = ?3"
    ))?;
    let rows = statement
        .query_map(
            params![chart_id, RADIOGRAPH_KIND, documents::REGISTERED_STATUS],
            |row| {
                let acquired_on: Option<SqlDate> = row.get(0)?;
                let registered_at: SqlInstant = row.get(1)?;
                Ok((acquired_on.map(|day| day.0), registered_at.0))
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut practice_zone: Option<Tz> = None;
    let mut latest: Option<NaiveDate> = None;
    for (acquired_on, registered_at) in rows {
        let day = match acquired_on {
            Some(day) => day,
            None => {
                let zone = match practice_zone {
                    Some(zone) => zone,
                    None => {
                        let loaded = local_time::the_practice_zone(db)?;
                        practice_zone = Some(loaded);
                        loaded
                    }
                };
                local_time::date_in_zone(zone, registered_at)
            }
        };
        latest = Some(latest.map_or(day, |current| current.max(day)));
    }
    Ok(latest)
}

pub(crate) fn open_accepted_for_booking(
    db: &Db,
    chart_id: &str,
) -> Result<Vec<SummaryPlanItem>, CommandError> {
    let subject = subject_of(db, chart_id)?;
    let Some(plan) = current_plan(db, chart_id, &subject, false, &[])? else {
        return Ok(Vec::new());
    };
    Ok(plan.items.into_iter().filter(open_accepted).collect())
}

fn open_accepted(item: &SummaryPlanItem) -> bool {
    if item.completed_on.is_some() || item.specialist_completed_on.is_some() {
        return false;
    }
    match item
        .decision
        .as_ref()
        .map(|decision| decision.decision.as_str())
    {
        Some("declined") => false,
        Some("accepted") => true,
        _ => item.status == ACCEPTED_STATUS,
    }
}

fn summarize(
    db: &Db,
    reader_id: &str,
    chart_id: &str,
    deciding: &[&str],
) -> Result<ChartSummary, CommandError> {
    let subject = subject_of(db, chart_id)?;
    let patient = PatientSight::of(db, reader_id, &subject.patient_id)?;
    let sight = ScheduleSight::for_patient(db, &patient)?;
    let sees_schedule = patient.holds(db, Permission::ScheduleView)?;
    let sees_patient = patient.holds(db, Permission::PatientView)?;
    let money = if patient.holds(db, Permission::MoneyViewLedger)? {
        Some(receipts::patient_money(db, &subject.patient_id)?)
    } else {
        None
    };
    let visit = day_book::visit_for_chart(db, reader_id, chart_id, sight.offices())?;
    let visit_withheld = visit.is_none() && sight.withholds_absent();
    let (next_visit, next_visit_withheld) =
        sight.filter(lists::next_visit(db, &subject.patient_id)?);
    let plan = current_plan(db, chart_id, &subject, sees_patient, deciding)?;
    let estimated_insurer_by_item: BTreeMap<String, i64> = plan
        .as_ref()
        .map(|plan| {
            plan.items
                .iter()
                .filter_map(|item| {
                    item.estimate
                        .map(|estimate| (item.plan_item_id.clone(), estimate.insurer_cents))
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(ChartSummary {
        identity: if sees_patient {
            identity_of(db, &subject)?
        } else {
            SummaryIdentity {
                birth_date: None,
                preferred_name: None,
                sex: None,
                language: None,
                interpreter_needed: false,
                provider_of_record: None,
                responsible_party: None,
            }
        },
        visit,
        visit_withheld,
        coverage: if sees_patient {
            current_coverage(db, chart_id, subject.today)?
        } else {
            Vec::new()
        },
        money,
        recall: if sees_schedule {
            lists::chart_recall(db, chart_id)?
        } else {
            None
        },
        next_visit,
        next_visit_withheld,
        perio_exams: recent_perio_exams(db, chart_id)?,
        plan,
        lab_cases: lab_cases(db, chart_id, &subject, &sight)?,
        outgoing_referrals: referrals::chart_outgoing_referrals(
            db,
            chart_id,
            subject.today,
            sees_patient,
        )?,
        predeterminations: if sees_patient {
            predeterminations::chart_predeterminations(
                db,
                chart_id,
                subject.today,
                &estimated_insurer_by_item,
            )?
        } else {
            Vec::new()
        },
        predetermination_requests: if sees_patient {
            predeterminations::chart_predetermination_requests(db, chart_id, subject.today)?
        } else {
            Vec::new()
        },
        conditions: conditions(db, chart_id, &subject.office_id)?,
        missing_forms_count: if sees_patient {
            Some(forms::missing_forms_count(db, &subject.patient_id)?)
        } else {
            None
        },
        perio_maintenance_status: perio::perio_maintenance_status(
            db,
            chart_id,
            subject.today,
            sees_patient,
        )?,
    })
}

pub(crate) fn subject_of(db: &Db, chart_id: &str) -> Result<Subject, CommandError> {
    let (patient_id, person_id, office_id, birth_date): (String, String, String, Option<SqlDate>) =
        db.conn()
            .prepare_cached(
                "SELECT patient.id, person.id, patient.home_office_id, person.birth_date \
                 FROM chart \
                 JOIN patient ON patient.id = chart.patient_id \
                 JOIN person ON person.id = patient.person_id \
                 WHERE chart.id = ?1",
            )?
            .query_row([chart_id], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })
            .optional()?
            .ok_or(ClinicalError::UnknownChart)?;
    Ok(Subject {
        today: local_time::local_today(db, &office_id)?,
        patient_id,
        person_id,
        office_id,
        birth_date: birth_date.map(|date| date.0),
    })
}

fn identity_of(db: &Db, subject: &Subject) -> Result<SummaryIdentity, CommandError> {
    let minor = subject
        .birth_date
        .is_some_and(|birth| registration::is_minor(birth, subject.today));
    let fields = patients::person_fields(db, &subject.patient_id)?;
    Ok(SummaryIdentity {
        birth_date: subject.birth_date,
        preferred_name: fields.preferred_name,
        sex: fields.sex,
        language: fields.language,
        interpreter_needed: fields.interpreter_needed,
        provider_of_record: fields.provider_of_record,
        responsible_party: registration::open_responsible_party(
            db,
            &subject.patient_id,
            &subject.person_id,
            minor,
        )?,
    })
}

fn limit_of(kind: &str, cents: Option<i64>) -> Limit {
    match (kind, cents) {
        ("amount", Some(cents)) => Limit::Amount(cents),
        ("unlimited", _) => Limit::Unlimited,
        _ => Limit::Unknown,
    }
}

fn coverage_in_force(on: &str) -> String {
    format!(
        "coverage.effective_from <= {on} AND (coverage.effective_to IS NULL OR {on} < coverage.effective_to)"
    )
}

pub(crate) fn birth_dates_by_chart(
    db: &Db,
    chart_ids: &[String],
) -> rusqlite::Result<BTreeMap<String, Option<NaiveDate>>> {
    if chart_ids.is_empty() {
        return Ok(BTreeMap::new());
    }
    let ids_json = crate::db::to_json(chart_ids)?;
    let rows = db.query_cached_all(
        "SELECT chart.id, person.birth_date AS day_book_birth \
         FROM chart \
         JOIN patient ON patient.id = chart.patient_id \
         JOIN person ON person.id = patient.person_id \
         WHERE chart.id IN (SELECT value FROM json_each(?1))",
        [ids_json],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<SqlDate>>(1)?.map(|date| date.0),
            ))
        },
    )?;
    Ok(rows.into_iter().collect())
}

pub(crate) fn primary_plan_names(
    db: &Db,
    chart_ids: &[String],
    on: NaiveDate,
) -> rusqlite::Result<BTreeMap<String, String>> {
    if chart_ids.is_empty() {
        return Ok(BTreeMap::new());
    }
    let ids_json = crate::db::to_json(chart_ids)?;
    let rows = db.query_cached_all(
        &format!(
            "SELECT coverage.chart_id, insurance_plan.name AS day_book_plan \
             FROM coverage \
             JOIN insurance_plan ON insurance_plan.id = coverage.insurance_plan_id \
             WHERE coverage.ordinal = ?1 \
               AND {in_force} \
               AND coverage.chart_id IN (SELECT value FROM json_each(?3)) \
             ORDER BY coverage.id",
            in_force = coverage_in_force("?2"),
        ),
        params![CoverageOrdinal::Primary.as_str(), date_text(on), ids_json],
        |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
    )?;
    let mut names = BTreeMap::new();
    for (chart_id, name) in rows {
        names.entry(chart_id).or_insert(name);
    }
    Ok(names)
}

fn current_coverage(
    db: &Db,
    chart_id: &str,
    today: NaiveDate,
) -> Result<Vec<SummaryCoverage>, CommandError> {
    let mut statement = db.conn().prepare_cached(&format!(
        "SELECT insurance_plan.name, carrier.name, coverage.ordinal, \
                insurance_plan.annual_max_kind, insurance_plan.annual_max_cents, \
                insurance_plan.deductible_kind, insurance_plan.deductible_cents, \
                insurance_plan.plan_kind, insurance_plan.monthly_capitation_cents \
         FROM coverage \
         JOIN insurance_plan ON insurance_plan.id = coverage.insurance_plan_id \
         JOIN carrier ON carrier.id = insurance_plan.carrier_id \
         WHERE coverage.chart_id = ?1 \
           AND {in_force} \
         ORDER BY coverage.ordinal, coverage.id",
        in_force = coverage_in_force("?2"),
    ))?;
    let rows = statement
        .query_map(params![chart_id, SqlDate(today)], |row| {
            let ordinal: String = row.get(2)?;
            let annual_max_kind: String = row.get(3)?;
            let deductible_kind: String = row.get(5)?;
            let plan_kind: String = row.get(7)?;
            Ok(SummaryCoverage {
                plan_name: row.get(0)?,
                carrier: row.get(1)?,
                ordinal: CoverageOrdinal::parse(&ordinal).ok_or(rusqlite::Error::InvalidQuery)?,
                plan_kind: PlanKind::parse(&plan_kind).ok_or(rusqlite::Error::InvalidQuery)?,
                monthly_capitation_cents: row.get(8)?,
                annual_max: limit_of(&annual_max_kind, row.get(4)?),
                deductible: limit_of(&deductible_kind, row.get(6)?),
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

fn recent_perio_exams(db: &Db, chart_id: &str) -> Result<Vec<SummaryPerioExam>, ClinicalError> {
    let mut statement = db.conn().prepare_cached(&format!(
        "SELECT exam.id, exam.exam_on, exam.stage, exam.grade FROM perio_exam exam \
         {created} \
         WHERE exam.chart_id = ?1 AND exam.status IN ({counted}) \
         ORDER BY exam.exam_on DESC, created.position DESC \
         LIMIT {PERIO_EXAM_LIMIT}",
        created = chart_events::creating_event_join("created", StreamType::PerioExam, "exam.id"),
        counted = ExamState::sql_list(ExamState::counts),
    ))?;
    let exams = statement
        .query_map([chart_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, SqlDate>(1)?.0,
                row.get::<_, Option<u8>>(2)?,
                row.get::<_, Option<PerioGrade>>(3)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut eligible_cache: BTreeMap<NaiveDate, u32> = BTreeMap::new();
    exams
        .into_iter()
        .map(|(id, exam_on, stage, grade)| {
            let sites_eligible = if let Some(&cached) = eligible_cache.get(&exam_on) {
                cached
            } else {
                let loaded = perio::sites_eligible(db, chart_id, exam_on)?;
                eligible_cache.entry(exam_on).or_insert(loaded);
                loaded
            };
            perio_stats(db, id, exam_on, stage, grade, sites_eligible)
        })
        .collect()
}

pub(crate) fn bleeding_tenths(bleeding_sites: u32, sites_assessed: u32) -> Option<u32> {
    (sites_assessed > 0).then(|| (bleeding_sites * 1000 + sites_assessed / 2) / sites_assessed)
}

fn perio_stats(
    db: &Db,
    id: String,
    exam_on: NaiveDate,
    stage: Option<u8>,
    grade: Option<PerioGrade>,
    sites_eligible: u32,
) -> Result<SummaryPerioExam, ClinicalError> {
    let mut statement = db.conn().prepare_cached(&format!(
        "SELECT tooth, site, depth_mm, bleeding, recession_mm, furcation, plaque, calculus, \
                CASE WHEN {} THEN 1 ELSE 0 END \
         FROM perio_site \
         WHERE perio_exam_id = ?1",
        perio::ASSESSED_SITE
    ))?;
    let mut measured: Vec<(WorstSite, Option<u8>, bool, Option<i16>)> = Vec::new();
    let mut furcations: Vec<(WorstSite, u8)> = Vec::new();
    let mut plaque_sites = 0_u32;
    let mut calculus_sites = 0_u32;
    let rows = statement.query_map([&id], |row| {
        Ok((
            WorstSite {
                tooth: row.get(0)?,
                site: row.get(1)?,
            },
            row.get::<_, Option<u8>>(2)?,
            row.get::<_, bool>(3)?,
            row.get::<_, Option<i16>>(4)?,
            row.get::<_, Option<u8>>(5)?,
            row.get::<_, bool>(6)?,
            row.get::<_, bool>(7)?,
            row.get::<_, i64>(8)? != 0,
        ))
    })?;
    for row in rows {
        let (at, depth, bleeding, recession, furcation, plaque, calculus, assessed) = row?;
        if assessed {
            measured.push((at, depth, bleeding, recession));
        }
        if let Some(grade) = furcation
            && grade > 0
        {
            furcations.push((at, grade));
        }
        if plaque {
            plaque_sites += 1;
        }
        if calculus {
            calculus_sites += 1;
        }
    }
    furcations.sort_by_key(|(at, _)| (at.tooth, site_order(at.site)));
    let sites_assessed = measured.len() as u32;
    let bleeding_sites = measured
        .iter()
        .filter(|(_, _, bleeding, _)| *bleeding)
        .count() as u32;
    let worst = measured
        .iter()
        .filter_map(|(at, depth, _, _)| Some((*at, (*depth)?)))
        .min_by_key(|(at, depth)| (std::cmp::Reverse(*depth), at.tooth, site_order(at.site)));
    let worst_cal = measured
        .iter()
        .filter_map(|(at, depth, _, recession)| {
            let cal = i16::from((*depth)?) + (*recession)?;
            (cal >= 0).then_some((*at, cal))
        })
        .min_by_key(|(at, cal)| (std::cmp::Reverse(*cal), at.tooth, site_order(at.site)));
    let mobility = tooth_mobility(db, &id)?;
    let worst_mobility = mobility.iter().map(|(_, grade)| *grade).max();
    let mobility_teeth = mobility
        .iter()
        .filter(|(_, grade)| Some(*grade) == worst_mobility)
        .map(|(tooth, _)| *tooth)
        .collect();
    let worst_furcation = furcations.iter().map(|(_, grade)| *grade).max();
    let furcation_sites = furcations
        .iter()
        .filter(|(_, grade)| Some(*grade) == worst_furcation)
        .map(|(at, _)| *at)
        .collect();
    let plaque_denom = sites_assessed.max(plaque_sites);
    let calculus_denom = sites_assessed.max(calculus_sites);
    Ok(SummaryPerioExam {
        id,
        exam_on: date_text(exam_on),
        worst_depth_mm: worst.map(|(_, depth)| depth),
        worst_site: worst.map(|(at, _)| at),
        worst_cal_mm: worst_cal.map(|(_, cal)| cal),
        worst_cal_site: worst_cal.map(|(at, _)| at),
        bleeding_pct_tenths: bleeding_tenths(bleeding_sites, sites_assessed),
        bleeding_sites,
        plaque_pct_tenths: bleeding_tenths(plaque_sites, plaque_denom),
        plaque_sites,
        calculus_pct_tenths: bleeding_tenths(calculus_sites, calculus_denom),
        calculus_sites,
        sites_assessed,
        sites_eligible,
        coverage: PerioCoverage::of(sites_assessed, sites_eligible),
        worst_mobility,
        mobility_teeth,
        worst_furcation,
        furcation_sites,
        stage,
        grade,
    })
}

fn tooth_mobility(db: &Db, exam_id: &str) -> rusqlite::Result<Vec<(u8, u8)>> {
    db.conn()
        .prepare_cached(
            "SELECT tooth, mobility FROM perio_tooth \
             WHERE perio_exam_id = ?1 AND mobility IS NOT NULL AND mobility > 0 ORDER BY tooth",
        )?
        .query_map([exam_id], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect()
}

fn site_order(site: PerioSite) -> usize {
    PerioSite::ALL
        .iter()
        .position(|candidate| *candidate == site)
        .unwrap_or(usize::MAX)
}

pub(crate) fn current_plan(
    db: &Db,
    chart_id: &str,
    subject: &Subject,
    sees_patient: bool,
    deciding: &[&str],
) -> Result<Option<SummaryPlan>, CommandError> {
    current_plan_for_provider(db, chart_id, subject, sees_patient, deciding, None)
}

pub(crate) fn current_plan_for_provider(
    db: &Db,
    chart_id: &str,
    subject: &Subject,
    sees_patient: bool,
    deciding: &[&str],
    provider_id: Option<&str>,
) -> Result<Option<SummaryPlan>, CommandError> {
    let Some(version_id) =
        chart_events::plan::latest_current_version_id(db, chart_id, CURRENT_PLAN_VERSION)?
    else {
        return Ok(None);
    };
    let resolved_provider = match provider_id {
        Some(id) => Some(id.to_string()),
        None => coverage::estimate_provider_id(db, chart_id, subject.today)?,
    };
    let effective_provider = resolved_provider
        .as_deref()
        .unwrap_or(fee_catalog::NO_PROVIDER);
    let figures = if sees_patient {
        coverage::plan_version_figures_for(
            db,
            chart_id,
            &version_id,
            &subject.office_id,
            effective_provider,
            subject.today,
            deciding,
        )?
    } else {
        coverage::PlanFigures::none()
    };
    let version_estimates = figures.items;
    let mut items = Vec::new();
    let all_listed = chart_events::plan::version_items(db, &version_id)?;
    let standings: Vec<_> = all_listed.iter().map(|listed| listed.standing()).collect();
    let uncounted = chart_events::plan::uncounted_options(&standings);
    let zone = local_time::building_zone(db, &subject.office_id)?;
    let mut code_cache: BTreeMap<String, String> = BTreeMap::new();
    let mut description_cache: BTreeMap<String, String> = BTreeMap::new();
    let mut fee_cache: BTreeMap<(String, NaiveDate), Option<i64>> = BTreeMap::new();
    let mut shares_cache: BTreeMap<NaiveDate, BTreeMap<String, (Option<PayerAmounts>, Basis)>> =
        BTreeMap::new();
    for listed in all_listed {
        let item_date = local_time::date_in_zone(zone, listed.recorded_at.0);
        let fee_key = (listed.procedure_code_id.clone(), item_date);
        let fee_cents = if let Some(&cached) = fee_cache.get(&fee_key) {
            cached
        } else {
            let loaded = fee_catalog::plan_item_fee_cents_for(
                db,
                chart_id,
                effective_provider,
                &listed.procedure_code_id,
                &subject.office_id,
                subject.today,
                item_date,
            )?;
            fee_cache.entry(fee_key).or_insert(loaded);
            loaded
        };
        let completed_on = chart_events::plan::completion_date(db, &listed.id)?;
        let specialist_completion = referrals::plan_item_specialist_completed(db, &listed.id)?;
        let (estimate, estimate_basis, allowed_cents) = if sees_patient {
            let completion_procedure = chart_events::plan::completion_procedure_id(db, &listed.id)?;
            let eob = match completion_procedure.as_deref() {
                Some(procedure_id) => posted_eob_of(db, procedure_id)?,
                None => None,
            };
            let (amounts, basis, allowed) = match eob {
                Some((amounts, basis)) => (
                    Some(amounts),
                    basis,
                    fee_cents.map(|fee| fee - amounts.writeoff_cents),
                ),
                None if completed_on.is_some() => {
                    let (amounts, basis) = match (completion_procedure.as_deref(), completed_on) {
                        (Some(procedure_id), Some(service_date)) => claimable_figure_cached(
                            db,
                            chart_id,
                            procedure_id,
                            service_date,
                            &mut shares_cache,
                        )?,
                        _ => (None, Basis::Unknown(coverage::UnknownReason::NoFee)),
                    };
                    let allowed = fee_cents
                        .zip(amounts)
                        .map(|(fee, amounts)| fee - amounts.writeoff_cents);
                    (amounts, basis, allowed)
                }
                None => match version_estimates.get(&listed.id) {
                    Some(result) => {
                        let (amounts, basis) = coverage::computed_amounts_and_basis(result);
                        let allowed = result.as_ref().ok().map(coverage::Computed::allowed_cents);
                        (amounts, basis, allowed)
                    }
                    None => (
                        None,
                        Basis::Unknown(coverage::UnknownReason::NoCoverage),
                        None,
                    ),
                },
            };
            (amounts, Some(basis), allowed)
        } else {
            (None, None, None)
        };
        let state = PlanItemState::parse(&listed.status).ok_or(rusqlite::Error::InvalidQuery)?;
        let context = PlanItemContext {
            version_current: true,
            live_procedure_linked: completed_on.is_some() || specialist_completion.is_some(),
        };
        let option_done = chart_events::plan::completed_alongside(db, &listed.id)?;
        items.push(SummaryPlanItem {
            code: cached_code(db, &listed.procedure_code_id, &mut code_cache)?,
            label: cached_description(
                db,
                &listed.procedure_code_id,
                subject.today,
                &mut description_cache,
            )?,
            decision: decision_of(db, &listed.id, zone)?,
            estimate,
            estimate_basis,
            allowed_cents,
            allowed_actions: allowed_actions(state, &context, listed.referred)
                .into_iter()
                .filter(|action| *action != PlanItemAction::Complete)
                .filter(|action| !(option_done && *action == PlanItemAction::Accept))
                .collect(),
            completed_on,
            specialist_completed_on: specialist_completion
                .as_ref()
                .map(|entry| entry.completed_on),
            specialist_completed_by: specialist_completion.map(|entry| entry.recipient_name),
            referred: listed.referred,
            target: target_of(db, &listed.id)?,
            alternative_to: listed.alternative_to,
            longevity_note: listed.longevity_note,
            counted: !uncounted.contains(&listed.id),
            plan_item_id: listed.id,
            phase: listed.phase,
            fee_cents,
            status: listed.status,
        });
    }
    let unaccepted_cents = items
        .iter()
        .filter(|item| {
            item.counted
                && item.status != ACCEPTED_STATUS
                && item.completed_on.is_none()
                && item.specialist_completed_on.is_none()
        })
        .filter_map(|item| item.fee_cents)
        .sum();
    let phases = phase_fees(&items, &chart_events::plan::phase_targets(db, &version_id)?);
    let fee_cents = phases.iter().map(|phase| phase.fee_cents).sum();
    Ok(Some(SummaryPlan {
        version_id,
        items,
        fee_cents,
        phases,
        max_note: figures.max_note,
        unaccepted_cents,
    }))
}

fn phase_fees(items: &[SummaryPlanItem], targets: &[(i64, SqlDate)]) -> Vec<SummaryPlanPhase> {
    let mut phases: Vec<i64> = items.iter().map(|item| item.phase).collect();
    phases.sort_unstable();
    phases.dedup();
    phases
        .into_iter()
        .map(|phase| {
            let in_phase: Vec<&SummaryPlanItem> = items
                .iter()
                .filter(|item| item.phase == phase && item.counted)
                .collect();
            let priced: Vec<&SummaryPlanItem> = in_phase
                .iter()
                .copied()
                .filter(|item| item.fee_cents.is_some())
                .collect();
            let amounts: Option<Vec<PayerAmounts>> = if priced.is_empty() {
                in_phase.iter().map(|item| item.estimate).collect()
            } else {
                priced.iter().map(|item| item.estimate).collect()
            };
            let sum = |part: fn(&PayerAmounts) -> i64| {
                amounts.as_ref().map(|all| all.iter().map(part).sum())
            };
            SummaryPlanPhase {
                phase,
                fee_cents: in_phase
                    .iter()
                    .map(|item| item.fee_cents.unwrap_or(0))
                    .sum(),
                target_on: targets
                    .iter()
                    .find(|(targeted, _)| *targeted == phase)
                    .map(|(_, target_on)| target_on.0),
                writeoff_cents: sum(|amounts| amounts.writeoff_cents),
                insurer_cents: sum(|amounts| amounts.insurer_cents),
                patient_cents: sum(|amounts| amounts.patient_cents),
            }
        })
        .collect()
}

fn posted_eob_of(
    db: &Db,
    procedure_id: &str,
) -> Result<Option<(PayerAmounts, Basis)>, CommandError> {
    let found = db
        .conn()
        .prepare_cached(&format!(
            "SELECT line.write_off_cents, line.paid_cents, line.patient_cents, carrier.name, \
                    claim.id, line.open_cents, claim.status \
             FROM claim_line line \
             JOIN claim ON claim.id = line.claim_id \
             JOIN carrier ON carrier.id = claim.carrier_id \
             {created} \
             WHERE line.procedure_id = ?1 AND line.payer_allowed_cents IS NOT NULL \
             ORDER BY created.position DESC LIMIT 1",
            created = chart_events::creating_event_join("created", StreamType::Claim, "claim.id"),
        ))?
        .query_row([procedure_id], |row| {
            Ok((
                PayerAmounts {
                    writeoff_cents: row.get(0)?,
                    insurer_cents: row.get(1)?,
                    patient_cents: row.get(2)?,
                },
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, i64>(5)?,
                row.get::<_, String>(6)?,
            ))
        })
        .optional()?;
    let Some((amounts, carrier, claim_id, open_cents, status)) = found else {
        return Ok(None);
    };
    let second_payer_open = claims::later_payer_open(db, &claim_id)?;
    Ok(Some((
        amounts,
        Basis::FromEob {
            carrier,
            second_payer_open,
            line_open: open_cents > 0 && status != claims::ClaimState::Closed.as_str(),
        },
    )))
}

fn claimable_figure_cached(
    db: &Db,
    chart_id: &str,
    procedure_id: &str,
    service_date: NaiveDate,
    shares_cache: &mut BTreeMap<NaiveDate, BTreeMap<String, (Option<PayerAmounts>, Basis)>>,
) -> Result<(Option<PayerAmounts>, Basis), CommandError> {
    if let Some(frozen) = claims::active_line_figure(db, procedure_id)? {
        return Ok(frozen);
    }
    if !shares_cache.contains_key(&service_date) {
        let by_proc: BTreeMap<String, (Option<PayerAmounts>, Basis)> =
            claims::claimable_shares_on(db, chart_id, service_date)?
                .into_iter()
                .map(|(claimable, computed)| {
                    (
                        claimable.procedure.procedure_id,
                        match computed {
                            Err(coverage::UnknownReason::NoCoverage) => (
                                Some(PayerAmounts {
                                    writeoff_cents: 0,
                                    insurer_cents: 0,
                                    patient_cents: claimable.procedure.fee_cents,
                                }),
                                Basis::SelfPay,
                            ),
                            other => coverage::computed_amounts_and_basis(&other),
                        },
                    )
                })
                .collect();
        shares_cache.entry(service_date).or_insert(by_proc);
    }
    Ok(shares_cache
        .get(&service_date)
        .and_then(|by_proc| by_proc.get(procedure_id))
        .cloned()
        .unwrap_or((None, Basis::Unknown(coverage::UnknownReason::NoFee))))
}

pub(crate) fn completed_procedure_figure(
    db: &Db,
    chart_id: &str,
    procedure_id: &str,
) -> Result<(Option<PayerAmounts>, Basis), CommandError> {
    if let Some((amounts, basis)) = posted_eob_of(db, procedure_id)? {
        return Ok((Some(amounts), basis));
    }
    let service_date: Option<SqlDate> = db
        .conn()
        .prepare_cached("SELECT service_date FROM procedure WHERE id = ?1")?
        .query_row([procedure_id], |row| row.get(0))
        .optional()?;
    match service_date {
        Some(date) => claimable_figure(db, chart_id, procedure_id, date.0),
        None => Ok((None, Basis::Unknown(coverage::UnknownReason::NoFee))),
    }
}

fn claimable_figure(
    db: &Db,
    chart_id: &str,
    procedure_id: &str,
    service_date: NaiveDate,
) -> Result<(Option<PayerAmounts>, Basis), CommandError> {
    if let Some(frozen) = claims::active_line_figure(db, procedure_id)? {
        return Ok(frozen);
    }
    let shares = claims::claimable_shares_on(db, chart_id, service_date)?;
    Ok(shares
        .into_iter()
        .find(|(claimable, _)| claimable.procedure.procedure_id == procedure_id)
        .map_or(
            (None, Basis::Unknown(coverage::UnknownReason::NoFee)),
            |(claimable, computed)| match computed {
                Err(coverage::UnknownReason::NoCoverage) => (
                    Some(PayerAmounts {
                        writeoff_cents: 0,
                        insurer_cents: 0,
                        patient_cents: claimable.procedure.fee_cents,
                    }),
                    Basis::SelfPay,
                ),
                other => coverage::computed_amounts_and_basis(&other),
            },
        ))
}

fn decision_of(
    db: &Db,
    plan_item_id: &str,
    zone: Tz,
) -> Result<Option<SummaryDecision>, CommandError> {
    let Some(latest) = chart_events::plan::latest_decision(db, plan_item_id)? else {
        return Ok(None);
    };
    Ok(Some(SummaryDecision {
        decision: latest.decision,
        reason: latest.reason,
        follow_up_on: latest.follow_up_on.map(|date| date.0),
        decided_on: local_time::date_in_zone(zone, latest.decided_at.0),
    }))
}

fn cached_code(
    db: &Db,
    procedure_code_id: &str,
    cache: &mut BTreeMap<String, String>,
) -> rusqlite::Result<String> {
    if let Some(cached) = cache.get(procedure_code_id) {
        return Ok(cached.clone());
    }
    let loaded = code_of(db, procedure_code_id)?;
    Ok(cache
        .entry(procedure_code_id.to_string())
        .or_insert(loaded)
        .clone())
}

fn cached_description(
    db: &Db,
    procedure_code_id: &str,
    on: NaiveDate,
    cache: &mut BTreeMap<String, String>,
) -> rusqlite::Result<String> {
    if let Some(cached) = cache.get(procedure_code_id) {
        return Ok(cached.clone());
    }
    let loaded = procedure_codes::description_on(db, procedure_code_id, on)?;
    Ok(cache
        .entry(procedure_code_id.to_string())
        .or_insert(loaded)
        .clone())
}

fn code_of(db: &Db, procedure_code_id: &str) -> rusqlite::Result<String> {
    let mut statement = db
        .conn()
        .prepare_cached("SELECT code FROM procedurecode WHERE id = ?1")?;
    statement.query_row([procedure_code_id], |row| row.get(0))
}

fn target_of(db: &Db, plan_item_id: &str) -> rusqlite::Result<Option<String>> {
    Ok(chart_events::plan::item_targets(db, plan_item_id)?
        .into_iter()
        .next()
        .map(|target| target.tooth.or(target.region).unwrap_or_default()))
}

fn lab_cases(
    db: &Db,
    chart_id: &str,
    subject: &Subject,
    sight: &ScheduleSight,
) -> Result<Vec<SummaryLabCase>, CommandError> {
    let ids: Vec<String> = db
        .conn()
        .prepare_cached("SELECT id FROM lab_case WHERE chart_id = ?1 ORDER BY due_on, id")?
        .query_map([chart_id], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let upcoming_visits = lists::upcoming_chart_visits(db, chart_id)?;
    let zone = local_time::building_zone(db, &subject.office_id)?;
    ids.iter()
        .map(|id| summary_lab_case(db, id, subject, sight, zone, &upcoming_visits))
        .collect()
}

fn summary_lab_case(
    db: &Db,
    lab_case_id: &str,
    subject: &Subject,
    sight: &ScheduleSight,
    zone: Tz,
    upcoming_visits: &[lists::NextVisit],
) -> Result<SummaryLabCase, CommandError> {
    let case = crate::lab_cases::load_lab_case(db, lab_case_id)?
        .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    let state = crate::lab_cases::read_state(&case)?;
    let (lab_name, provider_name): (String, String) = db
        .conn()
        .prepare_cached(
            "SELECT lab.name, provider.name FROM lab, provider WHERE lab.id = ?1 AND provider.id = ?2",
        )?
        .query_row(params![case.lab_id, case.provider_id], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?;
    let (visit_date, visit_date_withheld) =
        delivery_visit(db, case.appointment_id.as_deref(), sight)?;
    let seat_visits = upcoming_visits
        .iter()
        .filter(|visit| {
            sight.offices().contains(&visit.office_id)
                && case.try_in_appointment_id.as_deref() != Some(visit.appointment_id.as_str())
        })
        .cloned()
        .collect();
    let items = case
        .plan_item_ids
        .iter()
        .map(|plan_item_id| {
            Ok(SummaryLabCaseItem {
                plan_item_id: plan_item_id.clone(),
                item_text: item_text(db, plan_item_id, subject.today)?,
            })
        })
        .collect::<rusqlite::Result<_>>()?;
    let fee_cents = lab_case_fee_cents(db, &case.chart_id, subject, zone, &case.plan_item_ids)?;
    let margin_cents = fee_cents
        .zip(case.invoice_cents)
        .map(|(fee, cost)| fee - cost);
    Ok(SummaryLabCase {
        overdue: crate::lab_cases::is_overdue(&case.stage, case.due_on, subject.today),
        allowed_actions: crate::lab_cases::allowed_actions(state),
        id: case.id,
        items,
        lab_id: case.lab_id,
        lab_name,
        provider_name,
        material: case.material,
        shade: case.shade,
        impression_on: case.impression_on,
        impression_method: case.impression_method,
        stage: case.stage,
        due_on: case.due_on,
        sent_on: case.sent_on,
        at_lab_on: case.at_lab_on,
        shipped_on: case.shipped_on,
        received_on: case.received_on,
        cost_cents: case.invoice_cents,
        invoice_number: case.invoice_number,
        invoiced_on: case.invoiced_on,
        fee_cents,
        margin_cents,
        visit_date,
        visit_date_withheld,
        seat_visits,
    })
}

fn lab_case_fee_cents(
    db: &Db,
    chart_id: &str,
    subject: &Subject,
    zone: Tz,
    plan_item_ids: &[String],
) -> Result<Option<i64>, CommandError> {
    if plan_item_ids.is_empty() {
        return Ok(None);
    }
    let mut total = 0_i64;
    for plan_item_id in plan_item_ids {
        let code_id = chart_events::plan::item_procedure_code_id(db, plan_item_id)?
            .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        let recorded_at = chart_events::plan::item_recorded_at(db, plan_item_id)?;
        let item_date = local_time::date_in_zone(zone, recorded_at.0);
        let Some(item_fee) = fee_catalog::plan_item_fee_cents(
            db,
            chart_id,
            &code_id,
            &subject.office_id,
            subject.today,
            item_date,
        )?
        else {
            return Ok(None);
        };
        total += item_fee;
    }
    Ok(Some(total))
}

fn delivery_visit(
    db: &Db,
    appointment_id: Option<&str>,
    sight: &ScheduleSight,
) -> rusqlite::Result<(Option<NaiveDate>, bool)> {
    let visit: Option<(String, String)> = match appointment_id {
        Some(appointment_id) => db
            .conn()
            .prepare_cached(
                "SELECT starts_local, office_id FROM appointment WHERE id = ?1 AND status <> ?2",
            )?
            .query_row(
                params![appointment_id, AppointmentStatus::Cancelled.as_str()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?,
        None => None,
    };
    let Some((starts_local, office_id)) = visit else {
        return Ok((None, sight.withholds_absent()));
    };
    let date = starts_local
        .get(..10)
        .and_then(crate::dates::parse_date)
        .ok_or(rusqlite::Error::InvalidQuery)?;
    Ok(sight.filter_at(&office_id, date))
}

pub(crate) fn item_text(db: &Db, plan_item_id: &str, today: NaiveDate) -> rusqlite::Result<String> {
    let procedure_code_id = chart_events::plan::item_procedure_code_id(db, plan_item_id)?
        .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    let procedure_code_id = procedure_code_id.as_str();
    let target = chart_events::plan::item_targets(db, plan_item_id)?
        .into_iter()
        .next()
        .and_then(|target| {
            target
                .tooth
                .map(|tooth| format!("#{tooth}"))
                .or(target.region)
        });
    let code = code_of(db, procedure_code_id)?;
    let description = procedure_codes::description_on(db, procedure_code_id, today)?;
    Ok(match target {
        Some(target) => format!("{target} {code} {description}"),
        None => format!("{code} {description}"),
    })
}

fn conditions(
    db: &Db,
    chart_id: &str,
    office_id: &str,
) -> Result<Vec<SummaryCondition>, CommandError> {
    let mut statement = db.conn().prepare_cached(&format!(
        "SELECT problem.name, created.recorded_at FROM problem \
         {created} \
         WHERE problem.chart_id = ?1 AND problem.status = ?2 \
         ORDER BY created.position",
        created = chart_events::creating_event_join("created", StreamType::Problem, "problem.id"),
    ))?;
    let rows = statement
        .query_map(params![chart_id, ACTIVE_STATUS], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, SqlInstant>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let zone = local_time::building_zone(db, office_id)?;
    Ok(rows
        .into_iter()
        .map(|(name, recorded_at)| SummaryCondition {
            name,
            recorded_on: local_time::date_in_zone(zone, recorded_at.0),
        })
        .collect())
}
