use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io::BufRead;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::{NaiveDate, NaiveDateTime};
use prakari::access;
use prakari::backup::{self, BackupError, ServerLock};
use prakari::bundle_import::{self, BundleImportResult};
use prakari::commands::{CommandError, CommandRequest};
use prakari::credentials;
use prakari::dates::{date_text, parse_date};
use prakari::db::{Clock, Db};
use prakari::hours::{self, HoursChange, HoursSubject};
use prakari::ids::new_ulid;
use prakari::labs;
use prakari::local_time::ZoneError;
use prakari::organization::{self, NewUser, OperatoryKind, ProviderRole, SetupError, Termination};
use prakari::procedure_codes;
use prakari::sha256::sha256_hex;
use prakari::users;

use crate::admin_channel;
use crate::export;
use crate::hosted_replication::{self, DEFAULT_SYNC_INTERVAL_SECS, HostedLitestreamConfig};
use crate::hours_text;
use crate::managed_backup::bucket::LocalDirectoryBucket;
use crate::managed_backup::images::{backup_images_offsite, restore_images_offsite};
use crate::managed_backup::keys::{
    ManagedBackupKeys, default_rustic_meta_dir, init_or_rotate_keys_and_pdf,
};
use crate::managed_backup::snapshot::{backup_database_offsite, restore_database_offsite};
use crate::tls::acme::{compute_expiry_warning, days_until_expiry};
use crate::tls::rebind::{DnsLookup, RebindCheck, SystemAndDohLookup, check_dns_rebind};
use crate::tls::storage::{TlsStorage, default_tls_dir};

pub const USAGE: &str = "usage:\n  prakari-admin accept-clock --db <file>\n  prakari-admin set-password --db <file> --login <login>\n  prakari-admin create-user --db <file> --login <login> --name <name> --template <template key> [--office <office id>]\n  prakari-admin deactivate-user --db <file> --login <login>\n  prakari-admin reactivate-user --db <file> --login <login>\n  prakari-admin operatory-hide --db <file> (--operatory <id> | --operatory-name <name>) [--on YYYY-MM-DD]\n  prakari-admin operatory-unhide --db <file> (--operatory <id> | --operatory-name <name>)\n  prakari-admin operatory-kind --db <file> (--operatory <id> | --operatory-name <name>) --kind chair|note_lane\n  prakari-admin provider-hide --db <file> (--provider <id> | --provider-name <name>) [--on YYYY-MM-DD]\n  prakari-admin provider-unhide --db <file> (--provider <id> | --provider-name <name>)\n  prakari-admin provider-role --db <file> (--provider <id> | --provider-name <name>) --role dentist|hygienist|none\n  prakari-admin appointment-type-booking --db <file> (--appointment-type <id> | --appointment-type-name <name>) [--role dentist|hygienist] [--default-minutes <n>] [--exam-minutes <n>]\n  prakari-admin appointment-type-emergency --db <file> (--appointment-type <id> | --appointment-type-name <name>) --emergency yes|no\n  prakari-admin appointment-type-code --db <file> (--appointment-type <id> | --appointment-type-name <name>) (--code <code> | --clear)\n  prakari-admin appointment-type-operatory --db <file> (--appointment-type <id> | --appointment-type-name <name>) (--operatory <id> | --operatory-name <name>) [--remove]\n  prakari-admin office-production-goal --db <file> [--office <id> | --office-name <name>] (--cents <n> | --clear)\n  prakari-admin lab --db <file> --name <name> --turnaround-days <n> [--phone <phone>]\n  prakari-admin holiday --db <file> --on YYYY-MM-DD (--name <name> | --remove)\n  prakari-admin hours --db <file> [--office <id> | --office-name <name>] [--provider <id> | --provider-name <name> | --operatory <id> | --operatory-name <name>] --from YYYY-MM-DD (--weeks <weeks> | --practice-hours)\n  prakari-admin hours --db <file> [--office <id> | --office-name <name>] --no-schedule-from YYYY-MM-DD\n  prakari-admin backup --db <file> --to <folder or file>\n  prakari-admin restore --db <file> --from <copy>\n  prakari-admin import --db <new file> --from <bundle folder> [--reconcile]\n  prakari-admin reconcile --db <file> --from <bundle folder>\n  prakari-admin export --db <file> --to <new or empty folder> [--share <document folder>]\n  prakari-admin verify-export --from <export folder>\n  prakari-admin diagnostics --db <file> [--share <document folder>] [--format json|markdown]\n  prakari-admin tls status (--tls-dir <dir> | --db <file>)\n  prakari-admin tls check-rebind (--tls-dir <dir> | --db <file>) [--expected-ip <ip>]\n  prakari-admin hosted litestream-config --data-dir <dir> --bucket <bucket> --region <region> --kms-key <key> --out <yaml> [--sync-interval <seconds>]\n  prakari-admin hosted check-pitr --db <restored.sqlite>\n  prakari-admin managed-backup init-keys --keys-dir <dir> --practice-id <id> --practice-name <name> [--pdf <file>] [--rotate]\n  prakari-admin managed-backup backup-db --db <file> --keys <file> --bucket-dir <dir>\n  prakari-admin managed-backup restore-db --db <file> --bucket-dir <dir> --object <key> --db-key <age-secret-key>\n  prakari-admin managed-backup backup-images --share <dir> --keys <file> --bucket-dir <dir>\n  prakari-admin managed-backup restore-images --practice-id <id> --to <dir> --bucket-dir <dir> --image-password <password> [--snapshot <id|latest>]\n  prakari-admin mcp-stdio [--url <http(s)://host:port/mcp>] [--token <bearer>] [--ca-cert <pem>]\nset-password and create-user read the password from standard input, one line.\nappointment-type-booking does not read a password; an omitted --role, --default-minutes, or --exam-minutes clears that field.\nappointment-type-emergency does not read a password; --emergency yes flags the type as an emergency and --emergency no clears it.\nappointment-type-code does not read a password; --code sets the type's procedure code by code text and --clear stores none.\nappointment-type-operatory does not read a password; it lets the type be booked in that chair and, once a type has any chair, in no other. --remove takes the chair away again, and a type with no chairs set can be booked in any chair. Visits already booked stay where they are.\noffice-production-goal does not read a password; --cents sets the daily goal in cents and --clear stores no goal.\nlab does not read a password; it creates or updates the lab with that name, and omitting --phone clears the phone.\nholiday does not read a password; --name stores or renames the holiday on --on and --remove deletes it.\nprovider-role does not read a password; --role none clears the role.\nhours sets the practice schedule (no provider or operatory given), one operatory's hours, or one provider's own hours, from --from on; the office is optional when the file has one office. --weeks gives one to eight weeks separated by /, the first week starting on --from, repeating after the last. A week is groups separated by ;, each group is days then hours: days are Mon Tue Wed Thu Fri Sat Sun, listed with commas or as a span like Mon-Wed (Monday first), hours are 09:00-12:00 ranges joined with commas; a later week that is just off is a week with no hours. The first week must have days. Example, week 1 Mon Tue Wed and week 2 Wed Thu Fri, 9 to 5: --weeks \"Mon-Wed 09:00-17:00 / Wed-Fri 09:00-17:00\". A provider or operatory with --practice-hours goes back to the practice schedule from --from. --no-schedule-from DATE, for the practice schedule only, leaves the practice with no schedule from that date. hours prints the visits now outside the hours as a count per date; no patient is named. Week 1 is the seven days beginning on --from, so the weekdays in the example describe a Monday-to-Friday rotation only when --from is the first day of the practice's week: with --from 2026-11-09, a Monday, it opens Monday to Wednesday that week and Wednesday to Friday the next, while --from 2026-11-11, a Wednesday, makes week 1 Wednesday to Tuesday, so it opens Wednesday and then Monday to Friday. A range cannot end at 24:00, so a day that runs to midnight cannot be written. --provider-name and --operatory-name look only at the chosen office. A week of only off is refused: use --practice-hours or --no-schedule-from instead.\nrestore refuses while prakari-server is running and keeps the replaced file beside the database.\nimport validates a versioned interchange bundle, creates a new database file, and writes <db>.exceptions.tsv beside it; it refuses if --db already exists.\nexport writes prakari.sqlite (a checked copy of the database), dictionary.md (every table and column), documents.tsv (one row per stored document) and reconciliation.txt into the folder, with the document files under documents/ read from --share. It refuses a folder that is not empty, writes everything it can and then exits non-zero naming any document file it cannot find, cannot copy, whose path is unsafe (absolute or containing ..) or whose checksum differs, and exits non-zero if any count or the accounts receivable total differs between the database and its copy. Like backup, it opens the live file read-only, never changes it, and runs while the server is running; it refuses a file at another schema version.\nWhile prakari-server is running, write commands go through its admin channel (<db>.admin); backup reads the file read-only.";

const DATABASE_FLAG: &str = "--db";
const LOGIN_FLAG: &str = "--login";
const NAME_FLAG: &str = "--name";
const TEMPLATE_FLAG: &str = "--template";
const OFFICE_FLAG: &str = "--office";
const OPERATORY_FLAG: &str = "--operatory";
const OPERATORY_NAME_FLAG: &str = "--operatory-name";
const PROVIDER_FLAG: &str = "--provider";
const PROVIDER_NAME_FLAG: &str = "--provider-name";
const KIND_FLAG: &str = "--kind";
const ON_FLAG: &str = "--on";
const APPOINTMENT_TYPE_FLAG: &str = "--appointment-type";
const APPOINTMENT_TYPE_NAME_FLAG: &str = "--appointment-type-name";
const ROLE_FLAG: &str = "--role";
const DEFAULT_MINUTES_FLAG: &str = "--default-minutes";
const EXAM_MINUTES_FLAG: &str = "--exam-minutes";
const EMERGENCY_FLAG: &str = "--emergency";
const CODE_FLAG: &str = "--code";
const CENTS_FLAG: &str = "--cents";
const CLEAR_FLAG: &str = "--clear";
const TURNAROUND_DAYS_FLAG: &str = "--turnaround-days";
const PHONE_FLAG: &str = "--phone";
const REMOVE_FLAG: &str = "--remove";
const SET_PASSWORD_COMMAND: &str = "set-password";
const CREATE_USER_COMMAND: &str = "create-user";
const DEACTIVATE_USER_COMMAND: &str = "deactivate-user";
const REACTIVATE_USER_COMMAND: &str = "reactivate-user";
const OPERATORY_HIDE_COMMAND: &str = "operatory-hide";
const OPERATORY_UNHIDE_COMMAND: &str = "operatory-unhide";
const OPERATORY_KIND_COMMAND: &str = "operatory-kind";
const PROVIDER_HIDE_COMMAND: &str = "provider-hide";
const PROVIDER_UNHIDE_COMMAND: &str = "provider-unhide";
const PROVIDER_ROLE_COMMAND: &str = "provider-role";
const APPOINTMENT_TYPE_BOOKING_COMMAND: &str = "appointment-type-booking";
const APPOINTMENT_TYPE_EMERGENCY_COMMAND: &str = "appointment-type-emergency";
const APPOINTMENT_TYPE_CODE_COMMAND: &str = "appointment-type-code";
const APPOINTMENT_TYPE_OPERATORY_COMMAND: &str = "appointment-type-operatory";
const OFFICE_PRODUCTION_GOAL_COMMAND: &str = "office-production-goal";
const LAB_COMMAND: &str = "lab";
const HOLIDAY_COMMAND: &str = "holiday";
const BACKUP_COMMAND: &str = "backup";
const RESTORE_COMMAND: &str = "restore";
const IMPORT_COMMAND: &str = "import";
const RECONCILE_COMMAND: &str = "reconcile";
const EXPORT_COMMAND: &str = "export";
const VERIFY_EXPORT_COMMAND: &str = "verify-export";
const DIAGNOSTICS_COMMAND: &str = "diagnostics";
const FORMAT_FLAG: &str = "--format";
const MCP_STDIO_COMMAND: &str = "mcp-stdio";
const URL_FLAG: &str = "--url";
const TOKEN_FLAG: &str = "--token";
const CA_CERT_FLAG: &str = "--ca-cert";
const TLS_COMMAND: &str = "tls";
const TLS_STATUS_SUBCOMMAND: &str = "status";
const TLS_CHECK_REBIND_SUBCOMMAND: &str = "check-rebind";
const TLS_DIR_FLAG: &str = "--tls-dir";
const EXPECTED_IP_FLAG: &str = "--expected-ip";
const HOSTED_COMMAND: &str = "hosted";
const HOSTED_LITESTREAM_CONFIG_SUBCOMMAND: &str = "litestream-config";
const HOSTED_CHECK_PITR_SUBCOMMAND: &str = "check-pitr";
const DATA_DIR_FLAG: &str = "--data-dir";
const BUCKET_FLAG: &str = "--bucket";
const REGION_FLAG: &str = "--region";
const KMS_KEY_FLAG: &str = "--kms-key";
const OUT_FLAG: &str = "--out";
const SYNC_INTERVAL_FLAG: &str = "--sync-interval";
const MANAGED_BACKUP_COMMAND: &str = "managed-backup";
const MB_INIT_KEYS_SUBCOMMAND: &str = "init-keys";
const MB_BACKUP_DB_SUBCOMMAND: &str = "backup-db";
const MB_RESTORE_DB_SUBCOMMAND: &str = "restore-db";
const MB_BACKUP_IMAGES_SUBCOMMAND: &str = "backup-images";
const MB_RESTORE_IMAGES_SUBCOMMAND: &str = "restore-images";
const KEYS_DIR_FLAG: &str = "--keys-dir";
const PRACTICE_ID_FLAG: &str = "--practice-id";
const PRACTICE_NAME_FLAG: &str = "--practice-name";
const PDF_FLAG: &str = "--pdf";
const ROTATE_FLAG: &str = "--rotate";
const KEYS_FLAG: &str = "--keys";
const BUCKET_DIR_FLAG: &str = "--bucket-dir";
const OBJECT_FLAG: &str = "--object";
const DB_KEY_FLAG: &str = "--db-key";
const SNAPSHOT_FLAG: &str = "--snapshot";
const IMAGE_PASSWORD_FLAG: &str = "--image-password";
const SHARE_FLAG: &str = "--share";
const TO_FLAG: &str = "--to";
const FROM_FLAG: &str = "--from";
const OFFICE_NAME_FLAG: &str = "--office-name";
const WEEKS_FLAG: &str = "--weeks";
const PRACTICE_HOURS_FLAG: &str = "--practice-hours";
const NO_SCHEDULE_FROM_FLAG: &str = "--no-schedule-from";
const RECONCILE_FLAG: &str = "--reconcile";
const VALUELESS_FLAGS: &[&str] = &[
    PRACTICE_HOURS_FLAG,
    CLEAR_FLAG,
    REMOVE_FLAG,
    ROTATE_FLAG,
    RECONCILE_FLAG,
];
const HOURS_COMMAND: &str = "hours";
const OFFICE_NOUN: &str = "office";
const HOURS_FLAGS: &[&str] = &[
    DATABASE_FLAG,
    OFFICE_FLAG,
    OFFICE_NAME_FLAG,
    PROVIDER_FLAG,
    PROVIDER_NAME_FLAG,
    OPERATORY_FLAG,
    OPERATORY_NAME_FLAG,
    FROM_FLAG,
    WEEKS_FLAG,
    PRACTICE_HOURS_FLAG,
    NO_SCHEDULE_FROM_FLAG,
];
const BACKUP_FLAGS: &[&str] = &[DATABASE_FLAG, TO_FLAG];
const RESTORE_FLAGS: &[&str] = &[DATABASE_FLAG, FROM_FLAG];
const IMPORT_FLAGS: &[&str] = &[DATABASE_FLAG, FROM_FLAG, RECONCILE_FLAG];
const RECONCILE_FLAGS: &[&str] = &[DATABASE_FLAG, FROM_FLAG];
const EXPORT_FLAGS: &[&str] = &[DATABASE_FLAG, TO_FLAG, SHARE_FLAG];
const VERIFY_EXPORT_FLAGS: &[&str] = &[FROM_FLAG];
const DIAGNOSTICS_FLAGS: &[&str] = &[DATABASE_FLAG, SHARE_FLAG, FORMAT_FLAG];
const MCP_STDIO_FLAGS: &[&str] = &[URL_FLAG, TOKEN_FLAG, CA_CERT_FLAG];
const TLS_STATUS_FLAGS: &[&str] = &[TLS_DIR_FLAG, DATABASE_FLAG];
const TLS_CHECK_REBIND_FLAGS: &[&str] = &[TLS_DIR_FLAG, DATABASE_FLAG, EXPECTED_IP_FLAG];
const HOSTED_LITESTREAM_CONFIG_FLAGS: &[&str] = &[
    DATA_DIR_FLAG,
    BUCKET_FLAG,
    REGION_FLAG,
    KMS_KEY_FLAG,
    OUT_FLAG,
    SYNC_INTERVAL_FLAG,
];
const HOSTED_CHECK_PITR_FLAGS: &[&str] = &[DATABASE_FLAG];
const MB_INIT_KEYS_FLAGS: &[&str] = &[
    KEYS_DIR_FLAG,
    PRACTICE_ID_FLAG,
    PRACTICE_NAME_FLAG,
    PDF_FLAG,
    ROTATE_FLAG,
];
const MB_BACKUP_DB_FLAGS: &[&str] = &[DATABASE_FLAG, KEYS_FLAG, BUCKET_DIR_FLAG];
const MB_RESTORE_DB_FLAGS: &[&str] = &[DATABASE_FLAG, BUCKET_DIR_FLAG, OBJECT_FLAG, DB_KEY_FLAG];
const MB_BACKUP_IMAGES_FLAGS: &[&str] = &[SHARE_FLAG, KEYS_FLAG, BUCKET_DIR_FLAG];
const MB_RESTORE_IMAGES_FLAGS: &[&str] = &[
    PRACTICE_ID_FLAG,
    TO_FLAG,
    BUCKET_DIR_FLAG,
    SNAPSHOT_FLAG,
    IMAGE_PASSWORD_FLAG,
];
const SET_PASSWORD_FLAGS: &[&str] = &[DATABASE_FLAG, LOGIN_FLAG];
const USER_STATUS_FLAGS: &[&str] = &[DATABASE_FLAG, LOGIN_FLAG];
const CREATE_USER_FLAGS: &[&str] = &[
    DATABASE_FLAG,
    LOGIN_FLAG,
    NAME_FLAG,
    TEMPLATE_FLAG,
    OFFICE_FLAG,
];
const OPERATORY_HIDE_FLAGS: &[&str] =
    &[DATABASE_FLAG, OPERATORY_FLAG, OPERATORY_NAME_FLAG, ON_FLAG];
