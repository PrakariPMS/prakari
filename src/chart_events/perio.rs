use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{OptionalExtension, named_params, params};

use crate::chart_events::{
    EventAuthorship, StoredEvent, StreamType, authorship, authorship_of_stream, read_stream,
};
use crate::db::Db;
use crate::perio::{
    self, CarriedSite, PerioExamProjection, PerioExamSnapshot, PerioExamVersions, PerioGrade,
    PerioRevisionRecord, PerioSite, PerioSiteReading, PerioSurface, PerioToothReading, WrittenSite,
    exam_lifecycle::{self, ExamContext, ExamEvent, ExamState},
    readings_lifecycle::{self, ReadingsEvent, ReadingsState},
};

const SITE_SEPARATOR: char = ',';

type Readings = BTreeMap<(u8, PerioSite), PerioSiteReading>;

struct StoredEntry {
    first: u8,
    last: u8,
    sites: Vec<PerioSite>,
    depth_mm: Option<u8>,
    under_threshold: bool,
    bleeding: Option<bool>,
    suppuration: Option<bool>,
    recession_mm: Option<i8>,
    mobility: Option<u8>,
    furcation: Option<u8>,
    mgj_mm: Option<u8>,
    mucogingival_defect: Option<bool>,
    plaque: Option<bool>,
    calculus: Option<bool>,
}

