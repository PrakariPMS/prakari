# Backups and the self-managed offsite checklist

This page covers [ADR 0004](adr/0004-backup-and-replication.md) decisions 1 to 7 and 9: the snapshots every install makes, `prakari-admin backup` and `restore`, the checklist a self-managed practice follows to keep its own offsite copies, and the managed-backup tier (`prakari-admin managed-backup`).

## Built-in snapshots

`prakari-server --db <file>` copies the database on a schedule, in the background. It never copies on a request. Before taking a scheduled copy, it checks SQLite's `PRAGMA data_version` from a read-only connection: if nothing has changed since the last successful snapshot (and at least one good snapshot exists in the snapshot folder), the tick is skipped and logged as `snapshot skipped: database unchanged since last snapshot`.

When a snapshot is due and changes occurred (or no good snapshot exists yet), the server copies the database with the SQLite online backup API, the same copy it makes before a migration (ADR 0003). The copy is one rollback-journal file, with no `-wal` or `-shm` beside it. After writing the copy, the server opens it read-only and checks it: `PRAGMA integrity_check` must report `ok`, and the balanced-journal check must find no unbalanced entry. Only a copy that passes both checks is a good copy; the checked file is then Zstandard-compressed (`zstd`, level 3) into `<name>.sqlite.zst`.

| Flag | Default | Meaning |
|---|---|---|
| `--snapshot-dir <folder>` | `snapshots`, beside the database file | Where copies go. A local disk or a network path. Created if missing. |
| `--snapshot-minutes <n>` | `60` | Minutes between checks. The first snapshot is taken when the server starts. |
| `--snapshot-keep <n>` | `12` | How many most recent good copies to keep. |
| `--snapshot-keep-daily <n>` | `7` | How many active UTC days to keep the latest snapshot for (`0` disables). |
| `--snapshot-keep-weekly <n>` | `4` | How many active ISO weeks to keep the latest snapshot for (`0` disables). |

Why these defaults:

- Hourly checks keep at most one hour of work at risk during active hours, while skipping idle nights and weekends so quiet hours do not burn disk space or retention slots. For managed-backup practices this interval is also the offsite loss window (decision 4).
- Tiered retention (`12` recent + `7` active days + `4` active weeks) keeps ~12–21 compressed snapshots instead of 72 flat copies while expanding recovery history from 3 days to up to 4 active weeks.
- Zstandard compression shrinks typical SQLite copies by 3×–6× while preserving standard offline inspectability (`zstd -d` or `prakari-admin restore`).
- The default folder is beside the database so that every install has snapshots with no setup. A folder on the same disk does not survive a disk failure. Point `--snapshot-dir` at another disk or a network path, or sync the folder offsite (see the checklist).

Snapshot flags require a persistent office database. Both demo modes seed a temporary database at startup.

### File names

A good scheduled copy is `<database stem>-<UTC time>.sqlite.zst`, for example `office-20261106T150000Z.sqlite.zst` for `office.sqlite` (older uncompressed `<database stem>-<UTC time>.sqlite` files in the folder are also recognized by retention). The time is UTC, so names sort by time and do not repeat when daylight saving time ends.

While a copy is being written or compressed, temporary `.partial` files (`<name>.sqlite.partial` and `<name>.sqlite.zst.partial`) are used. A copy that fails its check is left uncompressed as `<name>.sqlite.failed` for direct inspection. Neither `.partial` nor `.failed` ends in `.sqlite` or `.sqlite.zst`, so neither is ever mistaken for a good copy.

### Failed copies

A failed copy is reported in the server log as `snapshot FAILED:` with the reason (the integrity problems, or the unbalanced entry ids). It is kept uncompressed as `.failed` for inspection and never counts as a good copy or advances the unchanged-skip marker, so the next tick retries.

### Retention

After every attempt the server keeps the union of three tiers and deletes older good copies beyond them, oldest first:
1. **Recent tier:** the newest `--snapshot-keep` good copies (at least 1).
2. **Daily tier:** the latest good copy from each of the newest `--snapshot-keep-daily` active UTC dates (`0` disables).
3. **Weekly tier:** the latest good copy from each of the newest `--snapshot-keep-weekly` active ISO weeks (`0` disables).

It counts only good copies, so failed copies never push a good copy out. The copy written in that attempt counts toward the recent keep count and is never deleted, even when its name sorts first because the computer's clock was set back. The keep count is at least 1, so the copy just written always survives. While the clock is behind, copies named with the later time are kept ahead of copies made since, until the clock passes them.

