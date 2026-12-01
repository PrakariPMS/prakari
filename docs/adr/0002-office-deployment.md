# ADR 0002: One office server, browser seats, local document share

- Status: Accepted
- Date: 2026-11-03
- Decider: project owner
- Amends: ADR 0001, decision 4 (where the Rust process runs)
- Amended by: [ADR 0007](0007-replicas-and-server-takeover.md) (replica PCs keep copies; any of them can take over as server)
- Amended by: [ADR 0011](0011-lan-tls.md) (decision 3: a seat opens `https://<label>.lan.<domain>`, a real certificate with nothing installed; `prakari.local` over HTTP is the offline fallback)
- Amended by: [ADR 0017](0017-updates-and-workstation-install.md) (consequence on updates: server self-updates via supervisor and LAN mirror; workstations install from `/install` across Windows, macOS, and Linux)
- Amended by: [ADR 0019](0019-interchange-bundle-and-external-converters.md) (document share terminology and PMS-agnostic bundle import)

## Context

ADR 0001 keeps the Rust core, the SQLite file, a web UI, and Electron. A literal reading of its decision 4 starts a Rust sidecar in every Electron. That gives each workstation a service, and it either splits the practice into several database files or lets several processes open one file.

The office this is for is one building: one doctor, four hygienists, six operatories, two front-desk seats, all on the same system. Dentists already run too many pieces (a database service, a client on every PC, a connector, a file share). This project stays on Rust and SQLite instead of Elixir/Phoenix so the practice has fewer of those pieces, not more.

Images stay in a practice document share on disk rather than inside SQLite. Each chart has a `document_folder` directory directly under the share root, and capture programs in the operatories write into those folders directly.

## Decision

1. **One server PC** runs the only Rust process. It owns the SQLite file. It starts at boot, before anyone logs in. A single-workstation install is the same shape: that one PC is the server.
2. **Every other computer is a client.** It does not open the database file, run a service, or keep a copy. The window is the UI from ADR 0001, loaded from the server.
3. **Electron is the tray host on the server PC**, and it is also installed on any PC that must print silently to a local USB printer (`webContents.print`, `printToPDF`). Other seats, including operatories and the second front desk, use the browser already on the machine (Chrome or Edge). UI code still reaches shell features only through the adapter in ADR 0001.
4. **The image store is the practice document share.** Prakari does not put radiographs or scanned forms into SQLite.
5. **The Rust process is the only Prakari reader and writer of that share.** Clients receive images over HTTP. The PMS UI does not read the share from the workstation's disk.
6. **A capture PC still mounts the share.** Sensor and imaging programs write the patient folder directly and are outside this process. Those PCs keep a UNC path for capture. The browser does not.
7. **The server finds the share from `--share <dir>`.** The directory is the root every stored document path is relative to; a path whose real location is not inside its own chart's folder (`chart.document_folder`, a real directory directly under that root, never a link) is never read or registered, so a link cannot reach another patient's folder. The unregistered-files listing walks real subfolders only, follows no links, and stops after 10,000 entries.

## Alternatives considered

- **Elixir/Phoenix/LiveView** with the database behind a BEAM release. Rejected for this office: a second runtime and a service install are more moving parts for the practice. The schedule-push benefits do not outweigh that.
- **Storing radiographs and documents as blobs in SQLite.** Rejected: image shares can reach hundreds of gigabytes, capture software writes files directly to disk, and keeping large binary assets in the document share keeps database snapshots fast and compact.
- **Every workstation maps the document share for the PMS.** Rejected for Prakari clients: a browser cannot read a UNC path, and eight mapped drives are eight places for images to disappear. Capture PCs are the exception in decision 6.

## Consequences

- The practice needs no separate database server, remote relay connector, or fat client installed on every workstation. Only the server PC and the document share remain.
- Backup is the SQLite file plus that share.
- Rebooting the server PC stops the whole office, including images in the PMS. Capture software can still write the share while the server is down, and the PMS shows those files when the server is back.
- Electron updates ship to the server and to silent-print PCs, not to every operatory. Browser seats pick up a UI update on refresh because the server sends the UI.
- `--share <dir>` tells the server where the document share is; the web UI never opens local filesystem paths directly.
