# ADR 0007: Replica PCs, server takeover, and image formats

- Status: Proposed
- Date: 2026-11-08
- Decider: project owner
- Amends: [ADR 0002](0002-office-deployment.md), decisions 2 and 4 and the consequence "Rebooting the server PC stops the whole office"; [ADR 0004](0004-backup-and-replication.md), decisions 1 and 10
- Amended by: [ADR 0010](0010-one-practice-per-file.md) (decisions 8 and 11 carry the practice id, so two practices' installs can share a network)
- Amended by: [ADR 0011](0011-lan-tls.md) (decision 8: `prakari.local` becomes the offline fallback address, not the seat address)

## Context

ADR 0002 puts the only Rust process and the SQLite file on one ordinary office PC. Every other computer is a browser seat that keeps no copy. If the server PC fails, the office stops until that PC is repaired or a backup is restored somewhere else.

An ordinary office PC can become the server. Prakari has no special hardware. What a replacement lacks is a current copy of the database and a copy of the images.

ADR 0004 already makes checked snapshots of the database on a schedule, to a local disk or a network path. The loss window is one snapshot interval. ADR 0004 decision 10 does not adopt a local read-only replica.

Images live in the practice document share. Capture software writes the share directly (ADR 0002 decision 6). A full share can be hundreds of gigabytes. Slice 9 records a SHA-256 checksum for each registered image (`src/documents.rs`).

SQLite must not be opened over a network file system (ADR 0001, Context). The live database file stays on the server's local disk.

Competing cloud products say on-premise systems need costly servers and stop when the server fails. Practices also ask whether images must be converted when they switch systems.

## Decision

### Replicas

1. **Any office PC can opt in as a replica.** Setup offers it on each PC. A replica runs the Prakari binary in replica mode and starts at boot. It never opens the live database and serves nothing to browser seats. Seats that do not opt in stay plain browser seats, as in ADR 0002.
2. **The server copies to every replica.** It sends each snapshot that passed its ADR 0004 check, and every file under the document share. The server pushes. A replica reports what it holds, and the server sends what is missing.
3. **Files are identified by SHA-256.** A replica computes the checksum of each received file and keeps it only if the checksum matches the server's. Files already registered use the slice 9 checksum. Other files in the share get their checksum when they are first copied. A copy that is sent twice is stored once.
4. **Replicas do not delete on the server's word.** A file that disappears from the server is kept on each replica for a retention period, which is a setting. A ransomware attack or a mistaken delete on the server does not empty the replicas. Snapshot retention follows ADR 0004.
5. **Replica copies sit on an encrypted disk.** A PC can be a replica only if the volume that holds the copies is encrypted: BitLocker on Windows, FileVault on macOS, LUKS on Linux. Setup checks this and refuses otherwise. The copy folder is readable only by the account the replica runs as. Copies are plain files, so a replica can take over without a restore step.
6. **Setup checks disk space.** It shows the space the current share and snapshots need, and refuses a replica that does not have that space plus a margin. The [PK-219 growth measurement](../design/audit-growth.md) led to deduping list read audits once per user, patient and UTC day, which projects about 3.9–4.7 GB after six years; there is no separate audit store, no cadence change and no audit loss.
7. **The snapshot interval defaults to 5 minutes** when at least one replica or shared storage (decision 13) exists. The interval is still the ADR 0004 setting.

### Finding the server and taking over

8. **The active server announces `prakari.local`** with mDNS (DNS-SD) on the office network. Browser seats use that name. Replicas find the server the same way. Windows 10 and later resolve `.local` names.
9. **Takeover is manual.** A person runs `prakari-admin promote` on a replica, or uses the same action in the tray. The replica restores the newest checked snapshot it holds, starts as the server, and announces `prakari.local`. The image copy becomes the image folder it serves.
10. **No automatic takeover.** On a small network, an unplugged cable looks the same as a dead server. Two PCs that each promote themselves would both accept writes.
11. **A takeover counter prevents two servers.** The database holds a server epoch. Promotion increases it by one, and the server includes it in its announcement. Before a server accepts writes, it checks the network for a higher epoch. A server that sees a higher epoch refuses to start and tells the user why. The old server's database file is kept on its disk and is never merged.
12. **Work after the last copied snapshot is lost on takeover.** The new server starts from that snapshot. The old disk keeps the newer work, but no merge tool exists.

### Shared storage (setup option)

13. **Setup offers shared storage.** The practice can put the document share and the snapshot destination on a network storage device (NAS) or another share the practice already runs. The server reads and writes images there, and writes snapshots there.
14. **The live database never goes on shared storage.** Only checked snapshots go there.
15. **With shared storage, any PC with Prakari installed can take over.** `prakari-admin promote` on that PC restores the newest snapshot from shared storage and serves images from the same share. The epoch rule in decision 11 still applies.
16. **Shared storage and replicas can be combined.** Replicas then copy from the server as in decision 2. A failed NAS is then not the end of the images.
17. **Setup warns when neither exists.** With no replica and no shared storage, setup warns that a failed server PC means a restore from backup. It does not refuse, because a one-PC office is a valid install (ADR 0002).

### Image formats

18. **Originals are kept as received.** Prakari never re-encodes or converts a file it receives, from capture software, an import, or an upload. The checksum proves the bytes are unchanged.
19. **The server reads standard image and document formats found on practice shares.** That includes JPEG, PNG, GIF, WebP, DICOM, PDF, TIFF (including 16-bit), BMP, and common office/text attachments. Proprietary formats kept inside a third-party imaging vendor's closed store require export into standard files during migration and are outside this ADR.
20. **Browsers get a display copy.** Browsers cannot show TIFF or DICOM. The server makes a lossless display copy on request and caches it. Display copies are not replicated, because the server can make them again.
21. **Images that Prakari encodes itself are PNG.** Radiographs are 16-bit grayscale PNG, which keeps the sensor's bit depth. This covers scans and screenshots. Prakari does not acquire images from sensors, and capture software writes its own format. Acquiring images is a device function in every FDA clearance read ([fda-radiograph-display.md](../reference/fda-radiograph-display.md)).
22. **Radiographs are shown for reference only.** Showing images, converting their format, and attaching them to claims are excluded from the FDA device definition (FD&C Act section 520(o)(1)(D) and (A)). Prakari stays inside that exclusion:
    - No window/level, zoom/pan, measurement or annotation tools on radiographs. FDA names these as functions of a Class I device (21 CFR 892.2020).
    - No enhancement, processing or AI on image pixels. These are Class II (21 CFR 892.2050 and 892.2070).
    - The word "diagnostic" does not appear in the UI, docs or marketing about images. Intended use follows from wording (21 CFR 801.4).
    - Every radiograph view shows the notice "Reference only. Not for diagnostic use."
    - Adding any of these tools needs a regulatory decision first, recorded in its own ADR.

    A radiograph is a document with `kind = 'radiograph'`. The rules in this decision (no tools, the "Reference only. Not for diagnostic use." notice) apply to exactly those documents.

    Slice 9 keeps a diagnostic viewer and sensor control out of scope.

## Alternatives considered

- **One standby PC only.** It is this design with one replica. Limiting it to one was rejected, so that any opted-in PC can take over.
- **Automatic takeover.** A network split makes two servers. Rejected (decision 10).
- **Litestream or our own write-ahead-log shipping to replicas.** Litestream does not support Windows, and ADR 0004 rejects writing our own. Rejected. Short snapshot intervals give a small loss window instead.
- **Syncthing or a similar sync program between PCs.** A separate program to install and update. It copies deletions and does not check against our checksums. Rejected.
- **Encrypted rustic repositories on replicas.** Takeover would wait for a full restore of the images. Rejected in favor of disk encryption (decision 5). rustic stays the offsite route in ADR 0004.
- **Replicas held in the browser.** Browser storage can be cleared and has quotas far below an image share. Rejected.
- **The live database on a NAS.** SQLite over a network file system can corrupt the file. Rejected (decision 14).

## Consequences

- A promoted PC starts through the same startup path as any server, and that path refuses a clock more than two minutes behind the newest stored `command.received_at` (data model, Storage). A replica whose clock lags the failed server's is told so, and either fixes its clock or runs `prakari-admin accept-clock`. The epoch check of decision 11 belongs beside it.

- A failed server PC no longer stops the office until repair. A person can promote a replica, or any PC when shared storage is set up.
- Takeover loses up to one snapshot interval of work, 5 minutes by default.
- Replica PCs run a Prakari service. Each one is a machine that must get updates.
- More copies of patient data exist in the building. Each sits on an encrypted disk, and a stolen replica PC with its disk encrypted does not expose the copies.
- The first copy to a new replica moves the whole image share across the office network.
- A replica needs disk space for the whole share.
- With shared storage, the NAS is an added device, which ADR 0002 tried to avoid. That is why it is an option and not the default.
- ADR 0002 decision 2 changes: a replica PC runs a service and keeps copies. It still does not open the live database.
- ADR 0002 decision 4 changes: replicas hold copies of the document share. A copy is never a capture destination while the server it copies is running.
- ADR 0004 decision 1 changes: the snapshot destinations include replicas and shared storage.
- ADR 0004 decision 10 still holds for live reads: one writer, and no replica serves reads. Replicas hold copies for takeover only.
- Radiograph views have no image tools; diagnostic imaging tools remain the responsibility of FDA-cleared imaging software.
- Images are read in place only where they live in the document share. Offices whose radiographs live in an imaging program's proprietary store see none of them until that store is exported into standard files (see Open).

## Open

- Capture PCs point at the document share by a UNC path (ADR 0002 decision 6). It is untested whether Windows resolves `\\prakari.local\share` reliably over SMB, which would let that path move with the server. The fallback is to change the path on each capture PC after a takeover.
- Managed-backup uploads (ADR 0004 decisions 4 and 5) need their keys on whichever PC is the server. It is not yet decided whether replicas hold those keys or whether they are re-entered from the printed sheet after takeover.
- How the server limits bandwidth during the first copy to a replica.
- The default retention for files deleted on the server (decision 4).
- How setup checks disk encryption on each operating system.
- Which additional image formats real practice shares contain beyond decision 19.
- Third-party imaging programs and cloud/SFTP/database-backed image stores that keep radiographs outside a local file share require dedicated export or bridge adapters; those are not decided here.
- FDA questions the research did not settle: whether a viewer labeled not for diagnostic use that offers zoom is a device, whether the browser's own zoom counts, and whether free open-source release is commercial distribution. A regulatory consultant's opinion is needed before any tool in decision 22 is added.