If a delete fails, the server logs `snapshot retention FAILED:` with the reason, on its own line after the line for the copy. The copy is still reported as written and checked; a retention failure never marks a good copy failed.

Failed copies are capped separately at `--snapshot-keep`: the oldest `.failed` copies beyond `--snapshot-keep` are deleted, except a failed copy written in that attempt, which is always kept. A database that keeps failing its check therefore cannot fill the disk. `.partial` files are left alone; one remains only if the server stopped in the middle of a copy, and it can be deleted.

A copy that `prakari-admin backup` writes into the snapshot folder follows the same naming, so it counts toward retention like any other good copy.

## `prakari-admin backup`

```
prakari-admin backup --db <file> --to <folder or file>
```

Makes a copy now, checked the same way. If `--to` is an existing folder, the copy gets the uncompressed `<stem>-<UTC>.sqlite` name inside it. Otherwise `--to` is the copy's file name; ending the filename in `.zst` writes a Zstandard-compressed copy, while other filenames write plain SQLite. It never overwrites an existing file.

It exits 0 when the copy passes its check. It exits non-zero when the copy fails its check (the copy is kept as `<file>.failed`) or cannot be made.

It runs while the server is running; the online backup API copies a consistent state without stopping the office. It opens the live file read-only, so it never writes to the database, never checkpoints it, and never competes with the server for the write lock. With the server stopped, a read-only connection to a database in write-ahead-log mode needs its `-wal` and `-shm` files to exist, or a folder where SQLite can create them; the folder the database lives in is normally writable, and the copy fails with SQLite's "unable to open database file" error if it is not. It also runs on a database at another schema version, unlike the other `prakari-admin` commands: a copy changes nothing in the database, and a copy is what you want before you sort out a version mismatch.

## `prakari-admin export`

```
prakari-admin export --db <file> --to <new or empty folder> [--share <document folder>]
```

Writes the practice's complete data in a form that opens without Prakari. It is a copy to hand over, not a backup: keep using `backup` and the snapshots for recovery. The folder gets:

| File | What it holds |
|---|---|
| `prakari.sqlite` | A checked copy of the database, made with the same online backup as `backup`: one rollback-journal file that any SQLite tool opens (`sqlite3 prakari.sqlite`). It holds every record: patients, coverage, appointments, plans, procedures, notes, perio charts, the whole ledger, claims, and the registered documents' associations. |
| `dictionary.md` | Every table and column with type, nullability, primary and unique keys and the table it references, followed by the table's own `CREATE TABLE`, which carries the allowed values. It is read from the copy's schema when the export runs, so it cannot drift from the file. |
| `documents.tsv` | One row per registered document, tab separated: id, patient, chart, kind, status, file name, path, bytes, sha256, the checksum recorded at registration, `file` (`present`, `missing` or `checksum_differs`), teeth, procedure, date acquired, media type. |
| `documents/` | The document files, copied from `--share` under the same relative paths. |
| `reconciliation.txt` | Row counts of every table, the patient, document and ledger-line counts, total debits and credits, the accounts receivable total (receivable-account debits minus credits, in cents) and the accounts receivable total of the A/R report (see below), each as the source database figure beside the copy's figure, then the A/R tie and its exceptions, with `PASS` or `FAIL` first. It is the last file written. |

It refuses a folder that already holds anything, and creates the folder if it does not exist. After writing everything it can, it exits non-zero when a document file is missing, cannot be copied, has a path that is absolute or contains `..` (reported as an unsafe path and never read), or no longer matches its registered checksum. Each is named on standard error and in `reconciliation.txt`, and each still gets its manifest row. It also exits non-zero when any figure in the reconciliation differs between the source and the copy. Without `--share`, every document is reported missing. Like `backup` it opens the live file read-only, so it never changes it, whatever its journal mode, and never takes the server lock, so it runs while the server runs; figures taken while the practice is writing can differ from the copy by that work, so export when the office is quiet. Export writes no audit event and takes no permission, as `backup` writes none, and it is not on the exports worklist of the reports design. It is an on-box file operation, outside the audit trail, which covers what a signed-in user does through the server ([ADR 0004](adr/0004-backup-and-replication.md) decision 12). Three reasons: an audit row would record only the polite path, since `prakari-admin backup --to <folder>` makes the same copy and a file copy makes it with no row; an admin command has no signed-in user, so the actor would be invented; and writing the row would make export a writer of the database it reads. A full export a signed-in user can reach later must be a command gated by `phi.export` that writes an audit row.

