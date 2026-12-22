//! Structural, parameter, type, and template validation for flows.
//!
//! Validation returns structured [`ValidationProblem`] items tied to an optional
//! `node_id` and `field` with stable [`ProblemCode`] variants so the UI can
//! display localized messages directly on the offending step card and field.

use std::collections::{HashMap, HashSet, VecDeque};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::catalogue::{
    infer_input_kinds, node_outputs, step_spec, ParamSpec, ParamType, StepSpec,
};
use crate::model::{
    ErrorPolicy, Flow, FlowNode, FLOW_VERSION, MAX_AI_CALLS_CAP, MAX_AI_CHOICES, MAX_EDGES,
    MAX_NAME_LEN, MAX_NODES, MAX_RETRIES, MIN_AI_CHOICES,
};
use crate::ranges::parse_page_ranges;
use crate::template::{
    check_safe_filename_template, check_safe_folder_path, check_safe_subfolder_template,
    is_valid_id, parse_template, TemplateError, TemplateVar,
};

/// Parameter names rejected anywhere in a flow because passwords are never stored.
const FORBIDDEN_PASSWORD_PARAMS: &[&str] = &[
    "password",
    "newPassword",
    "currentPassword",
    "userPassword",
    "ownerPassword",
    "passphrase",
];

/// Reserved output port names that cannot be used as `ai.decide` choice IDs.
const RESERVED_CHOICE_IDS: &[&str] = &["unknown", "error", "main"];

/// Stable validation problem codes for the UI and CLI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProblemCode {
    UnsupportedVersion,
    InvalidFlowId,
    EmptyFlowName,
    FlowNameTooLong,
    InvalidFlowName,
    UnsafePath,
    InvalidMaxAiCalls,
    TooManyNodes,
    TooManyEdges,
    MissingTrigger,
    MultipleTriggers,
    InvalidNodeId,
    DuplicateNodeId,
    InvalidNodeName,
    NodeNameTooLong,
    InvalidPosition,
    UnknownStepKind,
    InvalidRetries,
    TriggerCannotBranch,
    DanglingEdge,
    SelfLoop,
    EdgeIntoTrigger,
    DuplicateEdge,
    UnknownOutputPort,
    IncompatibleTypes,
    CycleDetected,
    UnreachableNode,
    PasswordInFlow,
    UnknownParam,
    MissingRequiredParam,
    InvalidParamType,
    ParamOutOfRange,
    ParamTooLong,
    InvalidEnumValue,
    InvalidPageRanges,
    InvalidColor,
    InvalidTime,
    InvalidChoices,
    DuplicateChoiceId,
    ReservedChoiceId,
    IncompatibleCondition,
    InvalidTemplate,
    UnknownTemplateVar,
    TemplateStepNotUpstream,
}

/// One validation issue found in a flow.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ValidationProblem {
    pub code: ProblemCode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl ValidationProblem {
    fn flow(code: ProblemCode, field: Option<&str>, detail: Option<String>) -> Self {
        Self {
            code,
            node_id: None,
            field: field.map(str::to_string),
            detail,
        }
    }

    fn node(
        code: ProblemCode,
        node_id: &str,
        field: Option<&str>,
        detail: Option<String>,
    ) -> Self {
        Self {
            code,
            node_id: Some(node_id.to_string()),
            field: field.map(str::to_string),
            detail,
        }
    }
}