const OPERATORY_UNHIDE_FLAGS: &[&str] = &[DATABASE_FLAG, OPERATORY_FLAG, OPERATORY_NAME_FLAG];
const OPERATORY_KIND_FLAGS: &[&str] = &[
    DATABASE_FLAG,
    OPERATORY_FLAG,
    OPERATORY_NAME_FLAG,
    KIND_FLAG,
];
const PROVIDER_HIDE_FLAGS: &[&str] = &[DATABASE_FLAG, PROVIDER_FLAG, PROVIDER_NAME_FLAG, ON_FLAG];
const PROVIDER_UNHIDE_FLAGS: &[&str] = &[DATABASE_FLAG, PROVIDER_FLAG, PROVIDER_NAME_FLAG];
const PROVIDER_ROLE_FLAGS: &[&str] = &[DATABASE_FLAG, PROVIDER_FLAG, PROVIDER_NAME_FLAG, ROLE_FLAG];
const APPOINTMENT_TYPE_BOOKING_FLAGS: &[&str] = &[
    DATABASE_FLAG,
    APPOINTMENT_TYPE_FLAG,
    APPOINTMENT_TYPE_NAME_FLAG,
    ROLE_FLAG,
    DEFAULT_MINUTES_FLAG,
    EXAM_MINUTES_FLAG,
];
const APPOINTMENT_TYPE_EMERGENCY_FLAGS: &[&str] = &[
    DATABASE_FLAG,
    APPOINTMENT_TYPE_FLAG,
    APPOINTMENT_TYPE_NAME_FLAG,
    EMERGENCY_FLAG,
];
const APPOINTMENT_TYPE_CODE_FLAGS: &[&str] = &[
    DATABASE_FLAG,
    APPOINTMENT_TYPE_FLAG,
    APPOINTMENT_TYPE_NAME_FLAG,
    CODE_FLAG,
    CLEAR_FLAG,
];
const APPOINTMENT_TYPE_OPERATORY_FLAGS: &[&str] = &[
    DATABASE_FLAG,
    APPOINTMENT_TYPE_FLAG,
    APPOINTMENT_TYPE_NAME_FLAG,
    OPERATORY_FLAG,
    OPERATORY_NAME_FLAG,
    REMOVE_FLAG,
];
const OFFICE_PRODUCTION_GOAL_FLAGS: &[&str] = &[
    DATABASE_FLAG,
    OFFICE_FLAG,
    OFFICE_NAME_FLAG,
    CENTS_FLAG,
    CLEAR_FLAG,
];
const LAB_FLAGS: &[&str] = &[DATABASE_FLAG, NAME_FLAG, TURNAROUND_DAYS_FLAG, PHONE_FLAG];
const HOLIDAY_FLAGS: &[&str] = &[DATABASE_FLAG, ON_FLAG, NAME_FLAG, REMOVE_FLAG];
const OPERATORY_NOUN: &str = "operatory";
const PROVIDER_NOUN: &str = "provider";
const APPOINTMENT_TYPE_NOUN: &str = "appointment-type";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Selector {
    Id(String),
    Name(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HoursTarget {
    Office,
    Provider(Selector),
    Operatory(Selector),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HoursPlan {
    Weeks(String),
    PracticeHours,
    NoSchedule,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    AcceptClock {
        database: PathBuf,
    },
    SetPassword {
        database: PathBuf,
        login: String,
    },
    CreateUser {
        database: PathBuf,
        login: String,
        name: String,
        template: String,
        office: Option<String>,
    },
    DeactivateUser {
        database: PathBuf,
        login: String,
    },
    ReactivateUser {
        database: PathBuf,
        login: String,
    },
    OperatoryHidden {
        database: PathBuf,
        operatory: Selector,
        termination: Termination,
    },
    OperatoryKind {
        database: PathBuf,
        operatory: Selector,
        kind: OperatoryKind,
    },
    ProviderHidden {
        database: PathBuf,
        provider: Selector,
        termination: Termination,
    },
    SetProviderRole {
        database: PathBuf,
        provider: Selector,
        role: Option<ProviderRole>,
    },
    AppointmentTypeBooking {
        database: PathBuf,
        appointment_type: Selector,
        role: Option<ProviderRole>,
        default_minutes: Option<i64>,
        exam_minutes: Option<i64>,
    },
    AppointmentTypeEmergency {
        database: PathBuf,
        appointment_type: Selector,
        is_emergency: bool,
    },
    AppointmentTypeCode {
        database: PathBuf,
        appointment_type: Selector,
        code: Option<String>,
    },
    AppointmentTypeOperatory {
        database: PathBuf,
        appointment_type: Selector,
        operatory: Selector,
        allowed: bool,
    },
    OfficeProductionGoal {
        database: PathBuf,
        office: Option<Selector>,
        goal_cents: Option<i64>,
    },
    Lab {
        database: PathBuf,
        name: String,
        phone: Option<String>,
        turnaround_business_days: i64,
    },
    Holiday {
        database: PathBuf,
        on_date: NaiveDate,
        name: Option<String>,
    },
    SetHours {
        database: PathBuf,
        office: Option<Selector>,
        target: HoursTarget,
        from: NaiveDate,
        plan: HoursPlan,
    },
    Backup {
        database: PathBuf,
        to: PathBuf,
    },
    Restore {
        database: PathBuf,
        from: PathBuf,
    },
    Import {
        database: PathBuf,
        from: PathBuf,
        reconcile: bool,
    },
    Reconcile {
        database: PathBuf,
        from: PathBuf,
    },
    Export {
        database: PathBuf,
        to: PathBuf,
        share: Option<PathBuf>,
    },
    VerifyExport {
        from: PathBuf,
    },
    Diagnostics {
        database: PathBuf,
        share: Option<PathBuf>,
        format: String,
    },
    TlsStatus {
        tls_dir: PathBuf,
    },
    TlsCheckRebind {
        tls_dir: PathBuf,
        expected_ip: Option<IpAddr>,
    },
    HostedLitestreamConfig {
        data_dir: PathBuf,
        bucket: String,
        region: String,
        kms_key: String,
        out: PathBuf,
        sync_interval_secs: u64,
    },
    HostedCheckPitr {
        database: PathBuf,
    },
    ManagedBackupInitKeys {
        keys_dir: PathBuf,
        practice_id: String,
        practice_name: String,
        pdf: Option<PathBuf>,
        rotate: bool,
    },
    ManagedBackupDb {
        database: PathBuf,
        keys: PathBuf,
        bucket_dir: PathBuf,
    },
    ManagedBackupRestoreDb {
        database: PathBuf,
        bucket_dir: PathBuf,
        object: String,
        db_key: String,
    },
    ManagedBackupImages {
        share: PathBuf,
        keys: PathBuf,
        bucket_dir: PathBuf,
    },
    ManagedBackupRestoreImages {
        practice_id: String,
        to: PathBuf,
        bucket_dir: PathBuf,
        snapshot: String,
        image_password: String,
    },
    McpStdio {
        url: Option<String>,
        token: Option<String>,
        ca_cert: Option<PathBuf>,
    },
}

impl Command {
    pub fn database(&self) -> &Path {
        match self {
            Command::AcceptClock { database }
            | Command::SetPassword { database, .. }
            | Command::CreateUser { database, .. }
            | Command::DeactivateUser { database, .. }
            | Command::ReactivateUser { database, .. }
            | Command::OperatoryHidden { database, .. }
            | Command::OperatoryKind { database, .. }
            | Command::ProviderHidden { database, .. }
            | Command::SetProviderRole { database, .. }
            | Command::AppointmentTypeBooking { database, .. }
            | Command::AppointmentTypeEmergency { database, .. }
            | Command::AppointmentTypeCode { database, .. }
            | Command::AppointmentTypeOperatory { database, .. }
            | Command::OfficeProductionGoal { database, .. }
            | Command::Lab { database, .. }
            | Command::Holiday { database, .. }
            | Command::SetHours { database, .. }
            | Command::Backup { database, .. }
            | Command::Restore { database, .. }
            | Command::Import { database, .. }
            | Command::Reconcile { database, .. }
            | Command::Export { database, .. }
            | Command::Diagnostics { database, .. }
            | Command::HostedCheckPitr { database }
            | Command::ManagedBackupDb { database, .. }
            | Command::ManagedBackupRestoreDb { database, .. } => database,
            Command::TlsStatus { tls_dir } | Command::TlsCheckRebind { tls_dir, .. } => tls_dir,
            Command::VerifyExport { from } => from,
            Command::HostedLitestreamConfig { data_dir, .. } => data_dir,
            Command::ManagedBackupInitKeys { keys_dir, .. } => keys_dir,
            Command::ManagedBackupImages { share, .. } => share,
            Command::ManagedBackupRestoreImages { to, .. } => to,
            Command::McpStdio { .. } => Path::new(""),
        }
    }

    pub fn is_write(&self) -> bool {
        !matches!(
            self,
            Command::Backup { .. }
                | Command::Restore { .. }
                | Command::Import { .. }
                | Command::Reconcile { .. }
                | Command::Export { .. }
                | Command::VerifyExport { .. }
                | Command::Diagnostics { .. }
                | Command::TlsStatus { .. }
                | Command::TlsCheckRebind { .. }
                | Command::HostedLitestreamConfig { .. }
                | Command::HostedCheckPitr { .. }
                | Command::ManagedBackupInitKeys { .. }
                | Command::ManagedBackupDb { .. }
                | Command::ManagedBackupRestoreDb { .. }
                | Command::ManagedBackupImages { .. }
                | Command::ManagedBackupRestoreImages { .. }
                | Command::McpStdio { .. }
        )
    }

    pub fn to_arguments(&self) -> Vec<String> {
        let mut arguments = Vec::new();
        let mut put = |flag: &str, value: String| {
            arguments.push(flag.to_string());
            if !VALUELESS_FLAGS.contains(&flag) {
                arguments.push(value);
            }
        };
        let command = match self {
            Command::AcceptClock { database } => {
                put(DATABASE_FLAG, path_text(database));
                "accept-clock"
            }
            Command::SetPassword { database, login } => {
                put(DATABASE_FLAG, path_text(database));
                put(LOGIN_FLAG, login.clone());
                SET_PASSWORD_COMMAND
            }
            Command::CreateUser {
                database,
                login,
                name,
                template,
                office,
            } => {
                put(DATABASE_FLAG, path_text(database));
                put(LOGIN_FLAG, login.clone());
                put(NAME_FLAG, name.clone());
                put(TEMPLATE_FLAG, template.clone());
                if let Some(office) = office {
                    put(OFFICE_FLAG, office.clone());
                }
                CREATE_USER_COMMAND
            }
            Command::DeactivateUser { database, login } => {
                put(DATABASE_FLAG, path_text(database));
                put(LOGIN_FLAG, login.clone());
                DEACTIVATE_USER_COMMAND
            }
            Command::ReactivateUser { database, login } => {
                put(DATABASE_FLAG, path_text(database));
                put(LOGIN_FLAG, login.clone());
                REACTIVATE_USER_COMMAND
            }
            Command::OperatoryHidden {
                database,
                operatory,
                termination,
            } => {
                put(DATABASE_FLAG, path_text(database));
                put_selector(&mut put, operatory, OPERATORY_FLAG, OPERATORY_NAME_FLAG);
                if let Termination::On(day) = termination {
                    put(ON_FLAG, day.to_string());
                }
                match termination {
                    Termination::Cleared => OPERATORY_UNHIDE_COMMAND,
                    _ => OPERATORY_HIDE_COMMAND,
                }
            }
            Command::OperatoryKind {
                database,
                operatory,
                kind,
            } => {
                put(DATABASE_FLAG, path_text(database));
                put_selector(&mut put, operatory, OPERATORY_FLAG, OPERATORY_NAME_FLAG);
                put(KIND_FLAG, kind.as_str().to_string());
                OPERATORY_KIND_COMMAND
            }
            Command::ProviderHidden {
                database,
                provider,
                termination,
            } => {
                put(DATABASE_FLAG, path_text(database));
                put_selector(&mut put, provider, PROVIDER_FLAG, PROVIDER_NAME_FLAG);
                if let Termination::On(day) = termination {
                    put(ON_FLAG, day.to_string());
                }
                match termination {
                    Termination::Cleared => PROVIDER_UNHIDE_COMMAND,
                    _ => PROVIDER_HIDE_COMMAND,
                }
            }
            Command::SetProviderRole {
                database,
                provider,
                role,
            } => {
                put(DATABASE_FLAG, path_text(database));
                put_selector(&mut put, provider, PROVIDER_FLAG, PROVIDER_NAME_FLAG);
                put(
                    ROLE_FLAG,
                    role.map(ProviderRole::as_str).unwrap_or("none").to_string(),
                );
                PROVIDER_ROLE_COMMAND
            }
            Command::AppointmentTypeBooking {
                database,
                appointment_type,
                role,
                default_minutes,
                exam_minutes,
            } => {
                put(DATABASE_FLAG, path_text(database));
                put_selector(
                    &mut put,
                    appointment_type,
                    APPOINTMENT_TYPE_FLAG,
                    APPOINTMENT_TYPE_NAME_FLAG,
                );
                if let Some(role) = role {
                    put(ROLE_FLAG, role.as_str().to_string());
                }
                if let Some(minutes) = default_minutes {
                    put(DEFAULT_MINUTES_FLAG, minutes.to_string());
                }
                if let Some(minutes) = exam_minutes {
                    put(EXAM_MINUTES_FLAG, minutes.to_string());
                }
                APPOINTMENT_TYPE_BOOKING_COMMAND
            }
            Command::AppointmentTypeEmergency {
                database,
                appointment_type,
                is_emergency,
            } => {
                put(DATABASE_FLAG, path_text(database));
                put_selector(
                    &mut put,
                    appointment_type,
                    APPOINTMENT_TYPE_FLAG,
                    APPOINTMENT_TYPE_NAME_FLAG,
                );
                put(
                    EMERGENCY_FLAG,
                    if *is_emergency { "yes" } else { "no" }.to_string(),
                );
                APPOINTMENT_TYPE_EMERGENCY_COMMAND
            }
            Command::AppointmentTypeCode {
                database,
                appointment_type,
                code,
            } => {
                put(DATABASE_FLAG, path_text(database));
                put_selector(
                    &mut put,
                    appointment_type,
                    APPOINTMENT_TYPE_FLAG,
                    APPOINTMENT_TYPE_NAME_FLAG,
                );
                match code {
                    Some(code) => put(CODE_FLAG, code.clone()),
                    None => put(CLEAR_FLAG, String::new()),
                }
                APPOINTMENT_TYPE_CODE_COMMAND
            }
            Command::AppointmentTypeOperatory {
                database,
                appointment_type,
                operatory,
                allowed,
            } => {
                put(DATABASE_FLAG, path_text(database));
                put_selector(
                    &mut put,
                    appointment_type,
                    APPOINTMENT_TYPE_FLAG,
                    APPOINTMENT_TYPE_NAME_FLAG,
                );
                put_selector(&mut put, operatory, OPERATORY_FLAG, OPERATORY_NAME_FLAG);
                if !allowed {
                    put(REMOVE_FLAG, String::new());
                }
                APPOINTMENT_TYPE_OPERATORY_COMMAND
            }
            Command::OfficeProductionGoal {
                database,
                office,
                goal_cents,
            } => {
                put(DATABASE_FLAG, path_text(database));
                if let Some(office) = office {
                    put_selector(&mut put, office, OFFICE_FLAG, OFFICE_NAME_FLAG);
                }
                match goal_cents {
                    Some(cents) => put(CENTS_FLAG, cents.to_string()),
                    None => put(CLEAR_FLAG, String::new()),
                }
                OFFICE_PRODUCTION_GOAL_COMMAND
            }
            Command::Lab {
                database,
                name,
                phone,
                turnaround_business_days,
            } => {
                put(DATABASE_FLAG, path_text(database));
                put(NAME_FLAG, name.clone());
                put(TURNAROUND_DAYS_FLAG, turnaround_business_days.to_string());
                if let Some(phone) = phone {
                    put(PHONE_FLAG, phone.clone());
                }
                LAB_COMMAND
            }
            Command::Holiday {
                database,
                on_date,
                name,
            } => {
                put(DATABASE_FLAG, path_text(database));
                put(ON_FLAG, date_text(*on_date));
                match name {
                    Some(name) => put(NAME_FLAG, name.clone()),
                    None => put(REMOVE_FLAG, String::new()),
                }
                HOLIDAY_COMMAND
            }
            Command::SetHours {
                database,
                office,
                target,
                from,
                plan,
            } => {
                put(DATABASE_FLAG, path_text(database));
                if let Some(office) = office {
                    put_selector(&mut put, office, OFFICE_FLAG, OFFICE_NAME_FLAG);
                }
                match target {
                    HoursTarget::Office => {}
                    HoursTarget::Provider(provider) => {
                        put_selector(&mut put, provider, PROVIDER_FLAG, PROVIDER_NAME_FLAG)
                    }
                    HoursTarget::Operatory(operatory) => {
                        put_selector(&mut put, operatory, OPERATORY_FLAG, OPERATORY_NAME_FLAG)
                    }
                }
                match plan {
                    HoursPlan::Weeks(weeks) => {
                        put(FROM_FLAG, from.to_string());
                        put(WEEKS_FLAG, weeks.clone());
                    }
                    HoursPlan::PracticeHours => {
                        put(FROM_FLAG, from.to_string());
                        put(PRACTICE_HOURS_FLAG, String::new());
                    }
                    HoursPlan::NoSchedule => put(NO_SCHEDULE_FROM_FLAG, from.to_string()),
                }
                HOURS_COMMAND
            }
            Command::Backup { database, to } => {
                put(DATABASE_FLAG, path_text(database));
                put(TO_FLAG, path_text(to));
                BACKUP_COMMAND
            }
            Command::Restore { database, from } => {
                put(DATABASE_FLAG, path_text(database));
                put(FROM_FLAG, path_text(from));
                RESTORE_COMMAND
            }
            Command::Import {
                database,
                from,
                reconcile,
            } => {
                put(DATABASE_FLAG, path_text(database));
                put(FROM_FLAG, path_text(from));
                if *reconcile {
                    put(RECONCILE_FLAG, String::new());
                }
                IMPORT_COMMAND
            }
            Command::Reconcile { database, from } => {
                put(DATABASE_FLAG, path_text(database));
                put(FROM_FLAG, path_text(from));
                RECONCILE_COMMAND
            }
            Command::Export {
                database,
                to,
                share,
            } => {
                put(DATABASE_FLAG, path_text(database));
                put(TO_FLAG, path_text(to));
                if let Some(share) = share {
                    put(SHARE_FLAG, path_text(share));
                }
                EXPORT_COMMAND
            }
            Command::VerifyExport { from } => {
                put(FROM_FLAG, path_text(from));
                VERIFY_EXPORT_COMMAND
            }
            Command::Diagnostics {
                database,
                share,
                format,
            } => {
                put(DATABASE_FLAG, path_text(database));
                if let Some(share) = share {
                    put(SHARE_FLAG, path_text(share));
                }
                put(FORMAT_FLAG, format.clone());
                DIAGNOSTICS_COMMAND
            }
            Command::TlsStatus { tls_dir } => {
                put(TLS_DIR_FLAG, path_text(tls_dir));
                TLS_COMMAND
            }
            Command::TlsCheckRebind {
                tls_dir,
                expected_ip,
            } => {
                put(TLS_DIR_FLAG, path_text(tls_dir));
                if let Some(ip) = expected_ip {
                    put(EXPECTED_IP_FLAG, ip.to_string());
                }
                TLS_COMMAND
            }
            Command::HostedLitestreamConfig {
                data_dir,
                bucket,
                region,
                kms_key,
                out,
                sync_interval_secs,
            } => {
                put(DATA_DIR_FLAG, path_text(data_dir));
                put(BUCKET_FLAG, bucket.clone());
                put(REGION_FLAG, region.clone());
                put(KMS_KEY_FLAG, kms_key.clone());
                put(OUT_FLAG, path_text(out));
                if *sync_interval_secs != DEFAULT_SYNC_INTERVAL_SECS {
                    put(SYNC_INTERVAL_FLAG, sync_interval_secs.to_string());
                }
                HOSTED_COMMAND
            }
            Command::HostedCheckPitr { database } => {
                put(DATABASE_FLAG, path_text(database));
                HOSTED_COMMAND
            }
            Command::ManagedBackupInitKeys {
                keys_dir,
                practice_id,
                practice_name,
                pdf,
                rotate,
            } => {
                put(KEYS_DIR_FLAG, path_text(keys_dir));
                put(PRACTICE_ID_FLAG, practice_id.clone());
                put(PRACTICE_NAME_FLAG, practice_name.clone());
                if let Some(pdf_path) = pdf {
                    put(PDF_FLAG, path_text(pdf_path));
                }
                if *rotate {
                    put(ROTATE_FLAG, String::new());
                }
                MANAGED_BACKUP_COMMAND
            }
            Command::ManagedBackupDb {
                database,
                keys,
                bucket_dir,
            } => {
                put(DATABASE_FLAG, path_text(database));
                put(KEYS_FLAG, path_text(keys));
                put(BUCKET_DIR_FLAG, path_text(bucket_dir));
                MANAGED_BACKUP_COMMAND
            }
            Command::ManagedBackupRestoreDb {
                database,
                bucket_dir,
                object,
                db_key,
            } => {
                put(DATABASE_FLAG, path_text(database));
                put(BUCKET_DIR_FLAG, path_text(bucket_dir));
                put(OBJECT_FLAG, object.clone());
                put(DB_KEY_FLAG, db_key.clone());
                MANAGED_BACKUP_COMMAND
            }
            Command::ManagedBackupImages {
                share,
                keys,
                bucket_dir,
            } => {
                put(SHARE_FLAG, path_text(share));
                put(KEYS_FLAG, path_text(keys));
                put(BUCKET_DIR_FLAG, path_text(bucket_dir));
                MANAGED_BACKUP_COMMAND
            }
            Command::ManagedBackupRestoreImages {
                practice_id,
                to,
                bucket_dir,
                snapshot,
                image_password,
            } => {
                put(PRACTICE_ID_FLAG, practice_id.clone());
                put(TO_FLAG, path_text(to));
                put(BUCKET_DIR_FLAG, path_text(bucket_dir));
                put(SNAPSHOT_FLAG, snapshot.clone());
                put(IMAGE_PASSWORD_FLAG, image_password.clone());
                MANAGED_BACKUP_COMMAND
            }
            Command::McpStdio {
                url,
                token,
                ca_cert,
            } => {
                if let Some(url) = url {
                    put(URL_FLAG, url.clone());
                }
                if let Some(token) = token {
                    put(TOKEN_FLAG, token.clone());
                }
                if let Some(ca_cert) = ca_cert {
                    put(CA_CERT_FLAG, path_text(ca_cert));
                }
                MCP_STDIO_COMMAND
            }
        };
        match self {
            Command::TlsStatus { .. } => arguments.insert(0, TLS_STATUS_SUBCOMMAND.to_string()),
            Command::TlsCheckRebind { .. } => {
                arguments.insert(0, TLS_CHECK_REBIND_SUBCOMMAND.to_string())
            }
            Command::HostedLitestreamConfig { .. } => {
                arguments.insert(0, HOSTED_LITESTREAM_CONFIG_SUBCOMMAND.to_string())
            }
            Command::HostedCheckPitr { .. } => {
                arguments.insert(0, HOSTED_CHECK_PITR_SUBCOMMAND.to_string())
            }
            Command::ManagedBackupInitKeys { .. } => {
                arguments.insert(0, MB_INIT_KEYS_SUBCOMMAND.to_string())
            }
            Command::ManagedBackupDb { .. } => {
                arguments.insert(0, MB_BACKUP_DB_SUBCOMMAND.to_string())
            }
            Command::ManagedBackupRestoreDb { .. } => {
                arguments.insert(0, MB_RESTORE_DB_SUBCOMMAND.to_string())
            }
            Command::ManagedBackupImages { .. } => {
                arguments.insert(0, MB_BACKUP_IMAGES_SUBCOMMAND.to_string())
            }
            Command::ManagedBackupRestoreImages { .. } => {
                arguments.insert(0, MB_RESTORE_IMAGES_SUBCOMMAND.to_string())
            }
            _ => {}
        }
        arguments.insert(0, command.to_string());
        arguments
    }

    pub fn needs_password(&self) -> bool {
        matches!(
            self,
            Command::SetPassword { .. } | Command::CreateUser { .. }
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdminError {
    MissingCommand,
    UnknownCommand(String),
    UnknownArgument(String),
    DuplicateArgument(String),
    MissingValue(String),
    MissingArgument(&'static str),
    ConflictingArguments(&'static str, &'static str),
    UnknownKind(String),
    UnknownRole(String),
    InvalidMinutes(String),
    InvalidDate(String),
    Invalid(String),
    NoPasswordOnInput,
    ServerRunning,
    Failed(String),
}

impl fmt::Display for AdminError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AdminError::MissingCommand => write!(formatter, "pass a command"),
            AdminError::UnknownCommand(text) => write!(formatter, "unknown command {text}"),
            AdminError::UnknownArgument(text) => write!(formatter, "unknown argument {text}"),
            AdminError::DuplicateArgument(text) => write!(formatter, "{text} given twice"),
            AdminError::MissingValue(flag) => write!(formatter, "{flag} needs a value"),
            AdminError::MissingArgument(flag) => write!(formatter, "{flag} is required"),
            AdminError::ConflictingArguments(first, second) => {
                write!(formatter, "pass {first} or {second}, not both")
            }
            AdminError::UnknownKind(text) => {
                write!(formatter, "unknown kind {text}; use chair or note_lane")
            }
            AdminError::UnknownRole(text) => {
                write!(formatter, "unknown role {text}; use dentist or hygienist")
            }
            AdminError::InvalidMinutes(text) => {
                write!(formatter, "{text} is not a whole number of minutes")
            }
            AdminError::InvalidDate(text) => {
                write!(formatter, "{text} is not a date; use YYYY-MM-DD")
            }
            AdminError::Invalid(text) => formatter.write_str(text),
            AdminError::NoPasswordOnInput => {
                write!(formatter, "no password on standard input")
            }
            AdminError::ServerRunning => {
                write!(
                    formatter,
                    "prakari-server is running; its admin channel was not used"
                )
            }
            AdminError::Failed(text) => formatter.write_str(text),
        }
    }
}

impl AdminError {
    fn failed(failure: impl fmt::Debug) -> Self {
        AdminError::Failed(format!("{failure:?}"))
    }
}

fn path_text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn put_selector(
    put: &mut impl FnMut(&str, String),
    selector: &Selector,
    id_flag: &str,
    name_flag: &str,
) {
    match selector {
        Selector::Id(id) => put(id_flag, id.clone()),
        Selector::Name(name) => put(name_flag, name.clone()),
    }
}

pub fn parse(arguments: impl IntoIterator<Item = String>) -> Result<Command, AdminError> {
    let mut arguments = arguments.into_iter();
    let command = arguments.next().ok_or(AdminError::MissingCommand)?;
    if command == TLS_COMMAND {
        return parse_tls(arguments);
    }
    if command == HOSTED_COMMAND {
        return parse_hosted(arguments);
    }
    if command == MANAGED_BACKUP_COMMAND {
        return parse_managed_backup(arguments);
    }
    let allowed = match command.as_str() {
        "accept-clock" => &[DATABASE_FLAG],
        SET_PASSWORD_COMMAND => SET_PASSWORD_FLAGS,
        CREATE_USER_COMMAND => CREATE_USER_FLAGS,
        DEACTIVATE_USER_COMMAND | REACTIVATE_USER_COMMAND => USER_STATUS_FLAGS,
        OPERATORY_HIDE_COMMAND => OPERATORY_HIDE_FLAGS,
        OPERATORY_UNHIDE_COMMAND => OPERATORY_UNHIDE_FLAGS,
        OPERATORY_KIND_COMMAND => OPERATORY_KIND_FLAGS,
        PROVIDER_HIDE_COMMAND => PROVIDER_HIDE_FLAGS,
        PROVIDER_UNHIDE_COMMAND => PROVIDER_UNHIDE_FLAGS,
        PROVIDER_ROLE_COMMAND => PROVIDER_ROLE_FLAGS,
        APPOINTMENT_TYPE_BOOKING_COMMAND => APPOINTMENT_TYPE_BOOKING_FLAGS,
        APPOINTMENT_TYPE_EMERGENCY_COMMAND => APPOINTMENT_TYPE_EMERGENCY_FLAGS,
        APPOINTMENT_TYPE_CODE_COMMAND => APPOINTMENT_TYPE_CODE_FLAGS,
        APPOINTMENT_TYPE_OPERATORY_COMMAND => APPOINTMENT_TYPE_OPERATORY_FLAGS,
        OFFICE_PRODUCTION_GOAL_COMMAND => OFFICE_PRODUCTION_GOAL_FLAGS,
        LAB_COMMAND => LAB_FLAGS,
        HOLIDAY_COMMAND => HOLIDAY_FLAGS,
        HOURS_COMMAND => HOURS_FLAGS,
        BACKUP_COMMAND => BACKUP_FLAGS,
        RESTORE_COMMAND => RESTORE_FLAGS,
        IMPORT_COMMAND => IMPORT_FLAGS,
        RECONCILE_COMMAND => RECONCILE_FLAGS,
        EXPORT_COMMAND => EXPORT_FLAGS,
        VERIFY_EXPORT_COMMAND => VERIFY_EXPORT_FLAGS,
        DIAGNOSTICS_COMMAND => DIAGNOSTICS_FLAGS,
        MCP_STDIO_COMMAND => MCP_STDIO_FLAGS,
        _ => return Err(AdminError::UnknownCommand(command)),
    };
    let mut values = BTreeMap::new();
    while let Some(flag) = arguments.next() {
        if !allowed.contains(&flag.as_str()) {
            return Err(AdminError::UnknownArgument(flag));
        }
        let value = if VALUELESS_FLAGS.contains(&flag.as_str()) {
            String::new()
        } else {
            arguments
                .next()
                .ok_or_else(|| AdminError::MissingValue(flag.clone()))?
        };
        if values.insert(flag.clone(), value).is_some() {
            return Err(AdminError::DuplicateArgument(flag));
        }
    }
    if command == VERIFY_EXPORT_COMMAND {
        return Ok(Command::VerifyExport {
            from: PathBuf::from(required(&mut values, FROM_FLAG)?),
        });
    }
    if command == MCP_STDIO_COMMAND {
        return Ok(Command::McpStdio {
            url: values.remove(URL_FLAG),
            token: values.remove(TOKEN_FLAG),
            ca_cert: values.remove(CA_CERT_FLAG).map(PathBuf::from),
        });
    }
    let database = PathBuf::from(required(&mut values, DATABASE_FLAG)?);
    match command.as_str() {
        "accept-clock" => Ok(Command::AcceptClock { database }),
        SET_PASSWORD_COMMAND => Ok(Command::SetPassword {
            database,
            login: required(&mut values, LOGIN_FLAG)?,
        }),
        CREATE_USER_COMMAND => Ok(Command::CreateUser {
            database,
            login: required(&mut values, LOGIN_FLAG)?,
            name: required(&mut values, NAME_FLAG)?,
            template: required(&mut values, TEMPLATE_FLAG)?,
            office: values.remove(OFFICE_FLAG),
        }),
        DEACTIVATE_USER_COMMAND => Ok(Command::DeactivateUser {
            database,
            login: required(&mut values, LOGIN_FLAG)?,
        }),
        REACTIVATE_USER_COMMAND => Ok(Command::ReactivateUser {
            database,
            login: required(&mut values, LOGIN_FLAG)?,
        }),
        OPERATORY_HIDE_COMMAND | OPERATORY_UNHIDE_COMMAND => Ok(Command::OperatoryHidden {
            database,
            operatory: selector(&mut values, OPERATORY_FLAG, OPERATORY_NAME_FLAG)?,
            termination: termination(&mut values, command == OPERATORY_HIDE_COMMAND)?,
        }),
        OPERATORY_KIND_COMMAND => {
            let operatory = selector(&mut values, OPERATORY_FLAG, OPERATORY_NAME_FLAG)?;
            let kind = required(&mut values, KIND_FLAG)?;
            Ok(Command::OperatoryKind {
                database,
                operatory,
                kind: OperatoryKind::parse(&kind).ok_or(AdminError::UnknownKind(kind))?,
            })
        }
        PROVIDER_HIDE_COMMAND | PROVIDER_UNHIDE_COMMAND => Ok(Command::ProviderHidden {
            database,
            provider: selector(&mut values, PROVIDER_FLAG, PROVIDER_NAME_FLAG)?,
            termination: termination(&mut values, command == PROVIDER_HIDE_COMMAND)?,
        }),
        PROVIDER_ROLE_COMMAND => Ok(Command::SetProviderRole {
            database,
            provider: selector(&mut values, PROVIDER_FLAG, PROVIDER_NAME_FLAG)?,
            role: required_provider_role(&mut values)?,
        }),
        APPOINTMENT_TYPE_BOOKING_COMMAND => {
            let appointment_type = selector(
                &mut values,
                APPOINTMENT_TYPE_FLAG,
                APPOINTMENT_TYPE_NAME_FLAG,
            )?;
            let role = optional_role(&mut values)?;
            let default_minutes = optional_minutes(&mut values, DEFAULT_MINUTES_FLAG)?;
            let exam_minutes = optional_minutes(&mut values, EXAM_MINUTES_FLAG)?;
            Ok(Command::AppointmentTypeBooking {
                database,
                appointment_type,
                role,
                default_minutes,
                exam_minutes,
            })
        }
        APPOINTMENT_TYPE_EMERGENCY_COMMAND => {
            let appointment_type = selector(
                &mut values,
                APPOINTMENT_TYPE_FLAG,
                APPOINTMENT_TYPE_NAME_FLAG,
            )?;
            let is_emergency = required_yes_no(&mut values, EMERGENCY_FLAG)?;
            Ok(Command::AppointmentTypeEmergency {
                database,
                appointment_type,
                is_emergency,
            })
        }
        APPOINTMENT_TYPE_CODE_COMMAND => {
            let appointment_type = selector(
                &mut values,
                APPOINTMENT_TYPE_FLAG,
                APPOINTMENT_TYPE_NAME_FLAG,
            )?;
            let code = procedure_code_option(&mut values)?;
            Ok(Command::AppointmentTypeCode {
                database,
                appointment_type,
                code,
            })
        }
        APPOINTMENT_TYPE_OPERATORY_COMMAND => Ok(Command::AppointmentTypeOperatory {
            database,
            appointment_type: selector(
                &mut values,
                APPOINTMENT_TYPE_FLAG,
                APPOINTMENT_TYPE_NAME_FLAG,
            )?,
            operatory: selector(&mut values, OPERATORY_FLAG, OPERATORY_NAME_FLAG)?,
            allowed: values.remove(REMOVE_FLAG).is_none(),
        }),
        OFFICE_PRODUCTION_GOAL_COMMAND => {
            let office = optional_selector(&mut values, OFFICE_FLAG, OFFICE_NAME_FLAG)?;
            let goal_cents = production_goal_cents(&mut values)?;
            Ok(Command::OfficeProductionGoal {
                database,
                office,
                goal_cents,
            })
        }
        LAB_COMMAND => {
            let name = required(&mut values, NAME_FLAG)?;
            let turnaround_text = required(&mut values, TURNAROUND_DAYS_FLAG)?;
            let turnaround_business_days = turnaround_text.parse::<i64>().map_err(|_| {
                AdminError::Invalid(format!("{turnaround_text} is not a whole number of days"))
            })?;
            let phone = values.remove(PHONE_FLAG);
            Ok(Command::Lab {
                database,
                name,
                phone,
                turnaround_business_days,
            })
        }
        HOLIDAY_COMMAND => {
            let on_text = required(&mut values, ON_FLAG)?;
            let on_date = parse_date(&on_text).ok_or(AdminError::InvalidDate(on_text))?;
            let name = holiday_name_or_remove(&mut values)?;
            Ok(Command::Holiday {
                database,
                on_date,
                name,
            })
        }
        HOURS_COMMAND => parse_hours(database, &mut values),
        BACKUP_COMMAND => Ok(Command::Backup {
            database,
            to: PathBuf::from(required(&mut values, TO_FLAG)?),
        }),
        RESTORE_COMMAND => Ok(Command::Restore {
            database,
            from: PathBuf::from(required(&mut values, FROM_FLAG)?),
        }),
        IMPORT_COMMAND => Ok(Command::Import {
            database,
            from: PathBuf::from(required(&mut values, FROM_FLAG)?),
            reconcile: values.remove(RECONCILE_FLAG).is_some(),
        }),
        RECONCILE_COMMAND => Ok(Command::Reconcile {
            database,
            from: PathBuf::from(required(&mut values, FROM_FLAG)?),
        }),
        EXPORT_COMMAND => Ok(Command::Export {
            database,
            to: PathBuf::from(required(&mut values, TO_FLAG)?),
            share: values.remove(SHARE_FLAG).map(PathBuf::from),
        }),
        DIAGNOSTICS_COMMAND => {
            let format = values
                .remove(FORMAT_FLAG)
                .unwrap_or_else(|| "json".to_string());
            if format != "json" && format != "markdown" {
                return Err(AdminError::Failed(format!(
                    "unsupported {FORMAT_FLAG} value '{format}'; use json or markdown"
                )));
            }
            Ok(Command::Diagnostics {
                database,
                share: values.remove(SHARE_FLAG).map(PathBuf::from),
                format,
            })
        }
        _ => Err(AdminError::UnknownCommand(command.clone())),
    }
}

fn optional_selector(
    values: &mut BTreeMap<String, String>,
    id_flag: &'static str,
    name_flag: &'static str,
) -> Result<Option<Selector>, AdminError> {
    if values.contains_key(id_flag) || values.contains_key(name_flag) {
        return selector(values, id_flag, name_flag).map(Some);
    }
    Ok(None)
}

fn hours_target(values: &mut BTreeMap<String, String>) -> Result<HoursTarget, AdminError> {
    let provider = optional_selector(values, PROVIDER_FLAG, PROVIDER_NAME_FLAG)?;
    let operatory = optional_selector(values, OPERATORY_FLAG, OPERATORY_NAME_FLAG)?;
    match (provider, operatory) {
        (Some(_), Some(_)) => Err(AdminError::ConflictingArguments(
            PROVIDER_NAME_FLAG,
            OPERATORY_NAME_FLAG,
        )),
        (Some(provider), None) => Ok(HoursTarget::Provider(provider)),
        (None, Some(operatory)) => Ok(HoursTarget::Operatory(operatory)),
        (None, None) => Ok(HoursTarget::Office),
    }
}

fn parse_hours(
    database: PathBuf,
    values: &mut BTreeMap<String, String>,
) -> Result<Command, AdminError> {
    let office = optional_selector(values, OFFICE_FLAG, OFFICE_NAME_FLAG)?;
    let target = hours_target(values)?;
    let from = values.remove(FROM_FLAG);
    let weeks = values.remove(WEEKS_FLAG);
    let practice_hours = values.remove(PRACTICE_HOURS_FLAG).is_some();
    let no_schedule_from = values.remove(NO_SCHEDULE_FROM_FLAG);
    let (from, plan) = match (from, weeks, practice_hours, no_schedule_from) {
        (None, None, false, Some(date)) => {
            if target != HoursTarget::Office {
                return Err(AdminError::Invalid(format!(
                    "{NO_SCHEDULE_FROM_FLAG} is for the practice schedule; leave out the provider or operatory"
                )));
            }
            (date, HoursPlan::NoSchedule)
        }
        (_, _, _, Some(_)) => {
            return Err(AdminError::Invalid(format!(
                "{NO_SCHEDULE_FROM_FLAG} takes the date itself; do not pass {FROM_FLAG}, {WEEKS_FLAG} or {PRACTICE_HOURS_FLAG} with it"
            )));
        }
        (Some(date), Some(weeks), false, None) => {
            let parsed = hours_text::parse_weeks(&weeks)
                .map_err(|failure| AdminError::Invalid(failure.to_string()))?;
            if parsed.iter().all(Vec::is_empty) {
                return Err(AdminError::Invalid(match target {
                    HoursTarget::Office => format!(
                        "every week is off; to remove the practice schedule use {NO_SCHEDULE_FROM_FLAG} <date>"
                    ),
                    _ => format!(
                        "every week is off; to return it to the practice schedule use {PRACTICE_HOURS_FLAG}"
                    ),
                }));
            }
            (date, HoursPlan::Weeks(weeks))
        }
        (Some(date), None, true, None) => {
            if target == HoursTarget::Office {
                return Err(AdminError::Invalid(format!(
                    "{PRACTICE_HOURS_FLAG} returns a provider or operatory to the practice schedule; name one, or use {NO_SCHEDULE_FROM_FLAG} to remove the practice schedule itself"
                )));
            }
            (date, HoursPlan::PracticeHours)
        }
        (Some(_), Some(_), true, None) => {
            return Err(AdminError::ConflictingArguments(
                WEEKS_FLAG,
                PRACTICE_HOURS_FLAG,
            ));
        }
        (None, _, _, None) => return Err(AdminError::MissingArgument(FROM_FLAG)),
        (Some(_), None, false, None) => return Err(AdminError::MissingArgument(WEEKS_FLAG)),
    };
    let from = parse_date(&from).ok_or(AdminError::InvalidDate(from))?;
    Ok(Command::SetHours {
        database,
        office,
        target,
        from,
        plan,
    })
}

fn required(
    values: &mut BTreeMap<String, String>,
    flag: &'static str,
) -> Result<String, AdminError> {
    values.remove(flag).ok_or(AdminError::MissingArgument(flag))
}

fn procedure_code_option(
    values: &mut BTreeMap<String, String>,
) -> Result<Option<String>, AdminError> {
    let code = values.remove(CODE_FLAG);
    let clear = values.remove(CLEAR_FLAG);
    match (code, clear) {
        (Some(_), Some(_)) => Err(AdminError::ConflictingArguments(CODE_FLAG, CLEAR_FLAG)),
        (None, None) => Err(AdminError::MissingArgument(CODE_FLAG)),
        (None, Some(_)) => Ok(None),
        (Some(text), None) if text.trim().is_empty() => {
            Err(AdminError::Invalid(format!("{CODE_FLAG} cannot be empty")))
        }
        (Some(text), None) => Ok(Some(text)),
    }
}

fn holiday_name_or_remove(
    values: &mut BTreeMap<String, String>,
) -> Result<Option<String>, AdminError> {
    let name = values.remove(NAME_FLAG);
    let remove = values.remove(REMOVE_FLAG);
    match (name, remove) {
        (Some(_), Some(_)) => Err(AdminError::ConflictingArguments(NAME_FLAG, REMOVE_FLAG)),
        (None, None) => Err(AdminError::MissingArgument(NAME_FLAG)),
        (Some(name), None) => Ok(Some(name)),
        (None, Some(_)) => Ok(None),
    }
}

fn production_goal_cents(values: &mut BTreeMap<String, String>) -> Result<Option<i64>, AdminError> {
    let cents = values.remove(CENTS_FLAG);
    let clear = values.remove(CLEAR_FLAG);
    match (cents, clear) {
        (Some(_), Some(_)) => Err(AdminError::ConflictingArguments(CENTS_FLAG, CLEAR_FLAG)),
        (None, None) => Err(AdminError::MissingArgument(CENTS_FLAG)),
        (None, Some(_)) => Ok(None),
        (Some(text), None) => match text.parse::<i64>() {
            Ok(cents) => Ok(Some(cents)),
            Err(_) => Err(AdminError::Invalid(format!(
                "{text} is not a whole number of cents"
            ))),
        },
    }
}

fn required_yes_no(
    values: &mut BTreeMap<String, String>,
    flag: &'static str,
) -> Result<bool, AdminError> {
    let text = required(values, flag)?;
    match text.as_str() {
        "yes" => Ok(true),
        "no" => Ok(false),
        _ => Err(AdminError::Invalid(format!(
            "{text} is not yes or no; pass {flag} yes or {flag} no"
        ))),
    }
}

fn termination(
    values: &mut BTreeMap<String, String>,
    hide: bool,
) -> Result<Termination, AdminError> {
    if !hide {
        return Ok(Termination::Cleared);
    }
    match values.remove(ON_FLAG) {
        None => Ok(Termination::Today),
        Some(text) => parse_date(&text)
            .map(Termination::On)
            .ok_or(AdminError::InvalidDate(text)),
    }
}

fn required_provider_role(
    values: &mut BTreeMap<String, String>,
) -> Result<Option<ProviderRole>, AdminError> {
    let text = required(values, ROLE_FLAG)?;
    if text == "none" {
        return Ok(None);
    }
    ProviderRole::parse(&text)
        .map(Some)
        .ok_or(AdminError::UnknownRole(text))
}

fn optional_role(
    values: &mut BTreeMap<String, String>,
) -> Result<Option<ProviderRole>, AdminError> {
    match values.remove(ROLE_FLAG) {
        None => Ok(None),
        Some(text) => ProviderRole::parse(&text)
            .map(Some)
            .ok_or(AdminError::UnknownRole(text)),
    }
}

fn optional_minutes(
    values: &mut BTreeMap<String, String>,
    flag: &'static str,
) -> Result<Option<i64>, AdminError> {
    match values.remove(flag) {
        None => Ok(None),
        Some(text) => text
            .parse()
            .map(Some)
            .map_err(|_| AdminError::InvalidMinutes(text)),
    }
}

fn selector(
    values: &mut BTreeMap<String, String>,
    id_flag: &'static str,
    name_flag: &'static str,
) -> Result<Selector, AdminError> {
    match (values.remove(id_flag), values.remove(name_flag)) {
        (Some(_), Some(_)) => Err(AdminError::ConflictingArguments(id_flag, name_flag)),
        (Some(id), None) => Ok(Selector::Id(id)),
        (None, Some(name)) => Ok(Selector::Name(name)),
        (None, None) => Err(AdminError::MissingArgument(id_flag)),
    }
}

pub fn read_password(mut input: impl BufRead) -> Result<String, AdminError> {
    let mut line = String::new();
    let read = input.read_line(&mut line).map_err(AdminError::failed)?;
    let password = line.trim_end_matches(['\r', '\n']);
    if read == 0 || password.is_empty() {
        return Err(AdminError::NoPasswordOnInput);
    }
    Ok(password.to_string())
}

pub fn run(command: &Command, password: &str, clock: Clock) -> Result<String, AdminError> {
    match command {
        Command::Backup { database, to } => backup::backup(database, to, clock.now())
            .map(|copy| format!("wrote {} and it passed its check", copy.display()))
            .map_err(|failure| AdminError::Failed(failure.to_string())),
        Command::Export {
            database,
            to,
            share,
        } => export::export(database, share.as_deref(), to, clock)
            .and_then(|report| report.outcome()),
        Command::VerifyExport { from } => {
            export::verify_export(from, clock).and_then(|report| report.outcome())
        }
        Command::McpStdio { .. } => Err(AdminError::Failed(
            "mcp-stdio runs as a stdio bridge from prakari-admin".into(),
        )),
        Command::Diagnostics {
            database,
            share,
            format,
        } => {
            let db = Db::open_prakari_for_reading(database, clock)
                .map_err(|failure| AdminError::Failed(failure.to_string()))?;
            let snapshot = prakari::diagnostics::collect_diagnostics(
                &db,
                prakari::diagnostics::DiagnosticsOptions {
                    uptime_seconds: 0,
                    database_path: Some(database.as_path()),
                    document_share_path: share.as_deref(),
                    hosted_replication_configured: false,
                },
            )
            .map_err(|failure| AdminError::Failed(failure.to_string()))?;
            if format == "markdown" {
                Ok(snapshot.render_markdown())
            } else {
                serde_json::to_string_pretty(&snapshot)
                    .map_err(|failure| AdminError::Failed(failure.to_string()))
            }
        }
        Command::Restore { database, from } => {
            let before = files_set_aside(database);
            backup::restore(database, from, clock.now())
                .map(|replaced| {
                    let set_aside: Vec<PathBuf> = files_set_aside(database)
                        .into_iter()
                        .filter(|path| !before.contains(path))
                        .collect();
                    restored_text(database, from, replaced.as_deref(), &set_aside)
                })
                .map_err(|failure| AdminError::Failed(failure.to_string()))
        }
        Command::Import {
            database,
            from,
            reconcile,
        } => {
            let result = bundle_import::import_bundle(from, database, clock)
                .map_err(|failure| AdminError::Failed(failure.to_string()))?;
            let mut text = imported_text(database, from, &result);
            if *reconcile {
                let reconciled = run_reconcile(database, from, clock)?;
                text.push('\n');
                text.push_str(&reconciled);
            }
            Ok(text)
        }
        Command::Reconcile { database, from } => run_reconcile(database, from, clock),
        Command::TlsStatus { tls_dir } => run_tls_status(tls_dir, clock.now().naive_utc()),
        Command::TlsCheckRebind {
            tls_dir,
            expected_ip,
        } => {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|failure| AdminError::Failed(failure.to_string()))?;
            runtime.block_on(run_tls_check_rebind(
                tls_dir,
                *expected_ip,
                &SystemAndDohLookup,
            ))
        }
        Command::HostedLitestreamConfig {
            data_dir,
            bucket,
            region,
            kms_key,
            out,
            sync_interval_secs,
        } => run_hosted_litestream_config(
            data_dir,
            bucket,
            region,
            kms_key,
            out,
            *sync_interval_secs,
        ),
        Command::HostedCheckPitr { database } => run_hosted_check_pitr(database),
        Command::ManagedBackupInitKeys {
            keys_dir,
            practice_id,
            practice_name,
            pdf,
            rotate,
        } => {
            let outcome = init_or_rotate_keys_and_pdf(
                keys_dir,
                pdf.as_deref(),
                practice_id,
                practice_name,
                *rotate,
                clock.now(),
            )
            .map_err(|failure| AdminError::Failed(failure.to_string()))?;
            let verb = if outcome.rotated {
                "rotated"
            } else {
                "initialized"
            };
            Ok(format!(
                "{verb} managed backup keys ({})\nkeys: {}\nrecovery_pdf: {}",
                outcome.keys.fingerprint,
                outcome.keys_path.display(),
                outcome.pdf_path.display()
            ))
        }
        Command::ManagedBackupDb {
            database,
            keys,
            bucket_dir,
        } => {
            let loaded_keys = ManagedBackupKeys::load_from_file(keys)
                .map_err(|failure| AdminError::Failed(failure.to_string()))?;
            let bucket = LocalDirectoryBucket::office_write_only(bucket_dir.clone());
            let receipt = backup_database_offsite(database, &bucket, &loaded_keys, clock.now())
                .map_err(|failure| AdminError::Failed(failure.to_string()))?;
            Ok(format!(
                "uploaded encrypted database snapshot {}\nplaintext_bytes: {}\nencrypted_bytes: {}\nfingerprint: {}",
                receipt.object_key,
                receipt.plaintext_bytes,
                receipt.encrypted_bytes,
                receipt.key_fingerprint
            ))
        }
        Command::ManagedBackupRestoreDb {
            database,
            bucket_dir,
            object,
            db_key,
        } => {
            let bucket = LocalDirectoryBucket::operator(bucket_dir.clone());
            let receipt = restore_database_offsite(&bucket, object, db_key, database, clock.now())
                .map_err(|failure| AdminError::Failed(failure.to_string()))?;
            match receipt.replaced_path {
                Some(replaced) => Ok(format!(
                    "restored {} from {}; replaced file kept at {}",
                    receipt.dest_path.display(),
                    receipt.object_key,
                    replaced.display()
                )),
                None => Ok(format!(
                    "restored {} from {}; there was no file to replace",
                    receipt.dest_path.display(),
                    receipt.object_key
                )),
            }
        }
        Command::ManagedBackupImages {
            share,
            keys,
            bucket_dir,
        } => {
            let loaded_keys = ManagedBackupKeys::load_from_file(keys)
                .map_err(|failure| AdminError::Failed(failure.to_string()))?;
            let bucket = Arc::new(LocalDirectoryBucket::office_write_only(bucket_dir.clone()));
            let meta_dir = default_rustic_meta_dir(keys);
            let receipt = backup_images_offsite(share, bucket, &meta_dir, &loaded_keys)
                .map_err(|failure| AdminError::Failed(failure.to_string()))?;
            Ok(format!(
                "uploaded encrypted image snapshot {}\nsnapshot_id: {}\nfiles_new: {}\nfiles_changed: {}\nfiles_unmodified: {}\ndata_added: {}\nfingerprint: {}",
                receipt.snapshot_key,
                receipt.snapshot_id,
                receipt.files_new,
                receipt.files_changed,
                receipt.files_unmodified,
                receipt.data_added,
                receipt.key_fingerprint
            ))
        }
        Command::ManagedBackupRestoreImages {
            practice_id,
            to,
            bucket_dir,
            snapshot,
            image_password,
        } => {
            let bucket = Arc::new(LocalDirectoryBucket::operator(bucket_dir.clone()));
            let receipt = restore_images_offsite(bucket, practice_id, snapshot, image_password, to)
                .map_err(|failure| AdminError::Failed(failure.to_string()))?;
            Ok(format!(
                "restored {} image files ({} bytes) from snapshot {} into {}",
                receipt.files_restored,
                receipt.bytes_restored,
                receipt.snapshot_id,
                to.display()
            ))
        }
        _ => match with_direct_database(command.database(), clock, |db| {
            execute(db, command, password)
        }) {
            Err(AdminError::ServerRunning) => admin_channel::send(command, password),
            outcome => outcome,
        },
    }
}

pub fn with_direct_database<T>(
    database: &Path,
    clock: Clock,
    work: impl FnOnce(&Db) -> Result<T, AdminError>,
) -> Result<T, AdminError> {
    let _lock = ServerLock::acquire(database).map_err(|failure| match failure {
        BackupError::ServerRunning(_) => AdminError::ServerRunning,
        other => AdminError::Failed(other.to_string()),
    })?;
    admin_channel::remove_token_file(database);
    let db = Db::open_prakari(database, clock)
        .map_err(|failure| AdminError::Failed(failure.to_string()))?;
    work(&db)
}

pub fn execute(db: &Db, command: &Command, password: &str) -> Result<String, AdminError> {
    match command {
        Command::AcceptClock { .. } => {
            let (owner, key) = owner_and_key(db)?;
            let request = CommandRequest {
                user_id: &owner,
                idempotency_key: &key,
                request_hash: "accept_clock",
            };
            prakari::server_clock::accept_clock(db, &request)
                .map_err(|failure| AdminError::Failed(failure.to_string()))?;
            Ok("accepted clock".into())
        }
        Command::Backup { .. }
        | Command::Restore { .. }
        | Command::Import { .. }
        | Command::Reconcile { .. }
        | Command::Export { .. }
        | Command::VerifyExport { .. }
        | Command::Diagnostics { .. }
        | Command::TlsStatus { .. }
        | Command::TlsCheckRebind { .. }
        | Command::HostedLitestreamConfig { .. }
        | Command::HostedCheckPitr { .. }
        | Command::ManagedBackupInitKeys { .. }
        | Command::ManagedBackupDb { .. }
        | Command::ManagedBackupRestoreDb { .. }
        | Command::ManagedBackupImages { .. }
        | Command::ManagedBackupRestoreImages { .. }
        | Command::McpStdio { .. } => Err(AdminError::Failed(
            "backup, restore, export, tls, hosted and managed-backup do not write through the store"
                .into(),
        )),
        Command::SetPassword { login, .. } => {
            let (owner, _) = owner_and_key(db)?;
            let user_id = user_id_for(db, login)?;
            set_password_as(db, &owner, &user_id, password).map_err(AdminError::failed)?;
            Ok(format!("password set for {login}"))
        }
        Command::CreateUser {
            login,
            name,
            template,
            office,
            ..
        } => {
            let (owner, key) = owner_and_key(db)?;
            let request_hash = sha256_hex(
                format!(
                    "create_user\n{login}\n{name}\n{template}\n{}",
                    office.as_deref().unwrap_or_default()
                )
                .as_bytes(),
            );
            let request = CommandRequest {
                user_id: &owner,
                idempotency_key: &key,
                request_hash: &request_hash,
            };
            let new_user = NewUser {
                name,
                login: Some(login),
                template_key: Some(template),
                office_id: office.as_deref(),
                password: Some(password),
            };
            let user_id =
                organization::create_user(db, &request, &new_user).map_err(AdminError::failed)?;
            Ok(format!("created user {login} ({user_id})"))
        }
        Command::DeactivateUser { login, .. } => {
            let (owner, key) = owner_and_key(db)?;
            let user_id = user_id_for(db, login)?;
            let request_hash = sha256_hex(format!("deactivate_user\n{user_id}").as_bytes());
            let request = CommandRequest {
                user_id: &owner,
                idempotency_key: &key,
                request_hash: &request_hash,
            };
            access::deactivate_user(db, &request, &user_id).map_err(AdminError::failed)?;
            Ok(format!("deactivated {login}"))
        }
        Command::ReactivateUser { login, .. } => {
            let (owner, key) = owner_and_key(db)?;
            let user_id = user_id_for(db, login)?;
            let request_hash = sha256_hex(format!("reactivate_user\n{user_id}").as_bytes());
            let request = CommandRequest {
                user_id: &owner,
                idempotency_key: &key,
                request_hash: &request_hash,
            };
            access::reactivate_user(db, &request, &user_id).map_err(AdminError::failed)?;
            Ok(format!("reactivated {login}"))
        }
        Command::OperatoryHidden {
            operatory,
            termination,
            ..
        } => {
            let (owner, key) = owner_and_key(db)?;
            let operatory_id = resolve(operatory, OPERATORY_NOUN, |name| {
                organization::operatory_ids_named(db, name)
            })?;
            let request_hash = sha256_hex(
                format!("set_operatory_hidden\n{operatory_id}\n{termination:?}").as_bytes(),
            );
            let request = CommandRequest {
                user_id: &owner,
                idempotency_key: &key,
                request_hash: &request_hash,
            };
            organization::set_operatory_hidden(db, &request, &operatory_id, *termination)
                .map_err(AdminError::failed)?;
            Ok(format!(
                "operatory {operatory_id} {}",
                visibility_text(*termination)
            ))
        }
        Command::OperatoryKind {
            operatory, kind, ..
        } => {
            let (owner, key) = owner_and_key(db)?;
            let operatory_id = resolve(operatory, OPERATORY_NOUN, |name| {
                organization::operatory_ids_named(db, name)
            })?;
            let request_hash = sha256_hex(
                format!("set_operatory_kind\n{operatory_id}\n{}", kind.as_str()).as_bytes(),
            );
            let request = CommandRequest {
                user_id: &owner,
                idempotency_key: &key,
                request_hash: &request_hash,
            };
            organization::set_operatory_kind(db, &request, &operatory_id, *kind)
                .map_err(AdminError::failed)?;
            Ok(format!("operatory {operatory_id} is a {}", kind.as_str()))
        }
        Command::ProviderHidden {
            provider,
            termination,
            ..
        } => {
            let (owner, key) = owner_and_key(db)?;
            let provider_id = resolve(provider, PROVIDER_NOUN, |name| {
                organization::provider_ids_named(db, name)
            })?;
            let request_hash = sha256_hex(
                format!("set_provider_hidden\n{provider_id}\n{termination:?}").as_bytes(),
            );
            let request = CommandRequest {
                user_id: &owner,
                idempotency_key: &key,
                request_hash: &request_hash,
            };
            organization::set_provider_hidden(db, &request, &provider_id, *termination)
                .map_err(AdminError::failed)?;
            Ok(format!(
                "provider {provider_id} {}",
                visibility_text(*termination)
            ))
        }
        Command::SetProviderRole { provider, role, .. } => {
            let (owner, key) = owner_and_key(db)?;
            let provider_id = resolve(provider, PROVIDER_NOUN, |name| {
                organization::provider_ids_named(db, name)
            })?;
            let request_hash = sha256_hex(
                format!(
                    "set_provider_role\n{provider_id}\n{}",
                    role.map(ProviderRole::as_str).unwrap_or("none")
                )
                .as_bytes(),
            );
            let request = CommandRequest {
                user_id: &owner,
                idempotency_key: &key,
                request_hash: &request_hash,
            };
            organization::set_provider_role(db, &request, &provider_id, *role)
                .map_err(AdminError::failed)?;
            Ok(format!(
                "provider {provider_id} role {}",
                role.map(ProviderRole::as_str).unwrap_or("cleared")
            ))
        }
        Command::AppointmentTypeBooking {
            appointment_type,
            role,
            default_minutes,
            exam_minutes,
            ..
        } => {
            let (owner, key) = owner_and_key(db)?;
            let appointment_type_id = resolve(appointment_type, APPOINTMENT_TYPE_NOUN, |name| {
                organization::appointment_type_ids_named(db, name)
            })?;
            let request_hash = sha256_hex(
                format!(
                    "set_appointment_type_booking\n{appointment_type_id}\n{}\n{}\n{}",
                    role.map(ProviderRole::as_str).unwrap_or_default(),
                    minutes_text(*default_minutes),
                    minutes_text(*exam_minutes),
                )
                .as_bytes(),
            );
            let request = CommandRequest {
                user_id: &owner,
                idempotency_key: &key,
                request_hash: &request_hash,
            };
            organization::set_appointment_type_booking(
                db,
                &request,
                &appointment_type_id,
                *role,
                *default_minutes,
                *exam_minutes,
            )
            .map_err(AdminError::failed)?;
            Ok(format!(
                "appointment type {appointment_type_id} role {} default {} exam {}",
                role.map(ProviderRole::as_str).unwrap_or("cleared"),
                minutes_text(*default_minutes),
                minutes_text(*exam_minutes),
            ))
        }
        Command::AppointmentTypeEmergency {
            appointment_type,
            is_emergency,
            ..
        } => {
            let (owner, key) = owner_and_key(db)?;
            let appointment_type_id = resolve(appointment_type, APPOINTMENT_TYPE_NOUN, |name| {
                organization::appointment_type_ids_named(db, name)
            })?;
            let flag_text = if *is_emergency { "yes" } else { "no" };
            let request_hash = sha256_hex(
                format!("set_appointment_type_emergency\n{appointment_type_id}\n{flag_text}")
                    .as_bytes(),
            );
            let request = CommandRequest {
                user_id: &owner,
                idempotency_key: &key,
                request_hash: &request_hash,
            };
            organization::set_appointment_type_emergency(
                db,
                &request,
                &appointment_type_id,
                *is_emergency,
            )
            .map_err(|failure| match failure {
                CommandError::Setup(SetupError::UnknownAppointmentType) => AdminError::Failed(
                    format!("no appointment type has the id {appointment_type_id}"),
                ),
                other => AdminError::failed(other),
            })?;
            Ok(format!(
                "appointment type {appointment_type_id} emergency {flag_text}"
            ))
        }
        Command::AppointmentTypeCode {
            appointment_type,
            code,
            ..
        } => {
            let (owner, key) = owner_and_key(db)?;
            let appointment_type_id = resolve(appointment_type, APPOINTMENT_TYPE_NOUN, |name| {
                organization::appointment_type_ids_named(db, name)
            })?;
            let code_text = code.as_deref().unwrap_or("cleared");
            let request_hash = sha256_hex(
                format!("set_appointment_type_procedure_code\n{appointment_type_id}\n{code_text}")
                    .as_bytes(),
            );
            let request = CommandRequest {
                user_id: &owner,
                idempotency_key: &key,
                request_hash: &request_hash,
            };
            let resolved_code_id = match code {
                None => None,
                Some(code_text) => {
                    match organization::appointment_type_practice_id(db, &appointment_type_id)
                        .map_err(plain)?
                    {
                        None => None,
                        Some(practice_id) => Some(
                            procedure_codes::code_id(db, &practice_id, code_text)
                                .map_err(plain)?
                                .unwrap_or_default(),
                        ),
                    }
                }
            };
            organization::set_appointment_type_procedure_code(
                db,
                &request,
                &appointment_type_id,
                resolved_code_id.as_deref(),
            )
            .map_err(|failure| match failure {
                CommandError::Setup(SetupError::UnknownAppointmentType) => AdminError::Failed(
                    format!("no appointment type has the id {appointment_type_id}"),
                ),
                CommandError::Setup(SetupError::UnknownProcedureCode) => {
                    AdminError::Failed(format!(
                        "no procedure code has the code {}",
                        code.as_deref().unwrap_or_default()
                    ))
                }
                other => AdminError::failed(other),
            })?;
            Ok(match code {
                Some(code_text) => {
                    format!("appointment type {appointment_type_id} procedure code {code_text}")
                }
                None => format!("appointment type {appointment_type_id} procedure code cleared"),
            })
        }
        Command::AppointmentTypeOperatory {
            appointment_type,
            operatory,
            allowed,
            ..
        } => {
            let (owner, key) = owner_and_key(db)?;
            let appointment_type_id = resolve(appointment_type, APPOINTMENT_TYPE_NOUN, |name| {
                organization::appointment_type_ids_named(db, name)
            })?;
            let operatory_id = resolve(operatory, OPERATORY_NOUN, |name| {
                organization::operatory_ids_named(db, name)
            })?;
            let request_hash = sha256_hex(
                format!(
                    "set_appointment_type_operatory\n{appointment_type_id}\n{operatory_id}\n{allowed}"
                )
                .as_bytes(),
            );
            let request = CommandRequest {
                user_id: &owner,
                idempotency_key: &key,
                request_hash: &request_hash,
            };
            organization::set_appointment_type_operatory(
                db,
                &request,
                &appointment_type_id,
                &operatory_id,
                *allowed,
            )
            .map_err(|failure| match failure {
                CommandError::Setup(SetupError::UnknownAppointmentType) => AdminError::Failed(
                    format!("no appointment type has the id {appointment_type_id}"),
                ),
                CommandError::Setup(SetupError::UnknownOperatory) => AdminError::Failed(format!(
                    "no chair of this practice has the id {operatory_id}"
                )),
                other => AdminError::failed(other),
            })?;
            Ok(format!(
                "appointment type {appointment_type_id} operatory {operatory_id} {}",
                if *allowed { "added" } else { "removed" }
            ))
        }
        Command::OfficeProductionGoal {
            office, goal_cents, ..
        } => {
            let (owner, key) = owner_and_key(db)?;
            let office_id = office_id_for(db, office.as_ref())?;
            let goal_text = match goal_cents {
                Some(cents) => cents.to_string(),
                None => "cleared".to_string(),
            };
            let request_hash = sha256_hex(
                format!("set_office_production_goal\n{office_id}\n{goal_text}").as_bytes(),
            );
            let request = CommandRequest {
                user_id: &owner,
                idempotency_key: &key,
                request_hash: &request_hash,
            };
            organization::set_office_production_goal(db, &request, &office_id, *goal_cents)
                .map_err(|failure| match failure {
                    CommandError::Setup(SetupError::GoalNotPositive) => AdminError::Failed(
                        "a production goal must be more than zero cents".to_string(),
                    ),
                    CommandError::Setup(SetupError::UnknownOffice) => {
                        AdminError::Failed(format!("no office has the id {office_id}"))
                    }
                    other => AdminError::failed(other),
                })?;
            Ok(match goal_cents {
                Some(cents) => format!("office {office_id} production goal {cents}"),
                None => format!("office {office_id} production goal cleared"),
            })
        }
        Command::Lab {
            name,
            phone,
            turnaround_business_days,
            ..
        } => {
            let (owner, key) = owner_and_key(db)?;
            let request_hash = sha256_hex(
                format!(
                    "set_lab\n{name}\n{}\n{turnaround_business_days}",
                    phone.as_deref().unwrap_or_default()
                )
                .as_bytes(),
            );
            let request = CommandRequest {
                user_id: &owner,
                idempotency_key: &key,
                request_hash: &request_hash,
            };
            let lab_id = labs::set_lab(
                db,
                &request,
                name,
                phone.as_deref(),
                *turnaround_business_days,
            )
            .map_err(|failure| match failure {
                CommandError::Setup(setup) => AdminError::Failed(setup.sentence().to_string()),
                other => AdminError::failed(other),
            })?;
            let trimmed_name = name.trim();
            let trimmed_phone = phone
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty());
            Ok(match trimmed_phone {
                Some(phone) => format!(
                    "lab {lab_id} {trimmed_name} turnaround {turnaround_business_days} days phone {phone}"
                ),
                None => format!(
                    "lab {lab_id} {trimmed_name} turnaround {turnaround_business_days} days"
                ),
            })
        }
        Command::Holiday { on_date, name, .. } => {
            let (owner, key) = owner_and_key(db)?;
            let on_text = date_text(*on_date);
            match name {
                Some(name) => {
                    let request_hash =
                        sha256_hex(format!("set_holiday\n{on_text}\n{name}").as_bytes());
                    let request = CommandRequest {
                        user_id: &owner,
                        idempotency_key: &key,
                        request_hash: &request_hash,
                    };
                    labs::set_holiday(db, &request, *on_date, name).map_err(
                        |failure| match failure {
                            CommandError::Setup(setup) => {
                                AdminError::Failed(setup.sentence().to_string())
                            }
                            other => AdminError::failed(other),
                        },
                    )?;
                    Ok(format!("holiday {on_text} {}", name.trim()))
                }
                None => {
                    let request_hash = sha256_hex(format!("remove_holiday\n{on_text}").as_bytes());
                    let request = CommandRequest {
                        user_id: &owner,
                        idempotency_key: &key,
                        request_hash: &request_hash,
                    };
                    labs::remove_holiday(db, &request, *on_date).map_err(
                        |failure| match failure {
                            CommandError::Setup(setup) => {
                                AdminError::Failed(setup.sentence().to_string())
                            }
                            other => AdminError::failed(other),
                        },
                    )?;
                    Ok(format!("holiday {on_text} removed"))
                }
            }
        }
        Command::SetHours {
            office,
            target,
            from,
            plan,
            ..
        } => set_hours_as_owner(db, office.as_ref(), target, *from, plan),
    }
}

fn plain(failure: impl fmt::Display) -> AdminError {
    AdminError::Failed(failure.to_string())
}

fn resolve_at_office(
    db: &Db,
    selector: &Selector,
    noun: &str,
    ids_sql: &str,
    office_id: &str,
) -> Result<String, AdminError> {
    let name = match selector {
        Selector::Id(id) => return Ok(id.clone()),
        Selector::Name(name) => name,
    };
    let mut statement = db.conn().prepare(ids_sql).map_err(plain)?;
    let mut ids = statement
        .query_map([name.as_str(), office_id], |row| row.get::<_, String>(0))
        .map_err(plain)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(plain)?;
    match ids.len() {
        0 => Err(AdminError::Failed(format!(
            "no {noun} is named {name} at this office"
        ))),
        1 => Ok(ids.remove(0)),
        count => Err(AdminError::Failed(format!(
            "{count} {noun} rows are named {name} at this office; pass --{noun} <id>"
        ))),
    }
}

fn office_id_for(db: &Db, selector: Option<&Selector>) -> Result<String, AdminError> {
    let offices = organization::list_offices(db).map_err(plain)?;
    match selector {
        Some(Selector::Id(id)) => {
            if offices.iter().any(|office| &office.id == id) {
                Ok(id.clone())
            } else {
                Err(AdminError::Failed(format!("no office has the id {id}")))
            }
        }
        Some(Selector::Name(name)) => {
            let mut ids: Vec<String> = offices
                .into_iter()
                .filter(|office| &office.name == name)
                .map(|office| office.id)
                .collect();
            match ids.len() {
                0 => Err(AdminError::Failed(format!(
                    "no {OFFICE_NOUN} is named {name}"
                ))),
                1 => Ok(ids.remove(0)),
                count => Err(AdminError::Failed(format!(
                    "{count} {OFFICE_NOUN} rows are named {name}; pass {OFFICE_FLAG} <id>"
                ))),
            }
        }
        None => match offices.as_slice() {
            [only] => Ok(only.id.clone()),
            many => Err(AdminError::Failed(format!(
                "the file has {} offices; pass {OFFICE_FLAG} <id> or {OFFICE_NAME_FLAG} <name>",
                many.len()
            ))),
        },
    }
}

fn set_hours_as_owner(
    db: &Db,
    office: Option<&Selector>,
    target: &HoursTarget,
    from: NaiveDate,
    plan: &HoursPlan,
) -> Result<String, AdminError> {
    let (owner, key) = owner_and_key(db)?;
    let office_id = office_id_for(db, office)?;
    let (subject_id, subject_text) = match target {
        HoursTarget::Office => (None, format!("the practice schedule of office {office_id}")),
        HoursTarget::Provider(provider) => {
            let id = resolve_at_office(
                db,
                provider,
                PROVIDER_NOUN,
                "SELECT DISTINCT provider.id FROM provider \
                 JOIN provider_office ON provider_office.provider_id = provider.id \
                 WHERE provider.name = ?1 AND provider_office.office_id = ?2",
                &office_id,
            )?;
            (Some(id.clone()), format!("provider {id}"))
        }
        HoursTarget::Operatory(operatory) => {
            let id = resolve_at_office(
                db,
                operatory,
                OPERATORY_NOUN,
                "SELECT id FROM operatory WHERE name = ?1 AND office_id = ?2",
                &office_id,
            )?;
            (Some(id.clone()), format!("operatory {id}"))
        }
    };
    let weeks = match plan {
        HoursPlan::Weeks(text) => hours_text::parse_weeks(text)
            .map_err(|failure| AdminError::Invalid(failure.to_string()))?,
        HoursPlan::PracticeHours | HoursPlan::NoSchedule => Vec::new(),
    };
    let subject = match (target, &subject_id) {
        (HoursTarget::Provider(_), Some(id)) => HoursSubject::Provider(id),
        (HoursTarget::Operatory(_), Some(id)) => HoursSubject::Operatory(id),
        _ => HoursSubject::Office,
    };
    let request_hash =
        sha256_hex(format!("set_hours\n{office_id}\n{subject_text}\n{from}\n{plan:?}").as_bytes());
    let request = CommandRequest {
        user_id: &owner,
        idempotency_key: &key,
        request_hash: &request_hash,
    };
    let change = HoursChange {
        office_id: &office_id,
        subject,
        starts_on: from,
        weeks: &weeks,
    };
    let stranded = hours::set_hours(db, &request, &change).map_err(|failure| match failure {
        CommandError::Hours(failure) => AdminError::Failed(failure.sentence().to_string()),
        CommandError::Zone(ZoneError::UnknownOffice) => {
            AdminError::Failed(format!("no office has the id {office_id}"))
        }
        CommandError::Database(failure) => AdminError::Failed(failure.to_string()),
        _ => AdminError::Failed("the hours could not be set".to_string()),
    })?;
    let mut lines = vec![match plan {
        HoursPlan::Weeks(_) => format!(
            "set hours for {subject_text} from {from}: {} {}",
            weeks.len(),
            if weeks.len() == 1 { "week" } else { "weeks" }
        ),
        HoursPlan::PracticeHours => format!(
            "removed the own hours of {subject_text} from {from}; it follows the practice schedule"
        ),
        HoursPlan::NoSchedule => {
            format!("{subject_text} has no schedule from {from}")
        }
    }];
    let mut per_date: BTreeMap<NaiveDate, usize> = BTreeMap::new();
    for visit in &stranded {
        *per_date.entry(visit.starts_local.date()).or_default() += 1;
    }
    if per_date.is_empty() {
        lines.push("no visits are outside the new hours".to_string());
    } else {
        lines.push(format!(
            "{} {} outside the new hours:",
            stranded.len(),
            if stranded.len() == 1 {
                "visit is"
            } else {
                "visits are"
            }
        ));
        for (date, count) in per_date {
            lines.push(format!("  {date}: {count}"));
        }
    }
    Ok(lines.join("\n"))
}

fn minutes_text(minutes: Option<i64>) -> String {
    minutes
        .map(|minutes| minutes.to_string())
        .unwrap_or_else(|| "cleared".to_string())
}

fn user_id_for(db: &Db, login: &str) -> Result<String, AdminError> {
    users::user_id_for_login(db, login)
        .map_err(AdminError::failed)?
        .ok_or_else(|| AdminError::Failed(format!("no user has the login {login}")))
}

fn restored_text(
    database: &Path,
    from: &Path,
    replaced: Option<&Path>,
    set_aside: &[PathBuf],
) -> String {
    let restored = format!("restored {} from {}", database.display(), from.display());
    if let Some(replaced) = replaced {
        let companions = set_aside
            .iter()
            .filter(|path| path.as_path() != replaced)
            .map(|path| path.display().to_string())
            .collect::<Vec<_>>();
        if companions.is_empty() {
            return format!("{restored}; the replaced file is {}", replaced.display());
        }
        return format!(
            "{restored}; the replaced files are {}, {}",
            replaced.display(),
            companions.join(", ")
        );
    }
    if set_aside.is_empty() {
        return format!("{restored}; there was no file to replace");
    }
    let names = set_aside
        .iter()
        .map(|path| path.display().to_string())
        .collect::<Vec<_>>()
        .join(", ");
    format!("{restored}; set aside {names}")
}

fn imported_text(database: &Path, from: &Path, result: &BundleImportResult) -> String {
    let mut lines = vec![format!(
        "imported {} into {}",
        from.display(),
        database.display()
    )];
    if result.source_version.is_empty() {
        lines.push(format!("source: {}", result.source_system));
    } else {
        lines.push(format!(
            "source: {} {}",
            result.source_system, result.source_version
        ));
    }
    lines.push(format!(
        "exceptions: {} ({})",
        result.exceptions.len(),
        result.exception_report_path.display()
    ));
    for (key, value) in &result.summary.counts {
        lines.push(format!("{key}: {value}"));
    }
    lines.join("\n")
}

fn run_reconcile(database: &Path, from: &Path, clock: Clock) -> Result<String, AdminError> {
    let report = bundle_import::reconcile_bundle(from, database, clock)
        .map_err(|failure| AdminError::Failed(failure.to_string()))?;
    let (md_path, json_path) = bundle_import::write_reconciliation_reports(database, &report)
        .map_err(|failure| AdminError::Failed(failure.to_string()))?;
    let summary = format!(
        "reconciled {} against {}\nstatus: {}\npositive_ar_variance_cents: {}\npatient_credit_variance_cents: {}\nnet_ar_variance_cents: {}\nopen_claim_billed_variance_cents: {}\naccount_discrepancies: {}\nmarkdown: {}\njson: {}",
        database.display(),
        from.display(),
        if report.passed { "PASS" } else { "FAIL" },
        report.positive_ar.variance_cents,
        report.patient_credit.variance_cents,
        report.net_ar.variance_cents,
        report.open_claim_billed.variance_cents,
        report.top_account_discrepancies.len(),
        md_path.display(),
        json_path.display(),
    );
    if !report.passed {
        return Err(AdminError::Failed(format!(
            "pre-cutover reconciliation failed with unexplained financial variance\n{summary}"
        )));
    }
    Ok(summary)
}

fn files_set_aside(database: &Path) -> Vec<PathBuf> {
    let Some(name) = database.file_name().and_then(|name| name.to_str()) else {
        return Vec::new();
    };
    let directory = database
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let prefix = format!("{name}.replaced-");
    let Ok(entries) = fs::read_dir(directory) else {
        return Vec::new();
    };
    let mut found = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|file_name| file_name.to_str())
                .is_some_and(|file_name| file_name.starts_with(&prefix))
        })
        .collect::<Vec<_>>();
    found.sort();
    found
}