**The accounts receivable tie.** The figure "accounts receivable (cents)" is the raw sum of the receivable accounts' lines. The figure "accounts receivable, A/R report (cents)" is the total of the system's own accounts receivable by responsible person report (`reports::accounts_receivable_by_responsible`), run for the whole practice as of the practice's local date at the moment of the export, once on the source and once on the copy. The report leaves out receivable lines that are not on an office chart with a responsible person, or are dated after the export day, so the two figures can differ. `reconciliation.txt` ties them: the copy's raw sum less the report total on the source must equal the sum of the lines the report leaves out. Each such line is listed under the first reason that matches, in this order, with its line count and cents under "Exceptions": not on an office chart (an imported chart, or none), no responsible person, dated after the export day. A line that matches none of the three reasons is counted under a fourth row, "matching no reason", and in the exceptions total; that row always comes with a `PROBLEM` naming the line and a non-zero exit. With no such line the block says `none`. Listed exceptions keep `PASS` and exit 0. A line the report leaves out that matches no reason, a report line of the source that is missing from the copy, or a tie that does not hold, is named in a `PROBLEM` line (a line by its id) and on standard error, and the command exits non-zero. Table counts are compared with the same query on both sides, and a difference stays a `FAIL`.

**A folder is a complete export only when `reconciliation.txt` is in it and its first line is `PASS`.** The command never deletes what it wrote, so an export that stopped part way leaves its files in the folder, and `reconciliation.txt` is written last. A folder without it, or whose first line is `FAIL`, is not a complete export. A rerun needs a new or empty folder, because the command refuses one that holds anything. The database it read is never changed, by a finished or a stopped export.

## `prakari-admin accept-clock`

After a restore or a move to another PC, startup refuses when the computer's clock is more than two minutes behind the newest stored command. Fix the clock, or run `prakari-admin accept-clock --db <file>` to record acceptance as the Owner with `security.admin`. It reads no password. The acceptance command and audit row preserve the behind instant and name the newest command. Newer stored work expires that acceptance. A clock within tolerance yields "nothing to accept" and writes no rows.

## `prakari-admin restore`

```
prakari-admin restore --db <file> --from <copy>
```

**Stop everything before you restore.** Stop the server, and make sure no other Prakari command, such as `prakari-admin import`, is running. Restore checks only the server lock (step 1). `prakari-admin` write commands hold that lock while they run, so restore refuses during one, but a command that does not take the lock cannot be detected. On Windows, a file another program has open makes restore fail safely. On macOS and Linux, a command still running could write into the replaced file.

1. **It refuses while the server is running.** The server holds an operating-system lock on `<file>.lock` for as long as it has the database open, and restore takes the same lock. The operating system drops the lock when the process ends, even after a crash, so a stale lock file never blocks a restore. The empty `.lock` file stays on disk; leave it. The same lock stops a second server from opening the database.
2. **It checks the copy before it replaces anything.** If `--from` is Zstandard-compressed (`.sqlite.zst`), it decompresses it into a temporary file first, then copies to `<file>.restoring` with the online backup API and runs the integrity and balanced-journal checks on that file. If decompression or either check fails, it deletes the temporary files and changes nothing.
3. **It keeps the replaced file.** The current database is renamed `<file>.replaced-<UTC time>`. Any `-wal` and `-shm` beside it are renamed the same way (`<file>.replaced-<UTC time>-wal`), each on its own, even when `<file>` itself is missing (for example, after a crashed database was moved away by hand). So changes left in a write-ahead log stay with the replaced file and are never applied to the restored one. The renames are all or nothing: if one fails, restore renames back the files it already moved and stops with an error, leaving the database, `-wal` and `-shm` where they were. If a file cannot be renamed back, the error names it. When `<file>` was missing and a `-wal` or `-shm` was set aside, the message names those files. When nothing was set aside, restore reports that there was no file to replace.
4. It renames `<file>.restoring` to `<file>`. Start the server again. If the copy is from an older release, the server migrates it at startup as usual.

If that rename fails, the live database and its `-wal` and `-shm` stay set aside under `<file>.replaced-<UTC time>` names, and the staged copy stays as `<file>.restoring`. **Stop everything before you finish by hand.** Stop the server, and make sure no other Prakari command, such as `prakari-admin`, is running. Then either rename `<file>.restoring` to `<file>`, or move the `<file>.replaced-<UTC time>` files back to `<file>`, `<file>-wal`, and `<file>-shm`.