/// Validates `flow` and returns every problem found. An empty list means valid.
pub fn validate(flow: &Flow) -> Vec<ValidationProblem> {
    let mut problems = Vec::new();

    validate_flow_meta(flow, &mut problems);

    if flow.nodes.len() > MAX_NODES {
        problems.push(ValidationProblem::flow(
            ProblemCode::TooManyNodes,
            Some("nodes"),
            Some(format!("{} > {MAX_NODES}", flow.nodes.len())),
        ));
    }
    if flow.edges.len() > MAX_EDGES {
        problems.push(ValidationProblem::flow(
            ProblemCode::TooManyEdges,
            Some("edges"),
            Some(format!("{} > {MAX_EDGES}", flow.edges.len())),
        ));
    }

    // Index nodes and validate basic node metadata.
    let mut seen_ids = HashSet::new();
    let mut node_map: HashMap<&str, &FlowNode> = HashMap::new();
    let mut trigger_ids: Vec<&str> = Vec::new();

    for node in &flow.nodes {
        if !is_valid_id(&node.id) {
            problems.push(ValidationProblem::node(
                ProblemCode::InvalidNodeId,
                &node.id,
                Some("id"),
                None,
            ));
        }
        if !seen_ids.insert(node.id.as_str()) {
            problems.push(ValidationProblem::node(
                ProblemCode::DuplicateNodeId,
                &node.id,
                Some("id"),
                None,
            ));
        } else {
            node_map.insert(node.id.as_str(), node);
        }

        if let Some(ref name) = node.name {
            if name.len() > MAX_NAME_LEN {
                problems.push(ValidationProblem::node(
                    ProblemCode::NodeNameTooLong,
                    &node.id,
                    Some("name"),
                    Some(format!("{} > {MAX_NAME_LEN}", name.len())),
                ));
            }
            if has_line_control_chars(name) {
                problems.push(ValidationProblem::node(
                    ProblemCode::InvalidNodeName,
                    &node.id,
                    Some("name"),
                    None,
                ));
            }
        }

        if !node.position.x.is_finite() || !node.position.y.is_finite() {
            problems.push(ValidationProblem::node(
                ProblemCode::InvalidPosition,
                &node.id,
                Some("position"),
                None,
            ));
        }

        if node.retries > MAX_RETRIES {
            problems.push(ValidationProblem::node(
                ProblemCode::InvalidRetries,
                &node.id,
                Some("retries"),
                Some(format!("{} > {MAX_RETRIES}", node.retries)),
            ));
        }

        match step_spec(&node.kind) {
            Some(spec) => {
                if spec.is_trigger() {
                    trigger_ids.push(node.id.as_str());
                    if node.on_error == ErrorPolicy::Branch {
                        problems.push(ValidationProblem::node(
                            ProblemCode::TriggerCannotBranch,
                            &node.id,
                            Some("onError"),
                            None,
                        ));
                    }
                }
            }
            None => {
                problems.push(ValidationProblem::node(
                    ProblemCode::UnknownStepKind,
                    &node.id,
                    Some("kind"),
                    Some(node.kind.clone()),
                ));
            }
        }
    }

    // Trigger cardinality check.
    if trigger_ids.is_empty() {
        problems.push(ValidationProblem::flow(
            ProblemCode::MissingTrigger,
            Some("nodes"),
            None,
        ));
    } else if trigger_ids.len() > 1 {
        for extra in &trigger_ids[1..] {
            problems.push(ValidationProblem::node(
                ProblemCode::MultipleTriggers,
                extra,
                None,
                None,
            ));
        }
    }

    // Infer item kinds across the graph before validating edges and outputs.
    let inferred_inputs = infer_input_kinds(flow);

    // Validate edges and build adjacency for cycle / reachability / ancestor checks.
    let mut seen_edges: HashSet<(&str, &str, &str)> = HashSet::new();
    let mut adj: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut rev_adj: HashMap<&str, Vec<&str>> = HashMap::new();

    for edge in &flow.edges {
        let src = node_map.get(edge.from.as_str()).copied();
        let dst = node_map.get(edge.to.as_str()).copied();

        if src.is_none() || dst.is_none() {
            let missing = if src.is_none() { &edge.from } else { &edge.to };
            problems.push(ValidationProblem::flow(
                ProblemCode::DanglingEdge,
                Some("edges"),
                Some(format!("{} -> {} (missing '{}')", edge.from, edge.to, missing)),
            ));
            continue;
        }

        let src = src.unwrap();
        let dst = dst.unwrap();

        if edge.from == edge.to {
            problems.push(ValidationProblem::node(
                ProblemCode::SelfLoop,
                &edge.from,
                Some("edges"),
                None,
            ));
            continue;
        }

        if !seen_edges.insert((edge.from.as_str(), edge.output.as_str(), edge.to.as_str())) {
            problems.push(ValidationProblem::node(
                ProblemCode::DuplicateEdge,
                &edge.from,
                Some("edges"),
                Some(format!("{}:{} -> {}", edge.from, edge.output, edge.to)),
            ));
            continue;
        }

        let dst_spec = step_spec(&dst.kind);
        if dst_spec.is_some_and(StepSpec::is_trigger) {
            problems.push(ValidationProblem::node(
                ProblemCode::EdgeIntoTrigger,
                &edge.to,
                Some("edges"),
                Some(format!("from '{}'", edge.from)),
            ));
        }

        if step_spec(&src.kind).is_some() {
            let src_in = inferred_inputs
                .get(&src.id)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let ports = node_outputs(src, src_in);
            match ports.iter().find(|p| p.id == edge.output) {
                None => {
                    problems.push(ValidationProblem::node(
                        ProblemCode::UnknownOutputPort,
                        &edge.from,
                        Some("edges"),
                        Some(edge.output.clone()),
                    ));
                }
                Some(port) => {
                    if let Some(dspec) = dst_spec {
                        if !dspec.is_trigger()
                            && !port
                                .produces
                                .iter()
                                .any(|k| dspec.input.accepts.contains(k))
                        {
                            problems.push(ValidationProblem::node(
                                ProblemCode::IncompatibleTypes,
                                &edge.to,
                                Some("edges"),
                                Some(format!("from '{}:{}'", edge.from, edge.output)),
                            ));
                        }
                    }
                }
            }
        }

        adj.entry(src.id.as_str()).or_default().push(dst.id.as_str());
        rev_adj
            .entry(dst.id.as_str())
            .or_default()
            .push(src.id.as_str());
    }

    // Cycle detection via Kahn's algorithm.
    let cycle_nodes = find_cycle_nodes(&node_map, &adj);
    for id in &cycle_nodes {
        problems.push(ValidationProblem::node(
            ProblemCode::CycleDetected,
            id,
            None,
            None,
        ));
    }

    // Reachability check from the trigger (when there is a valid trigger).
    if let Some(&trigger_id) = trigger_ids.first() {
        let reachable = reachable_from(trigger_id, &adj);
        for node in &flow.nodes {
            if !reachable.contains(node.id.as_str())
                && !trigger_ids.contains(&node.id.as_str())
                && !cycle_nodes.contains(&node.id)
            {
                problems.push(ValidationProblem::node(
                    ProblemCode::UnreachableNode,
                    &node.id,
                    None,
                    None,
                ));
            }
        }
    }

    // Validate parameters and templates on every node.
    for node in &flow.nodes {
        let Some(spec) = step_spec(&node.kind) else {
            // Still check for forbidden password fields even on unknown kinds.
            check_forbidden_passwords(node, &mut problems);
            continue;
        };
        let ancestors = strict_ancestors(node.id.as_str(), &rev_adj);
        validate_node_params(node, spec, &node_map, &ancestors, &mut problems);
    }

    problems
}

