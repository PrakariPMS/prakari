use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::domain_events::DomainEventType;

pub const WHITELISTED_FIELDS: &[&str] = &[
    "event_type",
    "office_id",
    "patient_id",
    "appointment_id",
    "entity_kind",
    "entity_id",
    "has_premed_flag",
    "has_unacknowledged_alert",
    "has_future_appointment",
    "days_since_accepted",
    "claim_age_days",
    "open_balance_cents",
    "recall_overdue_days",
    "lab_overdue_days",
    "appointment_confirmation",
    "appointment_status",
    "procedure_code",
    "priority",
    "channel",
    "kind",
    "reason_code",
    "stage",
    "billed_cents",
    "paid_cents",
    "patient_cents",
    "has_outreach_stop",
    "marketing_opted_out",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScheduleCohort {
    UnscheduledAcceptedPlan,
    AgedOpenClaim,
    DueRecall,
    OverdueLabCase,
    UnconfirmedVisit,
}

impl ScheduleCohort {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::UnscheduledAcceptedPlan => "unscheduled_accepted_plan",
            Self::AgedOpenClaim => "aged_open_claim",
            Self::DueRecall => "due_recall",
            Self::OverdueLabCase => "overdue_lab_case",
            Self::UnconfirmedVisit => "unconfirmed_visit",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum TriggerSpec {
    DomainEvent {
        event_types: Vec<String>,
    },
    Schedule {
        cohort: ScheduleCohort,
        min_days_elapsed: i64,
    },
}

impl TriggerSpec {
    pub fn kind_str(&self) -> &'static str {
        match self {
            Self::DomainEvent { .. } => "domain_event",
            Self::Schedule { .. } => "schedule",
        }
    }

    pub fn matches_event(&self, event_type: DomainEventType) -> bool {
        match self {
            Self::DomainEvent { event_types } => event_types
                .iter()
                .any(|raw| DomainEventType::parse(raw) == Some(event_type)),
            Self::Schedule { .. } => false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CriteriaOp {
    Eq,
    Neq,
    Gt,
    Gte,
    Lt,
    Lte,
    In,
    Contains,
    IsMissing,
    IsPresent,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LeafPredicate {
    pub field: String,
    pub op: CriteriaOp,
    #[serde(default)]
    pub value: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum CriteriaNode {
    All { all: Vec<CriteriaNode> },
    Any { any: Vec<CriteriaNode> },
    None { none: Vec<CriteriaNode> },
    Predicate(LeafPredicate),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlertSeverity {
    Fyi,
    Important,
    Urgent,
}

impl AlertSeverity {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Fyi => "fyi",
            Self::Important => "important",
            Self::Urgent => "urgent",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ActionSpec {
    InAppAlert {
        severity: AlertSeverity,
        title: String,
        body: String,
        #[serde(default)]
        delay_minutes: Option<i64>,
    },
    CreateStaffTask {
        title: String,
        #[serde(default)]
        notes: Option<String>,
        priority: String,
        #[serde(default)]
        due_in_days: Option<i64>,
        #[serde(default)]
        delay_minutes: Option<i64>,
    },
    QueuePatientMessage {
        channel: String,
        purpose: String,
        template_key: String,
        body: String,
        #[serde(default)]
        delay_minutes: Option<i64>,
    },
    GenerateDocument {
        document_kind: String,
        template_key: String,
        title: String,
        #[serde(default)]
        delay_minutes: Option<i64>,
    },
    ProposeRecordWrite {
        proposed_action: String,
        summary: String,
        payload: Value,
        #[serde(default)]
        delay_minutes: Option<i64>,
    },
}

impl ActionSpec {
    pub const fn kind_str(&self) -> &'static str {
        match self {
            Self::InAppAlert { .. } => "in_app_alert",
            Self::CreateStaffTask { .. } => "create_staff_task",
            Self::QueuePatientMessage { .. } => "queue_patient_message",
            Self::GenerateDocument { .. } => "generate_document",
            Self::ProposeRecordWrite { .. } => "propose_record_write",
        }
    }

    pub fn delay_minutes(&self) -> i64 {
        let raw = match self {
            Self::InAppAlert { delay_minutes, .. }
            | Self::CreateStaffTask { delay_minutes, .. }
            | Self::QueuePatientMessage { delay_minutes, .. }
            | Self::GenerateDocument { delay_minutes, .. }
            | Self::ProposeRecordWrite { delay_minutes, .. } => *delay_minutes,
        };
        raw.unwrap_or(0).max(0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuleSpec {
    pub trigger: TriggerSpec,
    pub criteria: CriteriaNode,
    pub actions: Vec<ActionSpec>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ContextBag {
    entries: Vec<(String, Value)>,
}

impl ContextBag {
    pub fn from_entries(entries: Vec<(String, Value)>) -> Self {
        Self { entries }
    }

    pub fn set(&mut self, key: impl Into<String>, value: Value) {
        let key = key.into();
        if let Some((_, slot)) = self.entries.iter_mut().find(|(k, _)| *k == key) {
            *slot = value;
        } else {
            self.entries.push((key, value));
        }
    }

    pub fn get(&self, key: &str) -> Option<&Value> {
        self.entries.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    pub fn as_json_object(&self) -> Value {
        let mut map = serde_json::Map::new();
        for (k, v) in &self.entries {
            map.extend([(k.clone(), v.clone())]);
        }
        Value::Object(map)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PredicateTrace {
    pub field: String,
    pub op: CriteriaOp,
    pub expected: Option<Value>,
    pub observed: Value,
    pub matched: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvaluationTrace {
    pub matched: bool,
    pub predicates: Vec<PredicateTrace>,
    pub notes: Vec<String>,
}

pub fn validate_rule_spec(spec: &RuleSpec) -> Result<(), Vec<String>> {
    let mut errors = Vec::new();
    match &spec.trigger {
        TriggerSpec::DomainEvent { event_types } => {
            if event_types.is_empty() {
                errors.push("domain_event trigger requires at least one event_type".to_string());
            }
            for raw in event_types {
                if DomainEventType::parse(raw).is_none() {
                    errors.push(format!("unknown domain event type '{raw}'"));
                }
            }
        }
        TriggerSpec::Schedule {
            min_days_elapsed, ..
        } => {
            if *min_days_elapsed < 0 || *min_days_elapsed > 3650 {
                errors.push("min_days_elapsed must be between 0 and 3650".to_string());
            }
        }
    }
    validate_criteria_node(&spec.criteria, 0, &mut errors);
    if spec.actions.is_empty() {
        errors.push("rule requires at least one action".to_string());
    }
    for (idx, action) in spec.actions.iter().enumerate() {
        validate_action(action, idx, &mut errors);
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

fn validate_criteria_node(node: &CriteriaNode, depth: usize, errors: &mut Vec<String>) {
    if depth > 12 {
        errors.push("criteria nesting exceeds maximum depth of 12".to_string());
        return;
    }
    match node {
        CriteriaNode::All { all } => {
            for child in all {
                validate_criteria_node(child, depth + 1, errors);
            }
        }
        CriteriaNode::Any { any } => {
            for child in any {
                validate_criteria_node(child, depth + 1, errors);
            }
        }
        CriteriaNode::None { none } => {
            for child in none {
                validate_criteria_node(child, depth + 1, errors);
            }
        }
        CriteriaNode::Predicate(leaf) => {
            if !WHITELISTED_FIELDS.contains(&leaf.field.as_str()) {
                errors.push(format!(
                    "field '{}' is not in the whitelisted criteria fields",
                    leaf.field
                ));
            }
            match leaf.op {
                CriteriaOp::IsMissing | CriteriaOp::IsPresent => {}
                CriteriaOp::In => {
                    if !matches!(leaf.value, Some(Value::Array(_))) {
                        errors.push(format!(
                            "predicate '{}' with 'in' requires an array value",
                            leaf.field
                        ));
                    }
                }
                _ => {
                    if leaf.value.is_none() || matches!(leaf.value, Some(Value::Null)) {
                        errors.push(format!(
                            "predicate '{}' requires a non-null value",
                            leaf.field
                        ));
                    }
                }
            }
        }
    }
}

fn validate_action(action: &ActionSpec, idx: usize, errors: &mut Vec<String>) {
    if action.delay_minutes() > 60 * 24 * 365 {
        errors.push(format!("action[{idx}] delay_minutes exceeds 365 days"));
    }
    match action {
        ActionSpec::InAppAlert { title, body, .. } => {
            if title.trim().is_empty() {
                errors.push(format!(
                    "action[{idx}] in_app_alert title must not be blank"
                ));
            }
            if body.trim().is_empty() {
                errors.push(format!("action[{idx}] in_app_alert body must not be blank"));
            }
        }
        ActionSpec::CreateStaffTask {
            title, priority, ..
        } => {
            if title.trim().is_empty() {
                errors.push(format!(
                    "action[{idx}] create_staff_task title must not be blank"
                ));
            }
            if !matches!(priority.as_str(), "fyi" | "important" | "urgent") {
                errors.push(format!("action[{idx}] invalid task priority '{priority}'"));
            }
        }
        ActionSpec::QueuePatientMessage {
            channel,
            purpose,
            body,
            ..
        } => {
            if !matches!(channel.as_str(), "sms" | "email" | "phone") {
                errors.push(format!(
                    "action[{idx}] invalid messaging channel '{channel}'"
                ));
            }
            if !matches!(
                purpose.as_str(),
                "appointment_reminders" | "recall" | "marketing"
            ) {
                errors.push(format!(
                    "action[{idx}] invalid messaging purpose '{purpose}'"
                ));
            }
            if body.trim().is_empty() {
                errors.push(format!("action[{idx}] message body must not be blank"));
            }
        }
        ActionSpec::GenerateDocument {
            document_kind,
            template_key,
            title,
            ..
        } => {
            if document_kind.trim().is_empty()
                || template_key.trim().is_empty()
                || title.trim().is_empty()
            {
                errors.push(format!(
                    "action[{idx}] generate_document fields must not be blank"
                ));
            }
        }
        ActionSpec::ProposeRecordWrite {
            proposed_action,
            summary,
            payload,
            ..
        } => {
            if proposed_action.trim().is_empty() || summary.trim().is_empty() {
                errors.push(format!(
                    "action[{idx}] propose_record_write proposed_action and summary must not be blank"
                ));
            }
            if !payload.is_object() {
                errors.push(format!(
                    "action[{idx}] propose_record_write payload must be a JSON object"
                ));
            }
        }
    }
}

pub fn evaluate_criteria(node: &CriteriaNode, ctx: &ContextBag) -> EvaluationTrace {
    let mut predicates = Vec::new();
    let matched = eval_node(node, ctx, &mut predicates);
    EvaluationTrace {
        matched,
        predicates,
        notes: Vec::new(),
    }
}

fn eval_node(node: &CriteriaNode, ctx: &ContextBag, traces: &mut Vec<PredicateTrace>) -> bool {
    match node {
        CriteriaNode::All { all } => {
            let mut result = true;
            for child in all {
                if !eval_node(child, ctx, traces) {
                    result = false;
                }
            }
            result
        }
        CriteriaNode::Any { any } => {
            if any.is_empty() {
                return false;
            }
            let mut result = false;
            for child in any {
                if eval_node(child, ctx, traces) {
                    result = true;
                }
            }
            result
        }
        CriteriaNode::None { none } => {
            let mut any_matched = false;
            for child in none {
                if eval_node(child, ctx, traces) {
                    any_matched = true;
                }
            }
            !any_matched
        }
        CriteriaNode::Predicate(leaf) => {
            let observed = ctx.get(&leaf.field).cloned().unwrap_or(Value::Null);
            let matched = eval_leaf(leaf.op, &observed, leaf.value.as_ref());
            traces.push(PredicateTrace {
                field: leaf.field.clone(),
                op: leaf.op,
                expected: leaf.value.clone(),
                observed,
                matched,
            });
            matched
        }
    }
}

fn eval_leaf(op: CriteriaOp, observed: &Value, expected: Option<&Value>) -> bool {
    match op {
        CriteriaOp::IsMissing => observed.is_null(),
        CriteriaOp::IsPresent => !observed.is_null(),
        _ if observed.is_null() => false,
        CriteriaOp::Eq => expected.is_some_and(|exp| values_equal(observed, exp)),
        CriteriaOp::Neq => expected.is_some_and(|exp| !values_equal(observed, exp)),
        CriteriaOp::Gt => compare_numbers(observed, expected).is_some_and(|o| o.is_gt()),
        CriteriaOp::Gte => compare_numbers(observed, expected).is_some_and(|o| o.is_ge()),
        CriteriaOp::Lt => compare_numbers(observed, expected).is_some_and(|o| o.is_lt()),
        CriteriaOp::Lte => compare_numbers(observed, expected).is_some_and(|o| o.is_le()),
        CriteriaOp::In => match expected {
            Some(Value::Array(items)) => items.iter().any(|item| values_equal(observed, item)),
            _ => false,
        },
        CriteriaOp::Contains => match (observed, expected) {
            (Value::String(haystack), Some(Value::String(needle))) => {
                haystack.to_lowercase().contains(&needle.to_lowercase())
            }
            (Value::Array(items), Some(needle)) => {
                items.iter().any(|item| values_equal(item, needle))
            }
            _ => false,
        },
    }
}

fn values_equal(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(na), Value::Number(nb)) => na
            .as_i64()
            .zip(nb.as_i64())
            .map(|(x, y)| x == y)
            .or_else(|| {
                na.as_f64()
                    .zip(nb.as_f64())
                    .map(|(x, y)| (x - y).abs() < f64::EPSILON)
            })
            .unwrap_or(false),
        (Value::String(sa), Value::String(sb)) => sa.eq_ignore_ascii_case(sb),
        _ => a == b,
    }
}

fn compare_numbers(observed: &Value, expected: Option<&Value>) -> Option<std::cmp::Ordering> {
    let exp = expected?;
    if let (Some(a), Some(b)) = (observed.as_i64(), exp.as_i64()) {
        return Some(a.cmp(&b));
    }
    if let (Some(a), Some(b)) = (observed.as_f64(), exp.as_f64()) {
        return a.partial_cmp(&b);
    }
    if let (Some(a), Some(b)) = (observed.as_str(), exp.as_str()) {
        return Some(a.cmp(b));
    }
    None
}

pub fn render_template(template: &str, ctx: &ContextBag) -> String {
    let mut rendered = template.to_string();
    for field in WHITELISTED_FIELDS {
        let token = format!("{{{{{field}}}}}");
        if rendered.contains(&token) {
            let replacement = match ctx.get(field) {
                Some(Value::String(s)) => s.clone(),
                Some(Value::Number(n)) => n.to_string(),
                Some(Value::Bool(b)) => b.to_string(),
                _ => String::new(),
            };
            rendered = rendered.replace(&token, &replacement);
        }
    }
    rendered
}

pub fn describe_planned_action(action: &ActionSpec, ctx: &ContextBag) -> Value {
    match action {
        ActionSpec::InAppAlert {
            severity,
            title,
            body,
            delay_minutes,
        } => json!({
            "kind": "in_app_alert",
            "severity": severity.as_str(),
            "title": render_template(title, ctx),
            "body": render_template(body, ctx),
            "delay_minutes": delay_minutes.unwrap_or(0),
        }),
        ActionSpec::CreateStaffTask {
            title,
            notes,
            priority,
            due_in_days,
            delay_minutes,
        } => json!({
            "kind": "create_staff_task",
            "title": render_template(title, ctx),
            "notes": notes.as_deref().map(|n| render_template(n, ctx)),
            "priority": priority,
            "due_in_days": due_in_days,
            "delay_minutes": delay_minutes.unwrap_or(0),
        }),
        ActionSpec::QueuePatientMessage {
            channel,
            purpose,
            template_key,
            body,
            delay_minutes,
        } => json!({
            "kind": "queue_patient_message",
            "channel": channel,
            "purpose": purpose,
            "template_key": template_key,
            "body": render_template(body, ctx),
            "delay_minutes": delay_minutes.unwrap_or(0),
        }),
        ActionSpec::GenerateDocument {
            document_kind,
            template_key,
            title,
            delay_minutes,
        } => json!({
            "kind": "generate_document",
            "document_kind": document_kind,
            "template_key": template_key,
            "title": render_template(title, ctx),
            "delay_minutes": delay_minutes.unwrap_or(0),
        }),
        ActionSpec::ProposeRecordWrite {
            proposed_action,
            summary,
            payload,
            delay_minutes,
        } => json!({
            "kind": "propose_record_write",
            "proposed_action": proposed_action,
            "summary": render_template(summary, ctx),
            "payload": payload,
            "delay_minutes": delay_minutes.unwrap_or(0),
        }),
    }
}
