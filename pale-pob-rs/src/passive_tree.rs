//! Embedded PoE2 1.0 passive tree graph (5,459 nodes, 153 KB zlib-compressed).
//! Decompressed lazily once on first optimizer run (0ms startup cost, fully offline-capable).

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::Read;
use std::sync::OnceLock;

use flate2::read::ZlibDecoder;
use serde::Deserialize;

const TREE_ZLIB: &[u8] = include_bytes!("../../assets/tree_1_0.zlib");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeKind {
    Small,
    AscSmall,
    Notable,
    Keystone,
    JewelSocket,
    Start,
}

impl NodeKind {
    fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::AscSmall,
            2 => Self::Notable,
            3 => Self::Keystone,
            4 => Self::JewelSocket,
            5 => Self::Start,
            _ => Self::Small,
        }
    }
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct PassiveNode {
    pub id: u32,
    pub name: String,
    pub kind: NodeKind,
    pub ascendancy: String,
    pub stats: Vec<String>,
    pub neighbors: Vec<u32>,
}

#[derive(Deserialize)]
struct RawTreeNode {
    n: String,
    k: u8,
    a: String,
    s: Vec<String>,
    c: Vec<u32>,
}

pub fn passive_tree() -> &'static HashMap<u32, PassiveNode> {
    static TREE: OnceLock<HashMap<u32, PassiveNode>> = OnceLock::new();
    TREE.get_or_init(|| {
        let mut json_str = String::new();
        ZlibDecoder::new(TREE_ZLIB)
            .read_to_string(&mut json_str)
            .expect("embedded tree_1_0.zlib decompresses cleanly");
        let raw: HashMap<String, RawTreeNode> =
            serde_json::from_str(&json_str).expect("embedded tree_1_0.zlib JSON is valid");
        raw.into_iter()
            .filter_map(|(k, v)| {
                let id = k.parse::<u32>().ok()?;
                Some((
                    id,
                    PassiveNode {
                        id,
                        name: v.n,
                        kind: NodeKind::from_u8(v.k),
                        ascendancy: v.a,
                        stats: v.s,
                        neighbors: v.c,
                    },
                ))
            })
            .collect()
    })
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct TreeSummary {
    pub total_allocated: usize,
    pub resolved_nodes: usize,
    pub notable_count: usize,
    pub keystone_count: usize,
    pub ascendancy_points: usize,
    pub allocated_notables: Vec<&'static PassiveNode>,
    pub allocated_keystones: Vec<&'static PassiveNode>,
    /// Unallocated non-ascendancy Notables, Keystones, and Jewel Sockets 1–2 steps from the tree
    pub nearby_nodes: Vec<(usize, &'static PassiveNode)>,
    /// Literal degree-1 dead-end pure attribute travel stubs (safe to prune if attributes aren't tight)
    pub dead_end_attr_stubs: Vec<&'static PassiveNode>,
}

pub fn analyze_tree(
    allocated: &[u32],
    ws1: &[u32],
    ws2: &[u32],
) -> Option<TreeSummary> {
    if allocated.is_empty() {
        return None;
    }
    let tree = passive_tree();
    let alloc_set: HashSet<u32> = allocated.iter().copied().collect();
    let ws_set: HashSet<u32> = ws1.iter().chain(ws2.iter()).copied().collect();

    let mut resolved_nodes = 0usize;
    let mut ascendancy_points = 0usize;
    let mut allocated_notables = Vec::new();
    let mut allocated_keystones = Vec::new();

    for &nid in allocated {
        let Some(node) = tree.get(&nid) else {
            continue;
        };
        resolved_nodes += 1;
        if !node.ascendancy.is_empty() {
            if node.kind != NodeKind::Start {
                ascendancy_points += 1;
            }
            continue;
        }
        match node.kind {
            NodeKind::Notable => allocated_notables.push(node),
            NodeKind::Keystone => allocated_keystones.push(node),
            _ => {}
        }
    }

    if resolved_nodes == 0 {
        return None;
    }

    // BFS 1-2 steps from all allocated non-ascendancy nodes to find nearby Notables, Keystones & Jewel Sockets
    let mut dist: HashMap<u32, usize> = HashMap::new();
    let mut q: VecDeque<u32> = VecDeque::new();
    for &nid in allocated {
        if let Some(nd) = tree.get(&nid) {
            if nd.ascendancy.is_empty() {
                dist.insert(nid, 0);
                q.push_back(nid);
            }
        }
    }
    while let Some(u) = q.pop_front() {
        let d = dist[&u];
        if d >= 2 {
            continue;
        }
        if let Some(und) = tree.get(&u) {
            for &v in &und.neighbors {
                if dist.contains_key(&v) {
                    continue;
                }
                if let Some(vnd) = tree.get(&v) {
                    if vnd.ascendancy.is_empty() {
                        dist.insert(v, d + 1);
                        q.push_back(v);
                    }
                }
            }
        }
    }

    let mut nearby_nodes: Vec<(usize, &'static PassiveNode)> = dist
        .into_iter()
        .filter_map(|(nid, d)| {
            if d == 0 || d > 2 || alloc_set.contains(&nid) {
                return None;
            }
            let nd = tree.get(&nid)?;
            if matches!(
                nd.kind,
                NodeKind::Notable | NodeKind::Keystone | NodeKind::JewelSocket
            ) {
                Some((d, nd))
            } else {
                None
            }
        })
        .collect();
    nearby_nodes.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.name.cmp(&b.1.name)));

    // Detect literal dead-end degree-1 pure "+5 Strength / Dexterity / Intelligence" travel stubs
    let mut dead_end_attr_stubs = Vec::new();
    for &nid in allocated {
        if ws_set.contains(&nid) {
            continue;
        }
        let Some(nd) = tree.get(&nid) else {
            continue;
        };
        if nd.kind != NodeKind::Small || !nd.ascendancy.is_empty() {
            continue;
        }
        let is_pure_attr = nd.name.eq_ignore_ascii_case("Attribute")
            || nd.name.eq_ignore_ascii_case("Strength")
            || nd.name.eq_ignore_ascii_case("Dexterity")
            || nd.name.eq_ignore_ascii_case("Intelligence");
        if !is_pure_attr {
            continue;
        }
        let alloc_deg = nd
            .neighbors
            .iter()
            .filter(|nb| alloc_set.contains(nb))
            .count();
        if alloc_deg == 1 {
            dead_end_attr_stubs.push(nd);
        }
    }

    Some(TreeSummary {
        total_allocated: allocated.len(),
        resolved_nodes,
        notable_count: allocated_notables.len(),
        keystone_count: allocated_keystones.len(),
        ascendancy_points,
        allocated_notables,
        allocated_keystones,
        nearby_nodes,
        dead_end_attr_stubs,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_embedded_passive_tree_loads_and_resolves_graph() {
        let tree = passive_tree();
        assert!(tree.len() > 5000, "expected 5000+ PoE2 1.0 tree nodes, got {}", tree.len());
        // Verify we can find Giant's Blood keystone and verify graph adjacency is bidirectional
        let gb = tree
            .values()
            .find(|n| n.name == "Giant's Blood" && n.kind == NodeKind::Keystone)
            .expect("Giant's Blood keystone present in PoE2 1.0 tree");
        assert!(!gb.neighbors.is_empty());
        let nb = tree.get(&gb.neighbors[0]).unwrap();
        assert!(nb.neighbors.contains(&gb.id), "adjacency must be bidirectional");

        // Analyze a tiny 2-node slice and confirm Giant's Blood appears as a 1-point nearby node
        let summary = analyze_tree(&[nb.id], &[], &[]).unwrap();
        assert_eq!(summary.total_allocated, 1);
        assert!(
            summary
                .nearby_nodes
                .iter()
                .any(|(d, n)| *d == 1 && n.name == "Giant's Blood"),
            "Giant's Blood should be 1 pt away from its neighbor"
        );
    }
}