fn owner_and_key(db: &Db) -> Result<(String, String), AdminError> {
    let owner = users::owner_user_id(db)
        .map_err(AdminError::failed)?
        .ok_or_else(|| AdminError::Failed("the file has no user holding the Owner role".into()))?;
    let key = new_ulid(db).map_err(AdminError::failed)?;
    Ok((owner, key))
}

fn resolve<E: fmt::Debug>(
    selector: &Selector,
    noun: &str,
    ids_named: impl FnOnce(&str) -> Result<Vec<String>, E>,
) -> Result<String, AdminError> {
    let name = match selector {
        Selector::Id(id) => return Ok(id.clone()),
        Selector::Name(name) => name,
    };
    let mut ids = ids_named(name).map_err(AdminError::failed)?;
    match ids.len() {
        0 => Err(AdminError::Failed(format!("no {noun} is named {name}"))),
        1 => Ok(ids.remove(0)),
        count => Err(AdminError::Failed(format!(
            "{count} {noun} rows are named {name}; pass --{noun} <id>"
        ))),
    }
}

fn visibility_text(termination: Termination) -> String {
    match termination {
        Termination::Cleared => "shown".to_string(),
        Termination::Today => "hidden after today".to_string(),
        Termination::On(day) => format!("hidden after {day}"),
    }
}

