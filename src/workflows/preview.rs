use serde_json::Value;

use crate::commands::{self, CommandError, ReadTarget, Reader};
use crate::db::Db;
use crate::permissions::{Access, Permission};
use crate::workflows::WorkflowError;
use crate::workflows::criteria::{
    EvaluationTrace, RuleSpec, describe_planned_action, evaluate_criteria, validate_rule_spec,
};
use crate::workflows::runner::preview_candidates_for_spec;

const PREVIEW_WORKFLOW_RULE: &str = "preview_workflow_rule";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkflowPreviewSample {
    pub entity_kind: String,
    pub entity_id: String,
    pub office_id: Option<String>,
    pub patient_id: Option<String>,
    pub matched: bool,
    pub trace: EvaluationTrace,
    pub planned_actions: Vec<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkflowPreviewResult {
    pub evaluated_count: usize,
    pub matched_count: usize,
    pub samples: Vec<WorkflowPreviewSample>,
}

pub fn preview_workflow_rule(
    db: &Db,
    reader: &Reader,
    spec: &RuleSpec,
    office_id: Option<&str>,
    sample_limit: usize,
) -> Result<WorkflowPreviewResult, CommandError> {
    let clamped = sample_limit.clamp(1, 50);
    commands::read(
        db,
        reader,
        PREVIEW_WORKFLOW_RULE,
        Access {
            permission: Permission::SetupOffice,
            office_id,
        },
        match office_id {
            Some(oid) => ReadTarget::Scope {
                table: "office",
                id: oid,
            },
            None => ReadTarget::Query,
        },
        |db| -> Result<WorkflowPreviewResult, WorkflowError> {
            if let Err(errors) = validate_rule_spec(spec) {
                return Err(WorkflowError::InvalidSpec(errors));
            }
            let candidates = preview_candidates_for_spec(db, spec, office_id, clamped.max(100))?;
            let evaluated_count = candidates.len();
            let mut matched_count = 0usize;
            let mut samples = Vec::new();
            for cand in candidates {
                let trace = evaluate_criteria(&spec.criteria, &cand.context);
                if trace.matched {
                    matched_count += 1;
                }
                if samples.len() < clamped {
                    let planned_actions = if trace.matched {
                        spec.actions
                            .iter()
                            .map(|action| describe_planned_action(action, &cand.context))
                            .collect()
                    } else {
                        Vec::new()
                    };
                    samples.push(WorkflowPreviewSample {
                        entity_kind: cand.entity_kind,
                        entity_id: cand.entity_id,
                        office_id: cand.office_id,
                        patient_id: cand.patient_id,
                        matched: trace.matched,
                        trace,
                        planned_actions,
                    });
                }
            }
            Ok(WorkflowPreviewResult {
                evaluated_count,
                matched_count,
                samples,
            })
        },
    )
}
