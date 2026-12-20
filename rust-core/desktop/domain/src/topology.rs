//! Process forest construction, traversal and subtree aggregation.
use crate::{ProcessIdentity, ProcessRecord};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// Parent links of one sample, shared between metric-only samples of the
/// same topology.
#[derive(Debug, Default)]
pub struct ProcessTopology {
    pub version: Option<u64>,
    parent_by_identity: HashMap<ProcessIdentity, Option<ProcessIdentity>>,
    children_by_parent: HashMap<Option<ProcessIdentity>, Vec<ProcessIdentity>>,
}

impl ProcessTopology {
    pub fn new(
        version: Option<u64>,
        mut parents: HashMap<ProcessIdentity, Option<ProcessIdentity>>,
        order: &[ProcessIdentity],
    ) -> Self {
        let mut seen = HashSet::with_capacity(parents.len());
        break_cycles(&mut parents, &mut seen);
        seen.clear();
        let mut children_by_parent: HashMap<Option<ProcessIdentity>, Vec<ProcessIdentity>> =
            HashMap::new();
        for identity in order {
            if seen.insert(*identity)
                && let Some(parent) = parents.get(identity)
            {
                children_by_parent
                    .entry(*parent)
                    .or_default()
                    .push(*identity);
            }
        }
        Self {
            version,
            parent_by_identity: parents,
            children_by_parent,
        }
    }

    /// Resolve PPIDs when a sample lacks explicit links. A live process wins
    /// over a terminated row retained for one publication after PID reuse.
    pub fn from_records(
        records: &[Arc<ProcessRecord>],
        terminated: impl Fn(ProcessIdentity) -> bool,
    ) -> Self {
        let mut by_pid = HashMap::with_capacity(records.len());
        for record in records {
            let id = record.identity();
            let current = by_pid.entry(id.pid).or_insert(id);
            if *current != id && terminated(*current) && !terminated(id) {
                *current = id;
            }
        }
        let order: Vec<_> = records.iter().map(|r| r.identity()).collect();
        let parents = records
            .iter()
            .map(|r| {
                (
                    r.identity(),
                    by_pid
                        .get(&r.ppid)
                        .copied()
                        .filter(|parent| parent.pid != r.pid),
                )
            })
            .collect();
        Self::new(None, parents, &order)
    }

    pub fn parents(&self) -> &HashMap<ProcessIdentity, Option<ProcessIdentity>> {
        &self.parent_by_identity
    }

    pub fn children(&self) -> &HashMap<Option<ProcessIdentity>, Vec<ProcessIdentity>> {
        &self.children_by_parent
    }

    pub fn subtree(&self, root: ProcessIdentity) -> impl Iterator<Item = ProcessIdentity> + '_ {
        let mut pending = vec![root];
        std::iter::from_fn(move || {
            let id = pending.pop()?;
            if let Some(children) = self.children_by_parent.get(&Some(id)) {
                pending.extend(children);
            }
            Some(id)
        })
    }

    pub fn metrics(
        &self,
        records: &HashMap<ProcessIdentity, Arc<ProcessRecord>>,
    ) -> HashMap<ProcessIdentity, TreeMetrics> {
        let mut memo: HashMap<ProcessIdentity, TreeMetrics> = HashMap::with_capacity(records.len());
        // Post-order over every identity without recursion.
        for root in records.keys() {
            if memo.contains_key(root) {
                continue;
            }
            let mut stack: Vec<(ProcessIdentity, bool)> = vec![(*root, false)];
            while let Some((identity, children_done)) = stack.pop() {
                if memo.contains_key(&identity) {
                    continue;
                }
                let record = records.get(&identity);
                if let Some(record) = record
                    && record.has_native_tree_metrics()
                {
                    memo.insert(identity, TreeMetrics::native(record));
                    continue;
                }
                let children = self
                    .children_by_parent
                    .get(&Some(identity))
                    .map_or(&[][..], Vec::as_slice);
                if !children_done {
                    stack.push((identity, true));
                    for child in children {
                        if !memo.contains_key(child) {
                            stack.push((*child, false));
                        }
                    }
                    continue;
                }
                let mut total =
                    record.map_or_else(TreeMetrics::default, |record| TreeMetrics::own(record));
                for child in children {
                    if let Some(metrics) = memo.get(child) {
                        total.add_child(metrics);
                    }
                }
                memo.insert(identity, total);
            }
        }
        memo
    }
}