`--from` itself is not moved or deleted.

## Self-managed offsite checklist (decision 3)

A self-managed practice runs the free edition and keeps its own offsite copies. We publish this checklist; we do not check that a practice follows it.

- [ ] **Snapshots go to a folder you can copy offsite.** Set `--snapshot-dir` to a folder that a sync service (such as Dropbox, OneDrive, or Google Drive) uploads, or that your own backup system copies. Snapshot files are closed, checked, single files, so syncing them is safe.
- [ ] **The live database is never in a synced folder.** The database file named by `--db`, and its `-wal`, `-shm`, `.lock`, and `.replaced-*` files beside it, must not be inside any folder a sync service or cloud drive watches. Syncing a database while the server writes it can corrupt it. If the snapshot folder sits beside the database (the default), sync only the `snapshots` folder, never its parent.
- [ ] **The sync service has a business associate agreement.** Snapshots contain patient records. Use a plan whose provider signs a HIPAA business associate agreement (BAA) with the practice.
- [ ] **Images live in a cloud drive with a signed BAA.** The image folder (the practice document share, ADR 0002) lives in a cloud drive on a plan that has:
  - [ ] a signed HIPAA business associate agreement,
  - [ ] version history for each file,
  - [ ] whole-folder rollback to a point in time (so ransomware or a mass deletion can be undone),
  - [ ] files kept on the server's local disk, not online-only. Capture software and the server read the files from disk; an online-only placeholder is not a file.
- [ ] **Check that copies arrive.** Now and then, look in the offsite copy for a snapshot from the last day, and watch the server log for `snapshot FAILED` and `snapshot retention FAILED`.
- [ ] **Practise a restore.** Once, on a spare computer: download a snapshot, run `prakari-admin restore --db <test file> --from <snapshot>`, start `prakari-server --db <test file>`, and sign in.

## Managed-backup tier (ADR 0004 decisions 4–7, 9)

For practices on the paid managed-backup tier, Prakari encrypts database snapshots and image shares inside the office before any byte leaves the building, uploads them using write-only bucket credentials, and generates a one-page recovery PDF that the practice prints and stores offline.

### Commands (`prakari-admin managed-backup` and `prakari-server`)

```
prakari-admin managed-backup init-keys --keys-dir <dir> --practice-id <id> --practice-name <name> [--pdf <file>] [--rotate]
prakari-admin managed-backup backup-db --db <file> --keys <file> --bucket-dir <dir>
prakari-admin managed-backup restore-db --db <file> --bucket-dir <dir> --object <key> --db-key <age-secret-key>
prakari-admin managed-backup backup-images --share <dir> --keys <file> --bucket-dir <dir>
prakari-admin managed-backup restore-images --practice-id <id> --to <dir> --bucket-dir <dir> --image-password <password> [--snapshot <id|latest>]
```

Background uploads in `prakari-server`:

```
prakari-server --db <file> [--share <dir>] --managed-backup-keys <keys.json> --managed-backup-bucket-dir <bucket-dir>
```

When `--managed-backup-keys` and `--managed-backup-bucket-dir` are passed to `prakari-server`, each successful built-in snapshot tick automatically encrypts the checked copy with `age` and uploads it in the background through write-only credentials (`api/src/snapshots.rs`); failed snapshots are never uploaded, and upload errors are logged without stopping the server. When `--share` is also configured, the background worker runs an incremental `rustic_core` image backup after each tick.