/// Convenience helper: returns `true` when `validate(flow)` reports no problems.
pub fn is_valid(flow: &Flow) -> bool {
    validate(flow).is_empty()
}

fn validate_flow_meta(flow: &Flow, problems: &mut Vec<ValidationProblem>) {
    if flow.v != FLOW_VERSION {
        problems.push(ValidationProblem::flow(
            ProblemCode::UnsupportedVersion,
            Some("v"),
            Some(flow.v.to_string()),
        ));
    }

    if !is_valid_id(&flow.id) {
        problems.push(ValidationProblem::flow(
            ProblemCode::InvalidFlowId,
            Some("id"),
            Some(flow.id.clone()),
        ));
    }

    let trimmed = flow.name.trim();
    if trimmed.is_empty() {
        problems.push(ValidationProblem::flow(
            ProblemCode::EmptyFlowName,
            Some("name"),
            None,
        ));
    } else if flow.name.len() > MAX_NAME_LEN {
        problems.push(ValidationProblem::flow(
            ProblemCode::FlowNameTooLong,
            Some("name"),
            Some(format!("{} > {MAX_NAME_LEN}", flow.name.len())),
        ));
    } else if has_line_control_chars(&flow.name) {
        problems.push(ValidationProblem::flow(
            ProblemCode::InvalidFlowName,
            Some("name"),
            None,
        ));
    }

    if let Some(ref folder) = flow.output_folder {
        if let Err(err) = check_safe_folder_path(folder) {
            problems.push(ValidationProblem::flow(
                ProblemCode::UnsafePath,
                Some("outputFolder"),
                Some(err.to_string()),
            ));
        }
    }

    if let Some(limit) = flow.max_ai_calls {
        if limit == 0 || limit > MAX_AI_CALLS_CAP {
            problems.push(ValidationProblem::flow(
                ProblemCode::InvalidMaxAiCalls,
                Some("maxAiCalls"),
                Some(format!("{limit} not in 1..={MAX_AI_CALLS_CAP}")),
            ));
        }
    }
}

fn check_forbidden_passwords(node: &FlowNode, problems: &mut Vec<ValidationProblem>) {
    for key in node.params.keys() {
        if FORBIDDEN_PASSWORD_PARAMS
            .iter()
            .any(|p| p.eq_ignore_ascii_case(key))
        {
            problems.push(ValidationProblem::node(
                ProblemCode::PasswordInFlow,
                &node.id,
                Some(key),
                None,
            ));
        }
    }
}

