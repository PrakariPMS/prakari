CREATE TABLE practice (
  id              TEXT PRIMARY KEY,
  name            TEXT NOT NULL,
  timezone        TEXT NOT NULL,
  closed_through  TEXT,
  cutover_on      TEXT,
  zone_release_hours  INTEGER CHECK (zone_release_hours IS NULL OR zone_release_hours >= 0),
  front_desk_adjustment_cap_cents  INTEGER NOT NULL DEFAULT 2500
                                   CHECK (front_desk_adjustment_cap_cents >= 0),
  billing_npi     TEXT CHECK (billing_npi IS NULL
                              OR (length(billing_npi) = 10 AND billing_npi NOT GLOB '*[^0-9]*')),
  tax_id          TEXT CHECK (tax_id IS NULL OR tax_id <> ''),
  export_alert_rows  INTEGER NOT NULL DEFAULT 500 CHECK (export_alert_rows > 0),
  idle_lock_minutes  INTEGER NOT NULL DEFAULT 10 CHECK (idle_lock_minutes BETWEEN 1 AND 30),
  predetermination_threshold_cents  INTEGER NOT NULL DEFAULT 50000
                                    CHECK (predetermination_threshold_cents >= 0),
  late_cancel_hours                 INTEGER NOT NULL DEFAULT 24
                                    CHECK (late_cancel_hours >= 0),
  late_cancel_fee_cents             INTEGER NOT NULL DEFAULT 0
                                    CHECK (late_cancel_fee_cents >= 0),
  late_cancel_fee_code              TEXT NOT NULL DEFAULT 'D9986'
                                    CHECK (trim(late_cancel_fee_code) <> '' AND late_cancel_fee_code = trim(late_cancel_fee_code)),
  long_visit_threshold_minutes      INTEGER NOT NULL DEFAULT 120
                                    CHECK (long_visit_threshold_minutes > 0),
  long_visit_deposit_cents          INTEGER NOT NULL DEFAULT 0
                                    CHECK (long_visit_deposit_cents >= 0),
  forbid_delete_finalized_perio     INTEGER NOT NULL DEFAULT 0
                                    CHECK (forbid_delete_finalized_perio IN (0, 1)),
  outbound_messaging_paused         INTEGER NOT NULL DEFAULT 0
                                    CHECK (outbound_messaging_paused IN (0, 1)),
  outbound_messaging_paused_reason  TEXT,
  outbound_messaging_paused_at      TEXT,
  outbound_messaging_paused_by      TEXT REFERENCES user (id),
  outbound_messaging_dedup_window_minutes  INTEGER NOT NULL DEFAULT 60
                                    CHECK (outbound_messaging_dedup_window_minutes >= 0)
) STRICT, WITHOUT ROWID;

CREATE TRIGGER practice_singleton_insert
BEFORE INSERT ON practice
BEGIN
  SELECT RAISE(ABORT, 'one practice per database file')
  WHERE EXISTS (SELECT 1 FROM practice);
END;

CREATE TABLE building (
  id           TEXT PRIMARY KEY,
  street       TEXT NOT NULL,
  city         TEXT NOT NULL,
  region       TEXT NOT NULL,
  postal_code  TEXT NOT NULL,
  timezone     TEXT NOT NULL CHECK (timezone <> '')
) STRICT, WITHOUT ROWID;

CREATE TABLE office (
  id                            TEXT PRIMARY KEY,
  practice_id                   TEXT NOT NULL REFERENCES practice (id),
  building_id                   TEXT NOT NULL REFERENCES building (id),
  name                          TEXT NOT NULL,
  sales_tax_bp                  INTEGER NOT NULL DEFAULT 0 CHECK (sales_tax_bp >= 0),
  daily_production_goal_cents   INTEGER CHECK (daily_production_goal_cents IS NULL OR daily_production_goal_cents > 0),
  billing_npi                   TEXT CHECK (billing_npi IS NULL
                                            OR (length(billing_npi) = 10 AND billing_npi NOT GLOB '*[^0-9]*')),
  tax_id                        TEXT CHECK (tax_id IS NULL OR tax_id <> ''),
  require_inter_office_travel_minutes INTEGER CHECK (require_inter_office_travel_minutes IS NULL
                                                     OR require_inter_office_travel_minutes >= 0)
) STRICT, WITHOUT ROWID;
CREATE INDEX office_practice ON office (practice_id);
CREATE INDEX office_building ON office (building_id);

CREATE TABLE user (
  id                  TEXT PRIMARY KEY,
  name                TEXT NOT NULL,
  login               TEXT COLLATE NOCASE UNIQUE CHECK (login IS NULL OR login <> ''),
  deactivation_state  TEXT NOT NULL DEFAULT 'active'
                      CHECK (deactivation_state IN ('active', 'deactivated'))
) STRICT, WITHOUT ROWID;

INSERT INTO user (id, name) VALUES ('00000000000000000000000000', 'System');

CREATE TABLE user_credential (
  user_id          TEXT PRIMARY KEY REFERENCES user (id),
  password_hash    TEXT NOT NULL CHECK (password_hash LIKE '$argon2id$%'),
  failed_attempts  INTEGER NOT NULL DEFAULT 0 CHECK (failed_attempts >= 0),
  locked_until     TEXT,
  changed_at       TEXT NOT NULL,
  CHECK (user_id <> '00000000000000000000000000')
) STRICT, WITHOUT ROWID;

CREATE TABLE user_deactivation (
  id                       TEXT PRIMARY KEY,
  position                 INTEGER NOT NULL UNIQUE CHECK (position >= 1),
  user_id                  TEXT NOT NULL REFERENCES user (id),
  deactivated_at           TEXT NOT NULL,
  deactivated_by           TEXT NOT NULL REFERENCES user (id),
  command_id               TEXT NOT NULL REFERENCES command (id),
  reactivated_at           TEXT,
  reactivated_by           TEXT REFERENCES user (id),
  reactivation_command_id  TEXT REFERENCES command (id),
  closed_by                TEXT CHECK (closed_by IS NULL OR closed_by IN ('undo', 'reactivate')),
  CHECK (user_id <> '00000000000000000000000000'),
  CHECK (user_id <> deactivated_by),
  CHECK ((reactivated_at IS NULL) = (reactivated_by IS NULL)),
  CHECK ((reactivated_at IS NULL) = (reactivation_command_id IS NULL)),
  CHECK ((reactivated_at IS NULL) = (closed_by IS NULL))
) STRICT, WITHOUT ROWID;
CREATE UNIQUE INDEX user_deactivation_open
  ON user_deactivation (user_id) WHERE reactivated_at IS NULL;
CREATE INDEX user_deactivation_deactivated_by ON user_deactivation (deactivated_by);
CREATE INDEX user_deactivation_command ON user_deactivation (command_id);
CREATE INDEX user_deactivation_reactivated_by
  ON user_deactivation (reactivated_by) WHERE reactivated_by IS NOT NULL;
CREATE INDEX user_deactivation_reactivation_command
  ON user_deactivation (reactivation_command_id) WHERE reactivation_command_id IS NOT NULL;

CREATE TABLE user_session (
  id              TEXT PRIMARY KEY,
  position        INTEGER NOT NULL UNIQUE CHECK (position >= 1),
  user_id         TEXT NOT NULL REFERENCES user (id),
  started_at      TEXT NOT NULL,
  address         TEXT NOT NULL CHECK (address <> ''),
  device          TEXT NOT NULL,
  outside_office  INTEGER NOT NULL CHECK (outside_office IN (0, 1)),
  second_factor   INTEGER NOT NULL CHECK (second_factor IN (0, 1)),
  ended_at        TEXT,
  ended_by        TEXT REFERENCES user (id),
  end_reason      TEXT CHECK (end_reason IS NULL OR end_reason IN (
    'signed_out', 'idle', 'revoked', 'deactivated', 'password_changed', 'server_restart'
  )),
  CHECK ((ended_at IS NULL) = (end_reason IS NULL)),
  CHECK (ended_by IS NULL OR end_reason = 'revoked'),
  CHECK (outside_office = 0 OR second_factor = 1),
  CHECK (user_id <> '00000000000000000000000000')
) STRICT, WITHOUT ROWID;
CREATE INDEX user_session_user ON user_session (user_id);
CREATE INDEX user_session_ended_by ON user_session (ended_by) WHERE ended_by IS NOT NULL;

CREATE TRIGGER user_session_ends_once
BEFORE UPDATE ON user_session
WHEN OLD.ended_at IS NOT NULL
  OR NEW.ended_at IS NULL
  OR NEW.id <> OLD.id
  OR NEW.position <> OLD.position
  OR NEW.user_id <> OLD.user_id
  OR NEW.started_at <> OLD.started_at
  OR NEW.address <> OLD.address
  OR NEW.device <> OLD.device
  OR NEW.outside_office <> OLD.outside_office
  OR NEW.second_factor <> OLD.second_factor
BEGIN
  SELECT RAISE(ABORT, 'session end is written once');
END;

CREATE TRIGGER user_session_no_delete
BEFORE DELETE ON user_session
BEGIN
  SELECT RAISE(ABORT, 'user session is immutable');
END;

CREATE TABLE command (
  id                     TEXT PRIMARY KEY,
  user_id                TEXT NOT NULL REFERENCES user (id),
  operation              TEXT NOT NULL,
  idempotency_key        TEXT NOT NULL,
  request_hash           TEXT NOT NULL,
  result                 TEXT NOT NULL,
  received_at            TEXT NOT NULL,
  offline_clock_skew_ms  INTEGER,
  UNIQUE (user_id, operation, idempotency_key)
) STRICT, WITHOUT ROWID;
CREATE INDEX command_user ON command (user_id);

CREATE TABLE user_second_factor (
  user_id      TEXT PRIMARY KEY REFERENCES user (id),
  secret       TEXT NOT NULL CHECK (length(secret) = 32 AND secret NOT GLOB '*[^A-Z2-7]*'),
  enrolled_at  TEXT NOT NULL,
  last_step    INTEGER CHECK (last_step IS NULL OR last_step >= 0),
  command_id   TEXT NOT NULL REFERENCES command (id),
  CHECK (user_id <> '00000000000000000000000000')
) STRICT, WITHOUT ROWID;
CREATE INDEX user_second_factor_command ON user_second_factor (command_id);

CREATE TABLE audit_event (
  id            TEXT PRIMARY KEY,
  position      INTEGER NOT NULL UNIQUE CHECK (position >= 1),
  occurred_at   TEXT NOT NULL,
  user_id       TEXT NOT NULL REFERENCES user (id),
  action        TEXT NOT NULL,
  target_table  TEXT NOT NULL,
  target_id     TEXT NOT NULL,
  patient_id    TEXT REFERENCES patient (id),
  command_id    TEXT REFERENCES command (id),
  outcome       TEXT NOT NULL CHECK (outcome IN ('success', 'failed', 'denied')),
  permission    TEXT CHECK (permission IS NULL OR permission IN (
    'patient.view',
    'patient.edit',
    'patient.merge',
    'schedule.view',
    'schedule.book',
    'schedule.flow',
    'schedule.hours_own',
    'chart.view_summary',
    'chart.view',
    'chart.record',
    'chart.complete',
    'chart.correct_own',
    'chart.correct_any',
    'plan.write',
    'note.view',
    'note.write',
    'note.sign',
    'money.view_ledger',
    'money.charge',
    'money.receive',
    'money.deposit',
    'money.adjust',
    'money.reverse_own',
    'money.reverse_any',
    'money.close_period',
    'money.refund',
    'claim.view',
    'claim.prepare',
    'claim.adjudicate',
    'claim.post_payment',
    'report.own_production',
    'report.production',
    'report.financial',
    'setup.office',
    'setup.catalog',
    'setup.fees',
    'users.manage',
    'security.admin',
    'security.audit_view',
    'phi.view_identifiers',
    'phi.export',
    'import.run',
    'breakglass.use',
    'breakglass.review')),
  reason        TEXT CHECK (reason IS NULL OR (trim(reason) <> '' AND reason = trim(reason)))
) STRICT, WITHOUT ROWID;
CREATE INDEX audit_event_read_once ON audit_event (user_id, action, patient_id, occurred_at) WHERE command_id IS NULL AND patient_id IS NOT NULL;
CREATE INDEX audit_event_patient ON audit_event (patient_id) WHERE patient_id IS NOT NULL;
CREATE INDEX audit_event_command ON audit_event (command_id) WHERE command_id IS NOT NULL;
CREATE INDEX audit_event_denied_occurred ON audit_event (occurred_at) WHERE outcome = 'denied' AND permission IS NOT NULL;
CREATE INDEX audit_event_user_occurred ON audit_event (user_id, occurred_at, outcome, action);

CREATE TRIGGER audit_event_no_update
BEFORE UPDATE ON audit_event
BEGIN
  SELECT RAISE(ABORT, 'audit event is immutable');
END;

CREATE TRIGGER audit_event_no_delete
BEFORE DELETE ON audit_event
BEGIN
  SELECT RAISE(ABORT, 'audit event is immutable');
END;

CREATE TABLE audit_change (
  command_id   TEXT NOT NULL REFERENCES command (id),
  position     INTEGER NOT NULL CHECK (position >= 1),
  field        TEXT NOT NULL CHECK (field <> ''),
  prior_value  TEXT,
  new_value    TEXT,
  CHECK (prior_value IS NOT new_value),
  PRIMARY KEY (command_id, position)
) STRICT, WITHOUT ROWID;

CREATE TRIGGER audit_change_no_update
BEFORE UPDATE ON audit_change
BEGIN
  SELECT RAISE(ABORT, 'audit event is immutable');
END;

CREATE TRIGGER audit_change_no_delete
BEFORE DELETE ON audit_change
BEGIN
  SELECT RAISE(ABORT, 'audit event is immutable');
END;

CREATE TABLE report_export (
  id           TEXT PRIMARY KEY,
  position     INTEGER NOT NULL UNIQUE CHECK (position >= 1),
  occurred_at  TEXT NOT NULL,
  user_id      TEXT NOT NULL REFERENCES user (id),
  report       TEXT NOT NULL CHECK (report <> ''),
  query        TEXT NOT NULL,
  row_count    INTEGER NOT NULL CHECK (row_count >= 0),
  columns      TEXT NOT NULL,
  phi          INTEGER NOT NULL CHECK (phi IN (0, 1)),
  patient_id   TEXT REFERENCES patient (id)
) STRICT, WITHOUT ROWID;
CREATE INDEX report_export_user ON report_export (user_id);
CREATE INDEX report_export_patient ON report_export (patient_id) WHERE patient_id IS NOT NULL;

CREATE TRIGGER report_export_no_update
BEFORE UPDATE ON report_export
BEGIN
  SELECT RAISE(ABORT, 'report export is immutable');
END;

CREATE TRIGGER report_export_no_delete
BEFORE DELETE ON report_export
BEGIN
  SELECT RAISE(ABORT, 'report export is immutable');
END;

CREATE TABLE role (
  id                     TEXT PRIMARY KEY,
  name                   TEXT NOT NULL,
  template_key           TEXT,
  template_ver           INTEGER,
  assignable_by_manager  INTEGER NOT NULL DEFAULT 0 CHECK (assignable_by_manager IN (0, 1)),
  hidden                 INTEGER NOT NULL DEFAULT 0 CHECK (hidden IN (0, 1)),
  modified               INTEGER NOT NULL DEFAULT 0 CHECK (modified IN (0, 1))
) STRICT, WITHOUT ROWID;

CREATE TABLE role_permission (
  role_id     TEXT NOT NULL REFERENCES role (id),
  permission  TEXT NOT NULL CHECK (permission IN (
    'patient.view',
    'patient.edit',
    'patient.merge',
    'schedule.view',
    'schedule.book',
    'schedule.flow',
    'schedule.hours_own',
    'chart.view_summary',
    'chart.view',
    'chart.record',
    'chart.complete',
    'chart.correct_own',
    'chart.correct_any',
    'plan.write',
    'note.view',
    'note.write',
    'note.sign',
    'money.view_ledger',
    'money.charge',
    'money.receive',
    'money.deposit',
    'money.adjust',
    'money.reverse_own',
    'money.reverse_any',
    'money.close_period',
    'money.refund',
    'claim.view',
    'claim.prepare',
    'claim.adjudicate',
    'claim.post_payment',
    'report.own_production',
    'report.production',
    'report.financial',
    'setup.office',
    'setup.catalog',
    'setup.fees',
    'users.manage',
    'security.admin',
    'security.audit_view',
    'phi.view_identifiers',
    'phi.export',
    'import.run',
    'breakglass.use',
    'breakglass.review')),
  PRIMARY KEY (role_id, permission)
) STRICT, WITHOUT ROWID;

CREATE TABLE user_role (
  id              TEXT PRIMARY KEY,
  user_id         TEXT NOT NULL REFERENCES user (id),
  role_id         TEXT NOT NULL REFERENCES role (id),
  office_id       TEXT REFERENCES office (id),
  effective_from  TEXT NOT NULL,
  effective_to    TEXT,
  CHECK (user_id <> '00000000000000000000000000'),
  CHECK (effective_to IS NULL OR effective_from <= effective_to)
) STRICT, WITHOUT ROWID;
CREATE INDEX user_role_user ON user_role (user_id);
CREATE INDEX user_role_role ON user_role (role_id);
CREATE INDEX user_role_office ON user_role (office_id) WHERE office_id IS NOT NULL;

CREATE TABLE user_override (
  id          TEXT PRIMARY KEY,
  position    INTEGER NOT NULL UNIQUE CHECK (position >= 1),
  user_id     TEXT NOT NULL REFERENCES user (id),
  permission  TEXT NOT NULL CHECK (permission IN (
    'patient.view',
    'patient.edit',
    'patient.merge',
    'schedule.view',
    'schedule.book',
    'schedule.flow',
    'schedule.hours_own',
    'chart.view_summary',
    'chart.view',
    'chart.record',
    'chart.complete',
    'chart.correct_own',
    'chart.correct_any',
    'plan.write',
    'note.view',
    'note.write',
    'note.sign',
    'money.view_ledger',
    'money.charge',
    'money.receive',
    'money.deposit',
    'money.adjust',
    'money.reverse_own',
    'money.reverse_any',
    'money.close_period',
    'money.refund',
    'claim.view',
    'claim.prepare',
    'claim.adjudicate',
    'claim.post_payment',
    'report.own_production',
    'report.production',
    'report.financial',
    'setup.office',
    'setup.catalog',
    'setup.fees',
    'users.manage',
    'security.admin',
    'security.audit_view',
    'phi.view_identifiers',
    'phi.export',
    'import.run',
    'breakglass.use',
    'breakglass.review')),
  effect      TEXT NOT NULL CHECK (effect IN ('grant', 'deny')),
  reason      TEXT NOT NULL CHECK (length(reason) >= 10),
  expires_at  TEXT,
  permanent_reason  TEXT CHECK (permanent_reason IS NULL OR length(permanent_reason) >= 10),
  granted_by  TEXT NOT NULL REFERENCES user (id),
  CHECK (user_id <> '00000000000000000000000000'),
  CHECK ((expires_at IS NULL) = (permanent_reason IS NOT NULL))
) STRICT, WITHOUT ROWID;
CREATE INDEX user_override_user ON user_override (user_id);
CREATE INDEX user_override_granted_by ON user_override (granted_by);

CREATE TABLE conflict_acknowledgement (
  id               TEXT PRIMARY KEY,
  position         INTEGER NOT NULL UNIQUE CHECK (position >= 1),
  user_id          TEXT NOT NULL REFERENCES user (id),
  collects         TEXT NOT NULL CHECK (collects IN ('money.receive', 'claim.post_payment')),
  controls         TEXT NOT NULL
                   CHECK (controls IN ('money.deposit', 'money.reverse_any', 'money.close_period', 'money.refund')),
  reason           TEXT NOT NULL CHECK (length(reason) >= 10),
  acknowledged_by  TEXT NOT NULL REFERENCES user (id),
  CHECK (user_id <> '00000000000000000000000000'),
  UNIQUE (user_id, collects, controls)
) STRICT, WITHOUT ROWID;
CREATE INDEX conflict_acknowledgement_acknowledged_by
  ON conflict_acknowledgement (acknowledged_by);

CREATE TABLE access_self_edit (
  command_id  TEXT PRIMARY KEY REFERENCES command (id)
) STRICT, WITHOUT ROWID;

CREATE TABLE sole_admin_window (
  removal_command_id  TEXT PRIMARY KEY REFERENCES command (id),
  actor_id            TEXT NOT NULL REFERENCES user (id),
  removed_user_id     TEXT NOT NULL REFERENCES user (id),
  CHECK (actor_id <> '00000000000000000000000000'),
  CHECK (removed_user_id <> '00000000000000000000000000')
) STRICT, WITHOUT ROWID;
CREATE INDEX sole_admin_window_actor ON sole_admin_window (actor_id);
CREATE INDEX sole_admin_window_removed_user ON sole_admin_window (removed_user_id);

CREATE TABLE breakglass_use (
  id                 TEXT PRIMARY KEY,
  position           INTEGER NOT NULL UNIQUE CHECK (position >= 1),
  user_id            TEXT NOT NULL REFERENCES user (id),
  patient_id         TEXT NOT NULL REFERENCES patient (id),
  reason_code        TEXT NOT NULL CHECK (reason_code IN (
    'patient_on_phone',
    'covering_colleague',
    'emergency_care',
    'records_request',
    'other'
  )),
  note               TEXT NOT NULL CHECK (length(trim(note)) >= 10),
  started_at         TEXT NOT NULL,
  expires_at         TEXT NOT NULL,
  command_id         TEXT NOT NULL REFERENCES command (id),
  reviewer_id        TEXT REFERENCES user (id),
  reviewed_at        TEXT,
  outcome            TEXT CHECK (outcome IS NULL OR outcome IN ('reviewed', 'flagged')),
  review_note        TEXT,
  review_command_id  TEXT REFERENCES command (id),
  review_state       TEXT NOT NULL DEFAULT 'unreviewed'
                     CHECK (review_state IN ('unreviewed', 'reviewed', 'flagged')),
  CHECK (user_id <> '00000000000000000000000000'),
  CHECK (started_at < expires_at),
  CHECK (reviewer_id IS NULL OR reviewer_id <> user_id),
  CHECK ((reviewer_id IS NULL) = (reviewed_at IS NULL)),
  CHECK ((reviewer_id IS NULL) = (outcome IS NULL)),
  CHECK ((reviewer_id IS NULL) = (review_command_id IS NULL)),
  CHECK (reviewer_id IS NOT NULL OR review_note IS NULL),
  CHECK ((review_state = 'unreviewed') = (outcome IS NULL)),
  CHECK (outcome IS NULL OR review_state = outcome)
) STRICT, WITHOUT ROWID;
CREATE INDEX breakglass_use_user_patient ON breakglass_use (user_id, patient_id);
CREATE INDEX breakglass_use_patient ON breakglass_use (patient_id);
CREATE INDEX breakglass_use_command ON breakglass_use (command_id);
CREATE INDEX breakglass_use_reviewer ON breakglass_use (reviewer_id) WHERE reviewer_id IS NOT NULL;
CREATE INDEX breakglass_use_review_command
  ON breakglass_use (review_command_id) WHERE review_command_id IS NOT NULL;

CREATE TABLE breakglass_review_undo (
  id                 TEXT PRIMARY KEY,
  position           INTEGER NOT NULL UNIQUE CHECK (position >= 1),
  breakglass_use_id  TEXT NOT NULL REFERENCES breakglass_use (id),
  reviewer_id        TEXT NOT NULL REFERENCES user (id),
  reviewed_at        TEXT NOT NULL,
  outcome            TEXT NOT NULL CHECK (outcome IN ('reviewed', 'flagged')),
  review_note        TEXT,
  review_command_id  TEXT NOT NULL REFERENCES command (id),
  undone_at          TEXT NOT NULL,
  command_id         TEXT NOT NULL REFERENCES command (id)
) STRICT, WITHOUT ROWID;
CREATE INDEX breakglass_review_undo_use ON breakglass_review_undo (breakglass_use_id);
CREATE INDEX breakglass_review_undo_reviewer ON breakglass_review_undo (reviewer_id);
CREATE INDEX breakglass_review_undo_review_command
  ON breakglass_review_undo (review_command_id);
CREATE INDEX breakglass_review_undo_command ON breakglass_review_undo (command_id);

CREATE TABLE notification (
  id                 INTEGER PRIMARY KEY,
  user_id            TEXT NOT NULL REFERENCES user (id),
  kind               TEXT NOT NULL CHECK (kind IN ('breakglass_use', 'integration_failure')),
  breakglass_use_id  TEXT REFERENCES breakglass_use (id),
  integration_id     TEXT REFERENCES integration (id),
  message            TEXT CHECK (message IS NULL OR trim(message) <> ''),
  created_at         TEXT NOT NULL,
  read_at            TEXT,
  CHECK (user_id <> '00000000000000000000000000'),
  CHECK ((kind = 'breakglass_use') = (breakglass_use_id IS NOT NULL)),
  CHECK ((kind = 'integration_failure') = (integration_id IS NOT NULL)),
  CHECK ((kind = 'integration_failure') = (message IS NOT NULL))
) STRICT;
CREATE INDEX notification_user ON notification (user_id);
CREATE INDEX notification_breakglass_use
  ON notification (breakglass_use_id) WHERE breakglass_use_id IS NOT NULL;
CREATE INDEX notification_integration
  ON notification (integration_id) WHERE integration_id IS NOT NULL;

