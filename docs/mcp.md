# MCP design

- Status: Proposed
- Date: 2026-11-03
- Relates to: [ADR 0001](adr/0001-frontend-architecture.md), [ADR 0002](adr/0002-office-deployment.md)

Agents that work on a practice call the same Rust process that owns the SQLite file. This document says how that call is made, and why the other shapes were set aside.

## Decision

The `api` crate from ADR 0001 serves the office UI and a streamable HTTP MCP endpoint on one router. Both call the `prakari` crate. The MCP handler does not open the database, and it does not contain business rules.

A stdio proxy may come later, for a coding agent that expects a local process. The proxy forwards tool calls to the server over HTTP and holds no database file.

Every MCP tool calls a domain function that already exists in `prakari`. A new tool waits until a core function exists for that operation.

## Why this shape

ADR 0002 puts one Rust process on the server PC. That process is the only Prakari reader and writer of the SQLite file. A second process that opened the file would be a second writer, so the MCP endpoint cannot live in a separate database-owning service.

ADR 0001 already names the boundary. The `prakari` crate owns the rules and is the only code that touches SQLite. The `api` crate is a thin wrapper. MCP is a second protocol on that wrapper, the same way HTTP and WebSocket are. The UI and an agent then share one clock, one acting user, and one transaction helper.

`Db` holds one `rusqlite::Connection` and a `Clock`. Writes that must commit or roll back together go through `Db::in_transaction`. The server runs database work one call at a time on that connection. An HTTP request and an MCP tool call wait their turn in that single-writer queue.

The core's public operations are the command and read functions in the `prakari` crate's domain modules. Each enforces its named permission and records an audit event before returning or mutating patient data, so the HTTP handler and the MCP handler both pass through the exact same guard.

## Shapes that were set aside

**A separate MCP process that opens the database.** This conflicts with ADR 0002. The office file would have two writers, or the MCP process would have to become the real server and move the UI with it. One process is the whole point of the deployment decision.

**Raw table-shaped or SQL-query tools.** Exposing table CRUD or arbitrary SQL lets an agent bypass domain invariants, audit logging, and permission checks. Every tool must invoke a named domain operation instead.

**Tools generated from table row types.** This fails for the same reason. Inserting rows from the outside skips the rules in the commands.

**stdio as the server.** Coding agents often speak MCP on stdin. The office server is one process on one PC, and the other seats are browsers. A stdio process that owned the database would conflict with ADR 0002's single-server model. stdio stays a proxy in front of the HTTP endpoint.

## Callers

An office agent on the LAN calls the MCP endpoint on the server PC. Its credential maps to one `user.id` before any tool runs.

A coding agent calls a server started against a copy, or uses the stdio proxy against that server. The on-disk schema is `schema/prakari/schema.sql`. The proxy does not open the office file.

A missing or unknown credential fails with unauthorized before any core function runs. A known user who lacks the permission for that tool gets a forbidden result, and the function does not run. The agent can tell a bad token from a tool it is not allowed to call.

An unattended agent uses a user whose role holds only the permissions its workflow requires (such as the read-only `agent_read_only` template).

## Permissions and audit

The core function checks the permission from `Permission` (`src/permissions.rs`). The MCP handler only translates the call, limits response size, and drops fields that permission does not allow.

`phi.export` is the permission required for full PHI export. `breakglass.use` is not an MCP tool—break-glass stays a human workflow that records a reason and a later review.

Every read or write of patient data writes its audit row inside the core operation's transaction, recording the acting user, operation, target id, and outcome.

## Limits

The agent cannot send SQL through a tool.

Every write tool takes an idempotency key. The server stores the key with the result and returns the stored result on retry. The key lives in the core, next to the write, so an HTTP retry and an MCP retry share it.

Tools identify records by their ULID ids returned by read tools. A patient name is not a sufficient identifier for a write.

Image bytes stay on the path ADR 0002 already chose. The Rust process reads the practice document share and serves the file over HTTP. An image tool, when one exists, calls that path. The MCP handler does not open the share itself.

The UI route and the MCP route are separate. A page loaded from the dev server is not an MCP client, and the UI origin rule does not apply to the MCP route.

Because the MCP endpoint stays up with the server process from ADR 0002, every seat on the LAN (or a single-workstation install on one PC) connects to the same server.