pub fn set_password_as(
    db: &Db,
    actor_id: &str,
    user_id: &str,
    password: &str,
) -> Result<String, CommandError> {
    let key = new_ulid(db)?;
    let request_hash = sha256_hex(format!("set_password\n{user_id}").as_bytes());
    let request = CommandRequest {
        user_id: actor_id,
        idempotency_key: &key,
        request_hash: &request_hash,
    };
    credentials::set_password(db, &request, user_id, password)
}

fn parse_tls(mut arguments: impl Iterator<Item = String>) -> Result<Command, AdminError> {
    let subcommand = arguments
        .next()
        .ok_or_else(|| AdminError::UnknownCommand(TLS_COMMAND.to_string()))?;
    let allowed = match subcommand.as_str() {
        TLS_STATUS_SUBCOMMAND => TLS_STATUS_FLAGS,
        TLS_CHECK_REBIND_SUBCOMMAND => TLS_CHECK_REBIND_FLAGS,
        other => return Err(AdminError::UnknownCommand(format!("{TLS_COMMAND} {other}"))),
    };
    let mut values = BTreeMap::new();
    while let Some(flag) = arguments.next() {
        if !allowed.contains(&flag.as_str()) {
            return Err(AdminError::UnknownArgument(flag));
        }
        let value = arguments
            .next()
            .ok_or_else(|| AdminError::MissingValue(flag.clone()))?;
        if values.insert(flag.clone(), value).is_some() {
            return Err(AdminError::DuplicateArgument(flag));
        }
    }
    let tls_dir = match (values.remove(TLS_DIR_FLAG), values.remove(DATABASE_FLAG)) {
        (Some(_), Some(_)) => {
            return Err(AdminError::ConflictingArguments(
                TLS_DIR_FLAG,
                DATABASE_FLAG,
            ));
        }
        (Some(dir), None) => PathBuf::from(dir),
        (None, Some(db)) => default_tls_dir(Path::new(&db)),
        (None, None) => return Err(AdminError::MissingArgument(TLS_DIR_FLAG)),
    };
    match subcommand.as_str() {
        TLS_STATUS_SUBCOMMAND => Ok(Command::TlsStatus { tls_dir }),
        TLS_CHECK_REBIND_SUBCOMMAND => {
            let expected_ip = match values.remove(EXPECTED_IP_FLAG) {
                Some(text) => Some(
                    text.parse::<IpAddr>()
                        .map_err(|_| AdminError::Invalid(format!("{text} is not an IP address")))?,
                ),
                None => None,
            };
            Ok(Command::TlsCheckRebind {
                tls_dir,
                expected_ip,
            })
        }
        other => Err(AdminError::UnknownCommand(format!("{TLS_COMMAND} {other}"))),
    }
}