fn validate_node_params(
    node: &FlowNode,
    spec: &StepSpec,
    node_map: &HashMap<&str, &FlowNode>,
    ancestors: &HashSet<&str>,
    problems: &mut Vec<ValidationProblem>,
) {
    // Reject password parameters and unknown parameters.
    for key in node.params.keys() {
        if FORBIDDEN_PASSWORD_PARAMS
            .iter()
            .any(|p| p.eq_ignore_ascii_case(key))
        {
            problems.push(ValidationProblem::node(
                ProblemCode::PasswordInFlow,
                &node.id,
                Some(key),
                None,
            ));
            continue;
        }
        if spec.param(key).is_none() {
            problems.push(ValidationProblem::node(
                ProblemCode::UnknownParam,
                &node.id,
                Some(key),
                None,
            ));
        }
    }

    // Validate each defined parameter on this step.
    for param in spec.params {
        if let Some(cond) = param.visible_when {
            let active_val = effective_str_param(node, spec, cond.param);
            if active_val != Some(cond.equals) {
                continue;
            }
        }

        let raw = node.params.get(param.name);
        let value = match raw {
            Some(Value::Null) | None => {
                if param.required {
                    problems.push(ValidationProblem::node(
                        ProblemCode::MissingRequiredParam,
                        &node.id,
                        Some(param.name),
                        None,
                    ));
                }
                continue;
            }
            Some(v) => v,
        };

        validate_param_value(node, param, value, node_map, ancestors, problems);
    }

    // Step-specific cross-field checks.
    validate_step_specific_params(node, spec, problems);
}

fn effective_str_param<'a>(node: &'a FlowNode, spec: &StepSpec, name: &str) -> Option<&'a str> {
    if let Some(s) = node.params.get(name).and_then(Value::as_str) {
        return Some(s);
    }
    match spec.param(name).map(|p| p.default) {
        Some(crate::catalogue::ParamDefault::Str(s)) => Some(s),
        _ => None,
    }
}

