use std::path::PathBuf;
use std::sync::Arc;

use chrono::{DateTime, FixedOffset};
use prakari::backup::{Scheduler, SnapshotAction, SnapshotAttempt};
use prakari::db::Clock;
use tokio::task::{self, JoinHandle};
use tokio::time;

use crate::managed_backup::bucket::WriteOnlyBucket;
use crate::managed_backup::images::backup_images_offsite;
use crate::managed_backup::keys::ManagedBackupKeys;
use crate::managed_backup::snapshot::encrypt_and_upload_checked_snapshot;

#[derive(Clone)]
pub struct ManagedBackupWorker {
    pub keys: ManagedBackupKeys,
    pub bucket: Arc<dyn WriteOnlyBucket>,
    pub share_dir: Option<PathBuf>,
    pub rustic_meta_dir: Option<PathBuf>,
}

pub fn spawn(scheduler: Scheduler, clock: Clock) -> JoinHandle<()> {
    spawn_with_managed_backup(scheduler, clock, None)
}

pub fn spawn_with_managed_backup(
    mut scheduler: Scheduler,
    clock: Clock,
    managed: Option<ManagedBackupWorker>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            time::sleep(scheduler.wait(clock.now())).await;
            let worker = managed.clone();
            let now = clock.now();
            let ticked = task::spawn_blocking(move || {
                let outcome = scheduler.tick(now);
                let extra = worker
                    .as_ref()
                    .map(|config| run_managed_backup_after_snapshot(outcome.as_ref(), config, now))
                    .unwrap_or_default();
                (scheduler, outcome, extra)
            })
            .await;
            match ticked {
                Ok((returned, outcome, extra)) => {
                    scheduler = returned;
                    report(outcome, &extra);
                }
                Err(failure) => {
                    eprintln!("snapshots stopped: {failure}");
                    return;
                }
            }
        }
    })
}

pub fn run_managed_backup_after_snapshot(
    outcome: Option<&SnapshotAttempt>,
    worker: &ManagedBackupWorker,
    now: DateTime<FixedOffset>,
) -> Vec<String> {
    let Some(attempt) = outcome else {
        return Vec::new();
    };
    let mut lines = Vec::new();
    if let Ok(SnapshotAction::Written(copy_path)) = &attempt.copy {
        match encrypt_and_upload_checked_snapshot(
            copy_path,
            worker.bucket.as_ref(),
            &worker.keys,
            now,
        ) {
            Ok(receipt) => lines.push(format!(
                "managed-backup db uploaded: {} ({} bytes)",
                receipt.object_key, receipt.encrypted_bytes
            )),
            Err(failure) => lines.push(format!("managed-backup db upload FAILED: {failure}")),
        }
    }
    if let (Some(share_dir), Some(meta_dir)) = (&worker.share_dir, &worker.rustic_meta_dir) {
        match backup_images_offsite(share_dir, worker.bucket.clone(), meta_dir, &worker.keys) {
            Ok(receipt) => lines.push(format!(
                "managed-backup images uploaded: {} (new={}, changed={}, unmodified={})",
                receipt.snapshot_key,
                receipt.files_new,
                receipt.files_changed,
                receipt.files_unmodified
            )),
            Err(failure) => lines.push(format!("managed-backup images upload FAILED: {failure}")),
        }
    }
    lines
}

fn report(outcome: Option<SnapshotAttempt>, extra_lines: &[String]) {
    for line in outcome.iter().flat_map(SnapshotAttempt::log_lines) {
        eprintln!("{line}");
    }
    for line in extra_lines {
        eprintln!("{line}");
    }
}