pub fn run_tls_status(tls_dir: &Path, now: NaiveDateTime) -> Result<String, AdminError> {
    let storage = TlsStorage::new(tls_dir.to_path_buf());
    let enrolment = storage.read_enrolment().map_err(AdminError::Failed)?;
    let meta = storage.read_meta().map_err(AdminError::Failed)?;
    let Some(enrolment) = enrolment else {
        return Ok(format!(
            "TLS not enrolled ({} has no enrolment.json)",
            tls_dir.display()
        ));
    };
    let mut lines = vec![
        format!("hostname: {}", enrolment.hostname),
        format!("label: {}", enrolment.label),
        format!(
            "lan_ip: {}",
            enrolment.last_lan_ip.as_deref().unwrap_or("unset")
        ),
    ];
    match meta {
        Some(meta) => {
            lines.push(format!("serial: {}", meta.serial));
            lines.push(format!("issued_at: {}", meta.issued_at));
            lines.push(format!("expires_at: {}", meta.expires_at));
            if let Some(days) = days_until_expiry(&meta, now) {
                lines.push(format!("days_remaining: {days}"));
            }
            if let Some(warning) = compute_expiry_warning(&meta, now) {
                lines.push(format!("warning: {}", warning.message));
            }
        }
        None => lines.push("certificate: none issued".to_string()),
    }
    Ok(lines.join("\n"))
}