fn validate_param_value(
    node: &FlowNode,
    param: &ParamSpec,
    value: &Value,
    node_map: &HashMap<&str, &FlowNode>,
    ancestors: &HashSet<&str>,
    problems: &mut Vec<ValidationProblem>,
) {
    match param.kind {
        ParamType::String | ParamType::Multiline => {
            let Some(s) = value.as_str() else {
                problems.push(ValidationProblem::node(
                    ProblemCode::InvalidParamType,
                    &node.id,
                    Some(param.name),
                    Some("expected string".to_string()),
                ));
                return;
            };
            if param.required && s.trim().is_empty() {
                problems.push(ValidationProblem::node(
                    ProblemCode::MissingRequiredParam,
                    &node.id,
                    Some(param.name),
                    None,
                ));
                return;
            }
            if let Some(max_len) = param.max_length {
                if s.len() > max_len {
                    problems.push(ValidationProblem::node(
                        ProblemCode::ParamTooLong,
                        &node.id,
                        Some(param.name),
                        Some(format!("{} > {max_len}", s.len())),
                    ));
                }
            }
            let bad_ctrl = if param.kind == ParamType::Multiline {
                has_multiline_control_chars(s)
            } else {
                has_line_control_chars(s)
            };
            if bad_ctrl {
                problems.push(ValidationProblem::node(
                    ProblemCode::InvalidParamType,
                    &node.id,
                    Some(param.name),
                    Some("contains control characters".to_string()),
                ));
            }
            if param.supports_templates {
                validate_template_field(node, param.name, s, node_map, ancestors, problems);
            }
        }
        ParamType::Path => {
            let Some(s) = value.as_str() else {
                problems.push(ValidationProblem::node(
                    ProblemCode::InvalidParamType,
                    &node.id,
                    Some(param.name),
                    Some("expected path string".to_string()),
                ));
                return;
            };
            if param.required && s.trim().is_empty() {
                problems.push(ValidationProblem::node(
                    ProblemCode::MissingRequiredParam,
                    &node.id,
                    Some(param.name),
                    None,
                ));
                return;
            }
            if let Some(max_len) = param.max_length {
                if s.len() > max_len {
                    problems.push(ValidationProblem::node(
                        ProblemCode::ParamTooLong,
                        &node.id,
                        Some(param.name),
                        Some(format!("{} > {max_len}", s.len())),
                    ));
                }
            }
            if let Err(err) = check_safe_folder_path(s) {
                problems.push(ValidationProblem::node(
                    ProblemCode::UnsafePath,
                    &node.id,
                    Some(param.name),
                    Some(err.to_string()),
                ));
            }
        }
        ParamType::Filename => {
            let Some(s) = value.as_str() else {
                problems.push(ValidationProblem::node(
                    ProblemCode::InvalidParamType,
                    &node.id,
                    Some(param.name),
                    Some("expected filename string".to_string()),
                ));
                return;
            };
            if param.required && s.trim().is_empty() {
                problems.push(ValidationProblem::node(
                    ProblemCode::MissingRequiredParam,
                    &node.id,
                    Some(param.name),
                    None,
                ));
                return;
            }
            if let Some(max_len) = param.max_length {
                if s.len() > max_len {
                    problems.push(ValidationProblem::node(
                        ProblemCode::ParamTooLong,
                        &node.id,
                        Some(param.name),
                        Some(format!("{} > {max_len}", s.len())),
                    ));
                }
            }
            if let Err(err) = check_safe_filename_template(s) {
                problems.push(ValidationProblem::node(
                    ProblemCode::UnsafePath,
                    &node.id,
                    Some(param.name),
                    Some(err.to_string()),
                ));
            }
            if param.supports_templates {
                validate_template_field(node, param.name, s, node_map, ancestors, problems);
            }
        }
        ParamType::Subfolder => {
            let Some(s) = value.as_str() else {
                problems.push(ValidationProblem::node(
                    ProblemCode::InvalidParamType,
                    &node.id,
                    Some(param.name),
                    Some("expected subfolder string".to_string()),
                ));
                return;
            };
            if let Some(max_len) = param.max_length {
                if s.len() > max_len {
                    problems.push(ValidationProblem::node(
                        ProblemCode::ParamTooLong,
                        &node.id,
                        Some(param.name),
                        Some(format!("{} > {max_len}", s.len())),
                    ));
                }
            }
            if let Err(err) = check_safe_subfolder_template(s) {
                problems.push(ValidationProblem::node(
                    ProblemCode::UnsafePath,
                    &node.id,
                    Some(param.name),
                    Some(err.to_string()),
                ));
            }
            if param.supports_templates {
                validate_template_field(node, param.name, s, node_map, ancestors, problems);
            }
        }
        ParamType::Integer => {
            let Some(n) = value.as_i64() else {
                problems.push(ValidationProblem::node(
                    ProblemCode::InvalidParamType,
                    &node.id,
                    Some(param.name),
                    Some("expected integer".to_string()),
                ));
                return;
            };
            let nf = n as f64;
            if param.min.is_some_and(|m| nf < m) || param.max.is_some_and(|m| nf > m) {
                problems.push(ValidationProblem::node(
                    ProblemCode::ParamOutOfRange,
                    &node.id,
                    Some(param.name),
                    Some(n.to_string()),
                ));
            }
        }
        ParamType::Number => {
            let Some(n) = value.as_f64() else {
                problems.push(ValidationProblem::node(
                    ProblemCode::InvalidParamType,
                    &node.id,
                    Some(param.name),
                    Some("expected number".to_string()),
                ));
                return;
            };
            if !n.is_finite()
                || param.min.is_some_and(|m| n < m)
                || param.max.is_some_and(|m| n > m)
            {
                problems.push(ValidationProblem::node(
                    ProblemCode::ParamOutOfRange,
                    &node.id,
                    Some(param.name),
                    Some(n.to_string()),
                ));
            }
        }
        ParamType::Boolean => {
            if !value.is_boolean() {
                problems.push(ValidationProblem::node(
                    ProblemCode::InvalidParamType,
                    &node.id,
                    Some(param.name),
                    Some("expected boolean".to_string()),
                ));
            }
        }
        ParamType::Enum => {
            let Some(s) = value.as_str() else {
                problems.push(ValidationProblem::node(
                    ProblemCode::InvalidParamType,
                    &node.id,
                    Some(param.name),
                    Some("expected string".to_string()),
                ));
                return;
            };
            if !param.enum_values.contains(&s) {
                problems.push(ValidationProblem::node(
                    ProblemCode::InvalidEnumValue,
                    &node.id,
                    Some(param.name),
                    Some(s.to_string()),
                ));
            }
        }
        ParamType::StringList => {
            let Some(arr) = value.as_array() else {
                problems.push(ValidationProblem::node(
                    ProblemCode::InvalidParamType,
                    &node.id,
                    Some(param.name),
                    Some("expected array of strings".to_string()),
                ));
                return;
            };
            let len = arr.len() as f64;
            if param.min.is_some_and(|m| len < m) || param.max.is_some_and(|m| len > m) {
                problems.push(ValidationProblem::node(
                    ProblemCode::ParamOutOfRange,
                    &node.id,
                    Some(param.name),
                    Some(arr.len().to_string()),
                ));
                return;
            }
            for item in arr {
                let Some(s) = item.as_str() else {
                    problems.push(ValidationProblem::node(
                        ProblemCode::InvalidParamType,
                        &node.id,
                        Some(param.name),
                        Some("expected string item".to_string()),
                    ));
                    break;
                };
                if param.max_length.is_some_and(|m| s.len() > m) {
                    problems.push(ValidationProblem::node(
                        ProblemCode::ParamTooLong,
                        &node.id,
                        Some(param.name),
                        Some(s.to_string()),
                    ));
                    break;
                }
                if !param.enum_values.is_empty() && !param.enum_values.contains(&s) {
                    problems.push(ValidationProblem::node(
                        ProblemCode::InvalidEnumValue,
                        &node.id,
                        Some(param.name),
                        Some(s.to_string()),
                    ));
                    break;
                }
            }
        }
        ParamType::ChoiceList => {
            validate_choice_list(node, param, value, problems);
        }
        ParamType::PageRanges => {
            let Some(s) = value.as_str() else {
                problems.push(ValidationProblem::node(
                    ProblemCode::InvalidParamType,
                    &node.id,
                    Some(param.name),
                    Some("expected page range string".to_string()),
                ));
                return;
            };
            if s.trim().is_empty() {
                if param.required {
                    problems.push(ValidationProblem::node(
                        ProblemCode::MissingRequiredParam,
                        &node.id,
                        Some(param.name),
                        None,
                    ));
                }
                return;
            }
            if param.max_length.is_some_and(|m| s.len() > m) {
                problems.push(ValidationProblem::node(
                    ProblemCode::ParamTooLong,
                    &node.id,
                    Some(param.name),
                    Some(format!("{} > {}", s.len(), param.max_length.unwrap())),
                ));
                return;
            }
            if let Err(err) = parse_page_ranges(s) {
                problems.push(ValidationProblem::node(
                    ProblemCode::InvalidPageRanges,
                    &node.id,
                    Some(param.name),
                    Some(err.to_string()),
                ));
            }
        }
        ParamType::Color => {
            let Some(s) = value.as_str() else {
                problems.push(ValidationProblem::node(
                    ProblemCode::InvalidParamType,
                    &node.id,
                    Some(param.name),
                    Some("expected #RRGGBB color".to_string()),
                ));
                return;
            };
            if !is_hex_color(s) {
                problems.push(ValidationProblem::node(
                    ProblemCode::InvalidColor,
                    &node.id,
                    Some(param.name),
                    Some(s.to_string()),
                ));
            }
        }
        ParamType::TimeHm => {
            let Some(s) = value.as_str() else {
                problems.push(ValidationProblem::node(
                    ProblemCode::InvalidParamType,
                    &node.id,
                    Some(param.name),
                    Some("expected HH:MM".to_string()),
                ));
                return;
            };
            if !is_valid_time_hm(s) {
                problems.push(ValidationProblem::node(
                    ProblemCode::InvalidTime,
                    &node.id,
                    Some(param.name),
                    Some(s.to_string()),
                ));
            }
        }
    }
}

