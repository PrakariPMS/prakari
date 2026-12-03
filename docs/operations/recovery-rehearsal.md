# Exit-Package Restore & Recovery Rehearsal Runbook

This runbook documents the repeatable verification procedure for practice data exit completeness and operational recovery under concurrent office load, interrupted requests, restarts, and signed upgrades ([ADR 0017](../adr/0017-updates-and-workstation-install.md)).

## Repeatable Rehearsal Command

```sh
./scripts/rehearsal.sh
```

Or run the verification CLI directly against any exported directory:

```sh
prakari-admin export --db /path/to/prakari.sqlite --share /path/to/documents --to /path/to/exit-package
prakari-admin verify-export --from /path/to/exit-package
```

## Verified Proof Points & Pass/Fail Metrics

| Proof Point | Automated Check | Pass Metric |
| --- | --- | --- |
| Exit package completeness | `prakari-admin verify-export` + `exit_package_round_trip_restore_boots_server_with_zero_checksum_or_ar_variance` | `integrity=ok`, `fk_violations=0`, `checksum_mismatches=0`, `missing_files=0`, `association_mismatches=0` |
| Ledger & A/R reconciliation | `reconciliation.txt` vs restored live `prakari.sqlite` | `ar_variance_cents=0`, `debits_cents == credits_cents` |
| Restored server boot & clinical access | Fresh `prakari-server` store opened on restored `prakari.sqlite` + `documents/` | Live HTTP reads return exact radiograph bytes and patient ledger |
| Concurrent multi-seat office load | `concurrent_workload_interrupted_request_restart_and_upgrade_rehearsal` (Front Desk, Clinician, Billing, Manager seats simultaneously) | Zero SQLite lock failures, 200/201 across all seats |
| Interrupted HTTP request & retry | Duplicate POSTs with identical `idempotency_key` (clinical note & card payment) concurrently and after server restart | `0` duplicate clinical notes, `0` duplicate receipts |
| Signed upgrade & rollback safety ([ADR 0017](../adr/0017-updates-and-workstation-install.md)) | Atomic pre-migration backup (`*.pre-v<N>.tmp` -> rename), `current.json` (`format: 1`), SHA-256 verification | Pre-upgrade backup passes `PRAGMA integrity_check = ok` |

## Operator Recovery Steps

1. **Interrupted write during a LAN blip:** Keep the browser tab open (or reload the same workstation as the same user) and click **Retry save** on the preserved draft banner. Prakari reuses the original `idempotency_key`, guaranteeing zero duplicate records if the server had already committed the write.
2. **Server restart or power loss:** Start `prakari-server`; SQLite WAL recovers committed transactions automatically. Re-signing in resumes work with zero lost committed data.
3. **Failed upgrade before readiness ([ADR 0017](../adr/0017-updates-and-workstation-install.md)):** `prakari-supervisor` automatically restores `<db>.pre-v<N>` (moving `<db>`, `<db>-wal`, and `<db>-shm` aside together) and restarts `releases/<active>/prakari-api`.
4. **Full exit-package restoration on new hardware:** Copy `prakari.sqlite` and `documents/` from the verified exit package to the new server directory, run `prakari-admin verify-export --from <dir>`, and start `prakari-server --db <dir>/prakari.sqlite --share <dir>/documents`.
