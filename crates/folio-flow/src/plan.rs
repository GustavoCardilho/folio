//! Topological run planning for validated flows.
//!
//! Produces a deterministic execution order where every predecessor settles
//! before any downstream step runs, and preserves exact edge order for joining
//! multiple incoming edges.

use std::collections::{BTreeSet, HashMap, HashSet};

use crate::catalogue::step_spec;
use crate::model::{Edge, Flow};
use crate::validate::{validate, ValidationProblem};

/// Error returned when a flow cannot be planned for execution.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PlanError {
    #[error("flow has {} validation problem(s)", .0.len())]
    InvalidFlow(Vec<ValidationProblem>),
}

/// Deterministic execution plan for a single flow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunPlan {
    /// ID of the single trigger node.
    pub trigger_id: String,
    /// Node IDs in topological execution order, starting with `trigger_id`.
    pub order: Vec<String>,
    /// Incoming edges per node, in the exact order they appear in `flow.edges`.
    pub incoming: HashMap<String, Vec<Edge>>,
    /// Outgoing edges per node, in the exact order they appear in `flow.edges`.
    pub outgoing: HashMap<String, Vec<Edge>>,
    /// Set of `(node_id, output_port)` pairs that have at least one outgoing edge.
    connected_ports: HashSet<(String, String)>,
}

impl RunPlan {
    /// Returns true if `(node_id, output_port)` has any downstream edge attached.
    pub fn has_outgoing_on(&self, node_id: &str, output_port: &str) -> bool {
        self.connected_ports
            .contains(&(node_id.to_string(), output_port.to_string()))
    }

    /// Returns incoming edges for `node_id` in flow edge order.
    pub fn incoming_edges(&self, node_id: &str) -> &[Edge] {
        self.incoming.get(node_id).map(Vec::as_slice).unwrap_or(&[])
    }

    /// Returns outgoing edges for `node_id` in flow edge order.
    pub fn outgoing_edges(&self, node_id: &str) -> &[Edge] {
        self.outgoing.get(node_id).map(Vec::as_slice).unwrap_or(&[])
    }
}

/// Validates `flow` and builds a deterministic topological [`RunPlan`].
pub fn plan(flow: &Flow) -> Result<RunPlan, PlanError> {
    let problems = validate(flow);
    if !problems.is_empty() {
        return Err(PlanError::InvalidFlow(problems));
    }

    let index_by_id: HashMap<&str, usize> = flow
        .nodes
        .iter()
        .enumerate()
        .map(|(idx, n)| (n.id.as_str(), idx))
        .collect();

    let trigger_id = flow
        .nodes
        .iter()
        .find(|n| step_spec(&n.kind).is_some_and(|s| s.is_trigger()))
        .expect("validated flow has exactly one trigger")
        .id
        .clone();

    let mut incoming: HashMap<String, Vec<Edge>> = flow
        .nodes
        .iter()
        .map(|n| (n.id.clone(), Vec::new()))
        .collect();
    let mut outgoing: HashMap<String, Vec<Edge>> = flow
        .nodes
        .iter()
        .map(|n| (n.id.clone(), Vec::new()))
        .collect();
    let mut connected_ports: HashSet<(String, String)> = HashSet::new();

    // Count distinct predecessor nodes (not parallel multi-port edges) for Kahn's in-degree.
    let mut pred_sets: HashMap<&str, HashSet<&str>> = flow
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), HashSet::new()))
        .collect();
    let mut succ_sets: HashMap<&str, Vec<&str>> = flow
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), Vec::new()))
        .collect();

    for edge in &flow.edges {
        incoming
            .entry(edge.to.clone())
            .or_default()
            .push(edge.clone());
        outgoing
            .entry(edge.from.clone())
            .or_default()
            .push(edge.clone());
        connected_ports.insert((edge.from.clone(), edge.output.clone()));

        if pred_sets
            .get_mut(edge.to.as_str())
            .is_some_and(|s| s.insert(edge.from.as_str()))
        {
            succ_sets
                .entry(edge.from.as_str())
                .or_default()
                .push(edge.to.as_str());
        }
    }

    let mut in_degree: HashMap<&str, usize> = pred_sets
        .iter()
        .map(|(&id, preds)| (id, preds.len()))
        .collect();

    // Use a BTreeSet keyed by original node index for deterministic tie-breaking.
    let mut ready: BTreeSet<(usize, &str)> = in_degree
        .iter()
        .filter(|(_, &deg)| deg == 0)
        .map(|(&id, _)| (index_by_id[id], id))
        .collect();

    let mut order = Vec::with_capacity(flow.nodes.len());
    while let Some((_, u)) = ready.pop_first() {
        order.push(u.to_string());
        if let Some(succs) = succ_sets.get(u) {
            for &v in succs {
                if let Some(deg) = in_degree.get_mut(v) {
                    *deg -= 1;
                    if *deg == 0 {
                        ready.insert((index_by_id[v], v));
                    }
                }
            }
        }
    }

    Ok(RunPlan {
        trigger_id,
        order,
        incoming,
        outgoing,
        connected_ports,
    })
}