- **`init-keys`** generates a fresh `age` X25519 identity (`AGE-SECRET-KEY-1...` + `age1...` recipient), a fresh 256-bit `rustic`/`restic` `image_repo_password`, and their SHA-256 `fingerprint` (`sha256:...`), writes `keys.json` (mode `0600` inside a `0700` directory on Unix), and renders a single-page `%PDF-1.4` recovery sheet (`recovery-sheet.pdf` by default) containing the practice name, practice ID, UTC timestamp, fingerprint, both keys in plain text, two scannable vector QR codes, and plain-language restore instructions. Pass `--rotate` to replace keys and regenerate the recovery sheet; without `--rotate`, existing keys are never overwritten.
- **`backup-db`** runs `prakari::backup` (SQLite online backup API, read-only open leaving rollback-mode source files byte-for-byte identical, `PRAGMA integrity_check`, and balanced-journal check) into a private temporary file, encrypts the checked database in standard `age-encryption.org/v1` format (`age = "=0.12.1"`), deletes the temporary plaintext file, and uploads via write-only put-if-absent to `practices/<practice_id>/db/<UTC>-<ulid>.sqlite.age`. A database that fails its integrity or balanced-journal check uploads nothing.
- **`backup-images`** pre-validates `--share` (refusing symlinks that escape the share root or form cycles) and runs pinned `rustic_core = "=0.14.0"` in-process over `RusticWriteOnlyBackend` + `WriteOnlyBucket`, storing standard restic v2 encrypted deduplicated packs and snapshots (`config`, `keys/`, `data/<2-hex>/<64-hex>`, `index/`, `snapshots/`) under `practices/<practice_id>/images/`. Metadata (`config`/`keys`/`index`/`snapshots`) is mirrored locally beside `keys.json` (`rustic-meta/`) so incremental backups never require read, list, or delete access on the offsite bucket.
- **`restore-db`** downloads the `.sqlite.age` snapshot using operator credentials, decrypts it with `age::Decryptor` using **only** the printed `AGE-SECRET-KEY-1...` identity, and restores it through `prakari::backup::restore` (requiring `prakari-server` to be stopped via `ServerLock`, running `PRAGMA integrity_check` and the balanced-journal check, and keeping any existing database and `-wal`/`-shm` companions as `<db>.replaced-<UTC>`). Emergency restore with stock `age`/`rage` CLI: save `AGE-SECRET-KEY-1...` to `key.txt`, run `age -d -i key.txt <snapshot.sqlite.age> > restored.sqlite` (or `rage -d -i key.txt ...`), then `prakari-admin restore --db <office.sqlite> --from restored.sqlite`.
- **`restore-images`** opens the restic v2 repository directly from operator bucket credentials using **only** `--image-password` from the printed recovery sheet (no local `rustic-meta/` required), refuses non-empty destinations, and restores the full image directory tree. Emergency restore with stock `restic` CLI: `RESTIC_PASSWORD=<image-repo-password> restic -r <bucket>/practices/<practice_id>/images restore latest --target <share-dir>`.

### Write-only S3 IAM policy for office servers (decision 6)

Office servers upload over S3-compatible HTTP (`S3CompatibleBucket::office_write_only`) with AWS Signature Version 4 and `If-None-Match: *` so existing objects cannot be overwritten. Scope each office server's IAM credential strictly to `s3:PutObject` under its own practice prefix—never grant `s3:DeleteObject`, `s3:DeleteObjectVersion`, `s3:GetObject`, or `s3:ListBucket` to an office PC:

```json
{
  "Version": "2012-10-17",
  "Statement": [
    {
      "Sid": "PrakariOfficeWriteOnlyBackup",
      "Effect": "Allow",
      "Action": ["s3:PutObject"],
      "Resource": "arn:aws:s3:::prakari-managed-backups/practices/<practice_id>/*",
      "Condition": {
        "StringEquals": {
          "s3:If-None-Match": "*"
        }
      }
    }
  ]
}
```

Enable S3 Object Lock (or Bucket Versioning with operator-only lifecycle pruning) so Prakari-side verification, restore, and retention pruning run exclusively under separate `OperatorBucket` credentials.

### Windows pre-ship verification runbook

Before enabling managed backups for Windows office servers, verify on a Windows Server / Windows 11 host:

1. Run `prakari-admin managed-backup init-keys` and restrict NTFS ACLs on `<keys-dir>`, `keys.json`, and `recovery-sheet.pdf` to the service account and local Administrators (`icacls <keys-dir> /inheritance:r /grant:r "*S-1-5-18:(OI)(CI)F" "Administrators:(OI)(CI)F"`).
2. Open `recovery-sheet.pdf` in Adobe Acrobat / Edge Print Preview and confirm it prints as a single US Letter page and both QR codes scan back to the exact `db_snapshot_key` and `image_repo_password`.
3. Run `backup-db` and `backup-images` against a live database (with `prakari-server` running) and a document share containing subdirectories and spaces in filenames; confirm zero plaintext strings appear in the bucket.
4. Confirm `restore-db` refuses while `prakari-server` is running, succeeds after stopping `prakari-server`, keeps `<db>.replaced-<UTC>`, and passes `PRAGMA integrity_check`.
5. Confirm `restore-images` restores all files byte-for-byte into a fresh directory.