// A stale PPID or imported sample can form a loop. Promote the smallest
// identity in each cycle so the result is independent of sample order.
fn break_cycles(
    parents: &mut HashMap<ProcessIdentity, Option<ProcessIdentity>>,
    visited: &mut HashSet<ProcessIdentity>,
) {
    let mut path = Vec::new();
    for start in parents.keys().copied().collect::<Vec<_>>() {
        path.clear();
        let mut next = Some(start);
        while let Some(id) = next {
            if !visited.insert(id) {
                if let Some(index) = path.iter().position(|node| *node == id) {
                    let root = *path[index..].iter().min().expect("cycle contains id");
                    parents.insert(root, None);
                }
                break;
            }
            path.push(id);
            next = parents.get(&id).copied().flatten();
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct TreeMetrics {
    pub cpu: f64,
    pub gpu: f64,
    pub rss: u64,
    pub network_in: f64,
    pub network_out: f64,
    pub storage_read: f64,
    pub storage_write: f64,
    pub storage_available: bool,
    pub descendant_count: u64,
}

impl TreeMetrics {
    fn own(record: &ProcessRecord) -> Self {
        Self {
            cpu: record.cpu_usage,
            gpu: record.gpu_usage,
            rss: record.rss_bytes,
            network_in: record.network_in_bytes_per_second,
            network_out: record.network_out_bytes_per_second,
            storage_read: record.storage_read_bytes_per_second,
            storage_write: record.storage_write_bytes_per_second,
            storage_available: record.storage_io_available,
            descendant_count: 0,
        }
    }

    fn native(record: &ProcessRecord) -> Self {
        Self {
            cpu: record.tree_cpu_usage,
            gpu: record.tree_gpu_usage,
            rss: record.tree_rss_bytes,
            network_in: record.tree_network_in_bytes_per_second,
            network_out: record.tree_network_out_bytes_per_second,
            storage_read: record.tree_storage_read_bytes_per_second,
            storage_write: record.tree_storage_write_bytes_per_second,
            storage_available: record.tree_storage_io_available,
            descendant_count: record.descendant_count,
        }
    }

    fn add_child(&mut self, other: &Self) {
        self.cpu += other.cpu;
        self.gpu += other.gpu;
        self.rss += other.rss;
        self.network_in += other.network_in;
        self.network_out += other.network_out;
        self.storage_read += other.storage_read;
        self.storage_write += other.storage_write;
        self.storage_available |= other.storage_available;
        self.descendant_count += other.descendant_count + 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(pid: i32, ppid: i32, start: u64) -> Arc<ProcessRecord> {
        Arc::new(ProcessRecord {
            pid,
            ppid,
            start_time_unix_ms: start,
            cpu_usage: 1.0,
            tree_cpu_usage: 1.0,
            ..Default::default()
        })
    }

    #[test]
    fn cycles_have_a_stable_root_and_metrics_count_each_process_once() {
        let mut rows = [record(1, 3, 1), record(3, 2, 1), record(2, 3, 1)];
        let root = rows[2].identity();
        for _ in 0..rows.len() {
            rows.rotate_left(1);
            let tree = ProcessTopology::from_records(&rows, |_| false);
            assert_eq!(tree.children()[&None], [root]);
            assert_eq!(tree.subtree(root).count(), 3);
            let records = rows.iter().map(|r| (r.identity(), Arc::clone(r))).collect();
            let metrics = tree.metrics(&records);
            assert_eq!(metrics[&root].cpu, 3.0);
            assert_eq!(metrics[&root].descendant_count, 2);
        }
    }

    #[test]
    fn repeated_rows_do_not_duplicate_subtrees() {
        let root = record(1, 0, 1);
        let child = record(2, 1, 1);
        let rows = [root.clone(), child.clone(), child.clone()];
        let tree = ProcessTopology::from_records(&rows, |_| false);
        assert_eq!(
            tree.subtree(root.identity()).collect::<Vec<_>>(),
            [root.identity(), child.identity()]
        );
    }

    #[test]
    fn reused_pid_prefers_live_parent_and_self_links_stay_roots() {
        let old = record(2, 2, 1);
        let live = record(2, 2, 2);
        let child = record(3, 2, 3);
        let mut rows = [old.clone(), live.clone(), child.clone()];
        for _ in 0..2 {
            rows.swap(0, 1);
            let tree = ProcessTopology::from_records(&rows, |id| id == old.identity());
            assert_eq!(tree.parents()[&child.identity()], Some(live.identity()));
            assert_eq!(tree.parents()[&old.identity()], None);
            assert_eq!(tree.parents()[&live.identity()], None);
        }
    }
}