fn validate_choice_list(
    node: &FlowNode,
    param: &ParamSpec,
    value: &Value,
    problems: &mut Vec<ValidationProblem>,
) {
    let Some(arr) = value.as_array() else {
        problems.push(ValidationProblem::node(
            ProblemCode::InvalidChoices,
            &node.id,
            Some(param.name),
            Some("expected array of { id, label }".to_string()),
        ));
        return;
    };

    if arr.len() < MIN_AI_CHOICES || arr.len() > MAX_AI_CHOICES {
        problems.push(ValidationProblem::node(
            ProblemCode::InvalidChoices,
            &node.id,
            Some(param.name),
            Some(format!(
                "expected {MIN_AI_CHOICES}..={MAX_AI_CHOICES} choices, got {}",
                arr.len()
            )),
        ));
        return;
    }

    let mut seen = HashSet::new();
    for entry in arr {
        let Some(obj) = entry.as_object() else {
            problems.push(ValidationProblem::node(
                ProblemCode::InvalidChoices,
                &node.id,
                Some(param.name),
                Some("each choice must be an object".to_string()),
            ));
            return;
        };
        let Some(id) = obj.get("id").and_then(Value::as_str) else {
            problems.push(ValidationProblem::node(
                ProblemCode::InvalidChoices,
                &node.id,
                Some(param.name),
                Some("choice missing string 'id'".to_string()),
            ));
            return;
        };
        let Some(label) = obj.get("label").and_then(Value::as_str) else {
            problems.push(ValidationProblem::node(
                ProblemCode::InvalidChoices,
                &node.id,
                Some(param.name),
                Some("choice missing string 'label'".to_string()),
            ));
            return;
        };

        if !is_valid_id(id) {
            problems.push(ValidationProblem::node(
                ProblemCode::InvalidChoices,
                &node.id,
                Some(param.name),
                Some(format!("invalid choice id '{id}'")),
            ));
        } else if RESERVED_CHOICE_IDS.contains(&id) {
            problems.push(ValidationProblem::node(
                ProblemCode::ReservedChoiceId,
                &node.id,
                Some(param.name),
                Some(id.to_string()),
            ));
        } else if !seen.insert(id) {
            problems.push(ValidationProblem::node(
                ProblemCode::DuplicateChoiceId,
                &node.id,
                Some(param.name),
                Some(id.to_string()),
            ));
        }

        if label.trim().is_empty()
            || param.max_length.is_some_and(|m| label.len() > m)
            || has_line_control_chars(label)
        {
            problems.push(ValidationProblem::node(
                ProblemCode::InvalidChoices,
                &node.id,
                Some(param.name),
                Some(format!("invalid label for choice '{id}'")),
            ));
        }
    }
}