pub async fn run_tls_check_rebind(
    tls_dir: &Path,
    expected_ip: Option<IpAddr>,
    lookup: &dyn DnsLookup,
) -> Result<String, AdminError> {
    let storage = TlsStorage::new(tls_dir.to_path_buf());
    let enrolment = storage
        .read_enrolment()
        .map_err(AdminError::Failed)?
        .ok_or_else(|| AdminError::Failed("office is not enrolled for LAN TLS".into()))?;
    let ip = match expected_ip {
        Some(ip) => ip,
        None => enrolment
            .last_lan_ip
            .as_deref()
            .ok_or_else(|| {
                AdminError::Failed("no last LAN IP recorded; pass --expected-ip <ip>".to_string())
            })?
            .parse::<IpAddr>()
            .map_err(|failure| AdminError::Failed(failure.to_string()))?,
    };
    match check_dns_rebind(&enrolment.hostname, &enrolment.domain, ip, lookup).await {
        RebindCheck::Ok => Ok(format!(
            "ok: {} resolves locally to {ip}",
            enrolment.hostname
        )),
        RebindCheck::RebindBlocked { remediation, .. } => Ok(remediation.format_lines()),
        RebindCheck::PublicResolutionFailed { hostname, detail } => Err(AdminError::Failed(
            format!("public DoH lookup for {hostname} failed: {detail}"),
        )),
        RebindCheck::Mismatch {
            hostname,
            expected,
            observed,
        } => Err(AdminError::Failed(format!(
            "{hostname} resolved locally to {observed:?}, expected {expected}"
        ))),
    }
}

