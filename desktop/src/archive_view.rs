use native_pack::Entry;
use std::collections::HashMap;

pub type Id = usize;
pub const ROOT: Id = 0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sort {
    #[default]
    Name,
    Type,
    Size,
}

pub fn normalized_query(query: &str) -> String {
    query.trim().replace('\\', "/").to_lowercase()
}

#[derive(Debug)]
pub struct Node {
    pub id: Id,
    pub parent: Id,
    pub name: String,
    pub size: u64,
    pub is_dir: bool,
    name_key: String,
    extension: String,
    children: Vec<Id>,
}

impl Node {
    pub fn extension(&self) -> &str {
        &self.extension
    }
}

#[derive(Debug)]
pub struct ArchiveView {
    nodes: Vec<Node>,
    total_bytes: u64,
}

impl ArchiveView {
    pub fn new(entries: Vec<Entry>) -> Self {
        let mut view = Self {
            nodes: Vec::new(),
            total_bytes: 0,
        };
        view.push(ROOT, "", 0, true);
        let mut folders: HashMap<Id, HashMap<String, (Id, bool)>> = HashMap::new();
        for entry in entries {
            let mut parent = ROOT;
            let mut parts = entry
                .name
                .split(['/', '\\'])
                .filter(|p| !p.is_empty())
                .peekable();
            while let Some(part) = parts.next() {
                let last = parts.peek().is_none();
                if last && !entry.is_dir {
                    view.total_bytes = view.total_bytes.saturating_add(entry.size);
                    view.push(parent, part, entry.size, false);
                    continue;
                }
                // An explicit directory fills a placeholder once. Duplicate
                // records still get distinct rows; descendants use the first.
                let map = folders.entry(parent).or_default();
                if let Some((id, explicit)) = map.get_mut(part) {
                    if last && *explicit {
                        view.push(parent, part, 0, true);
                    }
                    *explicit |= last;
                    parent = *id;
                } else {
                    let id = view.push(parent, part, 0, true);
                    map.insert(part.into(), (id, last));
                    parent = id;
                }
            }
        }
        // The archive index is built on the open worker. Normal folder
        // navigation should borrow this order, never sort on the UI thread.
        for parent in 0..view.nodes.len() {
            if view.nodes[parent].children.len() > 1 {
                let mut children = std::mem::take(&mut view.nodes[parent].children);
                view.sort_items(&mut children, Sort::Name, false);
                view.nodes[parent].children = children;
            }
        }
        view
    }

    pub fn children(&self, folder: Id) -> &[Id] {
        self.node(folder).map_or(&[], |node| &node.children)
    }

    fn push(&mut self, parent: Id, name: &str, size: u64, is_dir: bool) -> Id {
        let id = self.nodes.len();
        let extension = if is_dir {
            String::new()
        } else {
            name.rsplit_once('.')
                .filter(|(stem, _)| !stem.is_empty())
                .map_or_else(String::new, |(_, ext)| ext.to_lowercase())
        };
        self.nodes.push(Node {
            id,
            parent,
            name: name.into(),
            size,
            is_dir,
            name_key: name.to_lowercase(),
            extension,
            children: Vec::new(),
        });
        if id != ROOT {
            self.nodes[parent].children.push(id);
        }
        id
    }

    pub fn node(&self, id: Id) -> Option<&Node> {
        self.nodes.get(id)
    }
    pub fn total_bytes(&self) -> u64 {
        self.total_bytes
    }

    pub fn crumbs(&self, mut folder: Id) -> Vec<Id> {
        if !self.node(folder).is_some_and(|node| node.is_dir) {
            return Vec::new();
        }
        let mut result = Vec::new();
        while folder != ROOT {
            result.push(folder);
            folder = self.nodes[folder].parent;
        }
        result.reverse();
        result
    }

    pub fn relative_path(&self, mut id: Id, folder: Id) -> Option<String> {
        self.node(id)?;
        let mut parts = Vec::new();
        while id != folder {
            if id == ROOT {
                return None;
            }
            let node = &self.nodes[id];
            parts.push(node.name.as_str());
            id = node.parent;
        }
        parts.reverse();
        Some(parts.join("/"))
    }

    pub fn rows_for(
        &self,
        folder: Id,
        normalized: &str,
        sort: Sort,
        descending: bool,
        mut superseded: impl FnMut() -> bool,
    ) -> Option<Vec<Id>> {
        if superseded() {
            return None;
        }
        let children = self.children(folder);
        let mut ids = Vec::new();
        if normalized.is_empty() {
            ids.extend_from_slice(children);
        } else {
            // Search relative paths in one buffer, without recursive calls.
            let mut path = String::new();
            let mut stack = vec![(children.iter(), 0, false)];
            let mut visited = 0usize;
            while let Some((children, path_len, ancestor_match)) = stack.last_mut() {
                let Some(&id) = children.next() else {
                    stack.pop();
                    continue;
                };
                visited += 1;
                if visited.is_multiple_of(256) && superseded() {
                    return None;
                }
                path.truncate(*path_len);
                if !path.is_empty() {
                    path.push('/');
                }
                let child = &self.nodes[id];
                path.push_str(&child.name_key);
                let matches = *ancestor_match || path.contains(normalized);
                if matches {
                    ids.push(id);
                }
                if !child.children.is_empty() {
                    stack.push((child.children.iter(), path.len(), matches));
                }
            }
        }
        if superseded() {
            return None;
        }
        if !(normalized.is_empty() && sort == Sort::Name && !descending) {
            self.sort_items(&mut ids, sort, descending);
        }
        (!superseded()).then_some(ids)
    }

