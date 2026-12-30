use hashbrown::{HashMap, HashSet};
use nohash_hasher::{IntMap, IntSet};
use sqruff_lib_core::dialects::syntax::SyntaxSet;
use sqruff_lib_core::parser::segments::{ErasedSegment, PathStep};

/// An element of the stack_positions property of DepthInfo.
#[derive(Debug, PartialEq, Eq, Clone)]
pub struct StackPosition {
    pub idx: usize,
    pub len: usize,
    pub type_: Option<StackPositionType>,
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub enum StackPositionType {
    Solo,
    Start,
    End,
}

impl StackPosition {
    /// Interpret a path step for stack_positions.
    fn stack_pos_interpreter(path_step: &PathStep) -> Option<StackPositionType> {
        if path_step.code_idxs.is_empty() {
            None
        } else if path_step.code_idxs.len() == 1 {
            Some(StackPositionType::Solo)
        } else if path_step.idx == *path_step.code_idxs.first().unwrap() {
            Some(StackPositionType::Start)
        } else if path_step.idx == *path_step.code_idxs.last().unwrap() {
            Some(StackPositionType::End)
        } else {
            None
        }
    }

    /// Interpret a PathStep to construct a StackPosition
    fn from_path_step(path_step: &PathStep) -> StackPosition {
        StackPosition {
            idx: path_step.idx,
            len: path_step.len,
            type_: StackPosition::stack_pos_interpreter(path_step),
        }
    }
}

#[derive(Clone, Debug)]
pub struct DepthMap {
    depth_info: HashMap<u32, DepthInfo>,
}

impl DepthMap {
    pub fn from_raws_with_stack(raws_with_stack: &[(ErasedSegment, Vec<PathStep>)]) -> Self {
        let depth_info = raws_with_stack
            .iter()
            .map(|(raw, stack)| (raw.id(), DepthInfo::from_stack(stack)))
            .collect();
        Self { depth_info }
    }

    pub fn get_depth_info(&self, seg: &ErasedSegment) -> DepthInfo {
        self.depth_info[&seg.id()].clone()
    }

    pub fn copy_depth_info(
        &mut self,
        anchor: &ErasedSegment,
        new_segment: &ErasedSegment,
        trim: u32,
    ) {
        self.depth_info.insert(
            new_segment.id(),
            self.get_depth_info(anchor).trim(trim.try_into().unwrap()),
        );
    }

    pub fn from_parent(parent: &ErasedSegment) -> Self {
        Self::from_parent_with_raws(parent).0
    }

    pub(crate) fn from_parent_with_raws(parent: &ErasedSegment) -> (Self, Vec<ErasedSegment>) {
        let mut depth_info = HashMap::new();
        let mut raws = Vec::new();
        let mut stack = vec![DepthInfo::from_stack(&[]).children(parent)];
        while let Some(children) = stack.last_mut() {
            let Some((child, child_depth)) = children.next() else {
                stack.pop();
                continue;
            };
            if child.segments().is_empty() {
                raws.push(child.clone());
                depth_info.insert(child.id(), child_depth);
            } else {
                stack.push(child_depth.children(child));
            }
        }
        (Self { depth_info }, raws)
    }

    pub(crate) fn subset(&self, raws: &[ErasedSegment]) -> Self {
        Self {
            depth_info: raws
                .iter()
                .map(|raw| (raw.id(), self.get_depth_info(raw)))
                .collect(),
        }
    }

    pub fn from_raws_and_root(
        raw_segments: impl Iterator<Item = ErasedSegment>,
        root_segment: &ErasedSegment,
    ) -> DepthMap {
        let depth_info = raw_segments
            .into_iter()
            .map(|raw| {
                let stack = root_segment.path_to(&raw);
                (raw.id(), DepthInfo::from_stack(&stack))
            })
            .collect();

        DepthMap { depth_info }
    }
}

/// An object to hold the depth information for a specific raw segment.
#[derive(PartialEq, Eq, Clone)]
pub struct DepthInfo {
    pub stack_depth: usize,
    pub stack_hashes: Vec<u64>,
    /// Ancestors in stack_hashes order, owned by reflow rather than the tree.
    pub stack_segments: Vec<ErasedSegment>,
    /// This is a convenience cache to speed up operations.
    pub stack_hash_set: IntSet<u64>,
    pub stack_class_types: Vec<SyntaxSet>,
    pub stack_positions: IntMap<u64, StackPosition>,
}

// Printing whole ancestor trees for every raw segment makes diagnostics enormous.
impl std::fmt::Debug for DepthInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DepthInfo")
            .field("stack_depth", &self.stack_depth)
            .field("stack_hashes", &self.stack_hashes)
            .field(
                "stack_segment_ids",
                &self
                    .stack_segments
                    .iter()
                    .map(ErasedSegment::id)
                    .collect::<Vec<_>>(),
            )
            .field("stack_hash_set", &self.stack_hash_set)
            .field("stack_class_types", &self.stack_class_types)
            .field("stack_positions", &self.stack_positions)
            .finish()
    }
}