fn parse_hosted(mut arguments: impl Iterator<Item = String>) -> Result<Command, AdminError> {
    let subcommand = arguments
        .next()
        .ok_or_else(|| AdminError::UnknownCommand(HOSTED_COMMAND.to_string()))?;
    let allowed = match subcommand.as_str() {
        HOSTED_LITESTREAM_CONFIG_SUBCOMMAND => HOSTED_LITESTREAM_CONFIG_FLAGS,
        HOSTED_CHECK_PITR_SUBCOMMAND => HOSTED_CHECK_PITR_FLAGS,
        other => {
            return Err(AdminError::UnknownCommand(format!(
                "{HOSTED_COMMAND} {other}"
            )));
        }
    };
    let mut values = BTreeMap::new();
    while let Some(flag) = arguments.next() {
        if !allowed.contains(&flag.as_str()) {
            return Err(AdminError::UnknownArgument(flag));
        }
        let value = arguments
            .next()
            .ok_or_else(|| AdminError::MissingValue(flag.clone()))?;
        if values.insert(flag.clone(), value).is_some() {
            return Err(AdminError::DuplicateArgument(flag));
        }
    }
    match subcommand.as_str() {
        HOSTED_LITESTREAM_CONFIG_SUBCOMMAND => {
            let data_dir = PathBuf::from(required(&mut values, DATA_DIR_FLAG)?);
            let bucket = required(&mut values, BUCKET_FLAG)?;
            let region = required(&mut values, REGION_FLAG)?;
            let kms_key = required(&mut values, KMS_KEY_FLAG)?;
            let out = PathBuf::from(required(&mut values, OUT_FLAG)?);
            let sync_interval_secs = match values.remove(SYNC_INTERVAL_FLAG) {
                None => DEFAULT_SYNC_INTERVAL_SECS,
                Some(text) => {
                    let parsed = text.parse::<u64>().map_err(|_| {
                        AdminError::Invalid(format!("{text} is not a whole number of seconds"))
                    })?;
                    if parsed == 0 {
                        return Err(AdminError::Invalid(format!(
                            "{SYNC_INTERVAL_FLAG} must be at least 1 second"
                        )));
                    }
                    parsed
                }
            };
            Ok(Command::HostedLitestreamConfig {
                data_dir,
                bucket,
                region,
                kms_key,
                out,
                sync_interval_secs,
            })
        }
        HOSTED_CHECK_PITR_SUBCOMMAND => Ok(Command::HostedCheckPitr {
            database: PathBuf::from(required(&mut values, DATABASE_FLAG)?),
        }),
        other => Err(AdminError::UnknownCommand(format!(
            "{HOSTED_COMMAND} {other}"
        ))),
    }
}