    fn sort_items(&self, ids: &mut [Id], sort: Sort, descending: bool) {
        // Id is an explicit total-order tie break, so unstable sort preserves
        // equal-name duplicate order without allocating a stable sort buffer.
        ids.sort_unstable_by(|&a, &b| {
            let (a, b) = (&self.nodes[a], &self.nodes[b]);
            b.is_dir.cmp(&a.is_dir).then_with(|| {
                let by_name = || a.name_key.cmp(&b.name_key);
                let ordering = match sort {
                    Sort::Name => by_name(),
                    Sort::Type => a.extension.cmp(&b.extension).then_with(by_name),
                    Sort::Size => a.size.cmp(&b.size).then_with(by_name),
                };
                (if descending {
                    ordering.reverse()
                } else {
                    ordering
                })
                .then_with(|| a.id.cmp(&b.id))
            })
        });
    }

    #[cfg(test)]
    fn items(&self, folder: Id, query: &str, sort: Sort, descending: bool) -> Vec<Id> {
        self.rows_for(folder, &normalized_query(query), sort, descending, || false)
            .unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn entry(name: &str, size: u64, is_dir: bool) -> Entry {
        Entry {
            name: name.into(),
            size,
            is_dir,
        }
    }
    fn names(view: &ArchiveView, ids: Vec<Id>) -> Vec<&str> {
        ids.into_iter()
            .map(|id| view.node(id).unwrap().name.as_str())
            .collect()
    }
    #[test]
    fn folders_crumbs_and_casefolded_relative_search() {
        let view = ArchiveView::new(vec![
            entry(r"Фото\2026//Январь.png", 17, false),
            entry("Фото/", 0, true),
            entry("backup/2026/Январь.png", 1, false),
        ]);
        let root = view.items(ROOT, "", Sort::Name, false);
        assert_eq!(names(&view, root.clone()), ["backup", "Фото"]);
        let years = view.items(root[1], "", Sort::Name, false);
        let files = view.items(root[1], r"2026\ЯНВАРЬ", Sort::Name, false);
        assert_eq!(names(&view, files.clone()), ["Январь.png"]);
        assert_eq!(
            view.relative_path(files[0], root[1]).as_deref(),
            Some("2026/Январь.png")
        );
        assert_eq!(view.relative_path(files[0], root[0]), None);
        assert_eq!(view.crumbs(years[0]), [root[1], years[0]]);
        assert!(view.items(root[1], "фото", Sort::Name, false).is_empty());
        assert_eq!(view.total_bytes(), 18);
    }
    #[test]
    fn sort_and_duplicates_and_literal_segments() {
        let view = ArchiveView::new(vec![
            entry("a.zip", 10, false),
            entry("a.zip", 10, false),
            entry("a.md", 20, false),
            entry("Z", 0, true),
            entry("Z", 0, true),
            entry("/../a", 0, false),
            entry("a.zip/txt", 5, false),
        ]);
        let sorted = view.items(ROOT, "", Sort::Size, true);
        assert_eq!(
            names(&view, sorted.clone()),
            ["Z", "Z", "a.zip", "..", "a.md", "a.zip", "a.zip"]
        );
        assert!(sorted[5] < sorted[6]);
        assert_eq!(view.node(sorted[5]).unwrap().extension(), "zip");
        assert_eq!(
            names(&view, view.items(ROOT, "", Sort::Type, false)),
            ["..", "a.zip", "Z", "Z", "a.md", "a.zip", "a.zip"]
        );
        assert!(view.items(usize::MAX, "", Sort::Name, false).is_empty());
    }
    #[test]
    fn many_rows_and_deep_hierarchy() {
        let mut entries: Vec<_> = (0..10_000)
            .map(|n| entry(&format!("dir/{n:04}.txt"), n, false))
            .collect();
        entries.push(entry(&format!("{}leaf", "deeper/".repeat(4_000)), 0, false));
        let view = ArchiveView::new(entries);
        let dirs = view.items(ROOT, "", Sort::Name, false);
        assert_eq!(view.items(dirs[1], "", Sort::Name, false).len(), 10_000);
        let leaf = view.items(ROOT, "leaf", Sort::Name, false)[0];
        assert_eq!(view.crumbs(view.node(leaf).unwrap().parent).len(), 4_000);
    }
    #[test]
    fn large_rows_borrow_order_and_old_queries_stop_on_request() {
        let data = (0..40_000u64)
            .rev()
            .map(|n| entry(&format!("{n:05}-archive-report.txt"), n % 15, false))
            .collect();
        let view = ArchiveView::new(data);
        let root = view.children(ROOT);
        assert_eq!(root.len(), 40_000);
        assert_eq!(view.node(root[0]).unwrap().name, "00000-archive-report.txt");
        assert_eq!(
            view.node(root[39_999]).unwrap().name,
            "39999-archive-report.txt"
        );
        assert_eq!(root.as_ptr(), view.children(ROOT).as_ptr());

        let mut checks = 0;
        assert!(
            view.rows_for(ROOT, "archive", Sort::Name, false, || {
                checks += 1;
                checks >= 2
            })
            .is_none()
        );
        assert_eq!(checks, 2);
        let selected = view.items(ROOT, "39999", Sort::Size, true);
        assert_eq!(selected, [root[39_999]]);
        let reversed = view.items(ROOT, "", Sort::Name, true);
        assert!(root.iter().rev().eq(&reversed));
    }
}
