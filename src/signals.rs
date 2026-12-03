//! Review signals: places where the graph suggests something is off.
//!
//! - `RemovedButCalled`: a removed (or renamed) declaration that head code
//!   still calls by its old name.
//! - `ContractChange`: a function whose signature or return type changed and
//!   that has callers; high severity when some call sites were not touched
//!   by the PR.
//! - `AddedButUnused`: a new function, method or class that nothing else in
//!   the repo calls or even mentions by name.

use std::collections::HashMap;

use crate::model::{
    CallSite, ChangeReason, DeclKind, Edge, Node, NodeState, Severity, Side, Signal, SignalKind,
};

/// How many call sites a message lists before "and N more".
const LISTED_SITES: usize = 3;

fn site_list(sites: &[&CallSite]) -> String {
    let mut sorted = sites.to_vec();
    sorted.sort_by(|a, b| (&a.path, a.line).cmp(&(&b.path, b.line)));
    let mut out: Vec<String> = sorted
        .iter()
        .take(LISTED_SITES)
        .map(|s| format!("{}:{}", s.path, s.line))
        .collect();
    if sorted.len() > LISTED_SITES {
        out.push(format!("and {} more", sorted.len() - LISTED_SITES));
    }
    out.join(", ")
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// What `compute` needs to know beyond nodes and edges.
pub struct Context<'a> {
    /// Whether the node's name appears anywhere in the searched files
    /// outside its own declaration.
    pub mentioned: &'a dyn Fn(&Node) -> bool,
    /// Whether the node is run by the runtime or a test framework.
    pub entrypoint: &'a dyn Fn(&Node) -> bool,
    /// Some files were left out of the search (`--exclude`, `--no-tests`).
    pub excluded: bool,
}

pub fn compute(nodes: &[Node], edges: &[Edge], cx: &Context<'_>) -> Vec<Signal> {
    let kinds: HashMap<&str, DeclKind> = nodes.iter().map(|n| (n.id.as_str(), n.kind)).collect();
    // Head-side call sites into each node, with the edge they belong to.
    let mut incoming: HashMap<&str, Vec<(&Edge, &CallSite)>> = HashMap::new();
    for edge in edges {
        for site in edge.call_sites.iter().filter(|s| s.side == Side::Head) {
            incoming
                .entry(edge.to.as_str())
                .or_default()
                .push((edge, site));
        }
    }
    let edge_ids = |sites: &[(&Edge, &CallSite)]| -> Vec<String> {
        let mut ids: Vec<String> = sites.iter().map(|(e, _)| e.id.clone()).collect();
        ids.dedup();
        ids
    };

    let mut out = Vec::new();
    for node in nodes.iter().filter(|n| !n.context) {
        let calls = incoming
            .get(node.id.as_str())
            .map_or(&[][..], Vec::as_slice);
        let q = &node.qualified_name;

        // Removed or renamed, but still called by the old name.
        let renamed_from = node.reasons.iter().find_map(|r| match r {
            ChangeReason::Renamed { from } => Some(from.as_str()),
            _ => None,
        });
        let stale: Vec<(&Edge, &CallSite)> = match (node.state, renamed_from) {
            (NodeState::Removed, _) => calls.to_vec(),
            (_, Some(from)) => calls
                .iter()
                .copied()
                .filter(|(_, s)| s.callee == from)
                .collect(),
            _ => Vec::new(),
        };
        if !stale.is_empty() {
            let sites: Vec<&CallSite> = stale.iter().map(|(_, s)| *s).collect();
            let message = match renamed_from {
                Some(from) if node.state != NodeState::Removed => format!(
                    "`{q}` was renamed from `{from}`, but {} the old name: {}",
                    plural(sites.len(), "call site still uses", "call sites still use"),
                    site_list(&sites)
                ),
                _ => format!(
                    "`{q}` was removed but is still called at {}",
                    site_list(&sites)
                ),
            };
            out.push(Signal {
                kind: SignalKind::RemovedButCalled,
                severity: Severity::High,
                node: node.id.clone(),
                edges: edge_ids(&stale),
                message,
            });
        }

        // Signature or return type changed, and someone calls it.
        let contract = node.state == NodeState::Modified
            && matches!(node.kind, DeclKind::Function | DeclKind::Method)
            && node.reasons.iter().any(|r| {
                matches!(
                    r,
                    ChangeReason::SignatureChanged | ChangeReason::ReturnTypeChanged
                )
            });
        if contract && !calls.is_empty() {
            let not_updated: Vec<&CallSite> = calls
                .iter()
                .map(|(_, s)| *s)
                .filter(|s| !s.line_changed)
                .collect();
            let what = if node.reasons.contains(&ChangeReason::SignatureChanged) {
                "signature"
            } else {
                "return type"
            };
            let total = plural(calls.len(), "call site", "call sites");
            let (severity, message) = if not_updated.is_empty() {
                let updated = if calls.len() == 1 {
                    "its only call site was updated in this PR".to_owned()
                } else {
                    format!("all {total} were updated in this PR")
                };
                (
                    Severity::Medium,
                    format!("`{q}` changed its {what}; {updated}"),
                )
            } else {
                (
                    Severity::High,
                    format!(
                        "`{q}` changed its {what}; {} of {total} not touched by this PR: {}",
                        not_updated.len(),
                        site_list(&not_updated)
                    ),
                )
            };
            out.push(Signal {
                kind: SignalKind::ContractChange,
                severity,
                node: node.id.clone(),
                edges: edge_ids(calls),
                message,
            });
        }

        // New, and nothing calls or mentions it.
        let declaration_only = node
            .parent
            .as_deref()
            .and_then(|p| kinds.get(p))
            .is_some_and(|k| matches!(k, DeclKind::Interface | DeclKind::Trait));
        let unused = node.state == NodeState::Added
            && matches!(
                node.kind,
                DeclKind::Function | DeclKind::Method | DeclKind::Class
            )
            && !declaration_only
            && !(cx.entrypoint)(node)
            && calls.is_empty()
            && !(cx.mentioned)(node);
        if unused {
            let caveat = if cx.excluded {
                " (excluded files were not searched)"
            } else {
                ""
            };
            out.push(Signal {
                kind: SignalKind::AddedButUnused,
                severity: if node.kind == DeclKind::Method {
                    Severity::Low
                } else {
                    Severity::Medium
                },
                node: node.id.clone(),
                edges: Vec::new(),
                message: format!(
                    "`{q}` is new, but nothing in the repo calls or mentions it{caveat}"
                ),
            });
        }
    }
    let order = |k: SignalKind| match k {
        SignalKind::RemovedButCalled => 0,
        SignalKind::ContractChange => 1,
        SignalKind::AddedButUnused => 2,
    };
    out.sort_by_key(|s| (s.severity, order(s.kind)));
    out
}