CREATE TABLE person (
  id            TEXT PRIMARY KEY,
  first_name    TEXT NOT NULL,
  last_name     TEXT NOT NULL,
  birth_date    TEXT,
  mobile_phone  TEXT CHECK (mobile_phone IS NULL OR mobile_phone GLOB '[0-9]*'),
  email         TEXT CHECK (email IS NULL OR email <> ''),
  preferred_name  TEXT CHECK (preferred_name IS NULL OR trim(preferred_name) <> ''),
  sex           TEXT CHECK (sex IS NULL OR sex IN ('female', 'male', 'other')),
  deceased_on   TEXT CHECK (deceased_on IS NULL
                            OR (length(deceased_on) = 10
                                AND substr(deceased_on, 5, 1) = '-'
                                AND substr(deceased_on, 8, 1) = '-'
                                AND deceased_on GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]')),
  language      TEXT CHECK (language IS NULL
                            OR (length(language) BETWEEN 2 AND 3 AND language NOT GLOB '*[^a-z]*')),
  interpreter_needed  INTEGER NOT NULL DEFAULT 0 CHECK (interpreter_needed IN (0, 1)),
  record_state  TEXT NOT NULL DEFAULT 'active'
                CHECK (record_state IN ('active', 'entered_in_error')),
  CHECK (interpreter_needed = 0 OR language IS NOT NULL),
  CHECK (deceased_on IS NULL OR birth_date IS NULL OR deceased_on >= birth_date)
) STRICT, WITHOUT ROWID;
CREATE INDEX person_record_last_first
  ON person (record_state, last_name COLLATE NOCASE, first_name COLLATE NOCASE, id);
CREATE INDEX person_record_first_last
  ON person (record_state, first_name COLLATE NOCASE, last_name COLLATE NOCASE, id);
CREATE INDEX person_active_preferred_name
  ON person (preferred_name COLLATE NOCASE, id)
  WHERE record_state = 'active' AND preferred_name IS NOT NULL;

CREATE TABLE contact_point (
  id              TEXT PRIMARY KEY,
  person_id       TEXT NOT NULL REFERENCES person (id),
  kind            TEXT NOT NULL CHECK (kind IN ('phone', 'email', 'address')),
  value           TEXT NOT NULL CHECK (length(trim(value)) > 0),
  use             TEXT NOT NULL CHECK (use IN ('mobile', 'home', 'work')),
  rank            INTEGER NOT NULL DEFAULT 1 CHECK (rank >= 1),
  effective_from  TEXT NOT NULL
                  CHECK (length(effective_from) = 10
                         AND effective_from GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'),
  effective_to    TEXT CHECK (effective_to IS NULL
                              OR (length(effective_to) = 10
                                  AND effective_to GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'
                                  AND effective_to >= effective_from)),
  command_id      TEXT NOT NULL REFERENCES command (id)
) STRICT, WITHOUT ROWID;
CREATE INDEX contact_point_person ON contact_point (person_id);
CREATE INDEX contact_point_command ON contact_point (command_id);

CREATE TABLE messaging_consent (
  id                   TEXT PRIMARY KEY,
  position             INTEGER NOT NULL UNIQUE CHECK (position >= 1),
  person_id            TEXT NOT NULL REFERENCES person (id),
  channel              TEXT NOT NULL CHECK (channel IN ('sms', 'email', 'phone')),
  purpose              TEXT NOT NULL CHECK (purpose IN ('appointment_reminders', 'recall', 'marketing')),
  status               TEXT NOT NULL CHECK (status IN ('granted', 'revoked')),
  recorded_at          TEXT NOT NULL CHECK (recorded_at <> ''),
  source               TEXT NOT NULL CHECK (source IN ('verbal_front_desk', 'web_form', 'sms_reply')),
  recorded_by_user_id  TEXT NOT NULL REFERENCES user (id),
  command_id           TEXT NOT NULL REFERENCES command (id)
) STRICT, WITHOUT ROWID;
CREATE INDEX messaging_consent_person ON messaging_consent (person_id, channel, purpose, position);
CREATE INDEX messaging_consent_recorded_by ON messaging_consent (recorded_by_user_id);
CREATE INDEX messaging_consent_command ON messaging_consent (command_id);

CREATE TRIGGER messaging_consent_no_update
BEFORE UPDATE ON messaging_consent
BEGIN
  SELECT RAISE(ABORT, 'messaging consent is immutable');
END;

CREATE TRIGGER messaging_consent_no_delete
BEFORE DELETE ON messaging_consent
BEGIN
  SELECT RAISE(ABORT, 'messaging consent is immutable');
END;

CREATE TABLE referral_source (
  id           TEXT PRIMARY KEY,
  practice_id  TEXT NOT NULL REFERENCES practice (id),
  name         TEXT NOT NULL CHECK (name = trim(name) AND name <> ''),
  position     INTEGER NOT NULL CHECK (position >= 1),
  retired      INTEGER NOT NULL DEFAULT 0 CHECK (retired IN (0, 1)),
  UNIQUE (practice_id, position)
) STRICT, WITHOUT ROWID;
CREATE UNIQUE INDEX referral_source_name ON referral_source (practice_id, name COLLATE NOCASE);

CREATE TABLE patient (
  id              TEXT PRIMARY KEY,
  person_id       TEXT NOT NULL REFERENCES person (id),
  practice_id     TEXT NOT NULL REFERENCES practice (id),
  home_office_id  TEXT NOT NULL REFERENCES office (id),
  provider_of_record_id  TEXT REFERENCES provider (id),
  duplicate_override_reason  TEXT
                  CHECK (duplicate_override_reason IS NULL OR duplicate_override_reason <> ''),
  record_state    TEXT NOT NULL DEFAULT 'active'
                  CHECK (record_state IN ('active', 'entered_in_error', 'merged')),
  merged_into_patient_id  TEXT REFERENCES patient (id),
  recall_interval_months INTEGER
                  CHECK (recall_interval_months IS NULL OR recall_interval_months BETWEEN 1 AND 60),
  recall_kind     TEXT NOT NULL DEFAULT 'prophy'
                  CHECK (recall_kind IN ('prophy', 'perio_maintenance')),
  recall_from     TEXT,
  referral_source_id  TEXT REFERENCES referral_source (id),
  referral_note   TEXT CHECK (referral_note IS NULL OR trim(referral_note) <> ''),
  outreach_stop   TEXT CHECK (outreach_stop IS NULL OR outreach_stop IN
                  ('moved', 'deceased', 'do_not_contact', 'declined_recall')),
  outreach_stop_at  TEXT,
  treatment_follow_up_user_id  TEXT REFERENCES user (id),
  CHECK (referral_note IS NULL OR referral_source_id IS NOT NULL),
  CHECK ((outreach_stop IS NULL) = (outreach_stop_at IS NULL)),
  CHECK ((record_state = 'merged') = (merged_into_patient_id IS NOT NULL)),
  CHECK (merged_into_patient_id IS NULL OR merged_into_patient_id <> id)
) STRICT, WITHOUT ROWID;
CREATE UNIQUE INDEX patient_person ON patient (person_id);
CREATE INDEX patient_practice ON patient (practice_id);
CREATE INDEX patient_home_office ON patient (home_office_id);
CREATE INDEX patient_provider_of_record ON patient (provider_of_record_id);
CREATE INDEX patient_referral_source ON patient (referral_source_id);
CREATE INDEX patient_treatment_follow_up_user ON patient (treatment_follow_up_user_id);
CREATE INDEX patient_merged_into ON patient (merged_into_patient_id)
  WHERE merged_into_patient_id IS NOT NULL;

CREATE TRIGGER patient_merged_is_terminal
BEFORE UPDATE ON patient
WHEN OLD.record_state = 'merged' AND NEW.record_state <> 'merged'
BEGIN
  SELECT RAISE(ABORT, 'merged patient cannot change record state');
END;

CREATE TRIGGER patient_merged_target_must_be_active
BEFORE UPDATE ON patient
WHEN NEW.merged_into_patient_id IS NOT NULL
  AND NOT EXISTS (
    SELECT 1 FROM patient p
    WHERE p.id = NEW.merged_into_patient_id AND p.record_state = 'active')
BEGIN
  SELECT RAISE(ABORT, 'merge target patient must be active');
END;

CREATE TABLE patient_merge (
  id                 TEXT PRIMARY KEY,
  position           INTEGER NOT NULL UNIQUE CHECK (position >= 1),
  source_patient_id  TEXT NOT NULL UNIQUE REFERENCES patient (id),
  target_patient_id  TEXT NOT NULL REFERENCES patient (id),
  reason             TEXT NOT NULL CHECK (trim(reason) <> '' AND reason = trim(reason)),
  merged_at          TEXT NOT NULL CHECK (merged_at <> ''),
  command_id         TEXT NOT NULL REFERENCES command (id),
  CHECK (source_patient_id <> target_patient_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX patient_merge_target ON patient_merge (target_patient_id);
CREATE INDEX patient_merge_command ON patient_merge (command_id);

CREATE TRIGGER patient_merge_no_update
BEFORE UPDATE ON patient_merge
BEGIN
  SELECT RAISE(ABORT, 'patient merge is immutable');
END;

CREATE TRIGGER patient_merge_no_delete
BEFORE DELETE ON patient_merge
BEGIN
  SELECT RAISE(ABORT, 'patient merge is immutable');
END;

CREATE TRIGGER patient_merge_target_active
BEFORE INSERT ON patient_merge
BEGIN
  SELECT RAISE(ABORT, 'merge target patient must be active')
  WHERE NOT EXISTS (
    SELECT 1 FROM patient p
    WHERE p.id = NEW.target_patient_id AND p.record_state = 'active');
  SELECT RAISE(ABORT, 'merge source patient cannot be entered in error')
  WHERE EXISTS (
    SELECT 1 FROM patient p
    WHERE p.id = NEW.source_patient_id AND p.record_state = 'entered_in_error');
END;

CREATE TABLE recall_contact (
  id            TEXT PRIMARY KEY,
  position      INTEGER NOT NULL UNIQUE CHECK (position >= 1),
  patient_id    TEXT NOT NULL REFERENCES patient (id),
  purpose       TEXT NOT NULL CHECK (purpose IN ('recall', 'treatment', 'reactivation')),
  outcome       TEXT NOT NULL CHECK (outcome IN ('will_call', 'left_message', 'no_answer', 'declined', 'booked')),
  contacted_on  TEXT NOT NULL,
  recorded_at   TEXT NOT NULL,
  command_id    TEXT NOT NULL REFERENCES command (id)
) STRICT, WITHOUT ROWID;
CREATE INDEX recall_contact_patient ON recall_contact (patient_id);
CREATE INDEX recall_contact_command ON recall_contact (command_id);
CREATE INDEX recall_contact_contacted_on ON recall_contact (contacted_on);

CREATE TRIGGER recall_contact_no_update
BEFORE UPDATE ON recall_contact
BEGIN
  SELECT RAISE(ABORT, 'recall contact is immutable');
END;

CREATE TRIGGER recall_contact_no_delete
BEFORE DELETE ON recall_contact
BEGIN
  SELECT RAISE(ABORT, 'recall contact is immutable');
END;

CREATE TABLE patient_communication_preference (
  patient_id         TEXT PRIMARY KEY REFERENCES patient (id),
  preferred_channel  TEXT NOT NULL
                     CHECK (preferred_channel IN ('text', 'phone', 'email', 'mail')),
  allow_voicemail    INTEGER NOT NULL DEFAULT 1
                     CHECK (allow_voicemail IN (0, 1)),
  captured_on        TEXT NOT NULL
                     CHECK (captured_on GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'),
  captured_by        TEXT NOT NULL REFERENCES user (id),
  updated_at         TEXT NOT NULL CHECK (updated_at <> ''),
  command_id         TEXT NOT NULL REFERENCES command (id)
) STRICT, WITHOUT ROWID;
CREATE INDEX patient_communication_preference_captured_by
  ON patient_communication_preference (captured_by);
CREATE INDEX patient_communication_preference_command
  ON patient_communication_preference (command_id);

CREATE TABLE patient_marketing_consent_event (
  id           TEXT PRIMARY KEY,
  position     INTEGER NOT NULL UNIQUE CHECK (position >= 1),
  patient_id   TEXT NOT NULL REFERENCES patient (id),
  opted_out    INTEGER NOT NULL CHECK (opted_out IN (0, 1)),
  occurred_at  TEXT NOT NULL CHECK (occurred_at <> ''),
  recorded_by  TEXT NOT NULL REFERENCES user (id),
  command_id   TEXT NOT NULL REFERENCES command (id)
) STRICT, WITHOUT ROWID;
CREATE INDEX patient_marketing_consent_event_patient
  ON patient_marketing_consent_event (patient_id, position);
CREATE INDEX patient_marketing_consent_event_recorded_by
  ON patient_marketing_consent_event (recorded_by);
CREATE INDEX patient_marketing_consent_event_command
  ON patient_marketing_consent_event (command_id);

CREATE TRIGGER patient_marketing_consent_event_no_update
BEFORE UPDATE ON patient_marketing_consent_event
BEGIN
  SELECT RAISE(ABORT, 'marketing consent event is immutable');
END;

CREATE TRIGGER patient_marketing_consent_event_no_delete
BEFORE DELETE ON patient_marketing_consent_event
BEGIN
  SELECT RAISE(ABORT, 'marketing consent event is immutable');
END;

CREATE TABLE chart (
  id            TEXT PRIMARY KEY,
  patient_id    TEXT NOT NULL REFERENCES patient (id) ON DELETE RESTRICT,
  name          TEXT,
  role          TEXT NOT NULL CHECK (role IN ('office', 'imported', 'merged')),
  record_state  TEXT NOT NULL DEFAULT 'active'
                CHECK (record_state IN ('active', 'entered_in_error')),
  document_folder  TEXT NOT NULL,
  show_primary_teeth INTEGER NOT NULL DEFAULT 0
                     CHECK (show_primary_teeth IN (0, 1)),
  CHECK ((role = 'imported') = (name IS NOT NULL))
) STRICT, WITHOUT ROWID;
CREATE UNIQUE INDEX chart_one_office_role
  ON chart (patient_id) WHERE role = 'office';
CREATE INDEX chart_patient ON chart (patient_id);

CREATE TABLE responsible_party (
  id              TEXT PRIMARY KEY,
  patient_id      TEXT NOT NULL REFERENCES patient (id),
  person_id       TEXT NOT NULL REFERENCES person (id),
  effective_from  TEXT NOT NULL,
  effective_to    TEXT,
  CHECK (effective_to IS NULL OR effective_from < effective_to)
) STRICT, WITHOUT ROWID;
CREATE UNIQUE INDEX responsible_party_one_open
  ON responsible_party (patient_id) WHERE effective_to IS NULL;
CREATE INDEX responsible_party_patient ON responsible_party (patient_id);
CREATE INDEX responsible_party_person ON responsible_party (person_id);

CREATE TRIGGER responsible_party_no_overlap_insert
BEFORE INSERT ON responsible_party
BEGIN
  SELECT RAISE(ABORT, 'responsible party intervals overlap')
  WHERE EXISTS (
    SELECT 1 FROM responsible_party r
    WHERE r.patient_id = NEW.patient_id
      AND r.effective_from < COALESCE(NEW.effective_to, '9999-12-31')
      AND NEW.effective_from < COALESCE(r.effective_to, '9999-12-31'));
END;

CREATE TRIGGER responsible_party_no_overlap_update
BEFORE UPDATE ON responsible_party
BEGIN
  SELECT RAISE(ABORT, 'responsible party intervals overlap')
  WHERE EXISTS (
    SELECT 1 FROM responsible_party r
    WHERE r.patient_id = NEW.patient_id
      AND r.id <> NEW.id
      AND r.effective_from < COALESCE(NEW.effective_to, '9999-12-31')
      AND NEW.effective_from < COALESCE(r.effective_to, '9999-12-31'));
END;

CREATE TABLE provider (
  id             TEXT PRIMARY KEY,
  practice_id    TEXT NOT NULL REFERENCES practice (id),
  name           TEXT NOT NULL,
  terminated_on  TEXT,
  provider_role  TEXT CHECK (provider_role IS NULL OR provider_role IN ('dentist', 'hygienist')),
  user_id        TEXT UNIQUE REFERENCES user (id),
  npi            TEXT CHECK (npi IS NULL OR (length(npi) = 10 AND npi NOT GLOB '*[^0-9]*'))
) STRICT, WITHOUT ROWID;
CREATE INDEX provider_practice ON provider (practice_id);

CREATE TABLE provider_office (
  id              INTEGER PRIMARY KEY,
  provider_id     TEXT NOT NULL REFERENCES provider (id),
  office_id       TEXT NOT NULL REFERENCES office (id),
  effective_from  TEXT NOT NULL,
  effective_to    TEXT,
  CHECK (effective_to IS NULL OR effective_from < effective_to)
) STRICT;
CREATE INDEX provider_office_provider ON provider_office (provider_id);
CREATE INDEX provider_office_office ON provider_office (office_id);

CREATE TABLE operatory (
  id             TEXT PRIMARY KEY,
  office_id      TEXT NOT NULL REFERENCES office (id),
  name           TEXT NOT NULL,
  terminated_on  TEXT,
  kind           TEXT NOT NULL DEFAULT 'chair' CHECK (kind IN ('chair', 'note_lane'))
) STRICT, WITHOUT ROWID;
CREATE INDEX operatory_office ON operatory (office_id);

CREATE TABLE availability_rule (
  id              INTEGER PRIMARY KEY,
  office_id       TEXT NOT NULL REFERENCES office (id),
  provider_id     TEXT REFERENCES provider (id),
  operatory_id    TEXT REFERENCES operatory (id),
  weekday         INTEGER NOT NULL CHECK (weekday BETWEEN 0 AND 6),
  start_time      TEXT NOT NULL,
  end_time        TEXT NOT NULL,
  effective_from  TEXT NOT NULL,
  effective_to    TEXT,
  repeat_weeks    INTEGER NOT NULL DEFAULT 1 CHECK (repeat_weeks BETWEEN 1 AND 8),
  CHECK ((provider_id IS NOT NULL) + (operatory_id IS NOT NULL) <= 1),
  CHECK (start_time < end_time),
  CHECK (repeat_weeks = 1 OR CAST(strftime('%w', effective_from) AS INTEGER) = weekday)
) STRICT;
CREATE INDEX availability_rule_office ON availability_rule (office_id);
CREATE INDEX availability_rule_provider ON availability_rule (provider_id) WHERE provider_id IS NOT NULL;
CREATE INDEX availability_rule_operatory ON availability_rule (operatory_id) WHERE operatory_id IS NOT NULL;

CREATE TABLE appointment_type (
  id                 TEXT PRIMARY KEY,
  practice_id        TEXT NOT NULL REFERENCES practice (id),
  name               TEXT NOT NULL,
  color              TEXT NOT NULL,
  is_hidden          INTEGER NOT NULL DEFAULT 0 CHECK (is_hidden IN (0, 1)),
  is_emergency       INTEGER NOT NULL DEFAULT 0 CHECK (is_emergency IN (0, 1)),
  provider_role      TEXT CHECK (provider_role IS NULL OR provider_role IN ('dentist', 'hygienist')),
  default_minutes    INTEGER CHECK (default_minutes IS NULL OR (default_minutes > 0 AND default_minutes % 5 = 0)),
  exam_minutes       INTEGER CHECK (exam_minutes IS NULL OR (exam_minutes > 0 AND exam_minutes % 5 = 0)),
  procedure_code_id  TEXT REFERENCES procedurecode (id),
  CHECK (exam_minutes IS NULL OR provider_role IS 'hygienist'),
  UNIQUE (practice_id, name)
) STRICT, WITHOUT ROWID;
CREATE INDEX appointment_type_procedure_code
  ON appointment_type (procedure_code_id) WHERE procedure_code_id IS NOT NULL;

CREATE TABLE schedule_zone (
  id                   INTEGER PRIMARY KEY,
  office_id            TEXT NOT NULL REFERENCES office (id),
  provider_id          TEXT REFERENCES provider (id),
  operatory_id         TEXT REFERENCES operatory (id),
  appointment_type_id  TEXT NOT NULL REFERENCES appointment_type (id),
  weekday              INTEGER NOT NULL CHECK (weekday BETWEEN 0 AND 6),
  start_time           TEXT NOT NULL,
  end_time             TEXT NOT NULL,
  effective_from       TEXT NOT NULL,
  effective_to         TEXT,
  repeat_weeks         INTEGER NOT NULL DEFAULT 1 CHECK (repeat_weeks BETWEEN 1 AND 8),
  CHECK ((provider_id IS NOT NULL) + (operatory_id IS NOT NULL) = 1),
  CHECK (start_time < end_time),
  CHECK (repeat_weeks = 1 OR CAST(strftime('%w', effective_from) AS INTEGER) = weekday)
) STRICT;
CREATE INDEX schedule_zone_office ON schedule_zone (office_id);
CREATE INDEX schedule_zone_provider ON schedule_zone (provider_id) WHERE provider_id IS NOT NULL;
CREATE INDEX schedule_zone_operatory ON schedule_zone (operatory_id) WHERE operatory_id IS NOT NULL;

CREATE TABLE appointment (
  id                       TEXT PRIMARY KEY,
  chart_id                 TEXT NOT NULL REFERENCES chart (id),
  office_id                TEXT NOT NULL REFERENCES office (id),
  starts_local             TEXT NOT NULL,
  ends_local               TEXT NOT NULL,
  tz_id                    TEXT NOT NULL,
  tzdata_version           TEXT NOT NULL,
  start_utc_offset         TEXT NOT NULL,
  end_utc_offset           TEXT NOT NULL,
  time_review              INTEGER NOT NULL DEFAULT 0 CHECK (time_review IN (0, 1)),
  status                   TEXT NOT NULL DEFAULT 'scheduled'
                           CHECK (status IN ('scheduled', 'completed', 'cancelled', 'no-show')),
  confirmation             TEXT NOT NULL DEFAULT 'unconfirmed'
                           CHECK (confirmation IN ('unconfirmed', 'left message', 'confirmed')),
  flow                     TEXT NOT NULL DEFAULT 'none'
                           CHECK (flow IN ('none', 'arrived', 'seated', 'checked out')),
  asap                     INTEGER NOT NULL DEFAULT 0 CHECK (asap IN (0, 1)),
  replaces_appointment_id  TEXT REFERENCES appointment (id),
  appointment_type_id      TEXT REFERENCES appointment_type (id),
  source                   TEXT CHECK (source IS NULL OR source <> '')
) STRICT, WITHOUT ROWID;
CREATE INDEX appointment_chart ON appointment (chart_id);
CREATE INDEX appointment_chart_status_starts
  ON appointment (chart_id, status, starts_local, id);
CREATE INDEX appointment_office_status_starts
  ON appointment (office_id, status, starts_local, id);
CREATE INDEX appointment_asap_status_starts
  ON appointment (status, starts_local, id) WHERE asap = 1;
CREATE INDEX appointment_replaces
  ON appointment (replaces_appointment_id) WHERE replaces_appointment_id IS NOT NULL;

CREATE TABLE resource_reservation (
  id              INTEGER PRIMARY KEY,
  appointment_id  TEXT REFERENCES appointment (id),
  office_id       TEXT NOT NULL REFERENCES office (id),
  role            TEXT NOT NULL
                  CHECK (role IN ('operatory', 'dentist', 'hygienist', 'patient')),
  operatory_id    TEXT REFERENCES operatory (id),
  provider_id     TEXT REFERENCES provider (id),
  patient_id      TEXT REFERENCES patient (id),
  starts_at       TEXT NOT NULL,
  ends_at         TEXT NOT NULL,
  released_at     TEXT,
  created_command_id   TEXT NOT NULL REFERENCES command (id),
  released_command_id  TEXT REFERENCES command (id),
  source          TEXT CHECK (source IS NULL OR source <> ''),
  double_booked   INTEGER NOT NULL DEFAULT 0 CHECK (double_booked IN (0, 1)),
  CHECK (starts_at < ends_at),
  CHECK ((released_at IS NULL) = (released_command_id IS NULL)),
  CHECK ((operatory_id IS NOT NULL) + (provider_id IS NOT NULL) + (patient_id IS NOT NULL) = 1),
  CHECK ((role = 'operatory') = (operatory_id IS NOT NULL)),
  CHECK ((role = 'patient') = (patient_id IS NOT NULL)),
  CHECK (double_booked = 0 OR patient_id IS NULL)
) STRICT;
CREATE INDEX resource_reservation_appointment ON resource_reservation (appointment_id)
  WHERE appointment_id IS NOT NULL;
CREATE INDEX resource_reservation_office ON resource_reservation (office_id);
CREATE INDEX resource_reservation_active_office
  ON resource_reservation (office_id, starts_at, id) WHERE released_at IS NULL;
CREATE INDEX resource_reservation_active_operatory ON resource_reservation (operatory_id, starts_at)
  WHERE released_at IS NULL AND operatory_id IS NOT NULL;
CREATE INDEX resource_reservation_active_operatory_ends
  ON resource_reservation (operatory_id, ends_at, starts_at)
  WHERE released_at IS NULL AND operatory_id IS NOT NULL;
CREATE INDEX resource_reservation_active_provider ON resource_reservation (provider_id, starts_at)
  WHERE released_at IS NULL AND provider_id IS NOT NULL;
CREATE INDEX resource_reservation_active_provider_ends
  ON resource_reservation (provider_id, ends_at, starts_at)
  WHERE released_at IS NULL AND provider_id IS NOT NULL;
CREATE INDEX resource_reservation_active_patient ON resource_reservation (patient_id, starts_at)
  WHERE released_at IS NULL AND patient_id IS NOT NULL;
CREATE INDEX resource_reservation_active_patient_ends
  ON resource_reservation (patient_id, ends_at, starts_at)
  WHERE released_at IS NULL AND patient_id IS NOT NULL;
CREATE INDEX resource_reservation_created_command ON resource_reservation (created_command_id);
CREATE INDEX resource_reservation_released_command ON resource_reservation (released_command_id)
  WHERE released_command_id IS NOT NULL;

CREATE TRIGGER resource_reservation_no_overlap_insert
BEFORE INSERT ON resource_reservation
WHEN NEW.released_at IS NULL AND NEW.source IS NULL AND NEW.double_booked = 0
BEGIN
  SELECT RAISE(ABORT, 'resource already reserved')
  WHERE EXISTS (
    SELECT 1 FROM resource_reservation r
    WHERE r.released_at IS NULL
      AND r.starts_at < NEW.ends_at AND NEW.starts_at < r.ends_at
      AND (   (r.operatory_id IS NOT NULL AND r.operatory_id = NEW.operatory_id)
           OR (r.provider_id  IS NOT NULL AND r.provider_id  = NEW.provider_id)
           OR (r.patient_id   IS NOT NULL AND r.patient_id   = NEW.patient_id)));
END;

CREATE TRIGGER resource_reservation_no_overlap_update
BEFORE UPDATE ON resource_reservation
WHEN NEW.released_at IS NULL AND NEW.source IS NULL AND NEW.double_booked = 0
BEGIN
  SELECT RAISE(ABORT, 'resource already reserved')
  WHERE EXISTS (
    SELECT 1 FROM resource_reservation r
    WHERE r.released_at IS NULL
      AND r.id <> NEW.id
      AND r.starts_at < NEW.ends_at AND NEW.starts_at < r.ends_at
      AND (   (r.operatory_id IS NOT NULL AND r.operatory_id = NEW.operatory_id)
           OR (r.provider_id  IS NOT NULL AND r.provider_id  = NEW.provider_id)
           OR (r.patient_id   IS NOT NULL AND r.patient_id   = NEW.patient_id)));
END;

CREATE TABLE appointment_type_operatory (
  appointment_type_id  TEXT NOT NULL REFERENCES appointment_type (id),
  operatory_id         TEXT NOT NULL REFERENCES operatory (id),
  PRIMARY KEY (appointment_type_id, operatory_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX appointment_type_operatory_operatory ON appointment_type_operatory (operatory_id);

CREATE TRIGGER resource_reservation_capable_operatory_insert
BEFORE INSERT ON resource_reservation
WHEN NEW.role = 'operatory' AND NEW.appointment_id IS NOT NULL AND NEW.released_at IS NULL
BEGIN
  SELECT RAISE(ABORT, 'operatory_not_capable')
  WHERE EXISTS (
    SELECT 1 FROM appointment
    JOIN appointment_type_operatory ON appointment_type_operatory.appointment_type_id = appointment.appointment_type_id
    WHERE appointment.id = NEW.appointment_id)
  AND NOT EXISTS (
    SELECT 1 FROM appointment
    JOIN appointment_type_operatory ON appointment_type_operatory.appointment_type_id = appointment.appointment_type_id
    WHERE appointment.id = NEW.appointment_id AND appointment_type_operatory.operatory_id = NEW.operatory_id);
END;

CREATE TRIGGER resource_reservation_capable_operatory_update
BEFORE UPDATE OF operatory_id, appointment_id, released_at ON resource_reservation
WHEN NEW.role = 'operatory' AND NEW.appointment_id IS NOT NULL AND NEW.released_at IS NULL
BEGIN
  SELECT RAISE(ABORT, 'operatory_not_capable')
  WHERE EXISTS (
    SELECT 1 FROM appointment
    JOIN appointment_type_operatory ON appointment_type_operatory.appointment_type_id = appointment.appointment_type_id
    WHERE appointment.id = NEW.appointment_id)
  AND NOT EXISTS (
    SELECT 1 FROM appointment
    JOIN appointment_type_operatory ON appointment_type_operatory.appointment_type_id = appointment.appointment_type_id
    WHERE appointment.id = NEW.appointment_id AND appointment_type_operatory.operatory_id = NEW.operatory_id);
END;

CREATE TABLE appointment_event (
  id                     TEXT PRIMARY KEY,
  position               INTEGER NOT NULL UNIQUE CHECK (position >= 1),
  appointment_id         TEXT NOT NULL REFERENCES appointment (id),
  type                   TEXT NOT NULL
                         CHECK (type IN ('confirmed', 'left message', 'arrived', 'seated',
                                         'checked out', 'cancelled', 'no-show', 'rescheduled',
                                         'completed', 'booked', 'unconfirmed',
                                         'tz_recomputed', 'undone')),
  occurred_at            TEXT NOT NULL,
  user_id                TEXT NOT NULL REFERENCES user (id),
  reason                 TEXT,
  initiator              TEXT CHECK (initiator IS NULL OR initiator IN ('patient', 'office')),
  command_id             TEXT NOT NULL REFERENCES command (id),
  prev_starts_local      TEXT,
  prev_ends_local        TEXT,
  prev_start_utc_offset  TEXT,
  prev_end_utc_offset    TEXT,
  new_starts_local       TEXT,
  new_ends_local         TEXT,
  new_start_utc_offset   TEXT,
  new_end_utc_offset     TEXT,
  prev_tz_id             TEXT,
  prev_tzdata_version    TEXT,
  new_tz_id              TEXT,
  new_tzdata_version     TEXT,
  undoes_event_id        TEXT REFERENCES appointment_event (id),
  CHECK (CASE type
    WHEN 'rescheduled' THEN
          prev_starts_local IS NOT NULL AND prev_ends_local IS NOT NULL
      AND prev_start_utc_offset IS NOT NULL AND prev_end_utc_offset IS NOT NULL
      AND new_starts_local IS NOT NULL AND new_ends_local IS NOT NULL
      AND new_start_utc_offset IS NOT NULL AND new_end_utc_offset IS NOT NULL
      AND prev_tz_id IS NOT NULL AND prev_tzdata_version IS NOT NULL
      AND new_tz_id IS NOT NULL AND new_tzdata_version IS NOT NULL
      AND undoes_event_id IS NULL
    WHEN 'tz_recomputed' THEN
          prev_start_utc_offset IS NOT NULL AND prev_end_utc_offset IS NOT NULL
      AND new_start_utc_offset IS NOT NULL AND new_end_utc_offset IS NOT NULL
      AND prev_starts_local IS NULL AND prev_ends_local IS NULL
      AND new_starts_local IS NULL AND new_ends_local IS NULL
      AND prev_tz_id IS NULL AND prev_tzdata_version IS NULL
      AND new_tz_id IS NULL AND new_tzdata_version IS NULL
      AND undoes_event_id IS NULL
    WHEN 'undone' THEN
          prev_starts_local IS NULL AND prev_ends_local IS NULL
      AND prev_start_utc_offset IS NULL AND prev_end_utc_offset IS NULL
      AND new_starts_local IS NULL AND new_ends_local IS NULL
      AND new_start_utc_offset IS NULL AND new_end_utc_offset IS NULL
      AND prev_tz_id IS NULL AND prev_tzdata_version IS NULL
      AND new_tz_id IS NULL AND new_tzdata_version IS NULL
      AND undoes_event_id IS NOT NULL
    ELSE
          prev_starts_local IS NULL AND prev_ends_local IS NULL
      AND prev_start_utc_offset IS NULL AND prev_end_utc_offset IS NULL
      AND new_starts_local IS NULL AND new_ends_local IS NULL
      AND new_start_utc_offset IS NULL AND new_end_utc_offset IS NULL
      AND prev_tz_id IS NULL AND prev_tzdata_version IS NULL
      AND new_tz_id IS NULL AND new_tzdata_version IS NULL
      AND undoes_event_id IS NULL
    END)
) STRICT, WITHOUT ROWID;
CREATE INDEX appointment_event_appointment_type_position
  ON appointment_event (appointment_id, type, position);
CREATE INDEX appointment_event_type_occurred
  ON appointment_event (type, occurred_at, appointment_id);
CREATE INDEX appointment_event_user ON appointment_event (user_id);
CREATE INDEX appointment_event_command ON appointment_event (command_id);
CREATE UNIQUE INDEX appointment_event_undoes
  ON appointment_event (undoes_event_id) WHERE undoes_event_id IS NOT NULL;

CREATE TRIGGER appointment_event_no_update
BEFORE UPDATE ON appointment_event
BEGIN
  SELECT RAISE(ABORT, 'appointment event is immutable');
END;

CREATE TRIGGER appointment_event_no_delete
BEFORE DELETE ON appointment_event
BEGIN
  SELECT RAISE(ABORT, 'appointment event is immutable');
END;

CREATE TABLE appointment_reliability_excuse (
  id              TEXT PRIMARY KEY,
  position        INTEGER NOT NULL UNIQUE CHECK (position >= 1),
  appointment_id  TEXT NOT NULL REFERENCES appointment (id),
  target_event_id TEXT NOT NULL REFERENCES appointment_event (id),
  excused         INTEGER NOT NULL CHECK (excused IN (0, 1)),
  reason          TEXT NOT NULL CHECK (length(trim(reason)) > 0),
  user_id         TEXT NOT NULL REFERENCES user (id),
  command_id      TEXT NOT NULL REFERENCES command (id),
  occurred_at     TEXT NOT NULL
) STRICT, WITHOUT ROWID;
CREATE INDEX appointment_reliability_excuse_target
  ON appointment_reliability_excuse (target_event_id, position DESC);
CREATE INDEX appointment_reliability_excuse_appointment
  ON appointment_reliability_excuse (appointment_id);
CREATE INDEX appointment_reliability_excuse_command
  ON appointment_reliability_excuse (command_id);

CREATE TRIGGER appointment_reliability_excuse_no_update
BEFORE UPDATE ON appointment_reliability_excuse
BEGIN
  SELECT RAISE(ABORT, 'reliability excuse is immutable');
END;

CREATE TRIGGER appointment_reliability_excuse_no_delete
BEFORE DELETE ON appointment_reliability_excuse
BEGIN
  SELECT RAISE(ABORT, 'reliability excuse is immutable');
END;

CREATE TABLE appointment_reliability_override (
  id              TEXT PRIMARY KEY,
  appointment_id  TEXT NOT NULL REFERENCES appointment (id),
  override_kind   TEXT NOT NULL
                  CHECK (override_kind IN ('accommodation', 'clinical_urgency', 'staff_exception')),
  reason          TEXT NOT NULL CHECK (trim(reason) <> ''),
  user_id         TEXT NOT NULL REFERENCES user (id),
  command_id      TEXT NOT NULL REFERENCES command (id),
  occurred_at     TEXT NOT NULL CHECK (occurred_at <> '')
) STRICT, WITHOUT ROWID;
CREATE INDEX appointment_reliability_override_appointment
  ON appointment_reliability_override (appointment_id);
CREATE INDEX appointment_reliability_override_user
  ON appointment_reliability_override (user_id);
CREATE INDEX appointment_reliability_override_command
  ON appointment_reliability_override (command_id);

CREATE TRIGGER appointment_reliability_override_no_update
BEFORE UPDATE ON appointment_reliability_override
BEGIN
  SELECT RAISE(ABORT, 'appointment reliability override is immutable');
END;

CREATE TRIGGER appointment_reliability_override_no_delete
BEFORE DELETE ON appointment_reliability_override
BEGIN
  SELECT RAISE(ABORT, 'appointment reliability override is immutable');
END;

CREATE TABLE procedurecode (
  id           TEXT PRIMARY KEY,
  practice_id  TEXT NOT NULL REFERENCES practice (id),
  code         TEXT NOT NULL CHECK (code <> ''),
  treatment_area  TEXT CHECK (treatment_area IN ('none', 'mouth', 'arch', 'quadrant', 'sextant',
                                                 'tooth', 'tooth_range', 'surface')),
  surface_count   INTEGER CHECK (surface_count BETWEEN 1 AND 5),
  chart_effect    TEXT CHECK (chart_effect IN ('restoration', 'sealant', 'crown', 'veneer',
                                               'root_canal', 'post_core', 'bridge_retainer',
                                               'pontic', 'implant', 'extraction')),
  history_kind    TEXT CHECK (history_kind IN ('prophy', 'srp', 'exam', 'bitewings', 'full_mouth',
                                               'panoramic', 'periapical')),
  UNIQUE (practice_id, code)
) STRICT, WITHOUT ROWID;

CREATE TABLE procedurecode_revision (
  procedure_code_id  TEXT NOT NULL REFERENCES procedurecode (id),
  edition            INTEGER NOT NULL CHECK (edition BETWEEN 1 AND 9999),
  effective_from     TEXT NOT NULL CHECK (effective_from = printf('%04d-01-01', edition)),
  description        TEXT NOT NULL,
  is_retired         INTEGER NOT NULL DEFAULT 0 CHECK (is_retired IN (0, 1)),
  PRIMARY KEY (procedure_code_id, effective_from)
) STRICT, WITHOUT ROWID;

CREATE TABLE procedurecode_replacement (
  retired_code_id      TEXT NOT NULL REFERENCES procedurecode (id),
  replacement_code_id  TEXT NOT NULL REFERENCES procedurecode (id),
  PRIMARY KEY (retired_code_id, replacement_code_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX procedurecode_replacement_replacement
  ON procedurecode_replacement (replacement_code_id);

CREATE TABLE fee_schedule (
  id           TEXT PRIMARY KEY,
  practice_id  TEXT NOT NULL REFERENCES practice (id),
  name         TEXT NOT NULL,
  is_hidden    INTEGER NOT NULL DEFAULT 0 CHECK (is_hidden IN (0, 1))
) STRICT, WITHOUT ROWID;
CREATE INDEX fee_schedule_practice ON fee_schedule (practice_id);

CREATE TABLE fee (
  id                 INTEGER PRIMARY KEY,
  fee_schedule_id    TEXT NOT NULL REFERENCES fee_schedule (id),
  procedure_code_id  TEXT NOT NULL REFERENCES procedurecode (id),
  office_id          TEXT REFERENCES office (id),
  provider_id        TEXT REFERENCES provider (id),
  effective_from     TEXT NOT NULL,
  amount_cents       INTEGER CHECK (amount_cents IS NULL OR amount_cents >= 0)
) STRICT;
CREATE INDEX fee_procedure_code ON fee (procedure_code_id);
CREATE INDEX fee_office ON fee (office_id) WHERE office_id IS NOT NULL;
CREATE INDEX fee_provider ON fee (provider_id) WHERE provider_id IS NOT NULL;
CREATE UNIQUE INDEX fee_one_per_scope_and_date
  ON fee (fee_schedule_id, procedure_code_id, COALESCE(office_id, ''), COALESCE(provider_id, ''), effective_from);

CREATE TABLE chart_event (
  id              TEXT PRIMARY KEY,
  chart_id        TEXT NOT NULL REFERENCES chart (id),
  stream_type     TEXT NOT NULL
                  CHECK (stream_type IN ('procedure', 'finding', 'note', 'treatment_plan',
                                         'allergy', 'medication', 'problem', 'family_history',
                                         'history_review', 'prescription', 'perio_exam',
                                         'ortho_case', 'document', 'claim',
                                         'risk_flag', 'vital_sign', 'lab_case')),
  stream_id       TEXT NOT NULL,
  stream_seq      INTEGER NOT NULL CHECK (stream_seq >= 1),
  position        INTEGER NOT NULL UNIQUE CHECK (position >= 1),
  type            TEXT NOT NULL,
  schema_version  INTEGER NOT NULL CHECK (schema_version >= 1),
  payload         TEXT NOT NULL CHECK (json_valid(payload)),
  recorded_at     TEXT NOT NULL,
  user_id         TEXT NOT NULL REFERENCES user (id),
  command_id      TEXT NOT NULL REFERENCES command (id),
  hash_alg        TEXT NOT NULL,
  prev_hash       TEXT,
  hash            TEXT NOT NULL,
  UNIQUE (stream_type, stream_id, stream_seq),
  CHECK ((stream_seq = 1) = (prev_hash IS NULL))
) STRICT, WITHOUT ROWID;
CREATE INDEX chart_event_chart_stream_type
  ON chart_event (chart_id, stream_type, type, stream_id, position);
CREATE INDEX chart_event_stream_type_recorded
  ON chart_event (stream_type, type, recorded_at, stream_id);
CREATE INDEX chart_event_stream_id_type_pos
  ON chart_event (stream_type, stream_id, type, position);
CREATE INDEX chart_event_user ON chart_event (user_id);
CREATE INDEX chart_event_command ON chart_event (command_id);

CREATE TRIGGER chart_event_no_update
BEFORE UPDATE ON chart_event
BEGIN
  SELECT RAISE(ABORT, 'chart event is immutable');
END;

CREATE TRIGGER chart_event_no_delete
BEFORE DELETE ON chart_event
BEGIN
  SELECT RAISE(ABORT, 'chart event is immutable');
END;

CREATE TRIGGER chart_event_one_chart_per_stream
BEFORE INSERT ON chart_event
BEGIN
  SELECT RAISE(ABORT, 'stream belongs to another chart')
  WHERE EXISTS (
    SELECT 1 FROM chart_event e
    WHERE e.stream_type = NEW.stream_type
      AND e.stream_id = NEW.stream_id
      AND e.chart_id <> NEW.chart_id);
END;

CREATE TABLE procedure (
  id                 TEXT PRIMARY KEY,
  chart_id           TEXT NOT NULL REFERENCES chart (id),
  procedure_code_id  TEXT NOT NULL REFERENCES procedurecode (id),
  code_edition       TEXT NOT NULL CHECK (code_edition <> ''),
  service_date       TEXT NOT NULL,
  provider_id        TEXT NOT NULL REFERENCES provider (id),
  office_id          TEXT NOT NULL REFERENCES office (id),
  status             TEXT NOT NULL CHECK (status IN ('completed', 'entered_in_error')),
  fee_cents          INTEGER CHECK (fee_cents IS NULL OR fee_cents >= 0),
  material           TEXT CHECK (material IN ('amalgam', 'composite', 'gold', 'porcelain_ceramic',
                                              'porcelain_fused_to_metal', 'glass_ionomer',
                                              'temporary', 'unknown')),
  alloy              TEXT CHECK (alloy IN ('high_noble', 'noble', 'base')),
  missing_reason     TEXT CHECK (missing_reason IN ('periodontal', 'caries', 'trauma', 'unknown',
                                                    'other')),
  last_event_id      TEXT NOT NULL REFERENCES chart_event (id),
  CHECK (alloy IS NULL OR COALESCE(material IN ('gold', 'porcelain_fused_to_metal'), 0))
) STRICT, WITHOUT ROWID;
CREATE INDEX procedure_chart ON procedure (chart_id);
CREATE INDEX procedure_procedure_code ON procedure (procedure_code_id);
CREATE INDEX procedure_provider ON procedure (provider_id);
CREATE INDEX procedure_office ON procedure (office_id);
CREATE INDEX procedure_last_event ON procedure (last_event_id);

CREATE TABLE finding (
  id             TEXT PRIMARY KEY,
  chart_id       TEXT NOT NULL REFERENCES chart (id),
  finding_type   TEXT NOT NULL
                 CHECK (finding_type IN ('existing_restoration', 'existing_sealant', 'existing_crown',
                                         'existing_veneer', 'existing_root_canal', 'existing_post_core',
                                         'existing_implant', 'existing_bridge_retainer',
                                         'existing_pontic', 'existing_other', 'existing_denture_full',
                                         'existing_denture_partial', 'caries',
                                         'defective_restoration', 'fracture', 'impacted', 'unerupted',
                                         'periapical_lesion', 'condition_other', 'missing', 'present')),
  observed_on    TEXT NOT NULL,
  recorded_at    TEXT NOT NULL,
  status         TEXT NOT NULL CHECK (status IN ('recorded', 'resolved', 'entered_in_error')),
  resolved_on    TEXT,
  material       TEXT CHECK (material IN ('amalgam', 'composite', 'gold', 'porcelain_ceramic',
                                          'porcelain_fused_to_metal', 'glass_ionomer', 'temporary',
                                          'unknown')),
  alloy          TEXT CHECK (alloy IN ('high_noble', 'noble', 'base')),
  label          TEXT,
  missing_reason TEXT CHECK (missing_reason IN ('extracted', 'congenital', 'exfoliated', 'periodontal',
                                                'caries', 'trauma', 'unknown', 'other')),
  last_event_id  TEXT NOT NULL REFERENCES chart_event (id),
  CHECK (material IS NULL
         OR finding_type IN ('existing_restoration', 'existing_crown', 'existing_veneer')),
  CHECK (alloy IS NULL OR COALESCE(material IN ('gold', 'porcelain_fused_to_metal'), 0)),
  CHECK (finding_type NOT IN ('existing_other', 'condition_other')
         OR (label IS NOT NULL AND label <> '')),
  CHECK (missing_reason IS NULL OR finding_type = 'missing'),
  CHECK (status <> 'resolved' OR resolved_on IS NOT NULL),
  CHECK (status <> 'recorded' OR resolved_on IS NULL)
) STRICT, WITHOUT ROWID;
CREATE INDEX finding_chart ON finding (chart_id);
CREATE INDEX finding_last_event ON finding (last_event_id);

CREATE TABLE anatomical_target (
  id                INTEGER PRIMARY KEY,
  procedure_id      TEXT REFERENCES procedure (id),
  finding_id        TEXT REFERENCES finding (id),
  plan_item_id      TEXT REFERENCES treatment_plan_item (id),
  numbering_system  TEXT,
  tooth             TEXT,
  surfaces          TEXT,
  region_kind       TEXT CHECK (region_kind IN ('arch', 'quadrant', 'sextant', 'whole_mouth')),
  region            TEXT,
  last_event_id     TEXT NOT NULL REFERENCES chart_event (id),
  CHECK ((procedure_id IS NOT NULL) + (finding_id IS NOT NULL) + (plan_item_id IS NOT NULL) = 1),
  CHECK ((tooth IS NOT NULL) + (region_kind IS NOT NULL) = 1),
  CHECK (surfaces IS NULL OR tooth IS NOT NULL),
  CHECK ((region IS NOT NULL) = (COALESCE(region_kind, 'whole_mouth') <> 'whole_mouth')),
  CHECK (numbering_system IS NOT NULL OR COALESCE(region_kind, '') = 'whole_mouth')
) STRICT;
CREATE INDEX anatomical_target_procedure ON anatomical_target (procedure_id) WHERE procedure_id IS NOT NULL;
CREATE INDEX anatomical_target_finding ON anatomical_target (finding_id) WHERE finding_id IS NOT NULL;
CREATE INDEX anatomical_target_plan_item ON anatomical_target (plan_item_id) WHERE plan_item_id IS NOT NULL;
CREATE INDEX anatomical_target_last_event ON anatomical_target (last_event_id);

CREATE TABLE account (
  id           TEXT PRIMARY KEY,
  practice_id  TEXT NOT NULL REFERENCES practice (id),
  role         TEXT NOT NULL
               CHECK (role IN ('accounts_receivable', 'undeposited_funds', 'bank', 'production',
                               'fee_income', 'contractual_write_off', 'discount',
                               'sales_tax_payable', 'patient_credit', 'unapplied_payer_funds',
                               'opening_balance_equity')),
  name         TEXT NOT NULL,
  UNIQUE (practice_id, role)
) STRICT, WITHOUT ROWID;

CREATE TABLE journal_entry (
  id           TEXT PRIMARY KEY,
  practice_id  TEXT NOT NULL REFERENCES practice (id),
  occurred_on  TEXT NOT NULL,
  entered_at   TEXT NOT NULL,
  entered_by   TEXT NOT NULL REFERENCES user (id),
  reverses_id  TEXT REFERENCES journal_entry (id),
  state        TEXT NOT NULL DEFAULT 'standing'
               CHECK (state IN ('standing', 'reversed', 'reversal')),
  source           TEXT,
  cutoff_on        TEXT,
  historical_kind  TEXT CHECK (
    historical_kind IS NULL OR (
      (source IS NOT NULL OR reverses_id IS NOT NULL) AND historical_kind IN (
        'charge',
        'contractual_write_off',
        'adjustment',
        'patient_payment',
        'insurance_payment',
        'patient_refund',
        'insurance_recoupment',
        'balance_transfer'
      )
    )
  ),
  line_count       INTEGER NOT NULL CHECK (line_count >= 2),
  command_id       TEXT NOT NULL REFERENCES command (id)
) STRICT, WITHOUT ROWID;
CREATE INDEX journal_entry_practice_occurred ON journal_entry (practice_id, occurred_on, id);
CREATE INDEX journal_entry_command ON journal_entry (command_id);
CREATE INDEX journal_entry_practice_historical_occurred
  ON journal_entry (practice_id, historical_kind, occurred_on, id)
  WHERE historical_kind IS NOT NULL;

CREATE TABLE journal_line (
  id                     INTEGER PRIMARY KEY,
  entry_id               TEXT NOT NULL REFERENCES journal_entry (id) ON DELETE RESTRICT,
  account_id             TEXT NOT NULL REFERENCES account (id),
  office_id              TEXT NOT NULL REFERENCES office (id),
  chart_id               TEXT REFERENCES chart (id),
  procedure_id           TEXT REFERENCES procedure (id),
  provider_id            TEXT REFERENCES provider (id),
  claim_id               TEXT REFERENCES claim (id),
  responsible_person_id  TEXT REFERENCES person (id),
  debit_cents            INTEGER NOT NULL CHECK (debit_cents >= 0),
  credit_cents           INTEGER NOT NULL CHECK (credit_cents >= 0),
  CHECK (debit_cents = 0 OR credit_cents = 0),
  CHECK (debit_cents > 0 OR credit_cents > 0)
) STRICT;
CREATE INDEX journal_line_entry ON journal_line (entry_id);
CREATE INDEX journal_line_account ON journal_line (account_id);
CREATE INDEX journal_line_office ON journal_line (office_id);
CREATE INDEX journal_line_chart ON journal_line (chart_id) WHERE chart_id IS NOT NULL;
CREATE INDEX journal_line_procedure ON journal_line (procedure_id) WHERE procedure_id IS NOT NULL;
CREATE INDEX journal_line_provider ON journal_line (provider_id) WHERE provider_id IS NOT NULL;
CREATE INDEX journal_line_claim ON journal_line (claim_id) WHERE claim_id IS NOT NULL;
CREATE INDEX journal_line_responsible_person
  ON journal_line (responsible_person_id) WHERE responsible_person_id IS NOT NULL;
CREATE INDEX journal_line_responsible_account_chart
  ON journal_line (responsible_person_id, account_id, chart_id)
  WHERE responsible_person_id IS NOT NULL;

CREATE TRIGGER journal_entry_no_update
BEFORE UPDATE ON journal_entry
WHEN NEW.id <> OLD.id
  OR NEW.practice_id <> OLD.practice_id
  OR NEW.occurred_on <> OLD.occurred_on
  OR NEW.entered_at <> OLD.entered_at
  OR NEW.entered_by <> OLD.entered_by
  OR NEW.reverses_id IS NOT OLD.reverses_id
  OR NEW.source IS NOT OLD.source
  OR NEW.cutoff_on IS NOT OLD.cutoff_on
  OR NEW.historical_kind IS NOT OLD.historical_kind
  OR NEW.line_count <> OLD.line_count
  OR NEW.command_id <> OLD.command_id
  OR NEW.state = OLD.state
BEGIN
  SELECT RAISE(ABORT, 'posted journal entry is immutable');
END;

CREATE TRIGGER journal_entry_no_delete
BEFORE DELETE ON journal_entry
BEGIN
  SELECT RAISE(ABORT, 'posted journal entry is immutable');
END;

CREATE TRIGGER journal_line_no_update
BEFORE UPDATE ON journal_line
BEGIN
  SELECT RAISE(ABORT, 'posted journal line is immutable');
END;

CREATE TRIGGER journal_line_no_delete
BEFORE DELETE ON journal_line
BEGIN
  SELECT RAISE(ABORT, 'posted journal line is immutable');
END;

CREATE TRIGGER journal_line_entry_full
BEFORE INSERT ON journal_line
BEGIN
  SELECT RAISE(ABORT, 'entry already has all its lines')
  WHERE (SELECT COUNT(*) FROM journal_line WHERE entry_id = NEW.entry_id)
     >= (SELECT line_count FROM journal_entry WHERE id = NEW.entry_id);
END;

CREATE VIEW unbalanced_entries AS
SELECT e.id AS entry_id,
       e.line_count,
       COUNT(l.id) AS actual_lines,
       COALESCE(SUM(l.debit_cents), 0)  AS debit_cents,
       COALESCE(SUM(l.credit_cents), 0) AS credit_cents
FROM journal_entry e
LEFT JOIN journal_line l ON l.entry_id = e.id
GROUP BY e.id
HAVING COUNT(l.id) <> e.line_count
    OR COALESCE(SUM(l.debit_cents), 0) <> COALESCE(SUM(l.credit_cents), 0);

ALTER TABLE practice ADD COLUMN default_fee_schedule_id TEXT REFERENCES fee_schedule (id);
CREATE INDEX practice_default_fee_schedule
  ON practice (default_fee_schedule_id) WHERE default_fee_schedule_id IS NOT NULL;

ALTER TABLE office ADD COLUMN default_fee_schedule_id TEXT REFERENCES fee_schedule (id);
CREATE INDEX office_default_fee_schedule
  ON office (default_fee_schedule_id) WHERE default_fee_schedule_id IS NOT NULL;

ALTER TABLE provider ADD COLUMN fee_schedule_id TEXT REFERENCES fee_schedule (id);
CREATE INDEX provider_fee_schedule
  ON provider (fee_schedule_id) WHERE fee_schedule_id IS NOT NULL;

ALTER TABLE chart ADD COLUMN fee_schedule_override_id TEXT REFERENCES fee_schedule (id)
  CHECK (fee_schedule_override_id IS NULL OR role = 'office');
CREATE INDEX chart_fee_schedule_override
  ON chart (fee_schedule_override_id) WHERE fee_schedule_override_id IS NOT NULL;

ALTER TABLE procedurecode ADD COLUMN is_taxed INTEGER NOT NULL DEFAULT 0 CHECK (is_taxed IN (0, 1));
ALTER TABLE procedurecode ADD COLUMN coverage_category TEXT
  CHECK (coverage_category IS NULL OR coverage_category IN (
    'diagnostic', 'xray', 'preventive', 'restorative', 'crowns',
    'endodontics', 'periodontics', 'prosthodontics', 'oral_surgery',
    'orthodontics', 'adjunctive', 'implants'
  ));

CREATE TABLE discount_plan (
  id                     TEXT PRIMARY KEY,
  practice_id            TEXT NOT NULL REFERENCES practice (id),
  name                   TEXT NOT NULL,
  fee_schedule_id        TEXT NOT NULL REFERENCES fee_schedule (id),
  annual_max_cents       INTEGER CHECK (annual_max_cents IS NULL OR annual_max_cents >= 0),
  discount_percent       INTEGER NOT NULL DEFAULT 0 CHECK (discount_percent BETWEEN 0 AND 100),
  fee_procedure_code_id  TEXT REFERENCES procedurecode (id),
  fee_provider_id        TEXT REFERENCES provider (id),
  CHECK ((fee_procedure_code_id IS NULL) = (fee_provider_id IS NULL))
) STRICT, WITHOUT ROWID;
CREATE INDEX discount_plan_practice ON discount_plan (practice_id);
CREATE INDEX discount_plan_fee_schedule ON discount_plan (fee_schedule_id);
CREATE INDEX discount_plan_fee_procedure_code ON discount_plan (fee_procedure_code_id);
CREATE INDEX discount_plan_fee_provider ON discount_plan (fee_provider_id);

CREATE TABLE frequency_category_code (
  id                 INTEGER PRIMARY KEY,
  category           TEXT NOT NULL
                     CHECK (category IN ('exam', 'xray', 'prophy', 'fluoride', 'perio',
                                         'limited_exam', 'pa', 'crown')),
  procedure_code_id  TEXT NOT NULL REFERENCES procedurecode (id),
  UNIQUE (category, procedure_code_id)
) STRICT;
CREATE INDEX frequency_category_code_procedure_code ON frequency_category_code (procedure_code_id);

CREATE TABLE discount_plan_frequency_limit (
  id                INTEGER PRIMARY KEY,
  discount_plan_id  TEXT NOT NULL REFERENCES discount_plan (id),
  category          TEXT NOT NULL
                    CHECK (category IN ('exam', 'xray', 'prophy', 'fluoride', 'perio',
                                        'limited_exam', 'pa', 'crown')),
  max_per_year      INTEGER NOT NULL CHECK (max_per_year >= 0),
  UNIQUE (discount_plan_id, category)
) STRICT;

CREATE TABLE discount_plan_subscription (
  id                TEXT PRIMARY KEY,
  chart_id          TEXT NOT NULL REFERENCES chart (id),
  discount_plan_id  TEXT NOT NULL REFERENCES discount_plan (id),
  effective_from    TEXT NOT NULL,
  effective_to      TEXT,
  fee_procedure_id  TEXT REFERENCES procedure (id),
  CHECK (effective_to IS NULL OR effective_from < effective_to)
) STRICT, WITHOUT ROWID;
CREATE INDEX discount_plan_subscription_chart ON discount_plan_subscription (chart_id);
CREATE INDEX discount_plan_subscription_plan ON discount_plan_subscription (discount_plan_id);
CREATE INDEX discount_plan_subscription_fee_procedure ON discount_plan_subscription (fee_procedure_id);

CREATE TABLE receipt (
  id                TEXT PRIMARY KEY,
  office_id         TEXT NOT NULL REFERENCES office (id),
  payer_kind        TEXT NOT NULL CHECK (payer_kind IN ('person', 'carrier')),
  payer_person_id   TEXT REFERENCES person (id),
  payer_carrier_id  TEXT REFERENCES carrier (id),
  method            TEXT NOT NULL CHECK (method IN ('cash', 'check', 'card', 'hsa', 'eft', 'other', 'financing')),
  source            TEXT,
  amount_cents      INTEGER NOT NULL CHECK (amount_cents > 0),
  received_at       TEXT NOT NULL,
  command_id        TEXT NOT NULL REFERENCES command (id),
  CHECK ((payer_kind = 'person') = (payer_person_id IS NOT NULL)),
  CHECK ((payer_kind = 'carrier') = (payer_carrier_id IS NOT NULL)),
  CHECK ((method = 'financing') = (source IS NOT NULL)),
  CHECK (source IS NULL OR source <> '')
) STRICT, WITHOUT ROWID;
CREATE INDEX receipt_office ON receipt (office_id);
CREATE INDEX receipt_payer_person ON receipt (payer_person_id) WHERE payer_person_id IS NOT NULL;
CREATE INDEX receipt_command ON receipt (command_id);

CREATE TABLE allocation (
  id            TEXT PRIMARY KEY,
  position      INTEGER NOT NULL UNIQUE CHECK (position >= 1),
  receipt_id    TEXT NOT NULL REFERENCES receipt (id),
  procedure_id  TEXT NOT NULL REFERENCES procedure (id),
  amount_cents  INTEGER NOT NULL CHECK (amount_cents > 0),
  command_id    TEXT NOT NULL REFERENCES command (id),
  reversed_by_command_id  TEXT REFERENCES command (id),
  reversal_reason         TEXT,
  CHECK ((reversed_by_command_id IS NULL) = (reversal_reason IS NULL)),
  CHECK (reversal_reason IS NULL OR reversal_reason <> '')
) STRICT, WITHOUT ROWID;
CREATE INDEX allocation_receipt ON allocation (receipt_id);
CREATE INDEX allocation_procedure ON allocation (procedure_id);
CREATE INDEX allocation_command ON allocation (command_id);
CREATE INDEX allocation_reversed_by_command ON allocation (reversed_by_command_id) WHERE reversed_by_command_id IS NOT NULL;

CREATE TABLE refund (
  id            TEXT PRIMARY KEY,
  receipt_id    TEXT NOT NULL REFERENCES receipt (id),
  amount_cents  INTEGER NOT NULL CHECK (amount_cents > 0),
  method        TEXT NOT NULL CHECK (method IN ('cash', 'check', 'card', 'hsa', 'eft', 'other', 'financing')),
  reason        TEXT NOT NULL CHECK (reason <> ''),
  command_id    TEXT NOT NULL REFERENCES command (id)
) STRICT, WITHOUT ROWID;
CREATE INDEX refund_receipt ON refund (receipt_id);
CREATE INDEX refund_command ON refund (command_id);

CREATE TABLE recoupment (
  id            TEXT PRIMARY KEY,
  position      INTEGER NOT NULL UNIQUE CHECK (position >= 1),
  claim_id      TEXT NOT NULL,
  procedure_id  TEXT NOT NULL,
  office_id     TEXT NOT NULL REFERENCES office (id),
  method        TEXT NOT NULL CHECK (method IN ('check', 'eft')),
  amount_cents  INTEGER NOT NULL CHECK (amount_cents > 0),
  reason_code   TEXT CHECK (reason_code IS NULL OR reason_code <> ''),
  reason        TEXT NOT NULL CHECK (reason <> ''),
  command_id    TEXT NOT NULL REFERENCES command (id),
  FOREIGN KEY (claim_id, procedure_id) REFERENCES claim_line (claim_id, procedure_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX recoupment_claim ON recoupment (claim_id);
CREATE INDEX recoupment_procedure ON recoupment (procedure_id);
CREATE INDEX recoupment_office ON recoupment (office_id);
CREATE INDEX recoupment_command ON recoupment (command_id);

CREATE TRIGGER recoupment_no_update
BEFORE UPDATE ON recoupment
BEGIN
  SELECT RAISE(ABORT, 'recoupment is immutable');
END;

CREATE TRIGGER recoupment_no_delete
BEFORE DELETE ON recoupment
BEGIN
  SELECT RAISE(ABORT, 'recoupment is immutable');
END;

CREATE TABLE deposit (
  id                 TEXT PRIMARY KEY,
  office_id          TEXT NOT NULL REFERENCES office (id),
  kind               TEXT NOT NULL CHECK (kind IN ('bank', 'card')),
  amount_cents       INTEGER NOT NULL CHECK (amount_cents > 0),
  undeposited_cents  INTEGER NOT NULL,
  reason             TEXT CHECK (reason IS NULL OR reason <> ''),
  entry_id           TEXT NOT NULL UNIQUE REFERENCES journal_entry (id),
  command_id         TEXT NOT NULL REFERENCES command (id),
  CHECK (amount_cents = undeposited_cents OR reason IS NOT NULL)
) STRICT, WITHOUT ROWID;
CREATE INDEX deposit_office ON deposit (office_id);
CREATE INDEX deposit_command ON deposit (command_id);

CREATE TABLE patient_adjustment (
  id            TEXT PRIMARY KEY,
  entry_id      TEXT NOT NULL REFERENCES journal_entry (id),
  patient_id    TEXT NOT NULL REFERENCES patient (id),
  office_id     TEXT NOT NULL REFERENCES office (id),
  amount_cents  INTEGER NOT NULL CHECK (amount_cents <> 0),
  reason        TEXT NOT NULL CHECK (trim(reason) <> '' AND reason = trim(reason)),
  front_desk    INTEGER NOT NULL CHECK (front_desk IN (0, 1)),
  command_id    TEXT NOT NULL REFERENCES command (id)
) STRICT, WITHOUT ROWID;
CREATE UNIQUE INDEX patient_adjustment_entry ON patient_adjustment (entry_id);
CREATE INDEX patient_adjustment_patient ON patient_adjustment (patient_id);
CREATE INDEX patient_adjustment_office ON patient_adjustment (office_id);
CREATE INDEX patient_adjustment_command ON patient_adjustment (command_id);

CREATE TRIGGER patient_adjustment_no_update
BEFORE UPDATE ON patient_adjustment
BEGIN
  SELECT RAISE(ABORT, 'patient adjustment is immutable');
END;

CREATE TRIGGER patient_adjustment_no_delete
BEFORE DELETE ON patient_adjustment
BEGIN
  SELECT RAISE(ABORT, 'patient adjustment is immutable');
END;

CREATE TABLE payment_plan (
  id                     TEXT PRIMARY KEY,
  position               INTEGER NOT NULL UNIQUE CHECK (position >= 1),
  chart_id               TEXT NOT NULL REFERENCES chart (id),
  responsible_person_id  TEXT NOT NULL REFERENCES person (id),
  total_cents            INTEGER NOT NULL CHECK (total_cents > 0),
  started_on             TEXT NOT NULL,
  command_id             TEXT NOT NULL REFERENCES command (id),
  ended_on               TEXT,
  end_reason             TEXT CHECK (end_reason IS NULL OR end_reason <> ''),
  ended_by_command_id    TEXT REFERENCES command (id),
  CHECK ((ended_on IS NULL) = (ended_by_command_id IS NULL)),
  CHECK ((ended_on IS NULL) = (end_reason IS NULL))
) STRICT, WITHOUT ROWID;
CREATE UNIQUE INDEX payment_plan_one_open
  ON payment_plan (responsible_person_id) WHERE ended_on IS NULL;
CREATE INDEX payment_plan_chart ON payment_plan (chart_id);
CREATE INDEX payment_plan_command ON payment_plan (command_id);
CREATE INDEX payment_plan_ended_by_command
  ON payment_plan (ended_by_command_id) WHERE ended_by_command_id IS NOT NULL;

CREATE TABLE payment_plan_installment (
  payment_plan_id  TEXT NOT NULL REFERENCES payment_plan (id),
  position         INTEGER NOT NULL CHECK (position >= 1),
  kind             TEXT NOT NULL CHECK (kind IN ('down', 'monthly')),
  due_on           TEXT NOT NULL,
  amount_cents     INTEGER NOT NULL CHECK (amount_cents > 0),
  PRIMARY KEY (payment_plan_id, position)
) STRICT, WITHOUT ROWID;

CREATE TRIGGER payment_plan_no_delete
BEFORE DELETE ON payment_plan
BEGIN
  SELECT RAISE(ABORT, 'payment plan cannot be deleted');
END;

CREATE TRIGGER payment_plan_installment_no_update
BEFORE UPDATE ON payment_plan_installment
BEGIN
  SELECT RAISE(ABORT, 'payment plan installment is immutable');
END;

CREATE TRIGGER payment_plan_installment_no_delete
BEFORE DELETE ON payment_plan_installment
BEGIN
  SELECT RAISE(ABORT, 'payment plan installment is immutable');
END;

CREATE TABLE period_close (
  id                TEXT PRIMARY KEY,
  position          INTEGER NOT NULL UNIQUE CHECK (position >= 1),
  kind              TEXT NOT NULL CHECK (kind IN ('close', 'reopen')),
  closed_through    TEXT NOT NULL,
  previous_through  TEXT,
  reason            TEXT CHECK (reason IS NULL OR length(reason) >= 10),
  occurred_at       TEXT NOT NULL,
  user_id           TEXT NOT NULL REFERENCES user (id),
  command_id        TEXT NOT NULL UNIQUE REFERENCES command (id),
  CHECK (kind = 'reopen' OR previous_through IS NULL OR previous_through <= closed_through),
  CHECK (kind = 'close' OR (reason IS NOT NULL AND previous_through IS NOT NULL
                            AND closed_through < previous_through))
) STRICT, WITHOUT ROWID;
CREATE INDEX period_close_user ON period_close (user_id);

CREATE TRIGGER period_close_no_update
BEFORE UPDATE ON period_close
BEGIN
  SELECT RAISE(ABORT, 'period close history is immutable');
END;

CREATE TRIGGER period_close_no_delete
BEFORE DELETE ON period_close
BEGIN
  SELECT RAISE(ABORT, 'period close history is immutable');
END;

CREATE TABLE period_close_item (
  close_id      TEXT NOT NULL REFERENCES period_close (id),
  position      INTEGER NOT NULL CHECK (position >= 1),
  kind          TEXT NOT NULL CHECK (kind IN (
    'deposit_difference', 'unapplied_payer_money', 'unbilled_procedure'
  )),
  office_id     TEXT NOT NULL REFERENCES office (id),
  deposit_kind  TEXT CHECK (deposit_kind IS NULL OR deposit_kind IN ('bank', 'card')),
  receipt_id    TEXT REFERENCES receipt (id),
  procedure_id  TEXT REFERENCES procedure (id),
  cents         INTEGER NOT NULL,
  PRIMARY KEY (close_id, position),
  CHECK (
    (kind = 'deposit_difference'
       AND deposit_kind IS NOT NULL AND receipt_id IS NULL AND procedure_id IS NULL)
    OR (kind = 'unapplied_payer_money'
       AND deposit_kind IS NULL AND receipt_id IS NOT NULL AND procedure_id IS NULL)
    OR (kind = 'unbilled_procedure'
       AND deposit_kind IS NULL AND receipt_id IS NULL AND procedure_id IS NOT NULL)
  )
) STRICT, WITHOUT ROWID;
CREATE INDEX period_close_item_office ON period_close_item (office_id);
CREATE INDEX period_close_item_receipt ON period_close_item (receipt_id) WHERE receipt_id IS NOT NULL;
CREATE INDEX period_close_item_procedure
  ON period_close_item (procedure_id) WHERE procedure_id IS NOT NULL;

CREATE TRIGGER period_close_item_needs_an_override
BEFORE INSERT ON period_close_item
WHEN NOT EXISTS (
  SELECT 1 FROM period_close
  WHERE id = NEW.close_id AND kind = 'close' AND reason IS NOT NULL
)
BEGIN
  SELECT RAISE(ABORT, 'a close item belongs to a close with an override reason');
END;

CREATE TRIGGER period_close_item_no_update
BEFORE UPDATE ON period_close_item
BEGIN
  SELECT RAISE(ABORT, 'period close history is immutable');
END;

CREATE TRIGGER period_close_item_no_delete
BEFORE DELETE ON period_close_item
BEGIN
  SELECT RAISE(ABORT, 'period close history is immutable');
END;

CREATE TABLE allergy (
  id             TEXT PRIMARY KEY,
  chart_id       TEXT NOT NULL REFERENCES chart (id),
  allergen       TEXT NOT NULL CHECK (allergen <> ''),
  reaction       TEXT,
  status         TEXT NOT NULL CHECK (status IN ('active', 'inactive', 'entered_in_error')),
  last_event_id  TEXT NOT NULL REFERENCES chart_event (id)
) STRICT, WITHOUT ROWID;
CREATE INDEX allergy_chart ON allergy (chart_id);
CREATE INDEX allergy_last_event ON allergy (last_event_id);

CREATE TABLE medication (
  id             TEXT PRIMARY KEY,
  chart_id       TEXT NOT NULL REFERENCES chart (id),
  name           TEXT NOT NULL CHECK (name <> ''),
  dosage         TEXT,
  source         TEXT CHECK (source IS NULL OR source <> ''),
  status         TEXT NOT NULL CHECK (status IN ('active', 'inactive', 'entered_in_error')),
  last_event_id  TEXT NOT NULL REFERENCES chart_event (id)
) STRICT, WITHOUT ROWID;
CREATE INDEX medication_chart ON medication (chart_id);
CREATE INDEX medication_last_event ON medication (last_event_id);

CREATE TABLE problem (
  id             TEXT PRIMARY KEY,
  chart_id       TEXT NOT NULL REFERENCES chart (id),
  name           TEXT NOT NULL CHECK (name <> ''),
  note           TEXT,
  status         TEXT NOT NULL CHECK (status IN ('active', 'inactive', 'entered_in_error')),
  last_event_id  TEXT NOT NULL REFERENCES chart_event (id)
) STRICT, WITHOUT ROWID;
CREATE INDEX problem_chart ON problem (chart_id);
CREATE INDEX problem_last_event ON problem (last_event_id);

CREATE TABLE risk_flag (
  id             TEXT PRIMARY KEY,
  chart_id       TEXT NOT NULL REFERENCES chart (id),
  flag           TEXT NOT NULL CHECK (flag IN ('asa', 'pregnancy', 'premedication', 'anticoagulant',
                                               'bisphosphonate', 'immunosuppression',
                                               'prosthetic_joint', 'tobacco', 'diabetes')),
  detail         TEXT,
  status         TEXT NOT NULL CHECK (status IN ('active', 'inactive', 'entered_in_error')),
  last_event_id  TEXT NOT NULL REFERENCES chart_event (id)
) STRICT, WITHOUT ROWID;
CREATE INDEX risk_flag_chart ON risk_flag (chart_id);
CREATE INDEX risk_flag_last_event ON risk_flag (last_event_id);
CREATE UNIQUE INDEX risk_flag_one_active ON risk_flag (chart_id, flag) WHERE status = 'active';

CREATE TABLE vital_sign (
  id               TEXT PRIMARY KEY,
  chart_id         TEXT NOT NULL REFERENCES chart (id),
  blood_pressure   TEXT NOT NULL CHECK (blood_pressure <> ''),
  pulse            TEXT,
  status           TEXT NOT NULL CHECK (status IN ('active', 'inactive', 'entered_in_error')),
  last_event_id    TEXT NOT NULL REFERENCES chart_event (id)
) STRICT, WITHOUT ROWID;
CREATE INDEX vital_sign_chart ON vital_sign (chart_id);
CREATE INDEX vital_sign_last_event ON vital_sign (last_event_id);

CREATE TABLE medical_history_acknowledgment (
  id                  TEXT PRIMARY KEY,
  position            INTEGER NOT NULL UNIQUE CHECK (position >= 1),
  chart_id            TEXT NOT NULL REFERENCES chart (id),
  patient_id          TEXT NOT NULL REFERENCES patient (id),
  signer_name         TEXT NOT NULL CHECK (trim(signer_name) <> '' AND signer_name = trim(signer_name)),
  signer_person_id    TEXT REFERENCES person (id),
  signed_on           TEXT NOT NULL CHECK (signed_on GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'),
  acknowledged_at     TEXT NOT NULL CHECK (acknowledged_at <> ''),
  recorded_by_user_id TEXT NOT NULL REFERENCES user (id),
  appointment_id      TEXT REFERENCES appointment (id),
  note                TEXT CHECK (note IS NULL OR (trim(note) <> '' AND note = trim(note))),
  command_id          TEXT NOT NULL REFERENCES command (id)
) STRICT, WITHOUT ROWID;
CREATE INDEX medical_history_acknowledgment_chart ON medical_history_acknowledgment (chart_id);
CREATE INDEX medical_history_acknowledgment_patient ON medical_history_acknowledgment (patient_id);
CREATE INDEX medical_history_acknowledgment_signer_person ON medical_history_acknowledgment (signer_person_id)
  WHERE signer_person_id IS NOT NULL;
CREATE INDEX medical_history_acknowledgment_recorded_by ON medical_history_acknowledgment (recorded_by_user_id);
CREATE INDEX medical_history_acknowledgment_appointment ON medical_history_acknowledgment (appointment_id)
  WHERE appointment_id IS NOT NULL;
CREATE INDEX medical_history_acknowledgment_command ON medical_history_acknowledgment (command_id);

CREATE TRIGGER medical_history_acknowledgment_chart_matches_patient
BEFORE INSERT ON medical_history_acknowledgment
BEGIN
  SELECT RAISE(ABORT, 'medical history acknowledgment chart must belong to the patient')
  WHERE NOT EXISTS (
    SELECT 1 FROM chart
    WHERE chart.id = NEW.chart_id
      AND chart.patient_id = NEW.patient_id
      AND chart.role = 'office'
  );
END;

CREATE TRIGGER medical_history_acknowledgment_no_update
BEFORE UPDATE ON medical_history_acknowledgment
BEGIN
  SELECT RAISE(ABORT, 'medical history acknowledgment is immutable');
END;

CREATE TRIGGER medical_history_acknowledgment_no_delete
BEFORE DELETE ON medical_history_acknowledgment
BEGIN
  SELECT RAISE(ABORT, 'medical history acknowledgment is immutable');
END;

CREATE TABLE note (
  id                        TEXT PRIMARY KEY,
  chart_id                  TEXT NOT NULL REFERENCES chart (id),
  body                      TEXT NOT NULL CHECK (body <> ''),
  revision_event_id         TEXT NOT NULL REFERENCES chart_event (id),
  signed_event_id           TEXT REFERENCES chart_event (id),
  signed_revision_event_id  TEXT REFERENCES chart_event (id),
  last_event_id             TEXT NOT NULL REFERENCES chart_event (id),
  CHECK ((signed_event_id IS NULL) = (signed_revision_event_id IS NULL))
) STRICT, WITHOUT ROWID;
CREATE INDEX note_chart ON note (chart_id);
CREATE INDEX note_revision_event ON note (revision_event_id);
CREATE INDEX note_signed_event ON note (signed_event_id) WHERE signed_event_id IS NOT NULL;
CREATE INDEX note_unsigned_chart ON note (chart_id) WHERE signed_event_id IS NULL;
CREATE INDEX note_signed_revision_event
  ON note (signed_revision_event_id) WHERE signed_revision_event_id IS NOT NULL;
CREATE INDEX note_last_event ON note (last_event_id);

CREATE TABLE treatment_plan (
  id             TEXT PRIMARY KEY,
  chart_id       TEXT NOT NULL REFERENCES chart (id),
  last_event_id  TEXT NOT NULL REFERENCES chart_event (id)
) STRICT, WITHOUT ROWID;
CREATE INDEX treatment_plan_chart ON treatment_plan (chart_id);
CREATE INDEX treatment_plan_last_event ON treatment_plan (last_event_id);

CREATE TABLE treatment_plan_version (
  id              TEXT PRIMARY KEY,
  plan_id         TEXT NOT NULL REFERENCES treatment_plan (id),
  version_number  INTEGER NOT NULL CHECK (version_number >= 1),
  label           TEXT NOT NULL,
  status          TEXT NOT NULL CHECK (status IN ('current', 'superseded')),
  last_event_id   TEXT NOT NULL REFERENCES chart_event (id),
  UNIQUE (plan_id, version_number)
) STRICT, WITHOUT ROWID;
CREATE INDEX treatment_plan_version_last_event ON treatment_plan_version (last_event_id);
CREATE UNIQUE INDEX treatment_plan_version_one_current
  ON treatment_plan_version (plan_id) WHERE status = 'current';

CREATE TABLE treatment_plan_item (
  id                 TEXT PRIMARY KEY,
  version_id         TEXT NOT NULL REFERENCES treatment_plan_version (id),
  procedure_code_id  TEXT NOT NULL REFERENCES procedurecode (id),
  phase              INTEGER NOT NULL CHECK (phase >= 1),
  status             TEXT NOT NULL CHECK (status IN ('proposed', 'accepted', 'declined')),
  material           TEXT CHECK (material IN ('amalgam', 'composite', 'gold', 'porcelain_ceramic',
                                              'porcelain_fused_to_metal', 'glass_ionomer',
                                              'temporary', 'unknown')),
  alloy              TEXT CHECK (alloy IN ('high_noble', 'noble', 'base')),
  referred           INTEGER NOT NULL DEFAULT 0 CHECK (referred IN (0, 1)),
  alternative_to_item_id TEXT REFERENCES treatment_plan_item (id)
                         CHECK (alternative_to_item_id <> id),
  longevity_note     TEXT CHECK (longevity_note <> ''),
  last_event_id      TEXT NOT NULL REFERENCES chart_event (id),
  CHECK (alloy IS NULL OR COALESCE(material IN ('gold', 'porcelain_fused_to_metal'), 0))
) STRICT, WITHOUT ROWID;
CREATE INDEX treatment_plan_item_version ON treatment_plan_item (version_id);
CREATE INDEX treatment_plan_item_alternative_to
  ON treatment_plan_item (alternative_to_item_id) WHERE alternative_to_item_id IS NOT NULL;
CREATE INDEX treatment_plan_item_procedure_code ON treatment_plan_item (procedure_code_id);
CREATE INDEX treatment_plan_item_last_event ON treatment_plan_item (last_event_id);

CREATE TABLE treatment_plan_item_acceptance (
  id             TEXT PRIMARY KEY,
  position       INTEGER NOT NULL UNIQUE CHECK (position >= 1),
  plan_item_id   TEXT NOT NULL REFERENCES treatment_plan_item (id),
  decision       TEXT NOT NULL CHECK (decision IN ('accepted', 'declined')),
  reason         TEXT,
  follow_up_on   TEXT,
  estimate_id    TEXT REFERENCES estimate (id),
  last_event_id  TEXT NOT NULL REFERENCES chart_event (id)
) STRICT, WITHOUT ROWID;
CREATE INDEX treatment_plan_item_acceptance_item ON treatment_plan_item_acceptance (plan_item_id);
CREATE INDEX treatment_plan_item_acceptance_estimate ON treatment_plan_item_acceptance (estimate_id);
CREATE INDEX treatment_plan_item_acceptance_last_event ON treatment_plan_item_acceptance (last_event_id);

CREATE TABLE treatment_plan_phase (
  plan_id        TEXT NOT NULL REFERENCES treatment_plan (id),
  phase          INTEGER NOT NULL CHECK (phase >= 1),
  target_on      TEXT NOT NULL,
  last_event_id  TEXT NOT NULL REFERENCES chart_event (id),
  PRIMARY KEY (plan_id, phase)
) STRICT, WITHOUT ROWID;
CREATE INDEX treatment_plan_phase_last_event ON treatment_plan_phase (last_event_id);

CREATE TABLE procedure_plan_item (
  procedure_id   TEXT PRIMARY KEY REFERENCES procedure (id),
  plan_item_id   TEXT NOT NULL REFERENCES treatment_plan_item (id),
  last_event_id  TEXT NOT NULL REFERENCES chart_event (id)
) STRICT, WITHOUT ROWID;
CREATE INDEX procedure_plan_item_plan_item ON procedure_plan_item (plan_item_id);
CREATE INDEX procedure_plan_item_last_event ON procedure_plan_item (last_event_id);
CREATE TRIGGER procedure_plan_item_one_live_completion
BEFORE INSERT ON procedure_plan_item
BEGIN
  SELECT RAISE(ABORT, 'plan item already has a live procedure')
  WHERE EXISTS (
    SELECT 1 FROM procedure_plan_item link
    JOIN procedure ON procedure.id = link.procedure_id
    WHERE link.plan_item_id = NEW.plan_item_id
      AND procedure.status <> 'entered_in_error');
END;

CREATE TABLE appointment_item (
  id              TEXT PRIMARY KEY,
  position        INTEGER NOT NULL UNIQUE CHECK (position >= 1),
  appointment_id  TEXT NOT NULL REFERENCES appointment (id),
  plan_item_id    TEXT REFERENCES treatment_plan_item (id),
  procedure_id    TEXT REFERENCES procedure (id),
  CHECK ((plan_item_id IS NOT NULL) + (procedure_id IS NOT NULL) = 1)
) STRICT, WITHOUT ROWID;
CREATE INDEX appointment_item_appointment ON appointment_item (appointment_id);
CREATE INDEX appointment_item_plan_item ON appointment_item (plan_item_id) WHERE plan_item_id IS NOT NULL;
CREATE INDEX appointment_item_procedure ON appointment_item (procedure_id) WHERE procedure_id IS NOT NULL;

CREATE TABLE good_faith_estimate (
  id                  TEXT PRIMARY KEY,
  position            INTEGER NOT NULL UNIQUE CHECK (position >= 1),
  appointment_id      TEXT NOT NULL REFERENCES appointment (id),
  chart_id            TEXT NOT NULL REFERENCES chart (id),
  office_id           TEXT NOT NULL REFERENCES office (id),
  patient_name        TEXT NOT NULL CHECK (trim(patient_name) <> ''),
  patient_birth_date  TEXT NOT NULL,
  practice_name       TEXT NOT NULL,
  billing_npi         TEXT NOT NULL,
  tax_id              TEXT NOT NULL,
  office_address      TEXT NOT NULL,
  primary_service     TEXT NOT NULL,
  scheduled_on        TEXT NOT NULL,
  service_on          TEXT NOT NULL,
  due_on              TEXT,
  provided_on         TEXT NOT NULL,
  total_cents         INTEGER NOT NULL CHECK (total_cents >= 0),
  command_id          TEXT NOT NULL REFERENCES command (id),
  CHECK (service_on >= scheduled_on),
  CHECK (due_on IS NULL OR (due_on > scheduled_on AND due_on <= service_on)),
  CHECK (provided_on >= scheduled_on)
) STRICT, WITHOUT ROWID;
CREATE INDEX good_faith_estimate_appointment ON good_faith_estimate (appointment_id);
CREATE INDEX good_faith_estimate_chart ON good_faith_estimate (chart_id);
CREATE INDEX good_faith_estimate_command ON good_faith_estimate (command_id);

CREATE TABLE good_faith_estimate_item (
  estimate_id   TEXT NOT NULL REFERENCES good_faith_estimate (id),
  position      INTEGER NOT NULL CHECK (position >= 1),
  kind          TEXT NOT NULL CHECK (kind IN ('visit', 'separate')),
  plan_item_id  TEXT NOT NULL REFERENCES treatment_plan_item (id),
  code          TEXT NOT NULL,
  description   TEXT NOT NULL,
  tooth         TEXT,
  fee_cents     INTEGER CHECK (fee_cents >= 0),
  CHECK ((kind = 'visit') = (fee_cents IS NOT NULL)),
  PRIMARY KEY (estimate_id, position)
) STRICT, WITHOUT ROWID;
CREATE INDEX good_faith_estimate_item_plan_item ON good_faith_estimate_item (plan_item_id);

CREATE TRIGGER good_faith_estimate_no_update
BEFORE UPDATE ON good_faith_estimate
BEGIN
  SELECT RAISE(ABORT, 'good faith estimate is immutable');
END;

CREATE TRIGGER good_faith_estimate_no_delete
BEFORE DELETE ON good_faith_estimate
BEGIN
  SELECT RAISE(ABORT, 'good faith estimate is immutable');
END;

CREATE TRIGGER good_faith_estimate_item_no_update
BEFORE UPDATE ON good_faith_estimate_item
BEGIN
  SELECT RAISE(ABORT, 'good faith estimate is immutable');
END;

CREATE TRIGGER good_faith_estimate_item_no_delete
BEFORE DELETE ON good_faith_estimate_item
BEGIN
  SELECT RAISE(ABORT, 'good faith estimate is immutable');
END;

CREATE TABLE carrier (
  id           TEXT PRIMARY KEY,
  practice_id  TEXT NOT NULL REFERENCES practice (id),
  name         TEXT NOT NULL CHECK (name <> ''),
  UNIQUE (practice_id, name)
) STRICT, WITHOUT ROWID;

CREATE TABLE insurance_plan (
  id                       TEXT PRIMARY KEY,
  practice_id              TEXT NOT NULL REFERENCES practice (id),
  carrier_id               TEXT NOT NULL REFERENCES carrier (id),
  name                     TEXT NOT NULL CHECK (name <> ''),
  fee_schedule_id          TEXT REFERENCES fee_schedule (id),
  allowed_fee_schedule_id  TEXT REFERENCES fee_schedule (id),
  deductible_kind          TEXT NOT NULL DEFAULT 'unknown'
                           CHECK (deductible_kind IN ('unknown', 'unlimited', 'amount')),
  deductible_cents         INTEGER CHECK (deductible_cents IS NULL OR deductible_cents >= 0),
  coinsurance_kind         TEXT NOT NULL DEFAULT 'unknown'
                           CHECK (coinsurance_kind IN ('unknown', 'percent')),
  coinsurance_percent      INTEGER CHECK (coinsurance_percent IS NULL OR coinsurance_percent BETWEEN 0 AND 100),
  annual_max_kind          TEXT NOT NULL DEFAULT 'unknown'
                           CHECK (annual_max_kind IN ('unknown', 'unlimited', 'amount')),
  annual_max_cents         INTEGER CHECK (annual_max_cents IS NULL OR annual_max_cents >= 0),
  family_annual_max_cents  INTEGER CHECK (family_annual_max_cents IS NULL OR family_annual_max_cents >= 0),
  benefit_year_start_month INTEGER NOT NULL DEFAULT 1 CHECK (benefit_year_start_month BETWEEN 1 AND 12),
  is_medicaid              INTEGER NOT NULL DEFAULT 0 CHECK (is_medicaid IN (0, 1)),
  filing_limit_days        INTEGER CHECK (filing_limit_days IS NULL OR filing_limit_days > 0),
  predetermination_turnaround_days INTEGER CHECK (predetermination_turnaround_days IS NULL OR predetermination_turnaround_days > 0),
  perio_maintenance_wait_weeks INTEGER NOT NULL DEFAULT 8 CHECK (perio_maintenance_wait_weeks >= 0),
  plan_kind                TEXT NOT NULL DEFAULT 'ppo' CHECK (plan_kind IN ('ppo', 'dhmo')),
  monthly_capitation_cents INTEGER CHECK (monthly_capitation_cents IS NULL OR monthly_capitation_cents >= 0),
  CHECK ((deductible_kind = 'amount') = (deductible_cents IS NOT NULL)),
  CHECK ((coinsurance_kind = 'percent') = (coinsurance_percent IS NOT NULL)),
  CHECK ((annual_max_kind = 'amount') = (annual_max_cents IS NOT NULL)),
  CHECK (plan_kind = 'dhmo' OR monthly_capitation_cents IS NULL)
) STRICT, WITHOUT ROWID;
CREATE INDEX insurance_plan_practice ON insurance_plan (practice_id);
CREATE INDEX insurance_plan_carrier ON insurance_plan (carrier_id);
CREATE INDEX insurance_plan_fee_schedule ON insurance_plan (fee_schedule_id) WHERE fee_schedule_id IS NOT NULL;
CREATE INDEX insurance_plan_allowed_fee_schedule ON insurance_plan (allowed_fee_schedule_id) WHERE allowed_fee_schedule_id IS NOT NULL;

CREATE TABLE insurance_plan_office_fee_schedule (
  insurance_plan_id        TEXT NOT NULL REFERENCES insurance_plan (id),
  office_id                TEXT NOT NULL REFERENCES office (id),
  allowed_fee_schedule_id  TEXT NOT NULL REFERENCES fee_schedule (id),
  PRIMARY KEY (insurance_plan_id, office_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX insurance_plan_office_fee_schedule_office
  ON insurance_plan_office_fee_schedule (office_id);
CREATE INDEX insurance_plan_office_fee_schedule_schedule
  ON insurance_plan_office_fee_schedule (allowed_fee_schedule_id);

CREATE TABLE insurance_plan_frequency_limit (
  id                 INTEGER PRIMARY KEY,
  insurance_plan_id  TEXT NOT NULL REFERENCES insurance_plan (id),
  category           TEXT NOT NULL
                     CHECK (category IN ('exam', 'xray', 'prophy', 'fluoride', 'perio',
                                         'limited_exam', 'pa', 'crown')),
  max_count          INTEGER NOT NULL CHECK (max_count >= 1),
  window_months      INTEGER NOT NULL CHECK (window_months >= 1),
  same_tooth         INTEGER NOT NULL DEFAULT 0 CHECK (same_tooth IN (0, 1)),
  UNIQUE (insurance_plan_id, category)
) STRICT;

CREATE TABLE insurance_plan_category_coinsurance (
  insurance_plan_id    TEXT NOT NULL REFERENCES insurance_plan (id),
  category             TEXT NOT NULL
                       CHECK (category IN (
                         'diagnostic', 'xray', 'preventive', 'restorative', 'crowns',
                         'endodontics', 'periodontics', 'prosthodontics', 'oral_surgery',
                         'orthodontics', 'adjunctive', 'implants'
                       )),
  coinsurance_percent  INTEGER NOT NULL CHECK (coinsurance_percent BETWEEN 0 AND 100),
  deductible_applies   INTEGER NOT NULL DEFAULT 1 CHECK (deductible_applies IN (0, 1)),
  PRIMARY KEY (insurance_plan_id, category)
) STRICT, WITHOUT ROWID;

CREATE TABLE provider_plan_network (
  provider_id        TEXT NOT NULL REFERENCES provider (id),
  insurance_plan_id  TEXT NOT NULL REFERENCES insurance_plan (id),
  in_network         INTEGER NOT NULL CHECK (in_network IN (0, 1)),
  PRIMARY KEY (provider_id, insurance_plan_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX provider_plan_network_plan ON provider_plan_network (insurance_plan_id);

CREATE TABLE insurance_plan_attachment_rule (
  insurance_plan_id  TEXT NOT NULL REFERENCES insurance_plan (id),
  procedure_code_id  TEXT NOT NULL REFERENCES procedurecode (id),
  required_kinds     TEXT NOT NULL
                     CHECK (required_kinds IN ('perio_or_narrative', 'radiograph', 'narrative', 'perio_chart')),
  PRIMARY KEY (insurance_plan_id, procedure_code_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX insurance_plan_attachment_rule_code
  ON insurance_plan_attachment_rule (procedure_code_id);

CREATE TABLE coverage (
  id                    TEXT PRIMARY KEY,
  chart_id              TEXT NOT NULL REFERENCES chart (id),
  insurance_plan_id     TEXT NOT NULL REFERENCES insurance_plan (id),
  subscriber_person_id  TEXT NOT NULL REFERENCES person (id),
  subscriber_relationship  TEXT NOT NULL
                        CHECK (subscriber_relationship IN ('self', 'spouse', 'child', 'other')),
  member_id             TEXT CHECK (member_id IS NULL OR member_id <> ''),
  group_number          TEXT CHECK (group_number IS NULL OR group_number <> ''),
  ordinal               TEXT NOT NULL CHECK (ordinal IN ('primary', 'secondary')),
  effective_from        TEXT NOT NULL,
  effective_to          TEXT,
  CHECK (effective_to IS NULL OR effective_from < effective_to),
  UNIQUE (id, chart_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX coverage_chart ON coverage (chart_id);
CREATE INDEX coverage_insurance_plan ON coverage (insurance_plan_id);
CREATE INDEX coverage_subscriber ON coverage (subscriber_person_id);

CREATE TRIGGER coverage_office_chart_only_insert
BEFORE INSERT ON coverage
BEGIN
  SELECT RAISE(ABORT, 'coverage belongs to an office chart')
  WHERE NOT EXISTS (SELECT 1 FROM chart WHERE id = NEW.chart_id AND role = 'office');
END;

CREATE TRIGGER coverage_no_overlap_insert
BEFORE INSERT ON coverage
BEGIN
  SELECT RAISE(ABORT, 'coverage intervals overlap')
  WHERE EXISTS (
    SELECT 1 FROM coverage c
    WHERE c.chart_id = NEW.chart_id
      AND c.ordinal = NEW.ordinal
      AND c.effective_from < COALESCE(NEW.effective_to, '9999-12-31')
      AND NEW.effective_from < COALESCE(c.effective_to, '9999-12-31'));
END;

CREATE TRIGGER coverage_no_overlap_update
BEFORE UPDATE ON coverage
BEGIN
  SELECT RAISE(ABORT, 'coverage intervals overlap')
  WHERE EXISTS (
    SELECT 1 FROM coverage c
    WHERE c.chart_id = NEW.chart_id
      AND c.ordinal = NEW.ordinal
      AND c.id <> NEW.id
      AND c.effective_from < COALESCE(NEW.effective_to, '9999-12-31')
      AND NEW.effective_from < COALESCE(c.effective_to, '9999-12-31'));
END;

CREATE TABLE coverage_verification (
  id             TEXT PRIMARY KEY,
  position       INTEGER NOT NULL UNIQUE CHECK (position >= 1),
  chart_id       TEXT NOT NULL REFERENCES chart (id),
  coverage_id    TEXT NOT NULL,
  outcome        TEXT NOT NULL CHECK (outcome IN ('benefits_confirmed', 'benefits_not_confirmed', 'terminated')),
  verified_on    TEXT NOT NULL,
  terminated_on  TEXT,
  source         TEXT NOT NULL CHECK (source IN ('phone', 'portal')),
  reference      TEXT CHECK (reference IS NULL OR reference <> ''),
  annual_max_remaining_cents INTEGER CHECK (annual_max_remaining_cents IS NULL OR annual_max_remaining_cents >= 0),
  deductible_remaining_cents INTEGER CHECK (deductible_remaining_cents IS NULL OR deductible_remaining_cents >= 0),
  recorded_at    TEXT NOT NULL,
  command_id     TEXT NOT NULL REFERENCES command (id),
  FOREIGN KEY (coverage_id, chart_id) REFERENCES coverage (id, chart_id),
  CHECK ((outcome = 'terminated') = (terminated_on IS NOT NULL)),
  CHECK (outcome = 'benefits_confirmed'
         OR (annual_max_remaining_cents IS NULL AND deductible_remaining_cents IS NULL))
) STRICT, WITHOUT ROWID;
CREATE INDEX coverage_verification_chart ON coverage_verification (chart_id);
CREATE INDEX coverage_verification_coverage ON coverage_verification (coverage_id);
CREATE INDEX coverage_verification_command ON coverage_verification (command_id);

CREATE TRIGGER coverage_verification_no_update
BEFORE UPDATE ON coverage_verification
BEGIN
  SELECT RAISE(ABORT, 'coverage verification is immutable');
END;

CREATE TRIGGER coverage_verification_no_delete
BEFORE DELETE ON coverage_verification
BEGIN
  SELECT RAISE(ABORT, 'coverage verification is immutable');
END;

CREATE TABLE coverage_document (
  id           TEXT PRIMARY KEY,
  coverage_id  TEXT NOT NULL,
  chart_id     TEXT NOT NULL REFERENCES chart (id),
  document_id  TEXT NOT NULL REFERENCES document (id),
  side         TEXT NOT NULL DEFAULT 'front' CHECK (side IN ('front', 'back', 'both')),
  scanned_at   TEXT NOT NULL CHECK (scanned_at <> ''),
  scanned_by   TEXT NOT NULL REFERENCES user (id),
  command_id   TEXT NOT NULL REFERENCES command (id),
  FOREIGN KEY (coverage_id, chart_id) REFERENCES coverage (id, chart_id),
  UNIQUE (coverage_id, document_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX coverage_document_chart ON coverage_document (chart_id);
CREATE INDEX coverage_document_coverage ON coverage_document (coverage_id);
CREATE INDEX coverage_document_document ON coverage_document (document_id);
CREATE INDEX coverage_document_scanned_by ON coverage_document (scanned_by);
CREATE INDEX coverage_document_command ON coverage_document (command_id);

CREATE TRIGGER coverage_document_matches_chart_and_kind
BEFORE INSERT ON coverage_document
BEGIN
  SELECT RAISE(ABORT, 'coverage document must be an insurance card, scan or photo on the same chart')
  WHERE NOT EXISTS (
    SELECT 1 FROM document
    WHERE document.id = NEW.document_id
      AND document.chart_id = NEW.chart_id
      AND document.kind IN ('insurance_card', 'scan', 'photo'));
END;

CREATE TRIGGER coverage_document_no_update
BEFORE UPDATE ON coverage_document
BEGIN
  SELECT RAISE(ABORT, 'coverage document is immutable');
END;

CREATE TRIGGER coverage_document_no_delete
BEFORE DELETE ON coverage_document
BEGIN
  SELECT RAISE(ABORT, 'coverage document is immutable');
END;

CREATE TABLE benefit_accumulator_adjustment (
  id                  TEXT PRIMARY KEY,
  coverage_id         TEXT NOT NULL REFERENCES coverage (id),
  scope               TEXT NOT NULL CHECK (scope IN ('patient', 'family')),
  benefit_year_start  TEXT NOT NULL CHECK (benefit_year_start GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'),
  used_cents          INTEGER NOT NULL CHECK (used_cents >= 0),
  source              TEXT NOT NULL CHECK (trim(source) <> ''),
  note                TEXT,
  recorded_at         TEXT NOT NULL CHECK (recorded_at <> ''),
  recorded_by         TEXT NOT NULL REFERENCES user (id),
  command_id          TEXT NOT NULL REFERENCES command (id),
  position            INTEGER NOT NULL UNIQUE CHECK (position >= 1)
) STRICT, WITHOUT ROWID;
CREATE INDEX benefit_accumulator_adjustment_recorded_by
  ON benefit_accumulator_adjustment (recorded_by);
CREATE INDEX benefit_accumulator_adjustment_command
  ON benefit_accumulator_adjustment (command_id);
CREATE INDEX benefit_accumulator_adjustment_lookup
  ON benefit_accumulator_adjustment (coverage_id, scope, benefit_year_start, position);

CREATE TRIGGER benefit_accumulator_adjustment_no_update
BEFORE UPDATE ON benefit_accumulator_adjustment
BEGIN
  SELECT RAISE(ABORT, 'benefit accumulator adjustment is immutable');
END;

CREATE TRIGGER benefit_accumulator_adjustment_no_delete
BEFORE DELETE ON benefit_accumulator_adjustment
BEGIN
  SELECT RAISE(ABORT, 'benefit accumulator adjustment is immutable');
END;

CREATE TABLE estimate (
  id                   TEXT PRIMARY KEY,
  chart_id             TEXT NOT NULL REFERENCES chart (id),
  coverage_id          TEXT NOT NULL,
  insurance_plan_id    TEXT NOT NULL REFERENCES insurance_plan (id),
  procedure_code_id    TEXT NOT NULL REFERENCES procedurecode (id),
  office_id            TEXT NOT NULL REFERENCES office (id),
  provider_id          TEXT REFERENCES provider (id),
  service_date         TEXT NOT NULL,
  fee_cents            INTEGER NOT NULL CHECK (fee_cents >= 0),
  allowed_cents        INTEGER NOT NULL CHECK (allowed_cents >= 0),
  deductible_kind      TEXT NOT NULL CHECK (deductible_kind IN ('unknown', 'unlimited', 'amount')),
  deductible_cents     INTEGER CHECK (deductible_cents IS NULL OR deductible_cents >= 0),
  coinsurance_kind     TEXT NOT NULL CHECK (coinsurance_kind IN ('unknown', 'percent')),
  coinsurance_percent  INTEGER CHECK (coinsurance_percent IS NULL OR coinsurance_percent BETWEEN 0 AND 100),
  annual_max_kind      TEXT NOT NULL CHECK (annual_max_kind IN ('unknown', 'unlimited', 'amount')),
  annual_max_cents     INTEGER CHECK (annual_max_cents IS NULL OR annual_max_cents >= 0),
  writeoff_cents       INTEGER NOT NULL CHECK (writeoff_cents >= 0),
  insurer_cents        INTEGER CHECK (insurer_cents IS NULL OR insurer_cents >= 0),
  patient_cents        INTEGER CHECK (patient_cents IS NULL OR patient_cents >= 0),
  calculated_at        TEXT NOT NULL,
  command_id           TEXT NOT NULL REFERENCES command (id),
  FOREIGN KEY (coverage_id, chart_id) REFERENCES coverage (id, chart_id),
  CHECK ((deductible_kind = 'amount') = (deductible_cents IS NOT NULL)),
  CHECK ((coinsurance_kind = 'percent') = (coinsurance_percent IS NOT NULL)),
  CHECK ((annual_max_kind = 'amount') = (annual_max_cents IS NOT NULL)),
  CHECK ((insurer_cents IS NULL) = (patient_cents IS NULL)),
  CHECK ((deductible_kind = 'unknown' OR coinsurance_kind = 'unknown' OR annual_max_kind = 'unknown')
         = (insurer_cents IS NULL)),
  CHECK (insurer_cents IS NULL OR writeoff_cents + insurer_cents + patient_cents = fee_cents)
) STRICT, WITHOUT ROWID;
CREATE INDEX estimate_chart ON estimate (chart_id);
CREATE INDEX estimate_coverage ON estimate (coverage_id);
CREATE INDEX estimate_insurance_plan ON estimate (insurance_plan_id);
CREATE INDEX estimate_procedure_code ON estimate (procedure_code_id);
CREATE INDEX estimate_command ON estimate (command_id);

CREATE TRIGGER estimate_no_update
BEFORE UPDATE ON estimate
BEGIN
  SELECT RAISE(ABORT, 'estimate is immutable');
END;

CREATE TRIGGER estimate_no_delete
BEFORE DELETE ON estimate
BEGIN
  SELECT RAISE(ABORT, 'estimate is immutable');
END;

CREATE TABLE predetermination (
  id                     TEXT PRIMARY KEY,
  position               INTEGER NOT NULL UNIQUE CHECK (position >= 1),
  chart_id               TEXT NOT NULL REFERENCES chart (id),
  coverage_id            TEXT NOT NULL,
  insurance_plan_id      TEXT NOT NULL REFERENCES insurance_plan (id),
  number                 TEXT NOT NULL CHECK (number <> ''),
  approved_cents         INTEGER NOT NULL CHECK (approved_cents >= 0),
  patient_portion_cents  INTEGER CHECK (patient_portion_cents IS NULL OR patient_portion_cents >= 0),
  issued_on              TEXT NOT NULL,
  expires_on             TEXT NOT NULL,
  recorded_at            TEXT NOT NULL,
  command_id             TEXT NOT NULL REFERENCES command (id),
  request_id             TEXT REFERENCES predetermination_request (id),
  FOREIGN KEY (coverage_id, chart_id) REFERENCES coverage (id, chart_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX predetermination_chart ON predetermination (chart_id);
CREATE INDEX predetermination_coverage ON predetermination (coverage_id);
CREATE INDEX predetermination_insurance_plan ON predetermination (insurance_plan_id);
CREATE INDEX predetermination_command ON predetermination (command_id);
CREATE INDEX predetermination_request_id ON predetermination (request_id) WHERE request_id IS NOT NULL;

CREATE TABLE predetermination_item (
  predetermination_id         TEXT NOT NULL REFERENCES predetermination (id),
  plan_item_id                TEXT NOT NULL REFERENCES treatment_plan_item (id),
  position                    INTEGER NOT NULL CHECK (position >= 1),
  approved_cents              INTEGER CHECK (approved_cents IS NULL OR approved_cents >= 0),
  patient_portion_cents       INTEGER CHECK (patient_portion_cents IS NULL OR patient_portion_cents >= 0),
  coinsurance_pct             INTEGER CHECK (coinsurance_pct IS NULL
                                             OR (coinsurance_pct >= 0 AND coinsurance_pct <= 100)),
  reduction_reason            TEXT CHECK (reduction_reason IS NULL OR trim(reduction_reason) <> ''),
  approved_procedure_code_id  TEXT REFERENCES procedurecode (id),
  approved_tooth              TEXT,
  approved_fee_cents          INTEGER CHECK (approved_fee_cents IS NULL OR approved_fee_cents >= 0),
  PRIMARY KEY (predetermination_id, plan_item_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX predetermination_item_plan_item ON predetermination_item (plan_item_id);
CREATE INDEX predetermination_item_approved_procedure_code
  ON predetermination_item (approved_procedure_code_id)
  WHERE approved_procedure_code_id IS NOT NULL;

CREATE TABLE predetermination_override (
  id                   TEXT PRIMARY KEY,
  appointment_id       TEXT NOT NULL REFERENCES appointment (id),
  chart_id             TEXT NOT NULL REFERENCES chart (id),
  planned_total_cents  INTEGER NOT NULL CHECK (planned_total_cents > 0),
  threshold_cents      INTEGER NOT NULL CHECK (threshold_cents >= 0),
  reason               TEXT NOT NULL CHECK (length(trim(reason)) >= 10),
  authorized_by        TEXT NOT NULL REFERENCES user (id),
  occurred_at          TEXT NOT NULL CHECK (occurred_at <> ''),
  command_id           TEXT NOT NULL REFERENCES command (id)
) STRICT, WITHOUT ROWID;
CREATE UNIQUE INDEX predetermination_override_appointment
  ON predetermination_override (appointment_id);
CREATE INDEX predetermination_override_chart ON predetermination_override (chart_id);
CREATE INDEX predetermination_override_authorized_by ON predetermination_override (authorized_by);
CREATE INDEX predetermination_override_command ON predetermination_override (command_id);

CREATE TRIGGER predetermination_override_no_update
BEFORE UPDATE ON predetermination_override
BEGIN
  SELECT RAISE(ABORT, 'predetermination override is immutable');
END;

CREATE TRIGGER predetermination_override_no_delete
BEFORE DELETE ON predetermination_override
BEGIN
  SELECT RAISE(ABORT, 'predetermination override is immutable');
END;

CREATE TRIGGER predetermination_no_update
BEFORE UPDATE ON predetermination
BEGIN
  SELECT RAISE(ABORT, 'predetermination is immutable');
END;

CREATE TRIGGER predetermination_no_delete
BEFORE DELETE ON predetermination
BEGIN
  SELECT RAISE(ABORT, 'predetermination is immutable');
END;

CREATE TRIGGER predetermination_item_no_update
BEFORE UPDATE ON predetermination_item
BEGIN
  SELECT RAISE(ABORT, 'predetermination is immutable');
END;

CREATE TRIGGER predetermination_item_no_delete
BEFORE DELETE ON predetermination_item
BEGIN
  SELECT RAISE(ABORT, 'predetermination is immutable');
END;

CREATE TABLE predetermination_request (
  id                 TEXT PRIMARY KEY,
  position           INTEGER NOT NULL UNIQUE CHECK (position >= 1),
  chart_id           TEXT NOT NULL REFERENCES chart (id),
  coverage_id        TEXT NOT NULL,
  insurance_plan_id  TEXT NOT NULL REFERENCES insurance_plan (id),
  sent_on            TEXT NOT NULL,
  submitted_cents    INTEGER NOT NULL CHECK (submitted_cents >= 0),
  narrative          TEXT NOT NULL CHECK (narrative <> ''),
  recorded_at        TEXT NOT NULL,
  command_id         TEXT NOT NULL REFERENCES command (id),
  FOREIGN KEY (coverage_id, chart_id) REFERENCES coverage (id, chart_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX predetermination_request_chart ON predetermination_request (chart_id);
CREATE INDEX predetermination_request_coverage ON predetermination_request (coverage_id);
CREATE INDEX predetermination_request_insurance_plan ON predetermination_request (insurance_plan_id);
CREATE INDEX predetermination_request_command ON predetermination_request (command_id);

CREATE TABLE predetermination_request_item (
  request_id         TEXT NOT NULL REFERENCES predetermination_request (id),
  plan_item_id       TEXT NOT NULL REFERENCES treatment_plan_item (id),
  position           INTEGER NOT NULL CHECK (position >= 1),
  procedure_code_id  TEXT NOT NULL REFERENCES procedurecode (id),
  code               TEXT NOT NULL CHECK (code <> ''),
  tooth              TEXT,
  surfaces           TEXT,
  region             TEXT,
  fee_cents          INTEGER NOT NULL CHECK (fee_cents >= 0),
  PRIMARY KEY (request_id, plan_item_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX predetermination_request_item_plan_item ON predetermination_request_item (plan_item_id);
CREATE INDEX predetermination_request_item_procedure_code ON predetermination_request_item (procedure_code_id);

CREATE TABLE predetermination_request_document (
  request_id   TEXT NOT NULL REFERENCES predetermination_request (id),
  document_id  TEXT NOT NULL REFERENCES document (id),
  position     INTEGER NOT NULL CHECK (position >= 1),
  PRIMARY KEY (request_id, document_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX predetermination_request_document_document ON predetermination_request_document (document_id);

CREATE TRIGGER predetermination_request_no_update
BEFORE UPDATE ON predetermination_request
BEGIN
  SELECT RAISE(ABORT, 'predetermination request is immutable');
END;

CREATE TRIGGER predetermination_request_no_delete
BEFORE DELETE ON predetermination_request
BEGIN
  SELECT RAISE(ABORT, 'predetermination request is immutable');
END;

CREATE TRIGGER predetermination_request_item_no_update
BEFORE UPDATE ON predetermination_request_item
BEGIN
  SELECT RAISE(ABORT, 'predetermination request is immutable');
END;

CREATE TRIGGER predetermination_request_item_no_delete
BEFORE DELETE ON predetermination_request_item
BEGIN
  SELECT RAISE(ABORT, 'predetermination request is immutable');
END;

CREATE TRIGGER predetermination_request_document_no_update
BEFORE UPDATE ON predetermination_request_document
BEGIN
  SELECT RAISE(ABORT, 'predetermination request is immutable');
END;

CREATE TRIGGER predetermination_request_document_no_delete
BEFORE DELETE ON predetermination_request_document
BEGIN
  SELECT RAISE(ABORT, 'predetermination request is immutable');
END;

ALTER TABLE person ADD COLUMN street TEXT;
ALTER TABLE person ADD COLUMN city TEXT;
ALTER TABLE person ADD COLUMN region TEXT;
ALTER TABLE person ADD COLUMN postal_code TEXT;

CREATE TABLE claim (
  id                 TEXT PRIMARY KEY,
  chart_id           TEXT NOT NULL REFERENCES chart (id),
  coverage_id        TEXT NOT NULL,
  insurance_plan_id  TEXT NOT NULL REFERENCES insurance_plan (id),
  carrier_id         TEXT NOT NULL REFERENCES carrier (id),
  claim_kind         TEXT NOT NULL DEFAULT 'ffs' CHECK (claim_kind IN ('ffs', 'encounter')),
  fee_cents          INTEGER NOT NULL CHECK (fee_cents >= 0),
  status             TEXT NOT NULL CHECK (status IN (
                       'created', 'submitted', 'acknowledged', 'rejected', 'denied',
                       'adjudicated', 'closed', 'discarded')),
  submitted_at       TEXT,
  submission_method  TEXT CHECK (submission_method IS NULL OR submission_method <> ''),
  follows_claim_id   TEXT REFERENCES claim (id),
  replaces_claim_id  TEXT REFERENCES claim (id),
  next_coverage_id   TEXT,
  payer_refusal      TEXT CHECK (payer_refusal IS NULL OR payer_refusal IN ('rejected', 'denied')),
  payer_reason_code  TEXT CHECK (payer_reason_code IS NULL OR payer_reason_code <> ''),
  payer_reason_text  TEXT CHECK (payer_reason_text IS NULL OR payer_reason_text <> ''),
  appeal_due_on      TEXT,
  predetermination_id  TEXT REFERENCES predetermination (id),
  last_event_id      TEXT NOT NULL REFERENCES chart_event (id),
  FOREIGN KEY (coverage_id, chart_id) REFERENCES coverage (id, chart_id),
  FOREIGN KEY (next_coverage_id, chart_id) REFERENCES coverage (id, chart_id),
  CHECK ((submitted_at IS NULL) = (submission_method IS NULL)),
  CHECK (follows_claim_id IS NULL OR follows_claim_id <> id),
  CHECK (replaces_claim_id IS NULL OR replaces_claim_id <> id),
  CHECK (follows_claim_id IS NULL OR next_coverage_id IS NULL),
  CHECK ((payer_refusal IS NULL) = (payer_reason_code IS NULL)),
  CHECK ((payer_refusal IS NULL) = (payer_reason_text IS NULL)),
  CHECK (appeal_due_on IS NULL OR payer_refusal IS 'denied')
) STRICT, WITHOUT ROWID;
CREATE INDEX claim_chart ON claim (chart_id);
CREATE INDEX claim_coverage ON claim (coverage_id);
CREATE INDEX claim_insurance_plan ON claim (insurance_plan_id);
CREATE INDEX claim_carrier ON claim (carrier_id);
CREATE INDEX claim_last_event ON claim (last_event_id);
CREATE INDEX claim_predetermination ON claim (predetermination_id)
  WHERE predetermination_id IS NOT NULL;
CREATE UNIQUE INDEX claim_follows_open ON claim (follows_claim_id)
  WHERE follows_claim_id IS NOT NULL AND status NOT IN ('closed', 'discarded');
CREATE UNIQUE INDEX claim_replaces ON claim (replaces_claim_id)
  WHERE replaces_claim_id IS NOT NULL;
CREATE INDEX claim_next_coverage ON claim (next_coverage_id) WHERE next_coverage_id IS NOT NULL;
CREATE INDEX claim_refusal ON claim (payer_refusal) WHERE payer_refusal IS NOT NULL;
CREATE INDEX claim_status_submitted ON claim (status, submitted_at, id);

CREATE TABLE claim_line (
  id                 INTEGER PRIMARY KEY,
  claim_id           TEXT NOT NULL REFERENCES claim (id),
  line_number        INTEGER NOT NULL CHECK (line_number >= 1),
  procedure_id       TEXT NOT NULL REFERENCES procedure (id),
  procedure_code_id  TEXT NOT NULL REFERENCES procedurecode (id),
  code_edition       TEXT NOT NULL CHECK (code_edition <> ''),
  fee_cents          INTEGER NOT NULL CHECK (fee_cents >= 0),
  allowed_cents      INTEGER NOT NULL CHECK (allowed_cents >= 0),
  last_event_id      TEXT NOT NULL REFERENCES chart_event (id),
  expected_cents             INTEGER CHECK (expected_cents IS NULL OR expected_cents >= 0),
  expected_deductible_cents  INTEGER CHECK (expected_deductible_cents IS NULL OR expected_deductible_cents >= 0),
  payer_allowed_cents        INTEGER CHECK (payer_allowed_cents IS NULL OR payer_allowed_cents >= 0),
  write_off_cents         INTEGER NOT NULL DEFAULT 0 CHECK (write_off_cents >= 0),
  paid_cents              INTEGER NOT NULL DEFAULT 0 CHECK (paid_cents >= 0),
  patient_cents           INTEGER NOT NULL DEFAULT 0 CHECK (patient_cents >= 0),
  open_cents              INTEGER NOT NULL DEFAULT 0 CHECK (open_cents >= 0),
  clinical_warning        TEXT CHECK (clinical_warning IS NULL OR trim(clinical_warning) <> ''),
  UNIQUE (claim_id, line_number),
  UNIQUE (claim_id, procedure_id),
  CHECK (payer_allowed_cents IS NOT NULL
         OR write_off_cents + paid_cents + patient_cents + open_cents = 0),
  CHECK (payer_allowed_cents IS NULL
         OR write_off_cents + paid_cents + patient_cents + open_cents = fee_cents)
) STRICT;
CREATE INDEX claim_line_claim ON claim_line (claim_id);
CREATE INDEX claim_line_procedure ON claim_line (procedure_id);
CREATE INDEX claim_line_last_event ON claim_line (last_event_id);

CREATE TABLE outbox_message (
  id               TEXT PRIMARY KEY,
  command_id       TEXT NOT NULL REFERENCES command (id),
  destination      TEXT NOT NULL,
  kind             TEXT NOT NULL,
  payload          TEXT NOT NULL,
  dedup_key        TEXT,
  created_at       TEXT NOT NULL,
  delivery_state   TEXT NOT NULL DEFAULT 'pending' CHECK (delivery_state IN ('pending', 'sent', 'failed', 'unknown')),
  attempts         INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
  next_attempt_at  TEXT,
  sent_at          TEXT,
  last_error       TEXT
) STRICT, WITHOUT ROWID;
CREATE INDEX outbox_message_command ON outbox_message (command_id);
CREATE INDEX outbox_message_dedup ON outbox_message (destination, dedup_key, created_at)
  WHERE dedup_key IS NOT NULL;

CREATE TABLE inbox_message (
  id                    TEXT PRIMARY KEY,
  source                TEXT NOT NULL,
  external_id           TEXT NOT NULL,
  kind                  TEXT NOT NULL,
  body                  TEXT NOT NULL,
  received_at           TEXT NOT NULL,
  processed_command_id  TEXT REFERENCES command (id),
  UNIQUE (source, external_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX inbox_message_processed ON inbox_message (processed_command_id)
  WHERE processed_command_id IS NOT NULL;

CREATE TABLE document (
  id             TEXT PRIMARY KEY,
  chart_id       TEXT NOT NULL REFERENCES chart (id),
  relative_path  TEXT NOT NULL CHECK (relative_path <> '' AND substr(relative_path, 1, 1) <> '/'),
  checksum       TEXT NOT NULL CHECK (length(checksum) = 64),
  kind           TEXT NOT NULL CHECK (kind IN ('radiograph', 'photo', 'scan', 'form', 'perio_chart', 'narrative', 'insurance_card', 'cbct', 'other')),
  media_type     TEXT NOT NULL CHECK (media_type <> ''),
  status         TEXT NOT NULL CHECK (status IN ('registered', 'entered_in_error')),
  teeth          TEXT NOT NULL CHECK (json_valid(teeth) AND json_type(teeth) = 'array'),
  procedure_id   TEXT REFERENCES procedure (id),
  provider_id    TEXT REFERENCES provider (id),
  acquired_on    TEXT,
  last_event_id  TEXT NOT NULL REFERENCES chart_event (id),
  UNIQUE (relative_path)
) STRICT, WITHOUT ROWID;
CREATE INDEX document_chart ON document (chart_id);
CREATE INDEX document_procedure ON document (procedure_id) WHERE procedure_id IS NOT NULL;
CREATE INDEX document_provider ON document (provider_id) WHERE provider_id IS NOT NULL;
CREATE INDEX document_last_event ON document (last_event_id);

CREATE TRIGGER document_identity_never_changes
BEFORE UPDATE OF chart_id, relative_path, checksum ON document
BEGIN
  SELECT RAISE(ABORT, 'document path and checksum are never rewritten');
END;

CREATE TABLE form_signature (
  id                TEXT PRIMARY KEY,
  position          INTEGER NOT NULL UNIQUE CHECK (position >= 1),
  patient_id        TEXT NOT NULL REFERENCES patient (id),
  form_type         TEXT NOT NULL
                    CHECK (form_type IN ('hipaa_acknowledgment', 'financial_policy', 'treatment_consent')),
  status            TEXT NOT NULL CHECK (status IN ('on_file', 'declined')),
  document_id       TEXT REFERENCES document (id),
  signer_name       TEXT CHECK (signer_name IS NULL OR (trim(signer_name) <> '' AND signer_name = trim(signer_name))),
  signer_person_id  TEXT REFERENCES person (id),
  refusal_reason    TEXT CHECK (refusal_reason IS NULL OR refusal_reason IN ('patient_refused', 'emergency', 'communication_barrier', 'other')),
  refusal_note      TEXT CHECK (refusal_note IS NULL OR (trim(refusal_note) <> '' AND refusal_note = trim(refusal_note))),
  signed_on         TEXT NOT NULL CHECK (signed_on GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'),
  filed_at          TEXT NOT NULL CHECK (filed_at <> ''),
  filed_by          TEXT NOT NULL REFERENCES user (id),
  filed_from        TEXT NOT NULL CHECK (trim(filed_from) <> ''),
  command_id        TEXT NOT NULL REFERENCES command (id),
  CHECK ((status = 'on_file') = (document_id IS NOT NULL)),
  CHECK ((status = 'on_file') = (signer_name IS NOT NULL)),
  CHECK ((status = 'declined') = (refusal_reason IS NOT NULL)),
  CHECK (status = 'on_file' OR (form_type = 'hipaa_acknowledgment' AND signer_person_id IS NULL)),
  CHECK (status = 'declined' OR refusal_note IS NULL)
) STRICT, WITHOUT ROWID;
CREATE INDEX form_signature_patient ON form_signature (patient_id);
CREATE UNIQUE INDEX form_signature_document ON form_signature (document_id)
  WHERE document_id IS NOT NULL;
CREATE INDEX form_signature_signer_person ON form_signature (signer_person_id)
  WHERE signer_person_id IS NOT NULL;
CREATE INDEX form_signature_filed_by ON form_signature (filed_by);
CREATE INDEX form_signature_command ON form_signature (command_id);

CREATE TRIGGER form_signature_document_matches_patient
BEFORE INSERT ON form_signature
BEGIN
  SELECT RAISE(ABORT, 'form signature document must be a form on the patient office chart')
  WHERE NEW.document_id IS NOT NULL
    AND NOT EXISTS (
      SELECT 1 FROM document
      JOIN chart ON chart.id = document.chart_id
      WHERE document.id = NEW.document_id
        AND document.kind = 'form'
        AND chart.patient_id = NEW.patient_id
        AND chart.role = 'office');
END;

CREATE TRIGGER form_signature_no_update
BEFORE UPDATE ON form_signature
BEGIN
  SELECT RAISE(ABORT, 'form signature is immutable');
END;

CREATE TRIGGER form_signature_no_delete
BEFORE DELETE ON form_signature
BEGIN
  SELECT RAISE(ABORT, 'form signature is immutable');
END;

CREATE TABLE recall_setting (
  practice_id      TEXT PRIMARY KEY REFERENCES practice (id),
  interval_months  INTEGER NOT NULL CHECK (interval_months > 0)
) STRICT, WITHOUT ROWID;

CREATE TABLE recall_trigger_code (
  procedure_code_id  TEXT PRIMARY KEY REFERENCES procedurecode (id)
) STRICT, WITHOUT ROWID;

CREATE TABLE recall_type (
  id                       TEXT PRIMARY KEY,
  practice_id              TEXT NOT NULL REFERENCES practice (id),
  name                     TEXT NOT NULL CHECK (length(trim(name)) > 0),
  default_interval_months  INTEGER NOT NULL CHECK (default_interval_months BETWEEN 1 AND 120),
  active                   INTEGER NOT NULL DEFAULT 1 CHECK (active IN (0, 1)),
  command_id               TEXT NOT NULL REFERENCES command (id),
  UNIQUE (practice_id, name)
) STRICT, WITHOUT ROWID;
CREATE INDEX recall_type_practice ON recall_type (practice_id);
CREATE INDEX recall_type_command ON recall_type (command_id);

CREATE TABLE recall_type_trigger_code (
  recall_type_id     TEXT NOT NULL REFERENCES recall_type (id),
  procedure_code_id  TEXT NOT NULL REFERENCES procedurecode (id),
  PRIMARY KEY (recall_type_id, procedure_code_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX recall_type_trigger_code_proc ON recall_type_trigger_code (procedure_code_id);

CREATE TABLE patient_recall (
  id                        TEXT PRIMARY KEY,
  chart_id                  TEXT NOT NULL REFERENCES chart (id),
  recall_type_id            TEXT NOT NULL REFERENCES recall_type (id),
  interval_months_override  INTEGER CHECK (interval_months_override IS NULL OR interval_months_override BETWEEN 1 AND 120),
  disabled                  INTEGER NOT NULL DEFAULT 0 CHECK (disabled IN (0, 1)),
  disabled_reason           TEXT CHECK (disabled_reason IS NULL OR length(trim(disabled_reason)) > 0),
  note                      TEXT CHECK (note IS NULL OR length(trim(note)) > 0),
  command_id                TEXT NOT NULL REFERENCES command (id),
  UNIQUE (chart_id, recall_type_id),
  CHECK ((disabled = 0 AND disabled_reason IS NULL) OR (disabled = 1 AND disabled_reason IS NOT NULL))
) STRICT, WITHOUT ROWID;
CREATE INDEX patient_recall_chart ON patient_recall (chart_id);
CREATE INDEX patient_recall_type ON patient_recall (recall_type_id);
CREATE INDEX patient_recall_command ON patient_recall (command_id);

CREATE TABLE lab (
  id                        TEXT PRIMARY KEY,
  practice_id               TEXT NOT NULL REFERENCES practice (id),
  name                      TEXT NOT NULL CHECK (trim(name) <> ''),
  phone                     TEXT CHECK (phone IS NULL OR trim(phone) <> ''),
  turnaround_business_days  INTEGER NOT NULL CHECK (turnaround_business_days BETWEEN 1 AND 60),
  UNIQUE (practice_id, name)
) STRICT, WITHOUT ROWID;

CREATE TABLE holiday (
  practice_id  TEXT NOT NULL REFERENCES practice (id),
  on_date      TEXT NOT NULL,
  name         TEXT NOT NULL CHECK (trim(name) <> ''),
  PRIMARY KEY (practice_id, on_date)
) STRICT, WITHOUT ROWID;

CREATE TABLE office_closure (
  office_id   TEXT NOT NULL REFERENCES office (id),
  on_date     TEXT NOT NULL CHECK (on_date GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'),
  name        TEXT NOT NULL CHECK (trim(name) <> ''),
  command_id  TEXT NOT NULL REFERENCES command (id),
  PRIMARY KEY (office_id, on_date)
) STRICT, WITHOUT ROWID;
CREATE INDEX office_closure_command ON office_closure (command_id);

CREATE TABLE schedule_shift (
  id           TEXT PRIMARY KEY,
  office_id    TEXT NOT NULL REFERENCES office (id),
  provider_id  TEXT NOT NULL REFERENCES provider (id),
  on_date      TEXT NOT NULL CHECK (on_date GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'),
  from_local   TEXT NOT NULL,
  until_local  TEXT,
  minutes      INTEGER NOT NULL CHECK (minutes BETWEEN 5 AND 120 AND minutes % 5 = 0),
  command_id   TEXT NOT NULL REFERENCES command (id)
) STRICT, WITHOUT ROWID;
CREATE INDEX schedule_shift_office ON schedule_shift (office_id);
CREATE INDEX schedule_shift_provider ON schedule_shift (provider_id);
CREATE INDEX schedule_shift_command ON schedule_shift (command_id);

CREATE TABLE lab_case (
  id                     TEXT PRIMARY KEY,
  chart_id               TEXT NOT NULL REFERENCES chart (id),
  lab_id                 TEXT NOT NULL REFERENCES lab (id),
  provider_id            TEXT NOT NULL REFERENCES provider (id),
  appointment_id         TEXT REFERENCES appointment (id),
  try_in_appointment_id  TEXT REFERENCES appointment (id),
  material               TEXT NOT NULL CHECK (trim(material) <> '' AND material = trim(material)),
  shade                  TEXT CHECK (shade IS NULL OR (trim(shade) <> '' AND shade = trim(shade))),
  impression_on          TEXT NOT NULL CHECK (impression_on GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'),
  impression_method      TEXT NOT NULL CHECK (impression_method IN ('impression', 'scan')),
  due_on                 TEXT NOT NULL,
  stage                  TEXT NOT NULL CHECK (stage IN ('sent', 'at_lab', 'shipped', 'received')),
  sent_on                TEXT NOT NULL,
  at_lab_on              TEXT,
  shipped_on             TEXT,
  received_on            TEXT,
  invoice_cents          INTEGER CHECK (invoice_cents IS NULL OR invoice_cents >= 0),
  invoice_number         TEXT CHECK (invoice_number IS NULL OR trim(invoice_number) <> ''),
  invoiced_on            TEXT,
  last_event_id          TEXT NOT NULL REFERENCES chart_event (id),
  CHECK (impression_on <= sent_on),
  CHECK (due_on >= sent_on),
  CHECK ((stage = 'received') = (received_on IS NOT NULL)),
  CHECK (stage IN ('at_lab', 'shipped', 'received') OR at_lab_on IS NULL),
  CHECK (stage IN ('shipped', 'received') OR shipped_on IS NULL),
  CHECK ((at_lab_on IS NULL OR at_lab_on >= sent_on)
         AND (shipped_on IS NULL OR shipped_on >= COALESCE(at_lab_on, sent_on))
         AND (received_on IS NULL OR received_on >= COALESCE(shipped_on, at_lab_on, sent_on))),
  CHECK ((invoice_cents IS NULL) = (invoiced_on IS NULL)),
  CHECK (invoice_number IS NULL OR invoice_cents IS NOT NULL),
  CHECK (try_in_appointment_id IS NULL OR try_in_appointment_id IS NOT appointment_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX lab_case_chart ON lab_case (chart_id);
CREATE INDEX lab_case_lab ON lab_case (lab_id);
CREATE INDEX lab_case_provider ON lab_case (provider_id);
CREATE INDEX lab_case_appointment ON lab_case (appointment_id);
CREATE INDEX lab_case_try_in_appointment ON lab_case (try_in_appointment_id)
  WHERE try_in_appointment_id IS NOT NULL;
CREATE INDEX lab_case_last_event ON lab_case (last_event_id);
CREATE INDEX lab_case_stage_due ON lab_case (stage, due_on, id);

CREATE TABLE lab_case_item (
  plan_item_id  TEXT PRIMARY KEY REFERENCES treatment_plan_item (id),
  lab_case_id   TEXT NOT NULL REFERENCES lab_case (id),
  position      INTEGER NOT NULL CHECK (position >= 1),
  UNIQUE (lab_case_id, position)
) STRICT, WITHOUT ROWID;
CREATE INDEX lab_case_item_case ON lab_case_item (lab_case_id);

CREATE TABLE lab_case_contact (
  id              TEXT PRIMARY KEY,
  position        INTEGER NOT NULL UNIQUE CHECK (position >= 1),
  lab_case_id     TEXT NOT NULL REFERENCES lab_case (id),
  appointment_id  TEXT NOT NULL REFERENCES appointment (id),
  outcome         TEXT NOT NULL CHECK (outcome IN ('told', 'left_message', 'no_answer')),
  contacted_on    TEXT NOT NULL CHECK (contacted_on GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'),
  contacted_at    TEXT NOT NULL,
  contacted_by    TEXT NOT NULL REFERENCES user (id),
  command_id      TEXT NOT NULL REFERENCES command (id)
) STRICT, WITHOUT ROWID;
CREATE INDEX lab_case_contact_case ON lab_case_contact (lab_case_id);
CREATE INDEX lab_case_contact_appointment ON lab_case_contact (appointment_id);
CREATE INDEX lab_case_contact_user ON lab_case_contact (contacted_by);
CREATE INDEX lab_case_contact_command ON lab_case_contact (command_id);

CREATE TRIGGER lab_case_contact_no_update
BEFORE UPDATE ON lab_case_contact
BEGIN
  SELECT RAISE(ABORT, 'lab case contact is immutable');
END;

CREATE TRIGGER lab_case_contact_no_delete
BEFORE DELETE ON lab_case_contact
BEGIN
  SELECT RAISE(ABORT, 'lab case contact is immutable');
END;

CREATE TRIGGER lab_case_chart_is_appointment_chart_insert
BEFORE INSERT ON lab_case
BEGIN
  SELECT RAISE(ABORT, 'lab case chart must be the appointment chart')
  WHERE NEW.appointment_id IS NOT NULL
    AND NOT EXISTS (SELECT 1 FROM appointment
                    WHERE id = NEW.appointment_id AND chart_id = NEW.chart_id);
  SELECT RAISE(ABORT, 'lab case chart must be the appointment chart')
  WHERE NEW.try_in_appointment_id IS NOT NULL
    AND NOT EXISTS (SELECT 1 FROM appointment
                    WHERE id = NEW.try_in_appointment_id AND chart_id = NEW.chart_id);
END;

CREATE TRIGGER lab_case_chart_is_appointment_chart_update
BEFORE UPDATE OF chart_id, appointment_id, try_in_appointment_id ON lab_case
BEGIN
  SELECT RAISE(ABORT, 'lab case chart must be the appointment chart')
  WHERE NEW.appointment_id IS NOT NULL
    AND NOT EXISTS (SELECT 1 FROM appointment
                    WHERE id = NEW.appointment_id AND chart_id = NEW.chart_id);
  SELECT RAISE(ABORT, 'lab case chart must be the appointment chart')
  WHERE NEW.try_in_appointment_id IS NOT NULL
    AND NOT EXISTS (SELECT 1 FROM appointment
                    WHERE id = NEW.try_in_appointment_id AND chart_id = NEW.chart_id);
END;

CREATE TRIGGER appointment_chart_stays_the_lab_case_chart
BEFORE UPDATE OF chart_id ON appointment
BEGIN
  SELECT RAISE(ABORT, 'lab case chart must be the appointment chart')
  WHERE EXISTS (SELECT 1 FROM lab_case
                WHERE (appointment_id = OLD.id OR try_in_appointment_id = OLD.id)
                  AND chart_id <> NEW.chart_id);
END;

CREATE UNIQUE INDEX journal_entry_reverses_once
  ON journal_entry (reverses_id) WHERE reverses_id IS NOT NULL;

CREATE TABLE external_identifier (
  id           INTEGER PRIMARY KEY,
  source       TEXT NOT NULL,
  entity_type  TEXT NOT NULL,
  raw_value    TEXT NOT NULL,
  target_id    TEXT NOT NULL,
  UNIQUE (source, entity_type, raw_value)
) STRICT;
CREATE INDEX external_identifier_target ON external_identifier (target_id, entity_type);
CREATE INDEX external_identifier_chart_number
  ON external_identifier (raw_value COLLATE NOCASE, target_id) WHERE entity_type = 'chart_number';

CREATE TABLE perio_exam (
  id               TEXT PRIMARY KEY,
  chart_id         TEXT NOT NULL REFERENCES chart (id),
  exam_on          TEXT NOT NULL,
  recorded_at      TEXT NOT NULL,
  status           TEXT NOT NULL CHECK (status IN ('recorded', 'finished', 'entered_in_error')),
  finished_at      TEXT,
  carried_from_exam_id TEXT REFERENCES perio_exam (id),
  bone_loss_pct    INTEGER CHECK (bone_loss_pct IS NULL OR bone_loss_pct BETWEEN 0 AND 100),
  revision_stands  INTEGER NOT NULL DEFAULT 0 CHECK (revision_stands IN (0, 1)),
  stage            INTEGER CHECK (stage IS NULL OR stage BETWEEN 1 AND 4),
  grade            TEXT CHECK (grade IS NULL OR grade IN ('A', 'B', 'C')),
  last_event_id    TEXT NOT NULL REFERENCES chart_event (id),
  CHECK ((stage IS NULL) = (grade IS NULL)),
  CHECK (status <> 'finished' OR finished_at IS NOT NULL)
) STRICT, WITHOUT ROWID;
CREATE INDEX perio_exam_chart ON perio_exam (chart_id);
CREATE INDEX perio_exam_last_event ON perio_exam (last_event_id);

CREATE TABLE perio_readings (
  event_id       TEXT PRIMARY KEY REFERENCES chart_event (id),
  perio_exam_id  TEXT NOT NULL REFERENCES perio_exam (id),
  command_id     TEXT NOT NULL REFERENCES command (id),
  status         TEXT NOT NULL CHECK (status IN ('added', 'undone')),
  last_event_id  TEXT NOT NULL REFERENCES chart_event (id)
) STRICT, WITHOUT ROWID;
CREATE INDEX perio_readings_exam ON perio_readings (perio_exam_id);
CREATE INDEX perio_readings_command ON perio_readings (command_id);
CREATE INDEX perio_readings_last_event ON perio_readings (last_event_id);

CREATE TABLE perio_site (
  id                  INTEGER PRIMARY KEY,
  perio_exam_id       TEXT NOT NULL REFERENCES perio_exam (id),
  tooth               INTEGER NOT NULL CHECK (tooth BETWEEN 1 AND 32),
  site                TEXT NOT NULL CHECK (site IN ('DB', 'B', 'MB', 'DL', 'L', 'ML')),
  depth_mm            INTEGER CHECK (depth_mm IS NULL OR depth_mm BETWEEN 0 AND 15),
  under_threshold     INTEGER NOT NULL DEFAULT 0 CHECK (under_threshold IN (0, 1)),
  bleeding            INTEGER NOT NULL DEFAULT 0 CHECK (bleeding IN (0, 1)),
  suppuration         INTEGER NOT NULL DEFAULT 0 CHECK (suppuration IN (0, 1)),
  recession_mm        INTEGER CHECK (recession_mm IS NULL OR recession_mm BETWEEN -15 AND 15),
  furcation           INTEGER CHECK (furcation IS NULL OR (furcation BETWEEN 0 AND 3 AND (
                        (tooth IN (1, 2, 3, 14, 15, 16) AND site IN ('B', 'ML', 'DL'))
                        OR (tooth IN (17, 18, 19, 30, 31, 32) AND site IN ('B', 'L'))
                        OR (tooth IN (5, 12) AND site IN ('MB', 'DB'))))),
  mgj_mm              INTEGER CHECK (mgj_mm IS NULL OR (mgj_mm >= 0 AND mgj_mm <= 15)),
  mucogingival_defect INTEGER NOT NULL DEFAULT 0 CHECK (mucogingival_defect IN (0, 1)),
  plaque              INTEGER NOT NULL DEFAULT 0 CHECK (plaque IN (0, 1)),
  calculus            INTEGER NOT NULL DEFAULT 0 CHECK (calculus IN (0, 1)),
  author_event_id     TEXT NOT NULL REFERENCES chart_event (id),
  CHECK (under_threshold = 0 OR depth_mm IS NULL),
  UNIQUE (perio_exam_id, tooth, site)
) STRICT;
CREATE INDEX perio_site_author_event ON perio_site (author_event_id);

CREATE TABLE perio_tooth (
  id                       INTEGER PRIMARY KEY,
  perio_exam_id            TEXT NOT NULL REFERENCES perio_exam (id),
  tooth                    INTEGER NOT NULL CHECK (tooth BETWEEN 1 AND 32),
  mobility                 INTEGER CHECK (mobility IS NULL OR mobility BETWEEN 0 AND 3),
  facial_max_recession_mm  INTEGER CHECK (facial_max_recession_mm IS NULL OR (facial_max_recession_mm >= -15 AND facial_max_recession_mm <= 15)),
  lingual_max_recession_mm INTEGER CHECK (lingual_max_recession_mm IS NULL OR (lingual_max_recession_mm >= -15 AND lingual_max_recession_mm <= 15)),
  author_event_id          TEXT NOT NULL REFERENCES chart_event (id),
  CHECK (mobility IS NOT NULL OR facial_max_recession_mm IS NOT NULL OR lingual_max_recession_mm IS NOT NULL),
  UNIQUE (perio_exam_id, tooth)
) STRICT;
CREATE INDEX perio_tooth_author_event ON perio_tooth (author_event_id);

CREATE TABLE perio_carried_site (
  id               INTEGER PRIMARY KEY,
  perio_exam_id    TEXT NOT NULL REFERENCES perio_exam (id),
  tooth            INTEGER NOT NULL CHECK (tooth BETWEEN 1 AND 32),
  site             TEXT NOT NULL CHECK (site IN ('DB', 'B', 'MB', 'DL', 'L', 'ML')),
  depth_mm         INTEGER CHECK (depth_mm IS NULL OR depth_mm BETWEEN 0 AND 15),
  under_threshold  INTEGER NOT NULL DEFAULT 0 CHECK (under_threshold IN (0, 1)),
  bleeding         INTEGER NOT NULL DEFAULT 0 CHECK (bleeding IN (0, 1)),
  recession_mm     INTEGER CHECK (recession_mm IS NULL OR recession_mm BETWEEN -15 AND 15),
  CHECK (under_threshold = 0 OR depth_mm IS NULL),
  UNIQUE (perio_exam_id, tooth, site)
) STRICT;

CREATE TABLE perio_srp_decision (
  id                     TEXT PRIMARY KEY,
  exam_id                TEXT NOT NULL REFERENCES perio_exam (id),
  chart_id               TEXT NOT NULL REFERENCES chart (id),
  quadrant               TEXT NOT NULL CHECK (quadrant IN ('UR', 'UL', 'LL', 'LR')),
  qualifying_tooth_count INTEGER NOT NULL CHECK (qualifying_tooth_count >= 4),
  decision               TEXT NOT NULL CHECK (decision IN ('accepted', 'overridden')),
  plan_item_id           TEXT REFERENCES treatment_plan_item (id),
  override_reason        TEXT CHECK (override_reason IS NULL OR trim(override_reason) <> ''),
  decided_by             TEXT NOT NULL REFERENCES user (id),
  decided_at             TEXT NOT NULL,
  command_id             TEXT NOT NULL REFERENCES command (id),
  UNIQUE (exam_id, quadrant),
  CHECK ((decision = 'overridden') = (override_reason IS NOT NULL)),
  CHECK (decision <> 'accepted' OR plan_item_id IS NOT NULL),
  CHECK (decision <> 'overridden' OR plan_item_id IS NULL)
) STRICT, WITHOUT ROWID;
CREATE INDEX perio_srp_decision_exam ON perio_srp_decision (exam_id);
CREATE INDEX perio_srp_decision_chart ON perio_srp_decision (chart_id);
CREATE INDEX perio_srp_decision_plan_item ON perio_srp_decision (plan_item_id)
  WHERE plan_item_id IS NOT NULL;
CREATE INDEX perio_srp_decision_decided_by ON perio_srp_decision (decided_by);
CREATE INDEX perio_srp_decision_command ON perio_srp_decision (command_id);

CREATE TABLE prescription (
  id                              TEXT PRIMARY KEY,
  position                        INTEGER NOT NULL UNIQUE CHECK (position >= 1),
  chart_id                        TEXT NOT NULL REFERENCES chart (id),
  patient_id                      TEXT NOT NULL REFERENCES patient (id),
  office_id                       TEXT NOT NULL REFERENCES office (id),
  prescriber_provider_id          TEXT NOT NULL REFERENCES provider (id),
  prescribed_by_user_id           TEXT NOT NULL REFERENCES user (id),
  drug_name                       TEXT NOT NULL CHECK (trim(drug_name) <> ''),
  strength                        TEXT NOT NULL CHECK (trim(strength) <> ''),
  directions                      TEXT NOT NULL CHECK (trim(directions) <> ''),
  quantity                        TEXT NOT NULL CHECK (trim(quantity) <> ''),
  refills                         INTEGER NOT NULL DEFAULT 0 CHECK (refills >= 0),
  dea_schedule                    TEXT CHECK (dea_schedule IS NULL OR dea_schedule IN ('II', 'III', 'IV', 'V')),
  pregnancy_category              TEXT CHECK (pregnancy_category IS NULL OR pregnancy_category IN ('A', 'B', 'C', 'D', 'X')),
  status                          TEXT NOT NULL DEFAULT 'transmitted' CHECK (status IN ('signed', 'transmitted')),
  written_on                      TEXT NOT NULL CHECK (written_on GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'),
  signed_at                       TEXT NOT NULL,
  allergy_override_allergen       TEXT CHECK (allergy_override_allergen IS NULL OR trim(allergy_override_allergen) <> ''),
  allergy_override_reaction       TEXT,
  allergy_override_reason         TEXT CHECK (allergy_override_reason IS NULL OR trim(allergy_override_reason) <> ''),
  pregnancy_warning_acknowledged  INTEGER NOT NULL DEFAULT 0 CHECK (pregnancy_warning_acknowledged IN (0, 1)),
  pregnancy_warning_text          TEXT CHECK (pregnancy_warning_text IS NULL OR trim(pregnancy_warning_text) <> ''),
  command_id                      TEXT NOT NULL REFERENCES command (id),
  CHECK ((allergy_override_reason IS NULL) = (allergy_override_allergen IS NULL)),
  CHECK (pregnancy_warning_acknowledged = 0 OR pregnancy_warning_text IS NOT NULL)
) STRICT, WITHOUT ROWID;
CREATE INDEX prescription_chart ON prescription (chart_id);
CREATE INDEX prescription_patient ON prescription (patient_id);
CREATE INDEX prescription_office ON prescription (office_id);
CREATE INDEX prescription_prescriber ON prescription (prescriber_provider_id);
CREATE INDEX prescription_user ON prescription (prescribed_by_user_id);
CREATE INDEX prescription_command ON prescription (command_id);
CREATE INDEX prescription_written_on ON prescription (written_on);

CREATE TRIGGER prescription_no_update
BEFORE UPDATE ON prescription
BEGIN
  SELECT RAISE(ABORT, 'prescription is immutable after transmission; add an annotation instead');
END;

CREATE TRIGGER prescription_no_delete
BEFORE DELETE ON prescription
BEGIN
  SELECT RAISE(ABORT, 'prescription is immutable after transmission; add an annotation instead');
END;

CREATE TABLE prescription_annotation (
  id                   TEXT PRIMARY KEY,
  prescription_id      TEXT NOT NULL REFERENCES prescription (id),
  position             INTEGER NOT NULL UNIQUE CHECK (position >= 1),
  note                 TEXT NOT NULL CHECK (trim(note) <> ''),
  annotated_by_user_id TEXT NOT NULL REFERENCES user (id),
  annotated_at         TEXT NOT NULL,
  command_id           TEXT NOT NULL REFERENCES command (id)
) STRICT, WITHOUT ROWID;
CREATE INDEX prescription_annotation_prescription ON prescription_annotation (prescription_id);
CREATE INDEX prescription_annotation_user ON prescription_annotation (annotated_by_user_id);
CREATE INDEX prescription_annotation_command ON prescription_annotation (command_id);

CREATE TRIGGER prescription_annotation_no_update
BEFORE UPDATE ON prescription_annotation
BEGIN
  SELECT RAISE(ABORT, 'prescription annotation is immutable');
END;

CREATE TRIGGER prescription_annotation_no_delete
BEFORE DELETE ON prescription_annotation
BEGIN
  SELECT RAISE(ABORT, 'prescription annotation is immutable');
END;

CREATE TABLE referral_provider (
  id                  TEXT PRIMARY KEY,
  practice_id         TEXT NOT NULL REFERENCES practice (id),
  name                TEXT NOT NULL CHECK (trim(name) <> '' AND name = trim(name)),
  specialty           TEXT NOT NULL CHECK (trim(specialty) <> '' AND specialty = trim(specialty)),
  practice_name       TEXT CHECK (practice_name IS NULL OR (trim(practice_name) <> '' AND practice_name = trim(practice_name))),
  phone               TEXT CHECK (phone IS NULL OR (trim(phone) <> '' AND phone = trim(phone))),
  email               TEXT CHECK (email IS NULL OR (trim(email) <> '' AND email = trim(email))),
  direction           TEXT NOT NULL DEFAULT 'both' CHECK (direction IN ('outgoing', 'incoming', 'both')),
  referral_source_id  TEXT REFERENCES referral_source (id),
  retired             INTEGER NOT NULL DEFAULT 0 CHECK (retired IN (0, 1)),
  UNIQUE (practice_id, name)
) STRICT, WITHOUT ROWID;
CREATE INDEX referral_provider_referral_source ON referral_provider (referral_source_id)
  WHERE referral_source_id IS NOT NULL;

CREATE TABLE outgoing_referral (
  id                     TEXT PRIMARY KEY,
  chart_id               TEXT NOT NULL REFERENCES chart (id),
  patient_id             TEXT NOT NULL REFERENCES patient (id),
  office_id              TEXT NOT NULL REFERENCES office (id),
  recipient_provider_id  TEXT NOT NULL REFERENCES referral_provider (id),
  referring_provider_id  TEXT NOT NULL REFERENCES provider (id),
  plan_item_id           TEXT REFERENCES treatment_plan_item (id),
  tooth                  TEXT CHECK (tooth IS NULL OR (trim(tooth) <> '' AND tooth = trim(tooth))),
  reason                 TEXT NOT NULL CHECK (trim(reason) <> '' AND reason = trim(reason)),
  urgency                TEXT NOT NULL CHECK (urgency IN ('routine', 'soon', 'urgent')),
  status                 TEXT NOT NULL CHECK (status IN ('sent', 'scheduled', 'completed', 'lost')),
  sent_on                TEXT NOT NULL CHECK (sent_on GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'),
  scheduled_on           TEXT CHECK (scheduled_on IS NULL OR scheduled_on GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'),
  completed_on           TEXT CHECK (completed_on IS NULL OR completed_on GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'),
  note_id                TEXT REFERENCES note (id),
  coverage_id            TEXT,
  insurance_summary      TEXT CHECK (insurance_summary IS NULL OR (trim(insurance_summary) <> '' AND insurance_summary = trim(insurance_summary))),
  perio_diagnosis_summary TEXT CHECK (perio_diagnosis_summary IS NULL OR (trim(perio_diagnosis_summary) <> '' AND perio_diagnosis_summary = trim(perio_diagnosis_summary))),
  report_document_id     TEXT REFERENCES document (id),
  report_summary         TEXT CHECK (report_summary IS NULL OR (trim(report_summary) <> '' AND report_summary = trim(report_summary))),
  command_id             TEXT NOT NULL REFERENCES command (id),
  FOREIGN KEY (coverage_id, chart_id) REFERENCES coverage (id, chart_id),
  CHECK ((status = 'completed') = (completed_on IS NOT NULL)),
  CHECK (scheduled_on IS NULL OR scheduled_on >= sent_on),
  CHECK (completed_on IS NULL OR completed_on >= sent_on),
  CHECK (status = 'completed' OR (report_document_id IS NULL AND report_summary IS NULL))
) STRICT, WITHOUT ROWID;
CREATE INDEX outgoing_referral_chart ON outgoing_referral (chart_id);
CREATE INDEX outgoing_referral_patient ON outgoing_referral (patient_id);
CREATE INDEX outgoing_referral_office ON outgoing_referral (office_id);
CREATE INDEX outgoing_referral_recipient ON outgoing_referral (recipient_provider_id);
CREATE INDEX outgoing_referral_referring ON outgoing_referral (referring_provider_id);
CREATE INDEX outgoing_referral_plan_item ON outgoing_referral (plan_item_id)
  WHERE plan_item_id IS NOT NULL;
CREATE INDEX outgoing_referral_note ON outgoing_referral (note_id)
  WHERE note_id IS NOT NULL;
CREATE INDEX outgoing_referral_coverage ON outgoing_referral (coverage_id, chart_id)
  WHERE coverage_id IS NOT NULL;
CREATE INDEX outgoing_referral_report_document ON outgoing_referral (report_document_id)
  WHERE report_document_id IS NOT NULL;
CREATE INDEX outgoing_referral_command ON outgoing_referral (command_id);

CREATE TABLE outgoing_referral_document (
  referral_id  TEXT NOT NULL REFERENCES outgoing_referral (id),
  document_id  TEXT NOT NULL REFERENCES document (id),
  PRIMARY KEY (referral_id, document_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX outgoing_referral_document_document ON outgoing_referral_document (document_id);

CREATE TABLE incoming_referral (
  id                      TEXT PRIMARY KEY,
  patient_id              TEXT NOT NULL REFERENCES patient (id),
  office_id               TEXT NOT NULL REFERENCES office (id),
  referring_provider_id   TEXT NOT NULL REFERENCES referral_provider (id),
  referral_source_id      TEXT NOT NULL REFERENCES referral_source (id),
  reason                  TEXT CHECK (reason IS NULL OR (trim(reason) <> '' AND reason = trim(reason))),
  received_on             TEXT NOT NULL CHECK (received_on GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'),
  consult_report_sent_on  TEXT CHECK (consult_report_sent_on IS NULL OR consult_report_sent_on GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'),
  consult_report_summary  TEXT CHECK (consult_report_summary IS NULL OR (trim(consult_report_summary) <> '' AND consult_report_summary = trim(consult_report_summary))),
  consult_report_sent_by  TEXT REFERENCES user (id),
  command_id              TEXT NOT NULL REFERENCES command (id),
  CHECK ((consult_report_sent_on IS NULL) = (consult_report_summary IS NULL)),
  CHECK ((consult_report_sent_on IS NULL) = (consult_report_sent_by IS NULL)),
  CHECK (consult_report_sent_on IS NULL OR consult_report_sent_on >= received_on)
) STRICT, WITHOUT ROWID;
CREATE INDEX incoming_referral_patient ON incoming_referral (patient_id);
CREATE INDEX incoming_referral_office ON incoming_referral (office_id);
CREATE INDEX incoming_referral_provider ON incoming_referral (referring_provider_id);
CREATE INDEX incoming_referral_source ON incoming_referral (referral_source_id);
CREATE INDEX incoming_referral_sent_by ON incoming_referral (consult_report_sent_by)
  WHERE consult_report_sent_by IS NOT NULL;
CREATE INDEX incoming_referral_command ON incoming_referral (command_id);

CREATE TABLE waitlist_entry (
  id                     TEXT PRIMARY KEY,
  position               INTEGER NOT NULL UNIQUE CHECK (position >= 1),
  office_id              TEXT NOT NULL REFERENCES office (id),
  patient_id             TEXT NOT NULL REFERENCES patient (id),
  chart_id               TEXT NOT NULL REFERENCES chart (id),
  provider_id            TEXT REFERENCES provider (id),
  appointment_type_id    TEXT REFERENCES appointment_type (id),
  needed_minutes         INTEGER NOT NULL CHECK (needed_minutes > 0),
  priority               TEXT NOT NULL DEFAULT 'normal' CHECK (priority IN ('urgent', 'normal')),
  notes                  TEXT CHECK (notes IS NULL OR (trim(notes) <> '' AND notes = trim(notes))),
  status                 TEXT NOT NULL DEFAULT 'waiting' CHECK (status IN ('waiting', 'booked', 'removed')),
  added_at               TEXT NOT NULL CHECK (added_at <> ''),
  added_by               TEXT NOT NULL REFERENCES user (id),
  booked_appointment_id  TEXT REFERENCES appointment (id),
  command_id             TEXT NOT NULL REFERENCES command (id),
  CHECK ((status = 'booked') = (booked_appointment_id IS NOT NULL))
) STRICT, WITHOUT ROWID;
CREATE INDEX waitlist_entry_office ON waitlist_entry (office_id);
CREATE INDEX waitlist_entry_patient ON waitlist_entry (patient_id);
CREATE INDEX waitlist_entry_chart ON waitlist_entry (chart_id);
CREATE INDEX waitlist_entry_provider ON waitlist_entry (provider_id) WHERE provider_id IS NOT NULL;
CREATE INDEX waitlist_entry_appointment_type ON waitlist_entry (appointment_type_id) WHERE appointment_type_id IS NOT NULL;
CREATE INDEX waitlist_entry_added_by ON waitlist_entry (added_by);
CREATE INDEX waitlist_entry_booked_appointment ON waitlist_entry (booked_appointment_id) WHERE booked_appointment_id IS NOT NULL;
CREATE INDEX waitlist_entry_command ON waitlist_entry (command_id);

CREATE TABLE waitlist_offer (
  id                     TEXT PRIMARY KEY,
  waitlist_entry_id      TEXT NOT NULL REFERENCES waitlist_entry (id),
  source_appointment_id  TEXT NOT NULL REFERENCES appointment (id),
  office_id              TEXT NOT NULL REFERENCES office (id),
  starts_local           TEXT NOT NULL CHECK (starts_local <> ''),
  ends_local             TEXT NOT NULL CHECK (ends_local <> ''),
  operatory_id           TEXT REFERENCES operatory (id),
  provider_id            TEXT REFERENCES provider (id),
  offer_order            INTEGER NOT NULL CHECK (offer_order >= 1),
  status                 TEXT NOT NULL CHECK (status IN ('offered', 'queued', 'accepted', 'declined', 'superseded')),
  offered_at             TEXT,
  responded_at           TEXT,
  booked_appointment_id  TEXT REFERENCES appointment (id),
  command_id             TEXT NOT NULL REFERENCES command (id),
  UNIQUE (source_appointment_id, waitlist_entry_id),
  UNIQUE (source_appointment_id, offer_order),
  CHECK (starts_local < ends_local),
  CHECK ((status = 'accepted') = (booked_appointment_id IS NOT NULL)),
  CHECK (status IN ('queued', 'superseded') OR offered_at IS NOT NULL),
  CHECK (status NOT IN ('accepted', 'declined') OR responded_at IS NOT NULL)
) STRICT, WITHOUT ROWID;
CREATE UNIQUE INDEX waitlist_offer_one_accepted
  ON waitlist_offer (source_appointment_id) WHERE status = 'accepted';
CREATE INDEX waitlist_offer_entry ON waitlist_offer (waitlist_entry_id);
CREATE INDEX waitlist_offer_source_appointment ON waitlist_offer (source_appointment_id);
CREATE INDEX waitlist_offer_office ON waitlist_offer (office_id);
CREATE INDEX waitlist_offer_operatory ON waitlist_offer (operatory_id) WHERE operatory_id IS NOT NULL;
CREATE INDEX waitlist_offer_provider ON waitlist_offer (provider_id) WHERE provider_id IS NOT NULL;
CREATE INDEX waitlist_offer_booked_appointment ON waitlist_offer (booked_appointment_id) WHERE booked_appointment_id IS NOT NULL;
CREATE INDEX waitlist_offer_command ON waitlist_offer (command_id);

CREATE TABLE late_cancel_fee (
  id                      TEXT PRIMARY KEY,
  appointment_id          TEXT NOT NULL UNIQUE REFERENCES appointment (id),
  patient_id              TEXT NOT NULL REFERENCES patient (id),
  office_id               TEXT NOT NULL REFERENCES office (id),
  journal_entry_id        TEXT NOT NULL UNIQUE REFERENCES journal_entry (id),
  amount_cents            INTEGER NOT NULL CHECK (amount_cents > 0),
  code                    TEXT NOT NULL CHECK (trim(code) <> '' AND code = trim(code)),
  note                    TEXT NOT NULL CHECK (trim(note) <> '' AND note = trim(note)),
  waived_at               TEXT,
  waived_by               TEXT REFERENCES user (id),
  waive_reason            TEXT CHECK (waive_reason IS NULL OR (trim(waive_reason) <> '' AND waive_reason = trim(waive_reason))),
  waive_journal_entry_id  TEXT REFERENCES journal_entry (id),
  command_id              TEXT NOT NULL REFERENCES command (id),
  CHECK ((waived_at IS NULL) = (waived_by IS NULL)),
  CHECK ((waived_at IS NULL) = (waive_reason IS NULL)),
  CHECK ((waived_at IS NULL) = (waive_journal_entry_id IS NULL))
) STRICT, WITHOUT ROWID;
CREATE INDEX late_cancel_fee_patient ON late_cancel_fee (patient_id);
CREATE INDEX late_cancel_fee_office ON late_cancel_fee (office_id);
CREATE INDEX late_cancel_fee_waived_by ON late_cancel_fee (waived_by) WHERE waived_by IS NOT NULL;
CREATE UNIQUE INDEX late_cancel_fee_waive_journal_entry
  ON late_cancel_fee (waive_journal_entry_id) WHERE waive_journal_entry_id IS NOT NULL;
CREATE INDEX late_cancel_fee_command ON late_cancel_fee (command_id);

CREATE TABLE appointment_deposit (
  id               TEXT PRIMARY KEY,
  appointment_id   TEXT NOT NULL UNIQUE REFERENCES appointment (id),
  patient_id       TEXT NOT NULL REFERENCES patient (id),
  office_id        TEXT NOT NULL REFERENCES office (id),
  required_cents   INTEGER NOT NULL CHECK (required_cents > 0),
  collected_cents  INTEGER NOT NULL DEFAULT 0 CHECK (collected_cents >= 0),
  receipt_id       TEXT REFERENCES receipt (id),
  status           TEXT NOT NULL CHECK (status IN ('pending_deposit', 'held', 'applied', 'refunded')),
  policy_notice    TEXT NOT NULL CHECK (trim(policy_notice) <> '' AND policy_notice = trim(policy_notice)),
  collected_at     TEXT,
  applied_at       TEXT,
  command_id       TEXT NOT NULL REFERENCES command (id),
  CHECK (status = 'pending_deposit' OR (collected_cents >= required_cents AND receipt_id IS NOT NULL AND collected_at IS NOT NULL)),
  CHECK (status <> 'pending_deposit' OR (collected_cents = 0 AND receipt_id IS NULL AND collected_at IS NULL AND applied_at IS NULL)),
  CHECK ((status = 'applied') = (applied_at IS NOT NULL))
) STRICT, WITHOUT ROWID;
CREATE INDEX appointment_deposit_patient ON appointment_deposit (patient_id);
CREATE INDEX appointment_deposit_office ON appointment_deposit (office_id);
CREATE INDEX appointment_deposit_receipt ON appointment_deposit (receipt_id) WHERE receipt_id IS NOT NULL;
CREATE INDEX appointment_deposit_command ON appointment_deposit (command_id);

CREATE TABLE imported_claim (
  id               TEXT PRIMARY KEY,
  chart_id         TEXT NOT NULL REFERENCES chart (id),
  patient_id       TEXT NOT NULL REFERENCES patient (id),
  source_system    TEXT NOT NULL CHECK (trim(source_system) <> '' AND source_system = trim(source_system)),
  source_claim_id  TEXT NOT NULL CHECK (trim(source_claim_id) <> '' AND source_claim_id = trim(source_claim_id)),
  carrier_name     TEXT NOT NULL CHECK (trim(carrier_name) <> '' AND carrier_name = trim(carrier_name)),
  service_date     TEXT NOT NULL CHECK (service_date GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'),
  submitted_on     TEXT CHECK (submitted_on IS NULL OR submitted_on GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'),
  status           TEXT NOT NULL CHECK (trim(status) <> '' AND status = trim(status)),
  billed_cents     INTEGER NOT NULL CHECK (billed_cents >= 0),
  paid_cents       INTEGER NOT NULL CHECK (paid_cents >= 0),
  patient_cents    INTEGER NOT NULL CHECK (patient_cents >= 0),
  note             TEXT CHECK (note IS NULL OR (trim(note) <> '' AND note = trim(note))),
  imported_at      TEXT NOT NULL CHECK (imported_at <> ''),
  command_id       TEXT NOT NULL REFERENCES command (id),
  UNIQUE (source_system, source_claim_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX imported_claim_chart ON imported_claim (chart_id);
CREATE INDEX imported_claim_patient ON imported_claim (patient_id);
CREATE INDEX imported_claim_command ON imported_claim (command_id);

CREATE TRIGGER imported_claim_no_update
BEFORE UPDATE ON imported_claim
BEGIN
  SELECT RAISE(ABORT, 'imported claim is immutable');
END;

CREATE TRIGGER imported_claim_no_delete
BEFORE DELETE ON imported_claim
BEGIN
  SELECT RAISE(ABORT, 'imported claim is immutable');
END;

CREATE TABLE online_booking_rule (
  id                         TEXT PRIMARY KEY,
  office_id                  TEXT NOT NULL REFERENCES office (id),
  appointment_type_id        TEXT NOT NULL REFERENCES appointment_type (id),
  enabled                    INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
  earliest_time              TEXT NOT NULL DEFAULT '08:00'
                             CHECK (earliest_time GLOB '[0-2][0-9]:[0-5][0-9]'),
  latest_time                TEXT NOT NULL DEFAULT '16:00'
                             CHECK (latest_time GLOB '[0-2][0-9]:[0-5][0-9]'),
  require_in_network         INTEGER NOT NULL DEFAULT 0 CHECK (require_in_network IN (0, 1)),
  require_pre_arrival_forms  INTEGER NOT NULL DEFAULT 1 CHECK (require_pre_arrival_forms IN (0, 1)),
  CHECK (earliest_time < latest_time),
  UNIQUE (office_id, appointment_type_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX online_booking_rule_office ON online_booking_rule (office_id);
CREATE INDEX online_booking_rule_appointment_type ON online_booking_rule (appointment_type_id);

CREATE TABLE web_intake_request (
  id                            TEXT PRIMARY KEY,
  office_id                     TEXT NOT NULL REFERENCES office (id),
  first_name                    TEXT NOT NULL CHECK (trim(first_name) <> ''),
  last_name                     TEXT NOT NULL CHECK (trim(last_name) <> ''),
  birth_date                    TEXT NOT NULL CHECK (birth_date GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'),
  mobile_phone                  TEXT CHECK (mobile_phone IS NULL OR mobile_phone GLOB '[0-9]*'),
  email                         TEXT CHECK (email IS NULL OR email <> ''),
  chief_concern                 TEXT CHECK (chief_concern IS NULL OR trim(chief_concern) <> ''),
  requested_appointment_type_id TEXT NOT NULL REFERENCES appointment_type (id),
  requested_provider_id         TEXT REFERENCES provider (id),
  requested_starts_local        TEXT,
  insurance_plan_id             TEXT REFERENCES insurance_plan (id),
  member_id                     TEXT CHECK (member_id IS NULL OR trim(member_id) <> ''),
  group_number                  TEXT CHECK (group_number IS NULL OR trim(group_number) <> ''),
  card_front_relative_path      TEXT CHECK (card_front_relative_path IS NULL OR (card_front_relative_path <> '' AND substr(card_front_relative_path, 1, 1) <> '/')),
  card_back_relative_path       TEXT CHECK (card_back_relative_path IS NULL OR (card_back_relative_path <> '' AND substr(card_back_relative_path, 1, 1) <> '/')),
  pre_arrival_forms_completed   INTEGER NOT NULL DEFAULT 0 CHECK (pre_arrival_forms_completed IN (0, 1)),
  status                        TEXT NOT NULL CHECK (status IN ('pending', 'accepted', 'declined')),
  submitted_at                  TEXT NOT NULL CHECK (submitted_at <> ''),
  patient_id                    TEXT REFERENCES patient (id),
  appointment_id                TEXT REFERENCES appointment (id),
  decided_at                    TEXT,
  decided_by                    TEXT REFERENCES user (id),
  command_id                    TEXT REFERENCES command (id),
  CHECK ((status = 'accepted') = (patient_id IS NOT NULL)),
  CHECK ((status = 'accepted') = (appointment_id IS NOT NULL)),
  CHECK ((status = 'pending') = (decided_at IS NULL)),
  CHECK ((status = 'pending') = (decided_by IS NULL))
) STRICT, WITHOUT ROWID;
CREATE INDEX web_intake_request_office ON web_intake_request (office_id);
CREATE INDEX web_intake_request_appointment_type ON web_intake_request (requested_appointment_type_id);
CREATE INDEX web_intake_request_provider ON web_intake_request (requested_provider_id) WHERE requested_provider_id IS NOT NULL;
CREATE INDEX web_intake_request_insurance_plan ON web_intake_request (insurance_plan_id) WHERE insurance_plan_id IS NOT NULL;
CREATE INDEX web_intake_request_patient ON web_intake_request (patient_id) WHERE patient_id IS NOT NULL;
CREATE INDEX web_intake_request_appointment ON web_intake_request (appointment_id) WHERE appointment_id IS NOT NULL;
CREATE INDEX web_intake_request_decided_by ON web_intake_request (decided_by) WHERE decided_by IS NOT NULL;
CREATE INDEX web_intake_request_command ON web_intake_request (command_id) WHERE command_id IS NOT NULL;

CREATE TABLE api_client (
  id                     TEXT PRIMARY KEY,
  practice_id            TEXT NOT NULL REFERENCES practice (id),
  name                   TEXT NOT NULL CHECK (trim(name) <> '' AND name = trim(name)),
  key_prefix             TEXT NOT NULL CHECK (trim(key_prefix) <> ''),
  key_hash               TEXT NOT NULL UNIQUE CHECK (length(key_hash) = 64),
  scopes                 TEXT NOT NULL CHECK (json_valid(scopes) AND json_type(scopes) = 'array'),
  office_id              TEXT REFERENCES office (id),
  acting_user_id         TEXT REFERENCES user (id),
  rate_limit_per_minute  INTEGER NOT NULL DEFAULT 60 CHECK (rate_limit_per_minute > 0),
  sandbox                INTEGER NOT NULL DEFAULT 0 CHECK (sandbox IN (0, 1)),
  created_at             TEXT NOT NULL CHECK (created_at <> ''),
  created_by             TEXT NOT NULL REFERENCES user (id),
  revoked_at             TEXT,
  revoked_by             TEXT REFERENCES user (id),
  command_id             TEXT NOT NULL REFERENCES command (id),
  CHECK ((revoked_at IS NULL) = (revoked_by IS NULL))
) STRICT, WITHOUT ROWID;
CREATE INDEX api_client_practice ON api_client (practice_id);
CREATE INDEX api_client_office ON api_client (office_id) WHERE office_id IS NOT NULL;
CREATE INDEX api_client_acting_user ON api_client (acting_user_id);
CREATE INDEX api_client_created_by ON api_client (created_by);
CREATE INDEX api_client_revoked_by ON api_client (revoked_by) WHERE revoked_by IS NOT NULL;
CREATE INDEX api_client_command ON api_client (command_id);

CREATE TABLE api_client_log (
  id             TEXT PRIMARY KEY,
  api_client_id  TEXT NOT NULL REFERENCES api_client (id),
  method         TEXT NOT NULL CHECK (trim(method) <> ''),
  path           TEXT NOT NULL CHECK (trim(path) <> ''),
  status         INTEGER NOT NULL CHECK (status BETWEEN 100 AND 599),
  rate_limited   INTEGER NOT NULL DEFAULT 0 CHECK (rate_limited IN (0, 1)),
  occurred_at    TEXT NOT NULL CHECK (occurred_at <> '')
) STRICT, WITHOUT ROWID;
CREATE INDEX api_client_log_client_time ON api_client_log (api_client_id, occurred_at);

CREATE TRIGGER api_client_log_no_update
BEFORE UPDATE ON api_client_log
BEGIN
  SELECT RAISE(ABORT, 'api client log is immutable');
END;

CREATE TRIGGER api_client_log_no_delete
BEFORE DELETE ON api_client_log
BEGIN
  SELECT RAISE(ABORT, 'api client log is immutable');
END;

CREATE TABLE integration (
  id               TEXT PRIMARY KEY,
  practice_id      TEXT NOT NULL REFERENCES practice (id),
  name             TEXT NOT NULL CHECK (trim(name) <> '' AND name = trim(name)),
  kind             TEXT NOT NULL CHECK (kind IN ('imaging', 'clearinghouse', 'payments', 'messaging', 'analytics')),
  alert_role_name  TEXT NOT NULL CHECK (trim(alert_role_name) <> '' AND alert_role_name = trim(alert_role_name)),
  status           TEXT NOT NULL CHECK (status IN ('healthy', 'failing', 'paused')),
  last_success_at  TEXT,
  last_failure_at  TEXT,
  last_error       TEXT CHECK (last_error IS NULL OR trim(last_error) <> ''),
  UNIQUE (practice_id, name),
  CHECK (status <> 'failing' OR (last_failure_at IS NOT NULL AND last_error IS NOT NULL))
) STRICT, WITHOUT ROWID;
CREATE INDEX integration_practice ON integration (practice_id);

CREATE TABLE integration_sync_record (
  id               TEXT PRIMARY KEY,
  integration_id   TEXT NOT NULL REFERENCES integration (id),
  entity_type      TEXT NOT NULL CHECK (trim(entity_type) <> '' AND entity_type = trim(entity_type)),
  entity_id        TEXT NOT NULL CHECK (trim(entity_id) <> '' AND entity_id = trim(entity_id)),
  status           TEXT NOT NULL CHECK (status IN ('pending', 'failed', 'synced')),
  error_message    TEXT CHECK (error_message IS NULL OR trim(error_message) <> ''),
  attempts         INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
  last_attempt_at  TEXT,
  synced_at        TEXT,
  CHECK ((status = 'synced') = (synced_at IS NOT NULL)),
  CHECK (status <> 'failed' OR error_message IS NOT NULL)
) STRICT, WITHOUT ROWID;
CREATE INDEX integration_sync_record_integration ON integration_sync_record (integration_id);

CREATE TABLE office_heartbeat (
  id                TEXT PRIMARY KEY,
  position          INTEGER NOT NULL UNIQUE CHECK (position >= 1),
  office_pc_id      TEXT NOT NULL CHECK (length(trim(office_pc_id)) > 0),
  office_id         TEXT NOT NULL REFERENCES office (id),
  office_clock_utc  TEXT NOT NULL CHECK (office_clock_utc <> ''),
  server_clock_utc  TEXT NOT NULL CHECK (server_clock_utc <> ''),
  skew_ms           INTEGER NOT NULL,
  limit_ms          INTEGER NOT NULL CHECK (limit_ms > 0),
  exceeds_limit     INTEGER NOT NULL CHECK (exceeds_limit IN (0, 1)),
  recorded_at       TEXT NOT NULL CHECK (recorded_at <> ''),
  command_id        TEXT NOT NULL REFERENCES command (id),
  CHECK (exceeds_limit = (abs(skew_ms) > limit_ms))
) STRICT, WITHOUT ROWID;
CREATE INDEX office_heartbeat_pc_recorded ON office_heartbeat (office_id, office_pc_id, recorded_at, position);
CREATE INDEX office_heartbeat_command ON office_heartbeat (command_id);

CREATE TRIGGER office_heartbeat_no_update
BEFORE UPDATE ON office_heartbeat
BEGIN
  SELECT RAISE(ABORT, 'office heartbeat is immutable');
END;

CREATE TRIGGER office_heartbeat_no_delete
BEFORE DELETE ON office_heartbeat
BEGIN
  SELECT RAISE(ABORT, 'office heartbeat is immutable');
END;

CREATE TABLE practice_preference (
  key                TEXT PRIMARY KEY CHECK (length(trim(key)) > 0),
  value_json         TEXT NOT NULL CHECK (json_valid(value_json)),
  updated_at         TEXT NOT NULL CHECK (updated_at <> ''),
  updated_by_user_id TEXT NOT NULL REFERENCES user (id),
  command_id         TEXT NOT NULL REFERENCES command (id)
) STRICT, WITHOUT ROWID;
CREATE INDEX practice_preference_updated_by ON practice_preference (updated_by_user_id);
CREATE INDEX practice_preference_command ON practice_preference (command_id);

CREATE TABLE web_submission (
  id                     TEXT PRIMARY KEY,
  office_id              TEXT NOT NULL REFERENCES office (id),
  source                 TEXT NOT NULL CHECK (length(trim(source)) > 0),
  external_id            TEXT NOT NULL CHECK (length(trim(external_id)) > 0),
  kind                   TEXT NOT NULL CHECK (kind IN ('online_booking', 'intake_form')),
  raw_json               TEXT NOT NULL CHECK (json_valid(raw_json)),
  received_at            TEXT NOT NULL CHECK (received_at <> ''),
  processed_command_id   TEXT REFERENCES command (id),
  outcome                TEXT NOT NULL DEFAULT 'pending'
                         CHECK (outcome IN ('pending', 'matched_existing', 'created_new', 'booked', 'declined')),
  matched_person_id      TEXT REFERENCES person (id),
  matched_patient_id     TEXT REFERENCES patient (id),
  booked_appointment_id  TEXT REFERENCES appointment (id),
  UNIQUE (source, external_id),
  CHECK ((outcome = 'pending') = (processed_command_id IS NULL)),
  CHECK (outcome <> 'booked' OR (matched_person_id IS NOT NULL AND matched_patient_id IS NOT NULL AND booked_appointment_id IS NOT NULL)),
  CHECK (outcome NOT IN ('pending', 'declined') OR (matched_person_id IS NULL AND matched_patient_id IS NULL AND booked_appointment_id IS NULL)),
  CHECK (outcome <> 'matched_existing' OR (matched_person_id IS NOT NULL AND booked_appointment_id IS NULL)),
  CHECK (outcome <> 'created_new' OR (matched_person_id IS NOT NULL AND matched_patient_id IS NOT NULL AND booked_appointment_id IS NULL))
) STRICT, WITHOUT ROWID;
CREATE INDEX web_submission_office ON web_submission (office_id);
CREATE INDEX web_submission_command ON web_submission (processed_command_id)
  WHERE processed_command_id IS NOT NULL;
CREATE INDEX web_submission_person ON web_submission (matched_person_id)
  WHERE matched_person_id IS NOT NULL;
CREATE INDEX web_submission_patient ON web_submission (matched_patient_id)
  WHERE matched_patient_id IS NOT NULL;
CREATE INDEX web_submission_appointment ON web_submission (booked_appointment_id)
  WHERE booked_appointment_id IS NOT NULL;

CREATE TRIGGER web_submission_raw_immutable
BEFORE UPDATE ON web_submission
WHEN NEW.id <> OLD.id
  OR NEW.office_id <> OLD.office_id
  OR NEW.source <> OLD.source
  OR NEW.external_id <> OLD.external_id
  OR NEW.kind <> OLD.kind
  OR NEW.raw_json <> OLD.raw_json
  OR NEW.received_at <> OLD.received_at
  OR OLD.outcome <> 'pending'
BEGIN
  SELECT RAISE(ABORT, 'web submission raw payload and processed outcome are immutable');
END;

CREATE TRIGGER web_submission_no_delete
BEFORE DELETE ON web_submission
BEGIN
  SELECT RAISE(ABORT, 'web submission is immutable and cannot be deleted');
END;

CREATE TABLE staff_task (
  id                TEXT PRIMARY KEY,
  practice_id       TEXT NOT NULL REFERENCES practice (id),
  office_id         TEXT NOT NULL REFERENCES office (id),
  patient_id        TEXT REFERENCES patient (id),
  entity_kind       TEXT NOT NULL
                    CHECK (entity_kind IN ('patient', 'appointment', 'claim', 'treatment_plan', 'lab_case', 'web_submission', 'none')),
  entity_id         TEXT CHECK (entity_id IS NULL OR (trim(entity_id) <> '' AND entity_id = trim(entity_id))),
  title             TEXT NOT NULL CHECK (trim(title) <> '' AND title = trim(title)),
  notes             TEXT CHECK (notes IS NULL OR (trim(notes) <> '' AND notes = trim(notes))),
  priority          TEXT NOT NULL DEFAULT 'important' CHECK (priority IN ('fyi', 'important', 'urgent')),
  status            TEXT NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'snoozed', 'completed', 'cancelled')),
  assigned_user_id  TEXT REFERENCES user (id),
  assigned_role_id  TEXT REFERENCES role (id),
  due_on            TEXT CHECK (due_on IS NULL OR due_on GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'),
  snoozed_until     TEXT CHECK (snoozed_until IS NULL OR snoozed_until GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'),
  created_by        TEXT NOT NULL REFERENCES user (id),
  created_at        TEXT NOT NULL CHECK (created_at <> ''),
  completed_by      TEXT REFERENCES user (id),
  completed_at      TEXT CHECK (completed_at IS NULL OR completed_at <> ''),
  completion_note   TEXT CHECK (completion_note IS NULL OR (trim(completion_note) <> '' AND completion_note = trim(completion_note))),
  command_id        TEXT NOT NULL REFERENCES command (id),
  CHECK ((entity_kind = 'none') = (entity_id IS NULL)),
  CHECK (entity_kind <> 'patient' OR (patient_id IS NOT NULL AND patient_id = entity_id)),
  CHECK ((status = 'snoozed') = (snoozed_until IS NOT NULL)),
  CHECK (assigned_user_id IS NULL OR assigned_role_id IS NULL),
  CHECK ((status = 'completed') = (completed_by IS NOT NULL)),
  CHECK ((status = 'completed') = (completed_at IS NOT NULL)),
  CHECK (status = 'completed' OR completion_note IS NULL)
) STRICT, WITHOUT ROWID;
CREATE INDEX staff_task_practice ON staff_task (practice_id);
CREATE INDEX staff_task_patient ON staff_task (patient_id) WHERE patient_id IS NOT NULL;
CREATE INDEX staff_task_assigned_user ON staff_task (assigned_user_id) WHERE assigned_user_id IS NOT NULL;
CREATE INDEX staff_task_assigned_role ON staff_task (assigned_role_id) WHERE assigned_role_id IS NOT NULL;
CREATE INDEX staff_task_created_by ON staff_task (created_by);
CREATE INDEX staff_task_completed_by ON staff_task (completed_by) WHERE completed_by IS NOT NULL;
CREATE INDEX staff_task_command ON staff_task (command_id);
CREATE INDEX staff_task_office_status_due ON staff_task (office_id, status, due_on);

CREATE TRIGGER staff_task_no_delete
BEFORE DELETE ON staff_task
BEGIN
  SELECT RAISE(ABORT, 'staff task cannot be deleted');
END;

CREATE TABLE staff_task_event (
  id                TEXT PRIMARY KEY,
  position          INTEGER NOT NULL UNIQUE CHECK (position >= 1),
  task_id           TEXT NOT NULL REFERENCES staff_task (id),
  event_type        TEXT NOT NULL
                    CHECK (event_type IN ('created', 'assigned', 'snoozed', 'reopened', 'completed', 'cancelled')),
  occurred_at       TEXT NOT NULL CHECK (occurred_at <> ''),
  user_id           TEXT NOT NULL REFERENCES user (id),
  assigned_user_id  TEXT REFERENCES user (id),
  assigned_role_id  TEXT REFERENCES role (id),
  snoozed_until     TEXT CHECK (snoozed_until IS NULL OR snoozed_until GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'),
  note              TEXT CHECK (note IS NULL OR (trim(note) <> '' AND note = trim(note))),
  command_id        TEXT NOT NULL REFERENCES command (id),
  CHECK (assigned_user_id IS NULL OR assigned_role_id IS NULL),
  CHECK ((event_type = 'snoozed') = (snoozed_until IS NOT NULL)),
  CHECK (event_type <> 'cancelled' OR note IS NOT NULL)
) STRICT, WITHOUT ROWID;
CREATE INDEX staff_task_event_task ON staff_task_event (task_id, position);
CREATE INDEX staff_task_event_user ON staff_task_event (user_id);
CREATE INDEX staff_task_event_assigned_user ON staff_task_event (assigned_user_id) WHERE assigned_user_id IS NOT NULL;
CREATE INDEX staff_task_event_assigned_role ON staff_task_event (assigned_role_id) WHERE assigned_role_id IS NOT NULL;
CREATE INDEX staff_task_event_command ON staff_task_event (command_id);

CREATE TRIGGER staff_task_event_no_update
BEFORE UPDATE ON staff_task_event
BEGIN
  SELECT RAISE(ABORT, 'staff task event is immutable');
END;

CREATE TRIGGER staff_task_event_no_delete
BEFORE DELETE ON staff_task_event
BEGIN
  SELECT RAISE(ABORT, 'staff task event is immutable');
END;

CREATE TABLE exception_threshold (
  kind                 TEXT PRIMARY KEY
                       CHECK (kind IN (
                         'unconfirmed_visits',
                         'unacknowledged_medical_alerts',
                         'overdue_lab_cases',
                         'eligibility_reverification',
                         'unsigned_clinical_notes',
                         'aged_or_denied_claims',
                         'overdue_payment_plans',
                         'integration_sync_failures',
                         'overdue_staff_tasks'
                       )),
  fyi_threshold        INTEGER NOT NULL CHECK (fyi_threshold >= 0),
  important_threshold  INTEGER NOT NULL CHECK (important_threshold >= 0),
  urgent_threshold     INTEGER NOT NULL CHECK (urgent_threshold >= 0),
  updated_at           TEXT NOT NULL CHECK (updated_at <> ''),
  updated_by_user_id   TEXT NOT NULL REFERENCES user (id),
  command_id           TEXT NOT NULL REFERENCES command (id)
) STRICT, WITHOUT ROWID;
CREATE INDEX exception_threshold_updated_by ON exception_threshold (updated_by_user_id);
CREATE INDEX exception_threshold_command ON exception_threshold (command_id);

CREATE TABLE saved_worklist (
  id             TEXT PRIMARY KEY,
  practice_id    TEXT NOT NULL REFERENCES practice (id),
  name           TEXT NOT NULL CHECK (trim(name) <> '' AND name = trim(name)),
  source_report  TEXT NOT NULL CHECK (trim(source_report) <> '' AND source_report = trim(source_report)),
  filters_json   TEXT NOT NULL DEFAULT '{}',
  columns_json   TEXT NOT NULL DEFAULT '[]',
  sort_column    TEXT CHECK (sort_column IS NULL OR (trim(sort_column) <> '' AND sort_column = trim(sort_column))),
  sort_dir       TEXT NOT NULL DEFAULT 'asc' CHECK (sort_dir IN ('asc', 'desc')),
  shared         INTEGER NOT NULL DEFAULT 0 CHECK (shared IN (0, 1)),
  created_by     TEXT NOT NULL REFERENCES user (id),
  created_at     TEXT NOT NULL CHECK (created_at <> ''),
  updated_at     TEXT NOT NULL CHECK (updated_at <> ''),
  retired        INTEGER NOT NULL DEFAULT 0 CHECK (retired IN (0, 1)),
  command_id     TEXT NOT NULL REFERENCES command (id)
) STRICT, WITHOUT ROWID;
CREATE INDEX saved_worklist_practice ON saved_worklist (practice_id);
CREATE INDEX saved_worklist_created_by ON saved_worklist (created_by);
CREATE INDEX saved_worklist_command ON saved_worklist (command_id);

CREATE TABLE worklist_batch_policy (
  practice_id     TEXT PRIMARY KEY REFERENCES practice (id),
  max_batch_size  INTEGER NOT NULL CHECK (max_batch_size >= 1 AND max_batch_size <= 500),
  updated_at      TEXT NOT NULL CHECK (updated_at <> ''),
  updated_by      TEXT NOT NULL REFERENCES user (id),
  command_id      TEXT NOT NULL REFERENCES command (id)
) STRICT, WITHOUT ROWID;
CREATE INDEX worklist_batch_policy_updated_by ON worklist_batch_policy (updated_by);
CREATE INDEX worklist_batch_policy_command ON worklist_batch_policy (command_id);

CREATE TABLE worklist_batch_run (
  id            TEXT PRIMARY KEY,
  practice_id   TEXT NOT NULL REFERENCES practice (id),
  action_kind   TEXT NOT NULL CHECK (action_kind IN ('record_outreach', 'queue_message', 'create_staff_task')),
  preview_hash  TEXT NOT NULL CHECK (preview_hash <> ''),
  summary_json  TEXT NOT NULL CHECK (summary_json <> ''),
  executed_by   TEXT NOT NULL REFERENCES user (id),
  executed_at   TEXT NOT NULL CHECK (executed_at <> ''),
  command_id    TEXT NOT NULL REFERENCES command (id)
) STRICT, WITHOUT ROWID;
CREATE INDEX worklist_batch_run_practice ON worklist_batch_run (practice_id);
CREATE INDEX worklist_batch_run_executed_by ON worklist_batch_run (executed_by);
CREATE INDEX worklist_batch_run_command ON worklist_batch_run (command_id);

CREATE TRIGGER worklist_batch_run_no_update
BEFORE UPDATE ON worklist_batch_run
BEGIN
  SELECT RAISE(ABORT, 'worklist batch run is immutable');
END;

CREATE TRIGGER worklist_batch_run_no_delete
BEFORE DELETE ON worklist_batch_run
BEGIN
  SELECT RAISE(ABORT, 'worklist batch run is immutable');
END;

CREATE TABLE domain_event (
  cursor        INTEGER PRIMARY KEY AUTOINCREMENT,
  event_id      TEXT NOT NULL UNIQUE CHECK (event_id <> ''),
  event_type    TEXT NOT NULL CHECK (event_type IN (
                  'appointment.booked',
                  'appointment.confirmed',
                  'appointment.arrived',
                  'appointment.cancelled',
                  'appointment.no_show',
                  'procedure.completed',
                  'plan.accepted',
                  'claim.submitted',
                  'claim.denied',
                  'claim.adjudicated',
                  'lab_case.overdue',
                  'web_submission.staged',
                  'task.created',
                  'task.completed',
                  'patient.merged',
                  'inbox_message.received'
                )),
  entity_kind   TEXT NOT NULL CHECK (entity_kind <> ''),
  entity_id     TEXT NOT NULL CHECK (entity_id <> ''),
  office_id     TEXT REFERENCES office (id),
  patient_id    TEXT REFERENCES patient (id),
  command_id    TEXT NOT NULL REFERENCES command (id),
  occurred_at   TEXT NOT NULL CHECK (occurred_at <> ''),
  payload_json  TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(payload_json) AND json_type(payload_json) = 'object')
) STRICT;
CREATE INDEX domain_event_type_cursor ON domain_event (event_type, cursor);
CREATE INDEX domain_event_office_cursor ON domain_event (office_id, cursor);
CREATE INDEX domain_event_patient_cursor ON domain_event (patient_id, cursor);
CREATE INDEX domain_event_command ON domain_event (command_id);

CREATE TRIGGER domain_event_no_update
BEFORE UPDATE ON domain_event
BEGIN
  SELECT RAISE(ABORT, 'domain event is immutable');
END;

CREATE TRIGGER domain_event_no_delete
BEFORE DELETE ON domain_event
BEGIN
  SELECT RAISE(ABORT, 'domain event is immutable');
END;

CREATE TABLE mcp_event_subscription (
  id                   TEXT PRIMARY KEY,
  api_client_id        TEXT NOT NULL REFERENCES api_client (id),
  event_types_json     TEXT NOT NULL CHECK (json_valid(event_types_json) AND json_type(event_types_json) = 'array'),
  office_id            TEXT REFERENCES office (id),
  delivery_mode        TEXT NOT NULL CHECK (delivery_mode IN ('poll', 'sse', 'webhook')),
  webhook_url          TEXT CHECK (webhook_url IS NULL OR trim(webhook_url) <> ''),
  webhook_secret       TEXT CHECK (webhook_secret IS NULL OR trim(webhook_secret) <> ''),
  webhook_secret_hash  TEXT CHECK (webhook_secret_hash IS NULL OR length(webhook_secret_hash) = 64),
  last_acked_cursor    INTEGER NOT NULL DEFAULT 0 CHECK (last_acked_cursor >= 0),
  max_attempts         INTEGER NOT NULL DEFAULT 5 CHECK (max_attempts BETWEEN 1 AND 20),
  active               INTEGER NOT NULL DEFAULT 1 CHECK (active IN (0, 1)),
  created_at           TEXT NOT NULL CHECK (created_at <> ''),
  unsubscribed_at      TEXT,
  command_id           TEXT NOT NULL REFERENCES command (id),
  CHECK ((delivery_mode = 'webhook') = (webhook_url IS NOT NULL)),
  CHECK ((delivery_mode = 'webhook') = (webhook_secret IS NOT NULL)),
  CHECK ((delivery_mode = 'webhook') = (webhook_secret_hash IS NOT NULL)),
  CHECK ((active = 0) = (unsubscribed_at IS NOT NULL))
) STRICT, WITHOUT ROWID;
CREATE INDEX mcp_event_subscription_client ON mcp_event_subscription (api_client_id);
CREATE INDEX mcp_event_subscription_office ON mcp_event_subscription (office_id);
CREATE INDEX mcp_event_subscription_command ON mcp_event_subscription (command_id);

CREATE TABLE mcp_event_delivery (
  id                TEXT PRIMARY KEY,
  subscription_id   TEXT NOT NULL REFERENCES mcp_event_subscription (id),
  event_cursor      INTEGER NOT NULL REFERENCES domain_event (cursor),
  event_id          TEXT NOT NULL CHECK (event_id <> ''),
  delivery_state    TEXT NOT NULL CHECK (delivery_state IN ('pending', 'delivered', 'failed', 'dead_letter')),
  attempts          INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
  max_attempts      INTEGER NOT NULL DEFAULT 5 CHECK (max_attempts BETWEEN 1 AND 20),
  next_attempt_at   TEXT,
  last_http_status  INTEGER CHECK (last_http_status IS NULL OR last_http_status BETWEEN 100 AND 599),
  last_error        TEXT,
  created_at        TEXT NOT NULL CHECK (created_at <> ''),
  updated_at        TEXT NOT NULL CHECK (updated_at <> ''),
  UNIQUE (subscription_id, event_cursor)
) STRICT, WITHOUT ROWID;
CREATE INDEX mcp_event_delivery_subscription ON mcp_event_delivery (subscription_id, delivery_state);
CREATE INDEX mcp_event_delivery_cursor ON mcp_event_delivery (event_cursor);
CREATE INDEX mcp_event_delivery_due ON mcp_event_delivery (delivery_state, next_attempt_at);

CREATE TABLE workflow_setting (
  practice_id    TEXT PRIMARY KEY REFERENCES practice (id),
  global_paused  INTEGER NOT NULL DEFAULT 0 CHECK (global_paused IN (0, 1)),
  paused_reason  TEXT CHECK (paused_reason IS NULL OR trim(paused_reason) <> ''),
  paused_by      TEXT REFERENCES user (id),
  paused_at      TEXT,
  updated_at     TEXT NOT NULL CHECK (updated_at <> ''),
  command_id     TEXT NOT NULL REFERENCES command (id),
  CHECK ((global_paused = 0 AND paused_reason IS NULL AND paused_by IS NULL AND paused_at IS NULL)
         OR (global_paused = 1 AND paused_by IS NOT NULL AND paused_at IS NOT NULL))
) STRICT, WITHOUT ROWID;
CREATE INDEX workflow_setting_paused_by ON workflow_setting (paused_by) WHERE paused_by IS NOT NULL;
CREATE INDEX workflow_setting_command ON workflow_setting (command_id);

CREATE TABLE workflow_rule (
  id                     TEXT PRIMARY KEY,
  practice_id            TEXT NOT NULL REFERENCES practice (id),
  office_id              TEXT REFERENCES office (id),
  slug                   TEXT NOT NULL CHECK (trim(slug) <> '' AND slug = trim(slug)),
  name                   TEXT NOT NULL CHECK (trim(name) <> '' AND name = trim(name)),
  description            TEXT CHECK (description IS NULL OR trim(description) <> ''),
  status                 TEXT NOT NULL DEFAULT 'draft'
                         CHECK (status IN ('draft', 'pending_approval', 'active', 'paused', 'archived')),
  current_version_number INTEGER NOT NULL DEFAULT 1 CHECK (current_version_number >= 1),
  active_version_number  INTEGER CHECK (active_version_number IS NULL OR active_version_number >= 1),
  debounce_seconds       INTEGER NOT NULL DEFAULT 0 CHECK (debounce_seconds BETWEEN 0 AND 86400),
  max_recursion_depth    INTEGER NOT NULL DEFAULT 3 CHECK (max_recursion_depth BETWEEN 1 AND 10),
  created_by             TEXT NOT NULL REFERENCES user (id),
  created_at             TEXT NOT NULL CHECK (created_at <> ''),
  updated_at             TEXT NOT NULL CHECK (updated_at <> ''),
  command_id             TEXT NOT NULL REFERENCES command (id),
  UNIQUE (practice_id, slug),
  CHECK (status <> 'active' OR active_version_number IS NOT NULL)
) STRICT, WITHOUT ROWID;
CREATE INDEX workflow_rule_practice ON workflow_rule (practice_id);
CREATE INDEX workflow_rule_office ON workflow_rule (office_id);
CREATE INDEX workflow_rule_created_by ON workflow_rule (created_by);
CREATE INDEX workflow_rule_command ON workflow_rule (command_id);
CREATE INDEX workflow_rule_status ON workflow_rule (status, id);

CREATE TRIGGER workflow_rule_no_delete
BEFORE DELETE ON workflow_rule
BEGIN
  SELECT RAISE(ABORT, 'workflow rule cannot be deleted');
END;

CREATE TABLE workflow_rule_version (
  id              TEXT PRIMARY KEY,
  rule_id         TEXT NOT NULL REFERENCES workflow_rule (id),
  version_number  INTEGER NOT NULL CHECK (version_number >= 1),
  trigger_kind    TEXT NOT NULL CHECK (trigger_kind IN ('domain_event', 'schedule')),
  trigger_json    TEXT NOT NULL CHECK (json_valid(trigger_json) AND json_type(trigger_json) = 'object'),
  criteria_json   TEXT NOT NULL CHECK (json_valid(criteria_json) AND json_type(criteria_json) = 'object'),
  actions_json    TEXT NOT NULL CHECK (json_valid(actions_json) AND json_type(actions_json) = 'array'),
  authored_by     TEXT NOT NULL REFERENCES user (id),
  approved_by     TEXT REFERENCES user (id),
  created_at      TEXT NOT NULL CHECK (created_at <> ''),
  command_id      TEXT NOT NULL REFERENCES command (id),
  UNIQUE (rule_id, version_number)
) STRICT, WITHOUT ROWID;
CREATE INDEX workflow_rule_version_rule ON workflow_rule_version (rule_id, version_number);
CREATE INDEX workflow_rule_version_authored_by ON workflow_rule_version (authored_by);
CREATE INDEX workflow_rule_version_approved_by ON workflow_rule_version (approved_by) WHERE approved_by IS NOT NULL;
CREATE INDEX workflow_rule_version_command ON workflow_rule_version (command_id);

CREATE TRIGGER workflow_rule_version_no_update
BEFORE UPDATE ON workflow_rule_version
BEGIN
  SELECT RAISE(ABORT, 'workflow rule version is immutable');
END;

CREATE TRIGGER workflow_rule_version_no_delete
BEFORE DELETE ON workflow_rule_version
BEGIN
  SELECT RAISE(ABORT, 'workflow rule version is immutable');
END;

CREATE TABLE workflow_run (
  id                TEXT PRIMARY KEY,
  rule_id           TEXT NOT NULL REFERENCES workflow_rule (id),
  rule_version_id   TEXT NOT NULL REFERENCES workflow_rule_version (id),
  office_id         TEXT REFERENCES office (id),
  patient_id        TEXT REFERENCES patient (id),
  trigger_event_id  TEXT CHECK (trigger_event_id IS NULL OR trim(trigger_event_id) <> ''),
  trigger_cursor    INTEGER REFERENCES domain_event (cursor),
  dedupe_key        TEXT NOT NULL CHECK (dedupe_key <> ''),
  recursion_depth   INTEGER NOT NULL DEFAULT 0 CHECK (recursion_depth >= 0),
  status            TEXT NOT NULL
                    CHECK (status IN ('pending', 'running', 'waiting_delay', 'awaiting_approval', 'completed', 'skipped', 'failed', 'cancelled')),
  trace_json        TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(trace_json) AND json_type(trace_json) = 'object'),
  error_message     TEXT CHECK (error_message IS NULL OR trim(error_message) <> ''),
  next_resume_at    TEXT,
  started_at        TEXT NOT NULL CHECK (started_at <> ''),
  finished_at       TEXT,
  command_id        TEXT REFERENCES command (id),
  UNIQUE (rule_version_id, dedupe_key)
) STRICT, WITHOUT ROWID;
CREATE INDEX workflow_run_rule ON workflow_run (rule_id);
CREATE INDEX workflow_run_version ON workflow_run (rule_version_id);
CREATE INDEX workflow_run_office ON workflow_run (office_id);
CREATE INDEX workflow_run_patient ON workflow_run (patient_id);
CREATE INDEX workflow_run_trigger_cursor ON workflow_run (trigger_cursor) WHERE trigger_cursor IS NOT NULL;
CREATE INDEX workflow_run_command ON workflow_run (command_id) WHERE command_id IS NOT NULL;
CREATE INDEX workflow_run_status_resume ON workflow_run (status, next_resume_at);

CREATE TRIGGER workflow_run_no_delete
BEFORE DELETE ON workflow_run
BEGIN
  SELECT RAISE(ABORT, 'workflow run cannot be deleted');
END;

CREATE TABLE workflow_step (
  id                   TEXT PRIMARY KEY,
  run_id               TEXT NOT NULL REFERENCES workflow_run (id),
  step_index           INTEGER NOT NULL CHECK (step_index >= 0),
  action_kind          TEXT NOT NULL
                       CHECK (action_kind IN ('in_app_alert', 'create_staff_task', 'queue_patient_message', 'generate_document', 'propose_record_write')),
  status               TEXT NOT NULL
                       CHECK (status IN ('pending', 'completed', 'skipped', 'failed', 'cancelled')),
  attempts             INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
  max_attempts         INTEGER NOT NULL DEFAULT 3 CHECK (max_attempts BETWEEN 1 AND 10),
  delay_until          TEXT,
  input_json           TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(input_json) AND json_type(input_json) = 'object'),
  output_json          TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(output_json) AND json_type(output_json) = 'object'),
  error_message        TEXT CHECK (error_message IS NULL OR trim(error_message) <> ''),
  idempotency_key      TEXT NOT NULL CHECK (idempotency_key <> ''),
  executed_command_id  TEXT REFERENCES command (id),
  updated_at           TEXT NOT NULL CHECK (updated_at <> ''),
  UNIQUE (run_id, step_index),
  UNIQUE (idempotency_key)
) STRICT, WITHOUT ROWID;
CREATE INDEX workflow_step_run ON workflow_step (run_id, step_index);
CREATE INDEX workflow_step_executed_command ON workflow_step (executed_command_id) WHERE executed_command_id IS NOT NULL;
CREATE INDEX workflow_step_due ON workflow_step (status, delay_until);

CREATE TRIGGER workflow_step_no_delete
BEFORE DELETE ON workflow_step
BEGIN
  SELECT RAISE(ABORT, 'workflow step cannot be deleted');
END;

CREATE TABLE workflow_approval (
  id                     TEXT PRIMARY KEY,
  run_id                 TEXT NOT NULL REFERENCES workflow_run (id),
  step_id                TEXT NOT NULL REFERENCES workflow_step (id),
  rule_id                TEXT NOT NULL REFERENCES workflow_rule (id),
  office_id              TEXT REFERENCES office (id),
  patient_id             TEXT REFERENCES patient (id),
  proposed_action        TEXT NOT NULL CHECK (trim(proposed_action) <> ''),
  proposed_payload_json  TEXT NOT NULL CHECK (json_valid(proposed_payload_json) AND json_type(proposed_payload_json) = 'object'),
  summary                TEXT NOT NULL CHECK (trim(summary) <> ''),
  status                 TEXT NOT NULL DEFAULT 'pending'
                         CHECK (status IN ('pending', 'approved', 'rejected', 'expired')),
  requested_at           TEXT NOT NULL CHECK (requested_at <> ''),
  decided_by             TEXT REFERENCES user (id),
  decided_at             TEXT,
  decision_note          TEXT CHECK (decision_note IS NULL OR trim(decision_note) <> ''),
  executed_command_id    TEXT REFERENCES command (id),
  CHECK ((status IN ('approved', 'rejected')) = (decided_by IS NOT NULL)),
  CHECK ((status IN ('approved', 'rejected')) = (decided_at IS NOT NULL))
) STRICT, WITHOUT ROWID;
CREATE INDEX workflow_approval_run ON workflow_approval (run_id);
CREATE INDEX workflow_approval_step ON workflow_approval (step_id);
CREATE INDEX workflow_approval_rule ON workflow_approval (rule_id);
CREATE INDEX workflow_approval_office ON workflow_approval (office_id);
CREATE INDEX workflow_approval_patient ON workflow_approval (patient_id);
CREATE INDEX workflow_approval_decided_by ON workflow_approval (decided_by) WHERE decided_by IS NOT NULL;
CREATE INDEX workflow_approval_executed_command ON workflow_approval (executed_command_id) WHERE executed_command_id IS NOT NULL;
CREATE INDEX workflow_approval_status ON workflow_approval (status, requested_at);

CREATE TRIGGER workflow_approval_no_delete
BEFORE DELETE ON workflow_approval
BEGIN
  SELECT RAISE(ABORT, 'workflow approval cannot be deleted');
END;

CREATE TABLE workflow_in_app_alert (
  id                   TEXT PRIMARY KEY,
  rule_id              TEXT NOT NULL REFERENCES workflow_rule (id),
  run_id               TEXT NOT NULL REFERENCES workflow_run (id),
  office_id            TEXT REFERENCES office (id),
  patient_id           TEXT REFERENCES patient (id),
  appointment_id       TEXT REFERENCES appointment (id),
  severity             TEXT NOT NULL CHECK (severity IN ('fyi', 'important', 'urgent')),
  title                TEXT NOT NULL CHECK (trim(title) <> ''),
  body                 TEXT NOT NULL CHECK (trim(body) <> ''),
  status               TEXT NOT NULL DEFAULT 'active'
                       CHECK (status IN ('active', 'acknowledged', 'dismissed')),
  created_at           TEXT NOT NULL CHECK (created_at <> ''),
  acknowledged_by      TEXT REFERENCES user (id),
  acknowledged_at      TEXT,
  acknowledgment_note  TEXT CHECK (acknowledgment_note IS NULL OR trim(acknowledgment_note) <> ''),
  command_id           TEXT REFERENCES command (id),
  CHECK ((status = 'active') = (acknowledged_by IS NULL)),
  CHECK ((status = 'active') = (acknowledged_at IS NULL))
) STRICT, WITHOUT ROWID;
CREATE INDEX workflow_in_app_alert_rule ON workflow_in_app_alert (rule_id);
CREATE INDEX workflow_in_app_alert_run ON workflow_in_app_alert (run_id);
CREATE INDEX workflow_in_app_alert_office ON workflow_in_app_alert (office_id);
CREATE INDEX workflow_in_app_alert_appointment ON workflow_in_app_alert (appointment_id) WHERE appointment_id IS NOT NULL;
CREATE INDEX workflow_in_app_alert_acknowledged_by ON workflow_in_app_alert (acknowledged_by) WHERE acknowledged_by IS NOT NULL;
CREATE INDEX workflow_in_app_alert_command ON workflow_in_app_alert (command_id) WHERE command_id IS NOT NULL;
CREATE INDEX workflow_in_app_alert_active ON workflow_in_app_alert (patient_id, status);

CREATE TRIGGER workflow_in_app_alert_no_delete
BEFORE DELETE ON workflow_in_app_alert
BEGIN
  SELECT RAISE(ABORT, 'workflow in-app alert cannot be deleted');
END;