fn validate_step_specific_params(
    node: &FlowNode,
    spec: &StepSpec,
    problems: &mut Vec<ValidationProblem>,
) {
    match node.kind.as_str() {
        "pdf.split" => {
            if effective_str_param(node, spec, "mode") == Some("ranges") {
                let empty = node
                    .params
                    .get("ranges")
                    .and_then(Value::as_str)
                    .map(|s| s.trim().is_empty())
                    .unwrap_or(true);
                if empty {
                    problems.push(ValidationProblem::node(
                        ProblemCode::MissingRequiredParam,
                        &node.id,
                        Some("ranges"),
                        None,
                    ));
                }
            }
        }
        "pdf.watermark" => match effective_str_param(node, spec, "mode") {
            Some("text") => {
                let empty = node
                    .params
                    .get("text")
                    .and_then(Value::as_str)
                    .map(|s| s.trim().is_empty())
                    .unwrap_or(true);
                if empty {
                    problems.push(ValidationProblem::node(
                        ProblemCode::MissingRequiredParam,
                        &node.id,
                        Some("text"),
                        None,
                    ));
                }
            }
            Some("image") => {
                let empty = node
                    .params
                    .get("image")
                    .and_then(Value::as_str)
                    .map(|s| s.trim().is_empty())
                    .unwrap_or(true);
                if empty {
                    problems.push(ValidationProblem::node(
                        ProblemCode::MissingRequiredParam,
                        &node.id,
                        Some("image"),
                        None,
                    ));
                }
            }
            _ => {}
        },
        "logic.if" => {
            let field = effective_str_param(node, spec, "field");
            let op = effective_str_param(node, spec, "op");
            let val = node.params.get("value").and_then(Value::as_str);

            match (field, op) {
                (Some("type"), Some(op)) => {
                    if !matches!(op, "equals" | "not_equals") {
                        problems.push(ValidationProblem::node(
                            ProblemCode::IncompatibleCondition,
                            &node.id,
                            Some("op"),
                            Some(format!("operator '{op}' does not apply to 'type'")),
                        ));
                    }
                    if let Some(v) = val {
                        if !v.contains("{{") && !matches!(v, "pdf" | "note" | "text") {
                            problems.push(ValidationProblem::node(
                                ProblemCode::IncompatibleCondition,
                                &node.id,
                                Some("value"),
                                Some(format!("expected pdf, note, or text; got '{v}'")),
                            ));
                        }
                    }
                }
                (Some("pages" | "size"), Some(op)) => {
                    if !matches!(op, "equals" | "not_equals" | "gt" | "gte" | "lt" | "lte") {
                        problems.push(ValidationProblem::node(
                            ProblemCode::IncompatibleCondition,
                            &node.id,
                            Some("op"),
                            Some(format!("operator '{op}' does not apply to numeric field")),
                        ));
                    }
                    if let Some(v) = val {
                        if !v.contains("{{") && v.trim().parse::<u64>().is_err() {
                            problems.push(ValidationProblem::node(
                                ProblemCode::IncompatibleCondition,
                                &node.id,
                                Some("value"),
                                Some(format!("expected non-negative integer; got '{v}'")),
                            ));
                        }
                    }
                }
                (Some("name" | "text"), Some(op))
                    if !matches!(
                        op,
                        "contains"
                            | "not_contains"
                            | "starts_with"
                            | "ends_with"
                            | "equals"
                            | "not_equals"
                    ) => {
                        problems.push(ValidationProblem::node(
                            ProblemCode::IncompatibleCondition,
                            &node.id,
                            Some("op"),
                            Some(format!("operator '{op}' does not apply to text field")),
                        ));
                    }
                _ => {}
            }
        }
        _ => {}
    }
}