impl DepthInfo {
    fn children(mut self, parent: &ErasedSegment) -> impl Iterator<Item = (&ErasedSegment, Self)> {
        let hash = parent.hash_value();
        self.stack_depth += 1;
        self.stack_hashes.push(hash);
        self.stack_hash_set.insert(hash);
        self.stack_class_types.push(parent.class_types().clone());
        self.stack_segments.push(parent.clone());
        let children = parent.segments();
        let mut step = PathStep {
            segment: parent.clone(),
            idx: 0,
            len: children.len(),
            code_idxs: parent.code_indices(),
        };
        children.iter().enumerate().map(move |(idx, child)| {
            step.idx = idx;
            self.stack_positions
                .insert(hash, StackPosition::from_path_step(&step));
            (child, self.clone())
        })
    }

    fn from_stack(stack: &[PathStep]) -> DepthInfo {
        // Build all structures in a single pass to avoid repeated iteration and
        // intermediate allocations.
        let mut stack_hashes = Vec::with_capacity(stack.len());
        let mut stack_hash_set: IntSet<u64> = IntSet::default();
        stack_hash_set.reserve(stack.len());
        let mut stack_class_types = Vec::with_capacity(stack.len());
        let mut stack_positions: IntMap<u64, StackPosition> = IntMap::default();
        stack_positions.reserve(stack.len());

        for path in stack {
            let hash = path.segment.hash_value();
            stack_hashes.push(hash);
            stack_hash_set.insert(hash);
            stack_class_types.push(path.segment.class_types().clone());
            stack_positions.insert(hash, StackPosition::from_path_step(path));
        }

        DepthInfo {
            stack_depth: stack_hashes.len(),
            stack_segments: stack.iter().map(|path| path.segment.clone()).collect(),
            stack_hashes,
            stack_hash_set,
            stack_class_types,
            stack_positions,
        }
    }

    pub fn trim(self, amount: usize) -> DepthInfo {
        // Return a DepthInfo object with some amount trimmed.
        if amount == 0 {
            // The trivial case.
            return self;
        }

        let slice_set: IntSet<_> = IntSet::from_iter(
            self.stack_hashes[self.stack_hashes.len() - amount..]
                .iter()
                .copied(),
        );

        let new_hash_set: IntSet<_> = self
            .stack_hash_set
            .difference(&slice_set)
            .copied()
            .collect();

        let stack_positions = self
            .stack_positions
            .into_iter()
            .filter(|(hash, _)| new_hash_set.contains(hash))
            .collect();

        DepthInfo {
            stack_depth: self.stack_depth - amount,
            stack_segments: self.stack_segments[..self.stack_segments.len() - amount].to_vec(),
            stack_hashes: self.stack_hashes[..self.stack_hashes.len() - amount].to_vec(),
            stack_hash_set: new_hash_set,
            stack_class_types: self.stack_class_types[..self.stack_class_types.len() - amount]
                .to_vec(),
            stack_positions,
        }
    }

    pub fn common_with(&self, other: &DepthInfo) -> Vec<u64> {
        // Get the common depth and hashes with the other.
        // We use HashSet intersection because it's efficient and hashes should be
        // unique.

        let common_hashes: HashSet<_> = self
            .stack_hash_set
            .intersection(&other.stack_hash_set)
            .copied()
            .collect();

        // We should expect there to be _at least_ one common ancestor, because
        // they should share the same file segment. If that's not the case we
        // should error because it's likely a bug or programming error.
        assert!(
            !common_hashes.is_empty(),
            "DepthInfo comparison shares no common ancestor!"
        );

        let common_depth = common_hashes.len();
        self.stack_hashes
            .iter()
            .take(common_depth)
            .copied()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::DepthMap;
    use crate::core::test_functions::parse_ansi_string;

    #[test]
    fn depth_first_walk_preserves_raw_order_and_positions() {
        for sql in [
            "SELECT 1",
            "SELECT a, b + 1 AS c\nFROM (SELECT a, b FROM foo) AS sub\n",
            "WITH cte AS (SELECT 1 AS x) SELECT CASE WHEN x = 1 THEN 'a' END FROM cte;\nSELECT 2;\n",
            "/* comment */\n",
        ] {
            let root = parse_ansi_string(sql);
            let (map, raws) = DepthMap::from_parent_with_raws(&root);
            let expected = root.raw_segments_with_ancestors();
            assert_eq!(raws.len(), expected.len());
            for (raw, (original, path)) in raws.iter().zip(expected) {
                assert_eq!(raw.id(), original.id());
                assert_eq!(map.get_depth_info(raw), super::DepthInfo::from_stack(&path));
            }
        }
    }

    #[test]
    fn indexed_block_depths_match_paths_for_wide_and_nested_queries() {
        let unions = (0..100)
            .map(|idx| format!("SELECT {idx} AS id"))
            .collect::<Vec<_>>()
            .join("\nUNION ALL\n");
        let sql = format!("WITH cte AS ({unions}) SELECT * FROM cte\nUNION ALL\nSELECT 1");
        let root = parse_ansi_string(&sql);
        let raws = root.get_raw_segments();
        let indexed = DepthMap::from_parent(&root);
        let original = DepthMap::from_raws_and_root(raws.clone().into_iter(), &root);
        // Co-located indent/dedent tokens can compare equal in path_to().
        // Reflow blocks use the depths of non-meta tokens only.
        for raw in raws.iter().filter(|raw| !raw.is_meta()) {
            assert!(
                indexed.get_depth_info(raw) == original.get_depth_info(raw),
                "Depth mismatch for raw {} ({:?})",
                raw.id(),
                raw.get_type(),
            );
        }
    }
}
