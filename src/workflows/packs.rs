use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::commands::{self, CommandError, CommandRequest, ReadTarget, Reader};
use crate::dates::instant_text;
use crate::db::Db;
use crate::ids::new_ulid;
use crate::permissions::{Access, Permission};
use crate::workflows::WorkflowError;
use crate::workflows::criteria::{
    ActionSpec, CriteriaNode, RuleSpec, TriggerSpec, validate_rule_spec,
};
use prakari_rules::workflow_rule_lifecycle::WorkflowRuleState;

pub const RULE_PACK_SCHEMA_VERSION: &str = "prakari.rule_pack/v1";
const EXPORT_RULE_PACK: &str = "export_rule_pack";
const PREVIEW_RULE_PACK_IMPORT: &str = "preview_rule_pack_import";
const IMPORT_RULE_PACK: &str = "import_rule_pack";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RulePackRule {
    pub slug: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub debounce_seconds: i64,
    #[serde(default = "default_max_recursion_depth")]
    pub max_recursion_depth: i64,
    pub spec: RuleSpec,
}

fn default_max_recursion_depth() -> i64 {
    3
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RulePackWorklist {
    pub name: String,
    pub report_name: String,
    pub filter_json: Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RulePackTemplate {
    pub key: String,
    pub kind: String,
    pub title: String,
    pub body: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RulePackDependencies {
    #[serde(default)]
    pub recall_types: Vec<String>,
    #[serde(default)]
    pub procedure_codes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RulePack {
    pub schema_version: String,
    pub pack_name: String,
    #[serde(default)]
    pub description: Option<String>,
    pub exported_at: String,
    #[serde(default)]
    pub rules: Vec<RulePackRule>,
    #[serde(default)]
    pub saved_worklists: Vec<RulePackWorklist>,
    #[serde(default)]
    pub templates: Vec<RulePackTemplate>,
    #[serde(default)]
    pub dependencies: RulePackDependencies,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RulePackImportPreview {
    pub schema_valid: bool,
    pub valid_rule_count: usize,
    pub warnings: Vec<String>,
    pub conflicts: Vec<String>,
    pub missing_dependencies: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RulePackImportResult {
    pub imported_rule_ids: Vec<String>,
    pub warnings: Vec<String>,
    pub conflicts: Vec<String>,
    pub missing_dependencies: Vec<String>,
}

pub fn export_rule_pack(
    db: &Db,
    reader: &Reader,
    pack_name: &str,
    rule_ids: &[&str],
) -> Result<RulePack, CommandError> {
    let trimmed_name = pack_name.trim().to_string();
    let owned_ids: Vec<String> = rule_ids.iter().map(|s| (*s).to_string()).collect();
    commands::read(
        db,
        reader,
        EXPORT_RULE_PACK,
        Access {
            permission: Permission::SetupOffice,
            office_id: None,
        },
        ReadTarget::Query,
        |db| -> Result<RulePack, WorkflowError> {
            if trimmed_name.is_empty() {
                return Err(WorkflowError::InvalidRulePack(
                    "pack_name must not be blank".to_string(),
                ));
            }
            let mut stmt = db.conn().prepare(
                "SELECT r.id, r.slug, r.name, r.description, r.debounce_seconds, r.max_recursion_depth, \
                        v.trigger_json, v.criteria_json, v.actions_json \
                 FROM workflow_rule r \
                 JOIN workflow_rule_version v \
                   ON v.rule_id = r.id AND v.version_number = COALESCE(r.active_version_number, r.current_version_number) \
                 WHERE r.status <> ?1 \
                 ORDER BY r.slug ASC",
            )?;
            let rows = stmt
                .query_map([WorkflowRuleState::Archived.as_str()], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, Option<String>>(3)?,
                        row.get::<_, i64>(4)?,
                        row.get::<_, i64>(5)?,
                        row.get::<_, String>(6)?,
                        row.get::<_, String>(7)?,
                        row.get::<_, String>(8)?,
                    ))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;

            let mut rules = Vec::new();
            let mut proc_codes = Vec::new();
            for (id, slug, name, description, debounce_seconds, max_recursion_depth, tj, cj, aj) in
                rows
            {
                if !owned_ids.is_empty() && !owned_ids.iter().any(|want| want == &id) {
                    continue;
                }
                let trigger: TriggerSpec = serde_json::from_str(&tj)
                    .map_err(|err| WorkflowError::InvalidRulePack(err.to_string()))?;
                let criteria: CriteriaNode = serde_json::from_str(&cj)
                    .map_err(|err| WorkflowError::InvalidRulePack(err.to_string()))?;
                let actions: Vec<ActionSpec> = serde_json::from_str(&aj)
                    .map_err(|err| WorkflowError::InvalidRulePack(err.to_string()))?;
                collect_referenced_codes(&criteria, &mut proc_codes);
                rules.push(RulePackRule {
                    slug,
                    name,
                    description,
                    debounce_seconds,
                    max_recursion_depth,
                    spec: RuleSpec {
                        trigger,
                        criteria,
                        actions,
                    },
                });
            }
            proc_codes.sort();
            proc_codes.dedup();

            let mut wl_stmt = db.conn().prepare(
                "SELECT name, source_report, filters_json FROM saved_worklist ORDER BY name ASC LIMIT 50",
            )?;
            let saved_worklists = wl_stmt
                .query_map([], |row| {
                    let raw: String = row.get(2)?;
                    Ok(RulePackWorklist {
                        name: row.get(0)?,
                        report_name: row.get(1)?,
                        filter_json: serde_json::from_str(&raw).unwrap_or(Value::Null),
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;

            let mut rt_stmt = db
                .conn()
                .prepare("SELECT name FROM recall_type WHERE active = 1 ORDER BY name ASC")?;
            let recall_types = rt_stmt
                .query_map([], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;

            Ok(RulePack {
                schema_version: RULE_PACK_SCHEMA_VERSION.to_string(),
                pack_name: trimmed_name,
                description: None,
                exported_at: instant_text(db.now_utc()),
                rules,
                saved_worklists,
                templates: Vec::new(),
                dependencies: RulePackDependencies {
                    recall_types,
                    procedure_codes: proc_codes,
                },
            })
        },
    )
}

pub fn preview_rule_pack_import(
    db: &Db,
    reader: &Reader,
    pack: &RulePack,
) -> Result<RulePackImportPreview, CommandError> {
    commands::read(
        db,
        reader,
        PREVIEW_RULE_PACK_IMPORT,
        Access {
            permission: Permission::SetupOffice,
            office_id: None,
        },
        ReadTarget::Query,
        |db| -> Result<RulePackImportPreview, WorkflowError> { analyze_rule_pack(db, pack) },
    )
}

pub fn import_rule_pack(
    db: &Db,
    request: &CommandRequest,
    pack: &RulePack,
) -> Result<RulePackImportResult, CommandError> {
    let preview = analyze_rule_pack(db, pack).map_err(CommandError::Workflow)?;
    if !preview.schema_valid {
        return Err(CommandError::Workflow(WorkflowError::InvalidRulePack(
            preview.warnings.join("; "),
        )));
    }
    let imported_ids = commands::run_refusable(
        db,
        IMPORT_RULE_PACK,
        request,
        Access {
            permission: Permission::SetupOffice,
            office_id: None,
        },
        None,
        |db, command_id| -> Result<String, WorkflowError> {
            let practice_id: String =
                db.conn()
                    .query_row("SELECT id FROM practice ORDER BY id LIMIT 1", [], |row| {
                        row.get(0)
                    })?;
            let now = instant_text(db.now_utc());
            let mut ids = Vec::new();
            for rule in &pack.rules {
                if validate_rule_spec(&rule.spec).is_err() {
                    continue;
                }
                let final_slug = unique_draft_slug(db, &practice_id, &rule.slug)?;
                let rule_id = new_ulid(db)?;
                let version_id = new_ulid(db)?;
                let debounce = rule.debounce_seconds.clamp(0, 86400);
                let max_depth = rule.max_recursion_depth.clamp(1, 10);
                db.conn().execute(
                    "INSERT INTO workflow_rule \
                     (id, practice_id, office_id, slug, name, description, status, \
                      current_version_number, active_version_number, debounce_seconds, \
                      max_recursion_depth, created_by, created_at, updated_at, command_id) \
                     VALUES (?1, ?2, NULL, ?3, ?4, ?5, ?6, 1, NULL, ?7, ?8, ?9, ?10, ?10, ?11)",
                    params![
                        rule_id,
                        practice_id,
                        final_slug,
                        rule.name.trim(),
                        rule.description
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty()),
                        WorkflowRuleState::Draft.as_str(),
                        debounce,
                        max_depth,
                        request.user_id,
                        now,
                        command_id.id(),
                    ],
                )?;
                db.conn().execute(
                    "INSERT INTO workflow_rule_version \
                     (id, rule_id, version_number, trigger_kind, trigger_json, criteria_json, \
                      actions_json, authored_by, approved_by, created_at, command_id) \
                     VALUES (?1, ?2, 1, ?3, ?4, ?5, ?6, ?7, NULL, ?8, ?9)",
                    params![
                        version_id,
                        rule_id,
                        rule.spec.trigger.kind_str(),
                        serde_json::to_string(&rule.spec.trigger)
                            .unwrap_or_else(|_| "{}".to_string()),
                        serde_json::to_string(&rule.spec.criteria)
                            .unwrap_or_else(|_| "{}".to_string()),
                        serde_json::to_string(&rule.spec.actions)
                            .unwrap_or_else(|_| "[]".to_string()),
                        request.user_id,
                        now,
                        command_id.id(),
                    ],
                )?;
                ids.push(rule_id);
            }
            commands::audit_success(
                db,
                request,
                IMPORT_RULE_PACK,
                "workflow_rule",
                &pack.pack_name,
                None,
                command_id.id(),
            )?;
            Ok(serde_json::to_string(&ids).unwrap_or_else(|_| "[]".to_string()))
        },
    )?;
    let imported_rule_ids: Vec<String> = serde_json::from_str(&imported_ids).unwrap_or_default();
    Ok(RulePackImportResult {
        imported_rule_ids,
        warnings: preview.warnings,
        conflicts: preview.conflicts,
        missing_dependencies: preview.missing_dependencies,
    })
}

fn analyze_rule_pack(db: &Db, pack: &RulePack) -> Result<RulePackImportPreview, WorkflowError> {
    let mut warnings = Vec::new();
    let mut conflicts = Vec::new();
    let mut missing_dependencies = Vec::new();

    if pack.schema_version != RULE_PACK_SCHEMA_VERSION {
        warnings.push(format!(
            "unsupported rule pack schema_version '{}' (expected '{}')",
            pack.schema_version, RULE_PACK_SCHEMA_VERSION
        ));
        return Ok(RulePackImportPreview {
            schema_valid: false,
            valid_rule_count: 0,
            warnings,
            conflicts,
            missing_dependencies,
        });
    }

    let mut valid_rule_count = 0usize;
    for rule in &pack.rules {
        if rule.slug.trim().is_empty() || rule.name.trim().is_empty() {
            warnings.push("rule entry has blank slug or name".to_string());
            continue;
        }
        match validate_rule_spec(&rule.spec) {
            Ok(()) => valid_rule_count += 1,
            Err(errs) => {
                for err in errs {
                    warnings.push(format!("rule '{}': {err}", rule.slug));
                }
            }
        }
        let exists: bool = db.conn().query_row(
            "SELECT EXISTS(SELECT 1 FROM workflow_rule WHERE slug = ?1)",
            [rule.slug.trim()],
            |row| row.get(0),
        )?;
        if exists {
            conflicts.push(format!(
                "rule slug '{}' already exists; import will create a draft with a suffixed slug",
                rule.slug
            ));
        }
    }

    for rt in &pack.dependencies.recall_types {
        let found: bool = db.conn().query_row(
            "SELECT EXISTS(SELECT 1 FROM recall_type WHERE lower(name) = lower(?1) AND active = 1)",
            [rt],
            |row| row.get(0),
        )?;
        if !found {
            let msg = format!("missing recall_type dependency '{rt}'");
            missing_dependencies.push(msg.clone());
            warnings.push(msg);
        }
    }
    for code in &pack.dependencies.procedure_codes {
        let found: bool = db.conn().query_row(
            "SELECT EXISTS(SELECT 1 FROM procedurecode WHERE lower(code) = lower(?1))",
            [code],
            |row| row.get(0),
        )?;
        if !found {
            let msg = format!("missing procedure_code dependency '{code}'");
            missing_dependencies.push(msg.clone());
            warnings.push(msg);
        }
    }

    Ok(RulePackImportPreview {
        schema_valid: true,
        valid_rule_count,
        warnings,
        conflicts,
        missing_dependencies,
    })
}

fn unique_draft_slug(db: &Db, practice_id: &str, base: &str) -> rusqlite::Result<String> {
    let trimmed = base.trim();
    let exists: bool = db.conn().query_row(
        "SELECT EXISTS(SELECT 1 FROM workflow_rule WHERE practice_id = ?1 AND slug = ?2)",
        params![practice_id, trimmed],
        |row| row.get(0),
    )?;
    if !exists {
        return Ok(trimmed.to_string());
    }
    for suffix in 2..=999 {
        let candidate = format!("{trimmed}-import-{suffix}");
        let taken: bool = db.conn().query_row(
            "SELECT EXISTS(SELECT 1 FROM workflow_rule WHERE practice_id = ?1 AND slug = ?2)",
            params![practice_id, candidate],
            |row| row.get(0),
        )?;
        if !taken {
            return Ok(candidate);
        }
    }
    Ok(format!("{trimmed}-import"))
}

fn collect_referenced_codes(node: &CriteriaNode, out: &mut Vec<String>) {
    match node {
        CriteriaNode::All { all } => {
            for child in all {
                collect_referenced_codes(child, out);
            }
        }
        CriteriaNode::Any { any } => {
            for child in any {
                collect_referenced_codes(child, out);
            }
        }
        CriteriaNode::None { none } => {
            for child in none {
                collect_referenced_codes(child, out);
            }
        }
        CriteriaNode::Predicate(leaf) if leaf.field == "procedure_code" => match &leaf.value {
            Some(Value::String(code)) => out.push(code.clone()),
            Some(Value::Array(items)) => {
                for item in items {
                    if let Some(code) = item.as_str() {
                        out.push(code.to_string());
                    }
                }
            }
            _ => {}
        },
        CriteriaNode::Predicate(_) => {}
    }
}