impl StoredEntry {
    fn sets_site_parts(&self) -> bool {
        self.depth_mm.is_some()
            || self.under_threshold
            || self.bleeding.is_some()
            || self.suppuration.is_some()
            || self.recession_mm.is_some()
            || self.furcation.is_some()
            || self.mgj_mm.is_some()
            || self.mucogingival_defect.is_some()
            || self.plaque.is_some()
            || self.calculus.is_some()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct StoredReadings {
    command_id: String,
    state: ReadingsState,
    last_event_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct StoredExam {
    exam: PerioExamProjection,
    revision_stands: bool,
    readings: BTreeMap<String, StoredReadings>,
}

pub(crate) fn replay(db: &Db, exam_id: &str) -> rusqlite::Result<Option<PerioExamProjection>> {
    Ok(fold(
        db,
        exam_id,
        &read_stream(db, StreamType::PerioExam, exam_id)?,
    )?
    .map(|stored| stored.exam))
}

pub(crate) fn exam_revision(db: &Db, exam_id: &str) -> rusqlite::Result<i64> {
    db.conn().query_row(
        "SELECT COUNT(*) FROM chart_event WHERE stream_type = ?1 AND stream_id = ?2",
        params![StreamType::PerioExam.as_str(), exam_id],
        |row| row.get(0),
    )
}

pub(crate) type TouchedTargets = (BTreeSet<(u8, PerioSite)>, BTreeSet<u8>);

pub(crate) fn touched_after_revision(
    db: &Db,
    exam_id: &str,
    expected_revision: i64,
) -> rusqlite::Result<TouchedTargets> {
    let mut statement = db.conn().prepare(
        "SELECT type, payload FROM chart_event \
         WHERE stream_type = ?1 AND stream_id = ?2 AND stream_seq > ?3 \
         ORDER BY stream_seq",
    )?;
    let events = statement
        .query_map(
            params![StreamType::PerioExam.as_str(), exam_id, expected_revision],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut sites: BTreeSet<(u8, PerioSite)> = BTreeSet::new();
    let mut teeth: BTreeSet<u8> = BTreeSet::new();
    for (event_type, payload) in events {
        let entry_payload = if event_type == ExamEvent::UndoReadings.as_str() {
            let undone_id: Option<String> = db
                .conn()
                .query_row(
                    "SELECT json_extract(?1, '$.undone_event_id')",
                    [&payload],
                    |row| row.get(0),
                )
                .optional()?
                .flatten();
            match undone_id {
                Some(id) => db
                    .conn()
                    .query_row(
                        "SELECT payload FROM chart_event WHERE id = ?1",
                        [id],
                        |row| row.get::<_, String>(0),
                    )
                    .optional()?,
                None => None,
            }
        } else if matches!(
            event_type.as_str(),
            ExamEvent::RECORDED | ExamEvent::READINGS_ADDED | ExamEvent::REVISED
        ) {
            Some(payload)
        } else {
            None
        };
        let Some(entry_payload) = entry_payload else {
            continue;
        };
        for entry in stored_entries(db, &entry_payload)? {
            if entry.sets_site_parts() {
                let places = (entry.first..=entry.last)
                    .flat_map(|tooth| entry.sites.iter().map(move |site| (tooth, *site)));
                sites.extend(places);
            }
            if entry.mobility.is_some() {
                teeth.extend(entry.first..=entry.last);
            }
        }
    }
    Ok((sites, teeth))
}

fn snapshot_of(exam: &PerioExamProjection) -> PerioExamSnapshot {
    PerioExamSnapshot {
        status: exam.status.clone(),
        recorded_at: exam.recorded_at.clone(),
        finished_at: exam.finished_at.clone(),
        stage: exam.stage,
        grade: exam.grade,
        bone_loss_pct: exam.bone_loss_pct,
        sites: exam.sites.clone(),
        teeth: exam.teeth.clone(),
    }
}

fn user_name_of(db: &Db, user_id: &str) -> rusqlite::Result<String> {
    let found: Option<String> = db
        .conn()
        .query_row("SELECT name FROM user WHERE id = ?1", [user_id], |row| {
            row.get(0)
        })
        .optional()?;
    Ok(found.unwrap_or_else(|| user_id.to_string()))
}

fn event_reason(db: &Db, payload: &str) -> rusqlite::Result<String> {
    let reason: Option<String> =
        db.conn()
            .query_row("SELECT json_extract(?1, '$.reason')", [payload], |row| {
                row.get(0)
            })?;
    Ok(reason.unwrap_or_default())
}

pub(crate) fn replay_versions(
    db: &Db,
    exam_id: &str,
) -> rusqlite::Result<Option<PerioExamVersions>> {
    let events = read_stream(db, StreamType::PerioExam, exam_id)?;
    if events.is_empty() {
        return Ok(None);
    }
    let mut state: Option<StoredExam> = None;
    let mut original_finalized: Option<PerioExamSnapshot> = None;
    let mut revisions: Vec<PerioRevisionRecord> = Vec::new();
    for event in &events {
        let prior_sites = state
            .as_ref()
            .map(|stored| stored.exam.sites.clone())
            .unwrap_or_default();
        let prior_teeth = state
            .as_ref()
            .map(|stored| stored.exam.teeth.clone())
            .unwrap_or_default();
        state = apply(db, exam_id, state, event)?;
        let Some(current) = state.as_ref() else {
            continue;
        };
        if event.event_type == ExamEvent::Finish.as_str() && original_finalized.is_none() {
            original_finalized = Some(snapshot_of(&current.exam));
        }
        if event.event_type == ExamEvent::Revise.as_str() {
            let changes = perio::diff_revision_changes(
                &prior_sites,
                &current.exam.sites,
                &prior_teeth,
                &current.exam.teeth,
            );
            revisions.push(PerioRevisionRecord {
                event_id: event.id.clone(),
                recorded_at: event.recorded_at.clone(),
                actor_user_id: event.user_id.clone(),
                actor_name: user_name_of(db, &event.user_id)?,
                reason: event_reason(db, &event.payload)?,
                changes,
            });
        }
    }
    let Some(final_state) = state else {
        return Ok(None);
    };
    Ok(Some(PerioExamVersions {
        exam_id: final_state.exam.id.clone(),
        chart_id: final_state.exam.chart_id.clone(),
        exam_on: final_state.exam.exam_on.clone(),
        revision: events.len() as i64,
        original_finalized,
        current: snapshot_of(&final_state.exam),
        revisions,
    }))
}

pub(crate) fn authorship_of_sites(
    db: &Db,
    exam_id: &str,
    places: &[(u8, PerioSite)],
    teeth: &[u8],
) -> rusqlite::Result<Vec<Option<EventAuthorship>>> {
    if authorship_of_stream(db, StreamType::PerioExam.as_str(), exam_id)?.is_none() {
        return Ok(vec![None]);
    }
    let mut setting_event = db.conn().prepare_cached(
        "SELECT author_event_id FROM perio_site \
         WHERE perio_exam_id = ?1 AND tooth = ?2 AND site = ?3",
    )?;
    let mut authorships = Vec::new();
    for (tooth, site) in places {
        let event_id: Option<String> = setting_event
            .query_row(params![exam_id, tooth, site.as_str()], |row| row.get(0))
            .optional()?;
        if let Some(event_id) = event_id {
            authorships.push(authorship(db, "event.id = ?2", &[&event_id])?);
        }
    }
    let mut setting_tooth_event = db.conn().prepare_cached(
        "SELECT author_event_id FROM perio_tooth WHERE perio_exam_id = ?1 AND tooth = ?2",
    )?;
    for tooth in teeth {
        let event_id: Option<String> = setting_tooth_event
            .query_row(params![exam_id, tooth], |row| row.get(0))
            .optional()?;
        if let Some(event_id) = event_id {
            authorships.push(authorship(db, "event.id = ?2", &[&event_id])?);
        }
    }
    Ok(authorships)
}

pub(crate) fn command_of_event(db: &Db, event_id: &str) -> rusqlite::Result<String> {
    db.conn().query_row(
        "SELECT command_id FROM chart_event WHERE id = ?1",
        [event_id],
        |row| row.get(0),
    )
}

pub(crate) fn recorders(db: &Db, exam_id: &str) -> rusqlite::Result<Vec<String>> {
    let mut statement = db.conn().prepare(
        "SELECT user.name FROM chart_event event \
         JOIN user ON user.id = event.user_id \
         WHERE event.id IN (SELECT author_event_id FROM perio_site WHERE perio_exam_id = ?1 \
                            UNION SELECT author_event_id FROM perio_tooth WHERE perio_exam_id = ?1) \
         ORDER BY event.position",
    )?;
    let names = statement
        .query_map([exam_id], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut distinct = Vec::new();
    for name in names {
        if !distinct.contains(&name) {
            distinct.push(name);
        }
    }
    Ok(distinct)
}

pub(crate) fn sites_written_by(db: &Db, command_id: &str) -> rusqlite::Result<Vec<WrittenSite>> {
    let mut statement = db.conn().prepare(
        "SELECT payload FROM chart_event \
         WHERE command_id = ?1 AND stream_type = ?2 AND type IN (?3, ?4) \
         ORDER BY position",
    )?;
    let payloads = statement
        .query_map(
            params![
                command_id,
                StreamType::PerioExam.as_str(),
                ExamEvent::Record.as_str(),
                ExamEvent::AddReadings.as_str()
            ],
            |row| row.get::<_, String>(0),
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut written: BTreeMap<(u8, PerioSite), WrittenSite> = BTreeMap::new();
    for payload in payloads {
        for entry in stored_entries(db, &payload)?
            .into_iter()
            .filter(StoredEntry::sets_site_parts)
        {
            for tooth in entry.first..=entry.last {
                for site in &entry.sites {
                    let row = written.entry((tooth, *site)).or_insert(WrittenSite {
                        tooth,
                        site: *site,
                        depth_mm: None,
                        under_threshold: false,
                        bleeding: None,
                        suppuration: None,
                        recession_mm: None,
                        mgj_mm: None,
                        mucogingival_defect: None,
                        plaque: None,
                        calculus: None,
                    });
                    if entry.depth_mm.is_some() {
                        row.depth_mm = entry.depth_mm;
                        row.under_threshold = false;
                    }
                    if entry.under_threshold {
                        row.depth_mm = None;
                        row.under_threshold = true;
                    }
                    row.bleeding = entry.bleeding.or(row.bleeding);
                    row.suppuration = entry.suppuration.or(row.suppuration);
                    row.recession_mm = entry.recession_mm.or(row.recession_mm);
                    row.mgj_mm = entry.mgj_mm.or(row.mgj_mm);
                    row.mucogingival_defect = entry.mucogingival_defect.or(row.mucogingival_defect);
                    row.plaque = entry.plaque.or(row.plaque);
                    row.calculus = entry.calculus.or(row.calculus);
                }
            }
        }
    }
    Ok(written.into_values().collect())
}

pub(crate) fn event_types(db: &Db, exam_id: &str) -> rusqlite::Result<Vec<String>> {
    let mut statement = db.conn().prepare(
        "SELECT type FROM chart_event WHERE stream_type = ?1 AND stream_id = ?2 ORDER BY stream_seq",
    )?;
    statement
        .query_map(params![StreamType::PerioExam.as_str(), exam_id], |row| {
            row.get(0)
        })?
        .collect()
}

pub(crate) fn exam_ids_created_by(db: &Db, command_id: &str) -> rusqlite::Result<Vec<String>> {
    let mut statement = db.conn().prepare(
        "SELECT created.stream_id FROM chart_event created \
         WHERE created.command_id = ?1 AND created.stream_seq = 1 \
           AND created.stream_type = ?2 \
         ORDER BY created.stream_id",
    )?;
    statement
        .query_map(params![command_id, StreamType::PerioExam.as_str()], |row| {
            row.get(0)
        })?
        .collect()
}

pub(super) fn project(db: &Db, exam_id: &str, event: &StoredEvent) -> rusqlite::Result<()> {
    let current = load_stored(db, exam_id)?;
    let creates_exam = current.is_none();
    let earlier_sites = current
        .as_ref()
        .map(|stored| stored.exam.sites.clone())
        .unwrap_or_default();
    let earlier_teeth = current
        .as_ref()
        .map(|stored| stored.exam.teeth.clone())
        .unwrap_or_default();
    let earlier_readings = current
        .as_ref()
        .map(|stored| stored.readings.clone())
        .unwrap_or_default();
    let Some(next) = apply(db, exam_id, current, event)? else {
        return Ok(());
    };
    write_exam(db, &next)?;
    write_sites(db, exam_id, &earlier_sites, &next.exam.sites)?;
    write_teeth(db, exam_id, &earlier_teeth, &next.exam.teeth)?;
    if creates_exam {
        write_carried(db, exam_id, &next.exam.carried)?;
    }
    write_readings(db, exam_id, &earlier_readings, &next.readings)
}

fn write_carried(db: &Db, exam_id: &str, carried: &[CarriedSite]) -> rusqlite::Result<()> {
    let mut inserted = db.conn().prepare_cached(
        "INSERT INTO perio_carried_site \
           (perio_exam_id, tooth, site, depth_mm, under_threshold, bleeding, recession_mm) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )?;
    for site in carried {
        inserted.execute(params![
            exam_id,
            site.tooth,
            site.site.as_str(),
            site.depth_mm,
            site.under_threshold,
            site.bleeding,
            site.recession_mm,
        ])?;
    }
    Ok(())
}

fn load_stored(db: &Db, exam_id: &str) -> rusqlite::Result<Option<StoredExam>> {
    let Some(exam) = perio::load_exam(db, exam_id)? else {
        return Ok(None);
    };
    Ok(Some(StoredExam {
        exam,
        revision_stands: revision_stands(db, exam_id)?,
        readings: readings_of_exam(db, exam_id)?,
    }))
}

fn revision_stands(db: &Db, exam_id: &str) -> rusqlite::Result<bool> {
    db.conn().query_row(
        "SELECT revision_stands FROM perio_exam WHERE id = ?1",
        [exam_id],
        |row| row.get(0),
    )
}

fn readings_of_exam(db: &Db, exam_id: &str) -> rusqlite::Result<BTreeMap<String, StoredReadings>> {
    let mut statement = db.conn().prepare(
        "SELECT event_id, command_id, status, last_event_id FROM perio_readings \
         WHERE perio_exam_id = ?1",
    )?;
    let rows = statement.query_map([exam_id], |row| {
        let event_id: String = row.get(0)?;
        let status: String = row.get(2)?;
        Ok((
            event_id,
            StoredReadings {
                command_id: row.get(1)?,
                state: stored_readings_state(&status)?,
                last_event_id: row.get(3)?,
            },
        ))
    })?;
    rows.collect()
}

fn fold<'a>(
    db: &Db,
    exam_id: &str,
    events: impl IntoIterator<Item = &'a StoredEvent>,
) -> rusqlite::Result<Option<StoredExam>> {
    events.into_iter().try_fold(None, |projection, event| {
        apply(db, exam_id, projection, event)
    })
}

fn apply(
    db: &Db,
    exam_id: &str,
    previous: Option<StoredExam>,
    event: &StoredEvent,
) -> rusqlite::Result<Option<StoredExam>> {
    let state = match &previous {
        None => ExamState::Absent,
        Some(stored) => stored_exam_state(&stored.exam.status)?,
    };
    let action = stream_action(db, event)?;
    let ctx = previous.as_ref().map(context_of).unwrap_or(ExamContext {
        readings_still_stand: false,
        revision_stands: false,
    });
    let next_state = exam_lifecycle::transition(state, action, ctx)
        .map_err(|refusal| refused(&format!("{refusal:?}")))?;
    let status = stored_status(next_state)?;
    match action {
        ExamEvent::Record => recorded_exam(db, exam_id, event),
        ExamEvent::CarryForward => carried_exam(db, exam_id, event),
        ExamEvent::AddReadings => {
            let mut stored = previous.ok_or_else(|| refused("readings on an absent exam"))?;
            let batch = readings_lifecycle::transition(ReadingsState::Absent, ReadingsEvent::Add)
                .map_err(|refusal| refused(&format!("{refusal:?}")))?;
            stored.readings.insert(
                event.id.clone(),
                StoredReadings {
                    command_id: event.command_id.clone(),
                    state: batch,
                    last_event_id: event.id.clone(),
                },
            );
            stored.exam.sites = with_entries(db, stored.exam.sites, event)?;
            stored.exam.teeth = with_teeth(db, stored.exam.teeth, event)?;
            stored.exam.last_event_id = event.id.clone();
            stored.exam.revision = event.stream_seq;
            stored.exam.status = status.to_string();
            Ok(Some(stored))
        }
        ExamEvent::Revise => {
            let mut stored = previous.ok_or_else(|| refused("revision on an absent exam"))?;
            stored.revision_stands = true;
            stored.exam.sites = with_entries(db, stored.exam.sites, event)?;
            stored.exam.teeth = with_teeth(db, stored.exam.teeth, event)?;
            stored.exam.last_event_id = event.id.clone();
            stored.exam.revision = event.stream_seq;
            stored.exam.status = status.to_string();
            Ok(Some(stored))
        }
        ExamEvent::Stage => {
            let mut stored = previous.ok_or_else(|| refused("staging on an absent exam"))?;
            let (stage, grade) = staged_values(db, event)?;
            stored.revision_stands = true;
            stored.exam.stage = Some(stage);
            stored.exam.grade = Some(grade);
            stored.exam.last_event_id = event.id.clone();
            stored.exam.revision = event.stream_seq;
            stored.exam.status = status.to_string();
            Ok(Some(stored))
        }
        ExamEvent::RecordBoneLoss => {
            let mut stored = previous.ok_or_else(|| refused("bone loss on an absent exam"))?;
            stored.exam.bone_loss_pct = Some(bone_loss_value(db, event)?);
            stored.exam.last_event_id = event.id.clone();
            stored.exam.revision = event.stream_seq;
            stored.exam.status = status.to_string();
            Ok(Some(stored))
        }
        ExamEvent::RecordSurfaceRecession => {
            let mut stored =
                previous.ok_or_else(|| refused("surface recession on an absent exam"))?;
            stored.exam.teeth = with_surface_recession(db, stored.exam.teeth, event)?;
            stored.exam.last_event_id = event.id.clone();
            stored.exam.revision = event.stream_seq;
            stored.exam.status = status.to_string();
            Ok(Some(stored))
        }
        ExamEvent::Finish => {
            let mut stored = previous.ok_or_else(|| refused("finish on an absent exam"))?;
            stored.exam.finished_at = Some(event.recorded_at.clone());
            stored.exam.last_event_id = event.id.clone();
            stored.exam.revision = event.stream_seq;
            stored.exam.status = status.to_string();
            Ok(Some(stored))
        }
        ExamEvent::UndoReadings => undo_readings(db, exam_id, previous, event, status),
        ExamEvent::EnterInError | ExamEvent::UndoRecording => {
            let mut stored = previous.ok_or_else(|| refused("error mark on an absent exam"))?;
            stored.exam.status = status.to_string();
            stored.exam.last_event_id = event.id.clone();
            stored.exam.revision = event.stream_seq;
            Ok(Some(stored))
        }
    }
}

fn stream_action(db: &Db, event: &StoredEvent) -> rusqlite::Result<ExamEvent> {
    let action = ExamEvent::parse_stream(&event.event_type)
        .ok_or_else(|| refused(&format!("unknown perio event {}", event.event_type)))?;
    if action == ExamEvent::EnterInError && carries_undone_command(db, event)? {
        Ok(ExamEvent::UndoRecording)
    } else {
        Ok(action)
    }
}

fn carries_undone_command(db: &Db, event: &StoredEvent) -> rusqlite::Result<bool> {
    db.conn().query_row(
        "SELECT json_extract(?1, '$.undone_command_id') IS NOT NULL",
        [&event.payload],
        |row| row.get(0),
    )
}

fn context_of(stored: &StoredExam) -> ExamContext {
    ExamContext {
        readings_still_stand: stored
            .readings
            .values()
            .any(|batch| batch.state == ReadingsState::Added),
        revision_stands: stored.revision_stands,
    }
}

fn undo_readings(
    db: &Db,
    exam_id: &str,
    previous: Option<StoredExam>,
    event: &StoredEvent,
    status: &str,
) -> rusqlite::Result<Option<StoredExam>> {
    let mut stored = previous.ok_or_else(|| refused("undo on an absent exam"))?;
    let undone_event_id = undone_event_id(db, event)?;
    let batch_state = stored
        .readings
        .get(&undone_event_id)
        .map(|batch| batch.state)
        .unwrap_or(ReadingsState::Absent);
    let next_batch = readings_lifecycle::transition(batch_state, ReadingsEvent::Undo)
        .map_err(|refusal| refused(&format!("{refusal:?}")))?;
    let batch = stored
        .readings
        .get_mut(&undone_event_id)
        .ok_or_else(|| refused("readings undo names no batch"))?;
    batch.state = next_batch;
    batch.last_event_id = event.id.clone();
    let standing = standing_exam(db, exam_id, &stored.readings, event)?;
    stored.exam.sites = standing.sites;
    stored.exam.teeth = standing.teeth;
    stored.exam.last_event_id = event.id.clone();
    stored.exam.revision = event.stream_seq;
    stored.exam.status = status.to_string();
    Ok(Some(stored))
}

fn recorded_exam(
    db: &Db,
    exam_id: &str,
    event: &StoredEvent,
) -> rusqlite::Result<Option<StoredExam>> {
    let exam_on: String = db.conn().query_row(
        "SELECT json_extract(?1, '$.exam_on')",
        [&event.payload],
        |row| row.get(0),
    )?;
    Ok(Some(StoredExam {
        exam: PerioExamProjection {
            id: exam_id.to_string(),
            chart_id: event.chart_id.clone(),
            exam_on,
            recorded_at: event.recorded_at.clone(),
            status: stored_status(ExamState::Recorded)?.to_string(),
            finished_at: None,
            last_event_id: event.id.clone(),
            revision: event.stream_seq,
            stage: None,
            grade: None,
            carried_from_exam_id: None,
            bone_loss_pct: None,
            sites: with_entries(db, Vec::new(), event)?,
            teeth: with_teeth(db, Vec::new(), event)?,
            carried: Vec::new(),
            absent_teeth: Vec::new(),
        },
        revision_stands: false,
        readings: BTreeMap::new(),
    }))
}

fn carried_exam(
    db: &Db,
    exam_id: &str,
    event: &StoredEvent,
) -> rusqlite::Result<Option<StoredExam>> {
    let Some(mut stored) = recorded_exam(db, exam_id, event)? else {
        return Ok(None);
    };
    stored.exam.carried_from_exam_id = Some(db.conn().query_row(
        "SELECT json_extract(?1, '$.from_exam_id')",
        [&event.payload],
        |row| row.get(0),
    )?);
    stored.exam.carried = carried_sites(db, &event.payload)?;
    Ok(Some(stored))
}

fn carried_sites(db: &Db, payload: &str) -> rusqlite::Result<Vec<CarriedSite>> {
    let mut statement = db.conn().prepare(
        "SELECT json_extract(item.value, '$.tooth'), \
                json_extract(item.value, '$.site'), \
                json_extract(item.value, '$.depth_mm'), \
                json_extract(item.value, '$.under_threshold'), \
                json_extract(item.value, '$.bleeding'), \
                json_extract(item.value, '$.recession_mm') \
         FROM json_each(?1, '$.sites') item ORDER BY item.key",
    )?;
    let mut carried = statement
        .query_map([payload], |row| {
            Ok(CarriedSite {
                tooth: row.get(0)?,
                site: row.get(1)?,
                depth_mm: row.get(2)?,
                under_threshold: row.get(3)?,
                bleeding: row.get(4)?,
                recession_mm: row.get(5)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    carried.sort_by_key(|site| (site.tooth, site.site));
    Ok(carried)
}

fn bone_loss_value(db: &Db, event: &StoredEvent) -> rusqlite::Result<u8> {
    db.conn().query_row(
        "SELECT json_extract(?1, '$.bone_loss_pct')",
        [&event.payload],
        |row| row.get(0),
    )
}

fn staged_values(db: &Db, event: &StoredEvent) -> rusqlite::Result<(u8, PerioGrade)> {
    let (stage, grade): (u8, String) = db.conn().query_row(
        "SELECT json_extract(?1, '$.stage'), json_extract(?1, '$.grade')",
        [&event.payload],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let grade = PerioGrade::parse(&grade).ok_or_else(|| refused(&format!("grade {grade}")))?;
    Ok((stage, grade))
}

struct StandingExam {
    sites: Vec<PerioSiteReading>,
    teeth: Vec<PerioToothReading>,
}

fn standing_exam(
    db: &Db,
    exam_id: &str,
    readings: &BTreeMap<String, StoredReadings>,
    undo: &StoredEvent,
) -> rusqlite::Result<StandingExam> {
    let undone: BTreeSet<&str> = readings
        .iter()
        .filter(|(_, batch)| batch.state == ReadingsState::Undone)
        .map(|(event_id, _)| event_id.as_str())
        .collect();
    let earlier = read_stream(db, StreamType::PerioExam, exam_id)?;
    let kept = earlier.iter().filter(|event| {
        event.stream_seq < undo.stream_seq
            && event.event_type != ExamEvent::UndoReadings.as_str()
            && !undone.contains(event.id.as_str())
    });
    Ok(fold(db, exam_id, kept)?.map_or_else(
        || StandingExam {
            sites: Vec::new(),
            teeth: Vec::new(),
        },
        |stored| StandingExam {
            sites: stored.exam.sites,
            teeth: stored.exam.teeth,
        },
    ))
}

fn undone_event_id(db: &Db, event: &StoredEvent) -> rusqlite::Result<String> {
    db.conn().query_row(
        "SELECT json_extract(?1, '$.undone_event_id')",
        [&event.payload],
        |row| row.get(0),
    )
}

fn with_entries(
    db: &Db,
    sites: Vec<PerioSiteReading>,
    event: &StoredEvent,
) -> rusqlite::Result<Vec<PerioSiteReading>> {
    let mut readings: Readings = sites
        .into_iter()
        .map(|reading| ((reading.tooth, reading.site), reading))
        .collect();
    for entry in stored_entries(db, &event.payload)?
        .into_iter()
        .filter(StoredEntry::sets_site_parts)
    {
        for tooth in entry.first..=entry.last {
            for site in &entry.sites {
                let reading = readings
                    .entry((tooth, *site))
                    .or_insert_with(|| PerioSiteReading {
                        tooth,
                        site: *site,
                        depth_mm: None,
                        under_threshold: false,
                        bleeding: false,
                        suppuration: false,
                        recession_mm: None,
                        furcation: None,
                        mgj_mm: None,
                        mucogingival_defect: false,
                        plaque: false,
                        calculus: false,
                        author_event_id: event.id.clone(),
                    });
                if entry.depth_mm.is_some() {
                    reading.depth_mm = entry.depth_mm;
                    reading.under_threshold = false;
                    reading.author_event_id = event.id.clone();
                }
                if entry.under_threshold {
                    reading.depth_mm = None;
                    reading.under_threshold = true;
                    reading.author_event_id = event.id.clone();
                }
                if let Some(bleeding) = entry.bleeding {
                    reading.bleeding = bleeding;
                }
                if let Some(suppuration) = entry.suppuration {
                    reading.suppuration = suppuration;
                }
                if entry.recession_mm.is_some() {
                    reading.recession_mm = entry.recession_mm;
                }
                if entry.furcation.is_some() {
                    reading.furcation = entry.furcation;
                }
                if entry.mgj_mm.is_some() {
                    reading.mgj_mm = entry.mgj_mm;
                }
                if let Some(mucogingival_defect) = entry.mucogingival_defect {
                    reading.mucogingival_defect = mucogingival_defect;
                }
                if let Some(plaque) = entry.plaque {
                    reading.plaque = plaque;
                }
                if let Some(calculus) = entry.calculus {
                    reading.calculus = calculus;
                }
            }
        }
    }
    Ok(readings.into_values().collect())
}

fn with_teeth(
    db: &Db,
    teeth: Vec<PerioToothReading>,
    event: &StoredEvent,
) -> rusqlite::Result<Vec<PerioToothReading>> {
    let mut readings: BTreeMap<u8, PerioToothReading> = teeth
        .into_iter()
        .map(|reading| (reading.tooth, reading))
        .collect();
    for entry in stored_entries(db, &event.payload)? {
        let Some(mobility) = entry.mobility else {
            continue;
        };
        for tooth in entry.first..=entry.last {
            let row = readings.entry(tooth).or_insert_with(|| PerioToothReading {
                tooth,
                mobility: None,
                facial_max_recession_mm: None,
                lingual_max_recession_mm: None,
                author_event_id: event.id.clone(),
            });
            row.mobility = Some(mobility);
            row.author_event_id = event.id.clone();
        }
    }
    Ok(readings.into_values().collect())
}

fn with_surface_recession(
    db: &Db,
    teeth: Vec<PerioToothReading>,
    event: &StoredEvent,
) -> rusqlite::Result<Vec<PerioToothReading>> {
    let (tooth, surface_text, max_recession_mm): (u8, String, i8) = db.conn().query_row(
        "SELECT json_extract(?1, '$.tooth'), \
                json_extract(?1, '$.surface'), \
                json_extract(?1, '$.max_recession_mm')",
        [&event.payload],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    let surface = PerioSurface::parse(&surface_text)
        .ok_or_else(|| refused(&format!("surface {surface_text}")))?;
    let mut readings: BTreeMap<u8, PerioToothReading> = teeth
        .into_iter()
        .map(|reading| (reading.tooth, reading))
        .collect();
    let row = readings.entry(tooth).or_insert_with(|| PerioToothReading {
        tooth,
        mobility: None,
        facial_max_recession_mm: None,
        lingual_max_recession_mm: None,
        author_event_id: event.id.clone(),
    });
    match surface {
        PerioSurface::Facial => row.facial_max_recession_mm = Some(max_recession_mm),
        PerioSurface::Lingual => row.lingual_max_recession_mm = Some(max_recession_mm),
    }
    row.author_event_id = event.id.clone();
    Ok(readings.into_values().collect())
}

fn stored_entries(db: &Db, payload: &str) -> rusqlite::Result<Vec<StoredEntry>> {
    let mut statement = db.conn().prepare(
        "SELECT json_extract(entry.value, '$.first_tooth'), \
                json_extract(entry.value, '$.last_tooth'), \
                (SELECT group_concat(site.value, ',') FROM json_each(entry.value, '$.sites') site), \
                json_extract(entry.value, '$.depth_mm'), \
                json_extract(entry.value, '$.under_threshold'), \
                json_extract(entry.value, '$.bleeding'), \
                json_extract(entry.value, '$.suppuration'), \
                json_extract(entry.value, '$.recession_mm'), \
                json_extract(entry.value, '$.mobility'), \
                json_extract(entry.value, '$.furcation'), \
                json_extract(entry.value, '$.mgj_mm'), \
                json_extract(entry.value, '$.mucogingival_defect'), \
                json_extract(entry.value, '$.plaque'), \
                json_extract(entry.value, '$.calculus') \
         FROM json_each(?1, '$.entries') entry ORDER BY entry.key",
    )?;
    statement
        .query_map([payload], |row| {
            let sites: Option<String> = row.get(2)?;
            Ok(StoredEntry {
                first: row.get(0)?,
                last: row.get(1)?,
                sites: sites
                    .unwrap_or_default()
                    .split(SITE_SEPARATOR)
                    .filter_map(PerioSite::parse)
                    .collect(),
                depth_mm: row.get(3)?,
                under_threshold: row.get::<_, Option<bool>>(4)?.unwrap_or(false),
                bleeding: row.get(5)?,
                suppuration: row.get(6)?,
                recession_mm: row.get(7)?,
                mobility: row.get(8)?,
                furcation: row.get(9)?,
                mgj_mm: row.get(10)?,
                mucogingival_defect: row.get(11)?,
                plaque: row.get(12)?,
                calculus: row.get(13)?,
            })
        })?
        .collect()
}

fn write_exam(db: &Db, stored: &StoredExam) -> rusqlite::Result<()> {
    let exam = &stored.exam;
    db.conn().execute(
        "INSERT INTO perio_exam \
           (id, chart_id, exam_on, recorded_at, status, finished_at, revision_stands, stage, \
            grade, last_event_id, carried_from_exam_id, bone_loss_pct) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12) \
         ON CONFLICT (id) DO UPDATE SET \
           chart_id = excluded.chart_id, exam_on = excluded.exam_on, \
           recorded_at = excluded.recorded_at, status = excluded.status, \
           finished_at = excluded.finished_at, revision_stands = excluded.revision_stands, \
           stage = excluded.stage, grade = excluded.grade, \
           last_event_id = excluded.last_event_id, bone_loss_pct = excluded.bone_loss_pct",
        params![
            exam.id,
            exam.chart_id,
            exam.exam_on,
            exam.recorded_at,
            exam.status,
            exam.finished_at,
            stored.revision_stands,
            exam.stage,
            exam.grade.map(PerioGrade::as_str),
            exam.last_event_id,
            exam.carried_from_exam_id,
            exam.bone_loss_pct,
        ],
    )?;
    Ok(())
}

fn write_sites(
    db: &Db,
    exam_id: &str,
    earlier: &[PerioSiteReading],
    next: &[PerioSiteReading],
) -> rusqlite::Result<()> {
    let place = |reading: &PerioSiteReading| (reading.tooth, reading.site);
    let kept: BTreeSet<(u8, PerioSite)> = next.iter().map(place).collect();
    let mut removed = db.conn().prepare_cached(
        "DELETE FROM perio_site WHERE perio_exam_id = ?1 AND tooth = ?2 AND site = ?3",
    )?;
    for reading in earlier
        .iter()
        .filter(|reading| !kept.contains(&place(reading)))
    {
        removed.execute(params![exam_id, reading.tooth, reading.site.as_str()])?;
    }
    let mut upserted = db.conn().prepare_cached(
        "INSERT INTO perio_site (perio_exam_id, tooth, site, depth_mm, under_threshold, bleeding, suppuration, recession_mm, furcation, mgj_mm, mucogingival_defect, plaque, calculus, author_event_id) \
         VALUES (:exam_id, :tooth, :site, :depth_mm, :under_threshold, :bleeding, :suppuration, :recession_mm, :furcation, :mgj_mm, :mucogingival_defect, :plaque, :calculus, :event_id) \
         ON CONFLICT (perio_exam_id, tooth, site) DO UPDATE SET \
             depth_mm = excluded.depth_mm, under_threshold = excluded.under_threshold, \
             bleeding = excluded.bleeding, \
             suppuration = excluded.suppuration, recession_mm = excluded.recession_mm, \
             furcation = excluded.furcation, mgj_mm = excluded.mgj_mm, \
             mucogingival_defect = excluded.mucogingival_defect, \
             plaque = excluded.plaque, calculus = excluded.calculus, \
             author_event_id = excluded.author_event_id",
    )?;
    for reading in next.iter().filter(|reading| !earlier.contains(reading)) {
        upserted.execute(named_params! {
            ":exam_id": exam_id,
            ":tooth": reading.tooth,
            ":site": reading.site.as_str(),
            ":depth_mm": reading.depth_mm,
            ":under_threshold": reading.under_threshold,
            ":bleeding": reading.bleeding,
            ":suppuration": reading.suppuration,
            ":recession_mm": reading.recession_mm,
            ":furcation": reading.furcation,
            ":mgj_mm": reading.mgj_mm,
            ":mucogingival_defect": reading.mucogingival_defect,
            ":plaque": reading.plaque,
            ":calculus": reading.calculus,
            ":event_id": reading.author_event_id,
        })?;
    }
    Ok(())
}

fn write_teeth(
    db: &Db,
    exam_id: &str,
    earlier: &[PerioToothReading],
    next: &[PerioToothReading],
) -> rusqlite::Result<()> {
    let kept: BTreeSet<u8> = next.iter().map(|reading| reading.tooth).collect();
    let mut removed = db
        .conn()
        .prepare_cached("DELETE FROM perio_tooth WHERE perio_exam_id = ?1 AND tooth = ?2")?;
    for reading in earlier
        .iter()
        .filter(|reading| !kept.contains(&reading.tooth))
    {
        removed.execute(params![exam_id, reading.tooth])?;
    }
    let mut upserted = db.conn().prepare_cached(
        "INSERT INTO perio_tooth (perio_exam_id, tooth, mobility, facial_max_recession_mm, lingual_max_recession_mm, author_event_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
         ON CONFLICT (perio_exam_id, tooth) DO UPDATE SET \
             mobility = excluded.mobility, \
             facial_max_recession_mm = excluded.facial_max_recession_mm, \
             lingual_max_recession_mm = excluded.lingual_max_recession_mm, \
             author_event_id = excluded.author_event_id",
    )?;
    for reading in next.iter().filter(|reading| !earlier.contains(reading)) {
        upserted.execute(params![
            exam_id,
            reading.tooth,
            reading.mobility,
            reading.facial_max_recession_mm,
            reading.lingual_max_recession_mm,
            reading.author_event_id
        ])?;
    }
    Ok(())
}

fn write_readings(
    db: &Db,
    exam_id: &str,
    earlier: &BTreeMap<String, StoredReadings>,
    next: &BTreeMap<String, StoredReadings>,
) -> rusqlite::Result<()> {
    let mut upserted = db.conn().prepare_cached(
        "INSERT INTO perio_readings \
           (event_id, perio_exam_id, command_id, status, last_event_id) \
         VALUES (?1, ?2, ?3, ?4, ?5) \
         ON CONFLICT (event_id) DO UPDATE SET \
           status = excluded.status, last_event_id = excluded.last_event_id",
    )?;
    for (event_id, readings) in next {
        if earlier.get(event_id) == Some(readings) {
            continue;
        }
        let status = readings
            .state
            .as_stored()
            .ok_or_else(|| refused("an absent readings batch is not stored"))?;
        upserted.execute(params![
            event_id,
            exam_id,
            readings.command_id,
            status,
            readings.last_event_id,
        ])?;
    }
    Ok(())
}

fn stored_exam_state(status: &str) -> rusqlite::Result<ExamState> {
    ExamState::parse(status).ok_or_else(|| refused(&format!("exam status {status}")))
}

fn stored_readings_state(status: &str) -> rusqlite::Result<ReadingsState> {
    ReadingsState::parse(status).ok_or_else(|| refused(&format!("readings status {status}")))
}

fn stored_status(state: ExamState) -> rusqlite::Result<&'static str> {
    state
        .as_stored()
        .ok_or_else(|| refused("the next exam state is not stored"))
}

fn refused(detail: &str) -> rusqlite::Error {
    rusqlite::Error::SqliteFailure(
        rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CONSTRAINT),
        Some(format!("perio lifecycle refused an event: {detail}")),
    )
}