pub fn run_hosted_litestream_config(
    data_dir: &Path,
    bucket: &str,
    region: &str,
    kms_key: &str,
    out: &Path,
    sync_interval_secs: u64,
) -> Result<String, AdminError> {
    let mut config = HostedLitestreamConfig::new(data_dir.to_path_buf(), bucket, region, kms_key);
    config.sync_interval_secs = sync_interval_secs;
    let report = hosted_replication::sync_litestream_config(&config, out)
        .map_err(|failure| AdminError::Failed(failure.to_string()))?;
    let action = if report.changed { "wrote" } else { "unchanged" };
    let count = report.practice_ids.len();
    let noun = if count == 1 { "practice" } else { "practices" };
    if report.practice_ids.is_empty() {
        Ok(format!("{action} {} (0 practices)", out.display()))
    } else {
        Ok(format!(
            "{action} {} ({count} {noun}: {})",
            out.display(),
            report.practice_ids.join(", ")
        ))
    }
}

pub fn run_hosted_check_pitr(database: &Path) -> Result<String, AdminError> {
    hosted_replication::check_pitr_database(database)
        .map_err(|failure| AdminError::Failed(failure.to_string()))?;
    Ok(format!(
        "ok: {} passed integrity_check and balanced-journal check",
        database.display()
    ))
}

fn parse_managed_backup(
    mut arguments: impl Iterator<Item = String>,
) -> Result<Command, AdminError> {
    let subcommand = arguments
        .next()
        .ok_or_else(|| AdminError::UnknownCommand(MANAGED_BACKUP_COMMAND.to_string()))?;
    let allowed = match subcommand.as_str() {
        MB_INIT_KEYS_SUBCOMMAND => MB_INIT_KEYS_FLAGS,
        MB_BACKUP_DB_SUBCOMMAND => MB_BACKUP_DB_FLAGS,
        MB_RESTORE_DB_SUBCOMMAND => MB_RESTORE_DB_FLAGS,
        MB_BACKUP_IMAGES_SUBCOMMAND => MB_BACKUP_IMAGES_FLAGS,
        MB_RESTORE_IMAGES_SUBCOMMAND => MB_RESTORE_IMAGES_FLAGS,
        other => {
            return Err(AdminError::UnknownCommand(format!(
                "{MANAGED_BACKUP_COMMAND} {other}"
            )));
        }
    };
    let mut values = BTreeMap::new();
    while let Some(flag) = arguments.next() {
        if !allowed.contains(&flag.as_str()) {
            return Err(AdminError::UnknownArgument(flag));
        }
        let value = if VALUELESS_FLAGS.contains(&flag.as_str()) {
            String::new()
        } else {
            arguments
                .next()
                .ok_or_else(|| AdminError::MissingValue(flag.clone()))?
        };
        if values.insert(flag.clone(), value).is_some() {
            return Err(AdminError::DuplicateArgument(flag));
        }
    }
    match subcommand.as_str() {
        MB_INIT_KEYS_SUBCOMMAND => Ok(Command::ManagedBackupInitKeys {
            keys_dir: PathBuf::from(required(&mut values, KEYS_DIR_FLAG)?),
            practice_id: required(&mut values, PRACTICE_ID_FLAG)?,
            practice_name: required(&mut values, PRACTICE_NAME_FLAG)?,
            pdf: values.remove(PDF_FLAG).map(PathBuf::from),
            rotate: values.remove(ROTATE_FLAG).is_some(),
        }),
        MB_BACKUP_DB_SUBCOMMAND => Ok(Command::ManagedBackupDb {
            database: PathBuf::from(required(&mut values, DATABASE_FLAG)?),
            keys: PathBuf::from(required(&mut values, KEYS_FLAG)?),
            bucket_dir: PathBuf::from(required(&mut values, BUCKET_DIR_FLAG)?),
        }),
        MB_RESTORE_DB_SUBCOMMAND => Ok(Command::ManagedBackupRestoreDb {
            database: PathBuf::from(required(&mut values, DATABASE_FLAG)?),
            bucket_dir: PathBuf::from(required(&mut values, BUCKET_DIR_FLAG)?),
            object: required(&mut values, OBJECT_FLAG)?,
            db_key: required(&mut values, DB_KEY_FLAG)?,
        }),
        MB_BACKUP_IMAGES_SUBCOMMAND => Ok(Command::ManagedBackupImages {
            share: PathBuf::from(required(&mut values, SHARE_FLAG)?),
            keys: PathBuf::from(required(&mut values, KEYS_FLAG)?),
            bucket_dir: PathBuf::from(required(&mut values, BUCKET_DIR_FLAG)?),
        }),
        MB_RESTORE_IMAGES_SUBCOMMAND => Ok(Command::ManagedBackupRestoreImages {
            practice_id: required(&mut values, PRACTICE_ID_FLAG)?,
            to: PathBuf::from(required(&mut values, TO_FLAG)?),
            bucket_dir: PathBuf::from(required(&mut values, BUCKET_DIR_FLAG)?),
            snapshot: values
                .remove(SNAPSHOT_FLAG)
                .unwrap_or_else(|| "latest".to_string()),
            image_password: required(&mut values, IMAGE_PASSWORD_FLAG)?,
        }),
        other => Err(AdminError::UnknownCommand(format!(
            "{MANAGED_BACKUP_COMMAND} {other}"
        ))),
    }
}
