# Runbook: Hosted Litestream Point-in-Time Restore (PITR)

This runbook covers point-in-time recovery of a hosted practice's SQLite database replicated to S3 by Litestream 0.5 ([ADR 0004](../adr/0004-backup-and-replication.md) decisions 8–10 and 13).

Each hosted practice has:

- Local SQLite file on the Linux host: `/var/lib/prakari/practices/<practice_id>.sqlite` (plus `-wal` and `-shm` companions while running).
- Continuous S3 WAL replica under our HIPAA BAA with SSE-KMS: `s3://<hosted-bucket>/practices/<practice_id>/db`.
- Per-practice image storage in S3 (untouched by DB restore): `s3://<hosted-bucket>/practices/<practice_id>/images/`.
- Built-in hourly snapshots (ADR 0004 decision 1, `--snapshot-dir`), which continue running independently alongside Litestream.

## Single-writer and no-sync boundaries (ADR 0004 decision 10)

Hosted replication operates under the strict architectural boundaries of [ADR 0004](../adr/0004-backup-and-replication.md) decision 10:

- **One writer per practice file.** Exactly one `prakari-server` process writes to `<practice_id>.sqlite` at a time (or one `prakari-admin` command while the server is stopped under `<practice_id>.sqlite.lock`). Never run a second server or write tool against the same practice database concurrently.
- **No cross-site or multi-site database sync.** Prakari does not synchronize SQLite files between buildings or between an office PC and a hosted machine.
- **No local read-only replica.** Local read-only SQLite replicas and Litestream's experimental VFS read replicas are not adopted.
- **Internet connectivity is required for hosted buildings.** A hosted building without internet cannot use the system; do not attempt to spin up a temporary offline copy and merge it back later. Always restore the single authoritative hosted SQLite file on the hosted Linux machine using the procedure below.

## Prerequisites

- Shell access to the hosted Linux machine running `prakari-server` and `litestream.service`.
- IAM role or credentials permitted to read `s3://<hosted-bucket>/practices/<practice_id>/db/*` and decrypt with the practice's KMS key (`kms-key-id`).
- `litestream` 0.5 binary and `prakari-admin` installed on the host.

## 1. Identify the target UTC instant

1. Confirm the `practice_id` (`[A-Za-z0-9_-]+`) and check current replication status before taking action:

   ```bash
   curl -fsS --cookie "<security-admin-session>" \
     https://<host>/api/hosted/replication-status
   ```

2. Inspect available LTX/WAL generations and snapshots in S3 to verify the target UTC instant (`YYYY-MM-DDTHH:MM:SSZ`) falls within the replicated window:

   ```bash
   litestream snapshots -config /etc/prakari/litestream.yml \
     /var/lib/prakari/practices/<practice_id>.sqlite
   ```

3. Record the exact target UTC timestamp `TARGET_UTC` (for example, `2026-11-26T18:45:00Z`) just before the undesired write or corruption.

## 2. Stop `prakari-server` and pause Litestream

A SQLite restore must run with zero active writers (ADR 0004 decision 2, ADR 0009 decision 1).

1. Stop the practice's `prakari-server` unit and `litestream.service` so neither writes to the database or uploads a partial/stale WAL while restoring:

   ```bash
   sudo systemctl stop prakari-server@<practice_id>.service
   sudo systemctl stop litestream.service
   ```

2. Confirm no process still holds `/var/lib/prakari/practices/<practice_id>.sqlite` or its lock file:

   ```bash
   sudo fuser /var/lib/prakari/practices/<practice_id>.sqlite \
     /var/lib/prakari/practices/<practice_id>.sqlite.lock || true
   ```

## 3. Restore to a staging file with `litestream restore -timestamp`

Never restore directly over the live database file. Restore into a sibling staging path first:

```bash
export PRACTICE_ID="<practice_id>"
export TARGET_UTC="2026-11-26T18:45:00Z"
export LIVE_DB="/var/lib/prakari/practices/${PRACTICE_ID}.sqlite"
export STAGED_DB="/var/lib/prakari/practices/${PRACTICE_ID}.sqlite.pitr"

sudo -u prakari rm -f "${STAGED_DB}" "${STAGED_DB}-wal" "${STAGED_DB}-shm"
sudo -u prakari litestream restore \
  -config /etc/prakari/litestream.yml \
  -timestamp "${TARGET_UTC}" \
  -o "${STAGED_DB}" \
  "${LIVE_DB}"
```

## 4. Validate the restored file with `prakari-admin hosted check-pitr`

Before touching the live database, verify both SQLite structural integrity (`PRAGMA integrity_check`) and Prakari's balanced-journal invariant (`unbalanced_entries` empty):

```bash
sudo -u prakari prakari-admin hosted check-pitr --db "${STAGED_DB}"
```

Expected output (exit code `0`):

```text
ok: /var/lib/prakari/practices/<practice_id>.sqlite.pitr passed integrity_check and balanced-journal check
```

If `check-pitr` exits non-zero, **stop**. Do not replace the live database. Inspect the reported integrity or unbalanced-journal error, try an earlier `-timestamp`, or fall back to the latest checked built-in snapshot in `--snapshot-dir`.

## 5. Install the verified database atomically

Use `prakari-admin restore` so `<practice_id>.sqlite` and its `-wal`/`-shm` companions are set aside as `<practice_id>.sqlite.replaced-<UTC>` and the verified staging copy is installed safely under `<practice_id>.sqlite.lock`:

```bash
sudo -u prakari prakari-admin restore \
  --db "${LIVE_DB}" \
  --from "${STAGED_DB}"
sudo -u prakari rm -f "${STAGED_DB}"
```

If the host clock is ever more than two minutes behind the newest stored command in the restored file, fix NTP first (or run `prakari-admin accept-clock --db "${LIVE_DB}"` if authorized).

## 6. Regenerate Litestream config and confirm built-in snapshots remain enabled

1. Re-sync `/etc/prakari/litestream.yml` so all practice files in `/var/lib/prakari/practices` are covered with SSE-KMS and isolated `practices/<practice_id>/db` paths:

   ```bash
   sudo -u prakari prakari-admin hosted litestream-config \
     --data-dir /var/lib/prakari/practices \
     --bucket "<hosted-bucket>" \
     --region "<aws-region>" \
     --kms-key "<kms-key-arn>" \
     --out /etc/prakari/litestream.yml
   ```

2. Confirm the `prakari-server@<practice_id>.service` unit still passes `--snapshot-dir` (or uses the default `snapshots` folder beside the database) so built-in snapshots (ADR 0004 decision 1) keep running independently of Litestream:

   ```bash
   systemctl cat prakari-server@<practice_id>.service
   ```

## 7. Restart `prakari-server` and `litestream.service` and verify health

1. Start `litestream.service` and `prakari-server@<practice_id>.service`:

   ```bash
   sudo systemctl start litestream.service
   sudo systemctl start prakari-server@<practice_id>.service
   ```

2. Confirm Litestream is replicating the restored generation without errors and `GET /api/hosted/replication-status` reports `"overall_status": "healthy"` with `"alerts": []` (lag <= 30s, zero sync errors).
3. Confirm a fresh built-in snapshot appears in the practice's snapshot directory and passes its check in `journalctl -u prakari-server@<practice_id>.service`.
4. Retain the `.replaced-<UTC>` files until post-incident review is complete, then archive or shred per retention policy.
