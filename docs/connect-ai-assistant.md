# Connect an AI Assistant to Prakari (2-Minute Setup)

Prakari includes a built-in **Model Context Protocol (MCP)** server on `/mcp` so you can ask your AI assistant of choice (Claude Desktop, Claude Code, Cursor, VS Code, Windsurf, or a local LLM) plain-English questions about your dental practice — production, collections, AR aging, hygiene retention, morning huddle, patients diagnosed today, unscheduled treatment, open claims, and patient summaries — **without giving the AI write access to your database**.

---

## Step 1: HIPAA-Sanitized by Default & Privacy Tiers

Prakari protects patient privacy with two layers: **token access tiers** and **per-session HIPAA sanitization**.

### Default HIPAA Sanitization (Applies Automatically to Every Session)

Even when you grant clinical or schedule read access, **every new MCP session starts in `sanitized` mode by default**:

| Session Disclosure Mode | Patient Names | Direct Identifiers & Notes | How to Activate |
| --- | --- | --- | --- |
| **`sanitized`** *(Default)* | **Initials only** (e.g. `M. V.`) | Birth year only (`1984`), masked chart number (`****1042`), phone/email/address/SSN/member ID omitted, clinical note bodies withheld | Automatic on every new session (and any stateless call) |
| **`first_last_initial`** *(Per-session override)* | **First name + last initial** (e.g. `Marisol V.`) | Exact DOB, phone, email, address, SSN, member ID, and clinical note bodies remain masked/withheld | Doctor explicitly asks the AI during the session (e.g. *"Show first name and last initial for this session"*) |
| **`full`** *(Per-session override)* | **Full name** (e.g. `Marisol Vega`) | Full DOB, chart number, and clinical notes within the token's permissions (`ssn`/`member_id` still require `phi.export`) | Doctor explicitly asks the AI during the session (e.g. *"Show full patient names for this session — I'm reviewing today's diagnoses"*) |

- **Doctor confirmation required:** The AI calls `set_session_phi_mode` only after the doctor explicitly confirms in the conversation and provides a clinical/operational reason.
- **Per-session & auto-expiring:** Overrides apply only to the current `Mcp-Session-Id`, are never persisted to the database, auto-expire back to `sanitized` after **30 minutes** (configurable up to 60 minutes), and reset immediately when the session closes (`DELETE /mcp`).
- **No-PHI tokens cannot override:** Tokens without `patient.view` never see or run `set_session_phi_mode`.

### Choosing Your Token Preset

| Preset | What the AI can read | Can it change data? | Recommended AI Providers |
| --- | --- | --- | --- |
| **Practice Analytics (No PHI · Read-Only)** *(Default)* | Aggregate production, collections, provider productivity, AR aging totals, write-offs, hygiene/case-acceptance KPIs, and practice overview (`report.production`, `report.financial`). **Zero patient names, initials, DOBs, chart numbers, schedules, or clinical notes.** | **No** (read-only token, writes blocked server-side) | General / consumer AI plans (for practice metrics with zero patient data), or any enterprise/local LLM |
| **Full Practice Q&A (HIPAA-Sanitized Default · Read-Only)** | Everything above **plus** today's schedule, morning huddle, patients diagnosed today, daily exceptions, patient search, patient summaries, treatment plans, clinical records/notes, patient balances, and claim status (`patient.view`, `schedule.view`, `chart.view`, `note.view`, `money.view_ledger`, `claim.view`, `report.production`, `report.financial`, `setup.catalog`). **Returns initials only by default** until overridden per session by the doctor. Excludes SSN/identifier export (`phi.export`), audit logs, break-glass, and all writes. | **No** (read-only token, writes blocked server-side) | **Only** AI providers covered by a signed **HIPAA Business Associate Agreement (BAA)** (such as Claude Enterprise / Anthropic API with BAA, or ChatGPT Enterprise with BAA) **or a local on-LAN model** (Ollama, LM Studio, or an on-premise LLM server) before overriding to reveal full PHI |

> **HIPAA note:** Even with default initials sanitization, never override a session to reveal full PHI (`first_last_initial` or `full`) on a consumer AI account that does not have a signed HIPAA BAA. Every MCP call and session disclosure change is recorded in Prakari's immutable audit/client logs, and you can revoke any token instantly.

---

## Step 2: Create a Read-Only AI Assistant Token in Prakari

1. Sign in to Prakari as an administrator (Owner or any user with `security.admin`).
2. Press **`Ctrl+Space`** (or **`Cmd+K`**) and type **`ai`** or **`mcp`** — or open **Setup → API clients** (`s` `a`).
3. Click **Connect AI assistant** (or press **`a`**).
4. Pick your access level:
   - **`1`** for **Practice Analytics (No PHI · Read-Only)**
   - **`2`** for **Full Practice Q&A (HIPAA-Sanitized Default · Read-Only)** (confirms HIPAA/BAA guidance)