fn validate_template_field(
    node: &FlowNode,
    field: &str,
    text: &str,
    node_map: &HashMap<&str, &FlowNode>,
    ancestors: &HashSet<&str>,
    problems: &mut Vec<ValidationProblem>,
) {
    match parse_template(text) {
        Ok(segments) => {
            for seg in segments {
                if let crate::template::TemplateSegment::Var(TemplateVar::StepResponse(step_id)) =
                    seg
                {
                    if !node_map.contains_key(step_id.as_str()) {
                        problems.push(ValidationProblem::node(
                            ProblemCode::UnknownTemplateVar,
                            &node.id,
                            Some(field),
                            Some(format!("step.{step_id}")),
                        ));
                    } else if !ancestors.contains(step_id.as_str()) {
                        problems.push(ValidationProblem::node(
                            ProblemCode::TemplateStepNotUpstream,
                            &node.id,
                            Some(field),
                            Some(format!("step.{step_id}")),
                        ));
                    }
                }
            }
        }
        Err(TemplateError::UnknownVariable(var)) => {
            problems.push(ValidationProblem::node(
                ProblemCode::UnknownTemplateVar,
                &node.id,
                Some(field),
                Some(var),
            ));
        }
        Err(err) => {
            problems.push(ValidationProblem::node(
                ProblemCode::InvalidTemplate,
                &node.id,
                Some(field),
                Some(err.to_string()),
            ));
        }
    }
}

fn find_cycle_nodes(
    node_map: &HashMap<&str, &FlowNode>,
    adj: &HashMap<&str, Vec<&str>>,
) -> Vec<String> {
    let mut in_degree: HashMap<&str, usize> = node_map.keys().map(|&id| (id, 0)).collect();
    for targets in adj.values() {
        for &t in targets {
            if let Some(deg) = in_degree.get_mut(t) {
                *deg += 1;
            }
        }
    }

    let mut queue: VecDeque<&str> = in_degree
        .iter()
        .filter(|(_, &deg)| deg == 0)
        .map(|(&id, _)| id)
        .collect();

    let mut visited = 0usize;
    while let Some(u) = queue.pop_front() {
        visited += 1;
        if let Some(targets) = adj.get(u) {
            for &v in targets {
                if let Some(deg) = in_degree.get_mut(v) {
                    *deg -= 1;
                    if *deg == 0 {
                        queue.push_back(v);
                    }
                }
            }
        }
    }

    if visited == node_map.len() {
        return Vec::new();
    }

    let mut stuck: Vec<String> = in_degree
        .into_iter()
        .filter(|(_, deg)| *deg > 0)
        .map(|(id, _)| id.to_string())
        .collect();
    stuck.sort();
    stuck
}

fn reachable_from<'a>(start: &'a str, adj: &HashMap<&'a str, Vec<&'a str>>) -> HashSet<&'a str> {
    let mut visited = HashSet::new();
    let mut queue = VecDeque::new();
    visited.insert(start);
    queue.push_back(start);
    while let Some(cur) = queue.pop_front() {
        if let Some(nexts) = adj.get(cur) {
            for &n in nexts {
                if visited.insert(n) {
                    queue.push_back(n);
                }
            }
        }
    }
    visited
}

fn strict_ancestors<'a>(
    node_id: &'a str,
    rev_adj: &HashMap<&'a str, Vec<&'a str>>,
) -> HashSet<&'a str> {
    let mut visited = HashSet::new();
    let mut queue = VecDeque::new();
    if let Some(parents) = rev_adj.get(node_id) {
        for &p in parents {
            if p != node_id && visited.insert(p) {
                queue.push_back(p);
            }
        }
    }
    while let Some(cur) = queue.pop_front() {
        if let Some(parents) = rev_adj.get(cur) {
            for &p in parents {
                if p != node_id && visited.insert(p) {
                    queue.push_back(p);
                }
            }
        }
    }
    visited
}

fn has_line_control_chars(s: &str) -> bool {
    s.chars().any(|c| c == '\0' || (c as u32) < 0x20 || c == '\x7f')
}

fn has_multiline_control_chars(s: &str) -> bool {
    s.chars().any(|c| {
        c == '\0' || c == '\x7f' || ((c as u32) < 0x20 && !matches!(c, '\n' | '\r' | '\t'))
    })
}

fn is_hex_color(s: &str) -> bool {
    let bytes = s.as_bytes();
    bytes.len() == 7
        && bytes[0] == b'#'
        && bytes[1..].iter().all(|b| b.is_ascii_hexdigit())
}

fn is_valid_time_hm(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.len() != 5 || bytes[2] != b':' {
        return false;
    }
    let Ok(hour) = s[0..2].parse::<u8>() else {
        return false;
    };
    let Ok(min) = s[3..5].parse::<u8>() else {
        return false;
    };
    hour < 24 && min < 60
}
