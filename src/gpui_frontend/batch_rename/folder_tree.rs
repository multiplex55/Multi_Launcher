//! A projection of explicit directory rows in the scanner's ordinal order.
use super::{RenameScanResult, SnapshotEntryKind};
use std::{collections::HashMap, path::{Component, Path, PathBuf}};

pub(super) struct FolderNode {
    pub(super) relative: PathBuf,
    pub(super) parent: Option<usize>,
    pub(super) depth: usize,
    pub(super) has_children: bool,
}

#[derive(Default)]
pub(super) struct FolderTree {
    pub(super) nodes: Vec<FolderNode>,
}

fn normal_path(path: &Path) -> bool {
    let mut components = path.components();
    components.next().is_some_and(|c| matches!(c, Component::Normal(_)))
        && components.all(|c| matches!(c, Component::Normal(_)))
}

pub(super) fn generation_current(rendered: super::RenameScanGeneration,
    accepted: Option<super::RenameScanGeneration>, pending: bool, fenced: bool) -> bool {
    !pending && !fenced && accepted == Some(rendered)
}

impl FolderTree {
    pub(super) fn from_scan(scan: &RenameScanResult) -> Self {
        Self::from_rows(scan.rows().iter().map(|row|
            (row.relative_path(), row.kind() == SnapshotEntryKind::Directory, row.is_reparse_point())))
    }

    fn from_rows<'a>(rows: impl IntoIterator<Item = (&'a Path, bool, bool)>) -> Self {
        let mut nodes: Vec<FolderNode> = Vec::new();
        let mut indices = HashMap::<PathBuf, usize>::new();
        // Scan rows are already sorted by the shared Windows ordinal comparator.
        // A child is admitted only when its explicit parent row was admitted.
        for (path, directory, reparse) in rows {
            if !directory || reparse || !normal_path(path) || indices.contains_key(path) { continue; }
            let parent_path = path.parent().unwrap_or_else(|| Path::new(""));
            let parent = if parent_path.as_os_str().is_empty() { None } else {
                let Some(&index) = indices.get(parent_path) else { continue; };
                Some(index)
            };
            let depth = parent.map_or(0, |index| nodes[index].depth + 1);
            if let Some(index) = parent { nodes[index].has_children = true; }
            indices.insert(path.to_owned(), nodes.len());
            nodes.push(FolderNode { relative: path.to_owned(), parent, depth, has_children: false });
        }
        // Ordinal path order can interleave a sibling such as Alpha-2 between
        // Alpha and Alpha\\Child. Flatten explicit parent links in preorder.
        let mut children = vec![Vec::new(); nodes.len()];
        let mut roots = Vec::new();
        for (index, node) in nodes.iter().enumerate() {
            if let Some(parent) = node.parent { children[parent].push(index); }
            else { roots.push(index); }
        }
        let mut stack: Vec<_> = roots.into_iter().rev().collect();
        let mut ordered = Vec::with_capacity(nodes.len());
        let mut remap = vec![0; nodes.len()];
        while let Some(index) = stack.pop() {
            let node = &nodes[index];
            remap[index] = ordered.len();
            ordered.push(FolderNode {
                relative: node.relative.clone(), parent: node.parent.map(|p| remap[p]),
                depth: node.depth, has_children: node.has_children,
            });
            stack.extend(children[index].iter().rev().copied());
        }
        Self { nodes: ordered }
    }

    pub(super) fn target(&self, root: &Path, index: usize, relative: &Path) -> Option<PathBuf> {
        let node = self.nodes.get(index)?;
        (normal_path(relative) && node.relative == relative).then(|| root.join(relative))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn stale_or_pending_scan_cannot_select_a_subtree() {
        let old = super::super::RenameScanGeneration(1);
        let new = super::super::RenameScanGeneration(2);
        assert!(generation_current(old, Some(old), false, false));
        assert!(!generation_current(old, Some(new), false, false));
        assert!(!generation_current(old, None, false, false));
        assert!(!generation_current(old, Some(old), true, false));
        assert!(!generation_current(old, Some(old), false, true));
    }

    #[::core::prelude::v1::test]
    fn explicit_directories_preserve_scan_order_and_exclude_reparse_descendants() {
        let a = PathBuf::from("Alpha");
        let child = a.join("Child");
        let link = PathBuf::from("Link");
        let hidden = link.join("Hidden");
        let z = PathBuf::from("zebra");
        let tree = FolderTree::from_rows([
            (a.as_path(), true, false), (child.as_path(), true, false),
            (link.as_path(), true, true), (hidden.as_path(), true, false),
            (z.as_path(), true, false), (Path::new("file"), false, false),
            (Path::new("../escape"), true, false),
        ]);
        assert_eq!(tree.nodes.iter().map(|n| &n.relative).collect::<Vec<_>>(), vec![&a, &child, &z]);
        assert_eq!(tree.nodes[1].parent, Some(0));
        assert!(tree.nodes[0].has_children);
        let root = Path::new("root");
        assert_eq!(tree.target(root, 1, &child), Some(root.join(&child)));
        assert!(tree.target(root, 0, &child).is_none());
        assert!(tree.target(root, 3, &hidden).is_none());
        assert!(tree.target(root, 0, Path::new("../escape")).is_none());
    }

    #[::core::prelude::v1::test]
    fn interleaved_scan_rows_are_displayed_under_their_explicit_parent() {
        let alpha = PathBuf::from("Alpha");
        let sibling = PathBuf::from("Alpha-2");
        let child = alpha.join("Child");
        let grandchild = child.join("Grandchild");
        let tree = FolderTree::from_rows([
            (alpha.as_path(), true, false), (sibling.as_path(), true, false),
            (child.as_path(), true, false), (grandchild.as_path(), true, false),
        ]);
        assert_eq!(tree.nodes.iter().map(|n| &n.relative).collect::<Vec<_>>(),
            vec![&alpha, &child, &grandchild, &sibling]);
        assert_eq!(tree.nodes.iter().map(|n| n.parent).collect::<Vec<_>>(),
            vec![None, Some(0), Some(1), None]);
        assert_eq!(tree.target(Path::new("root"), 2, &grandchild), Some(Path::new("root").join(&grandchild)));
    }
}