5. Press **Enter** to accept the default name (or type your own, e.g. `Dr. Smith MacBook — Claude`), then press **`y`** to create the token.
6. Prakari displays your token **once** along with ready-to-paste configuration snippets for **Claude Code**, **Cursor**, **Claude Desktop**, and **HTTP / Other**. Click **Copy config** before closing the panel.

---

## Step 3: Paste Into Your AI Tool

### Claude Code (CLI)

Run the one-line command copied from Prakari:

```sh
claude mcp add --transport http prakari https://<your-prakari-host>/mcp \
  --header "Authorization: Bearer pk_sandbox_..."
```

### Cursor

Paste into `.cursor/mcp.json` (project) or `~/.cursor/mcp.json` (global):

```json
{
  "mcpServers": {
    "prakari": {
      "url": "https://<your-prakari-host>/mcp",
      "headers": {
        "Authorization": "Bearer pk_sandbox_..."
      }
    }
  }
}
```

### Claude Desktop (macOS & Windows)

Open Claude Desktop → **Settings → Developer → Edit Config** (`claude_desktop_config.json`), paste the snippet copied from Prakari, and restart Claude Desktop:

**Option A — Zero-install bridge (recommended on Mac/Windows workstations with Node.js):**

```json
{
  "mcpServers": {
    "prakari": {
      "command": "npx",
      "args": [
        "-y",
        "mcp-remote",
        "https://<your-prakari-host>/mcp",
        "--header",
        "Authorization: Bearer pk_sandbox_..."
      ]
    }
  }
}
```

**Option B — Built-in `prakari-admin` stdio bridge (no Node.js required on machines with Prakari installed):**

```json
{
  "mcpServers": {
    "prakari": {
      "command": "prakari-admin",
      "args": ["mcp-stdio", "--url", "https://<your-prakari-host>/mcp"],
      "env": {
        "PRAKARI_MCP_TOKEN": "pk_sandbox_..."
      }
    }
  }
}
```

### Other MCP Hosts & Local LLMs (VS Code, Windsurf, Ollama / LM Studio bridges)

Configure a **Streamable HTTP** MCP server using:

- **URL:** `https://<your-prakari-host>/mcp`
- **Header:** `Authorization: Bearer <your-token>`

---

## Office LAN vs. Hosted Connectivity

- **Office LAN installs (`https://<label>.lan.<domain>/mcp`):** Prakari automatically obtains a real, publicly trusted Let's Encrypt certificate for your office server (no self-signed certificates to install on workstations). Because the hostname resolves to your private office LAN IP (RFC 1918), **desktop AI apps running on your office Wi-Fi/LAN** (Claude Desktop, Claude Code, Cursor, VS Code, local LLMs) connect directly. Cloud-hosted web pages (such as `chatgpt.com` or `claude.ai` in a browser) cannot reach private LAN addresses.
- **Plain-HTTP LAN fallback (`http://prakari.local:8080/mcp` or `http://<ip>:8080/mcp`):** Works when LAN TLS is not enrolled or offline, though traffic on the LAN is unencrypted. If using `npx mcp-remote` over non-localhost plain HTTP, include `--allow-http` (Prakari adds this automatically in the copied snippet).
- **Hosted Prakari installs:** Reachable by both desktop AI apps and cloud-hosted MCP connectors over HTTPS.

---

## Example Questions You Can Ask

### Practice Analytics (No PHI Preset)
- *"How did our production and collections trend this month vs. last month?"*
- *"Break down provider productivity and write-offs for the last quarter."*
- *"What is our hygiene reappointment rate, case acceptance rate, and schedule utilization?"*
- *"Show our current AR aging buckets and total outstanding insurance claims."*
- *"Give me a monthly business review."* (uses the built-in `monthly_business_review` prompt)

### Full Practice Q&A (HIPAA-Sanitized Default; Per-Session Doctor Override)
- *"Which patients were diagnosed today?"* — returns initials (e.g. `M. V.`) and tooth/condition findings by default.
- *"For this session, switch to first name and last initial so I can review today's diagnoses."* — AI confirms and switches the session to `first_last_initial` (auto-expires after 30 min).
- *"Run today's morning huddle and highlight any schedule gaps or daily exceptions."* (uses `morning_huddle`)
- *"Which patients have unscheduled crown treatment over 30 days old?"*
- *"Pull a pre-visit brief for Marisol Vega — balance, open claims, active plan, and medical alerts."* (uses `patient_previsit_brief`)
- *"Who is overdue for recall and which openings do we have with a hygienist next week?"*
- *"Which lab cases are due this week and what staff tasks are overdue?"*

---

## Revoking Access & Auditing

1. Open **Setup → API clients** (`Ctrl+Space` → `s` `a`).
2. Select the AI assistant client row to inspect its **Recent API requests** log (`POST /mcp`, timestamps, HTTP statuses, and rate-limit counts).
3. Press **`x`** (or click **Revoke**) to immediately invalidate the token — subsequent MCP calls fail with `401 Unauthorized`.

For protocol specifications, session PHI disclosure modes, write tools, and SEP-3415 event subscriptions, see [docs/mcp.md](./mcp.md).
