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
        view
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

    pub fn items(&self, folder: Id, query: &str, sort: Sort, descending: bool) -> Vec<Id> {
        let Some(node) = self.node(folder).filter(|node| node.is_dir) else {
            return Vec::new();
        };
        let query = query.trim().replace('\\', "/").to_lowercase();
        let mut ids = Vec::new();
        if query.is_empty() {
            ids.extend_from_slice(&node.children);
        } else {
            // Search relative paths in one buffer, without recursive calls.
            let mut path = String::new();
            let mut stack = vec![(node.children.iter(), 0, false)];
            while let Some((children, path_len, ancestor_match)) = stack.last_mut() {
                let Some(&id) = children.next() else {
                    stack.pop();
                    continue;
                };
                path.truncate(*path_len);
                if !path.is_empty() {
                    path.push('/');
                }
                let child = &self.nodes[id];
                path.push_str(&child.name_key);
                let matches = *ancestor_match || path.contains(&query);
                if matches {
                    ids.push(id);
                }
                if !child.children.is_empty() {
                    stack.push((child.children.iter(), path.len(), matches));
                }
            }
        }
        ids.sort_by(|&a, &b| {
            let (a, b) = (&self.nodes[a], &self.nodes[b]);
            b.is_dir.cmp(&a.is_dir).then_with(|| {
                let ordering = match sort {
                    Sort::Name => a.name_key.cmp(&b.name_key),
                    Sort::Type => a.extension.cmp(&b.extension),
                    Sort::Size => a.size.cmp(&b.size),
                }
                .then_with(|| a.name_key.cmp(&b.name_key));
                (if descending {
                    ordering.reverse()
                } else {
                    ordering
                })
                .then_with(|| a.id.cmp(&b.id))
            })
        });
        ids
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
}
