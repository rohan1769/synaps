//! Knowledge graph queries (docs/architecture/knowledge-graph.md).
//!
//! Nodes are Markdown notes; edges come from two sources, never mixed up:
//! * **explicit**: links the user wrote (wikilinks, embeds, Markdown links, property links like
//!   `project:` / `area:` / `supersedes:`), resolved by the index;
//! * **derived**: membership by location (a note inside `Projects/X/` belongs to `Projects/X/X.md`).
//!
//! AI-suggested edges arrive with M5 and will carry `origin = "suggested"`.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use serde::Serialize;

use crate::{Index, Result};

/// path → (title, note type, mtime)
type NodeRows = BTreeMap<String, (String, String, Option<i64>)>;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct GraphNode {
    pub id: String,
    pub title: String,
    pub note_type: String,
    pub degree: usize,
    pub mtime: Option<i64>,
    /// Project the note belongs to (title), for "colour by project".
    pub project: Option<String>,
    /// Area (title): the note's own `area:` link, else its project's area.
    pub area: Option<String>,
    /// Top-level folder ("" for notes at the vault root).
    pub folder: String,
    /// First few tags, lower-cased.
    pub tags: Vec<String>,
    /// When the note was created (unix ms): frontmatter `created` / `date` / `captured`,
    /// else the file's modification time. Used by the time-lapse.
    pub created: Option<i64>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct GraphEdge {
    pub source: String,
    pub target: String,
    /// `link` | `embed` | `property:<key>` | `folder`
    pub kind: String,
    /// `explicit` | `derived`
    pub origin: String,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct Graph {
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<GraphEdge>,
}

#[derive(Debug, Clone, Default)]
pub struct GraphFilter {
    /// Only these note types (empty = all).
    pub types: Vec<String>,
    /// Drop notes with no connections.
    pub hide_orphans: bool,
    /// Drop notes under `Archive/`.
    pub hide_archived: bool,
}

impl Index {
    fn all_edges(&self) -> Result<Vec<GraphEdge>> {
        let mut edges: Vec<GraphEdge> = vec![];
        let mut seen: HashSet<(String, String, String)> = HashSet::new();
        let mut st = self.conn().prepare(
            "SELECT l.path, l.target_path, l.kind, l.property FROM links l
             JOIN documents s ON s.path = l.path AND s.kind = 'markdown'
             JOIN documents t ON t.path = l.target_path AND t.kind = 'markdown'
             WHERE l.target_path IS NOT NULL AND l.target_path != l.path",
        )?;
        let rows = st.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, Option<String>>(3)?))
        })?;
        for row in rows {
            let (source, target, kind, property) = row?;
            let kind = match (kind.as_str(), property) {
                ("property", Some(p)) => format!("property:{p}"),
                ("wiki_embed" | "markdown_embed", _) => "embed".into(),
                _ => "link".into(),
            };
            if seen.insert((source.clone(), target.clone(), kind.clone())) {
                edges.push(GraphEdge { source, target, kind, origin: "explicit".into() });
            }
        }
        // derived: notes inside a project folder belong to the project note
        // (one pass over the paths; hash lookups only, so this stays linear in vault size)
        let explicit_project: HashSet<(&str, &str)> = edges
            .iter()
            .filter(|e| e.kind.starts_with("property:"))
            .map(|e| (e.source.as_str(), e.target.as_str()))
            .collect();
        let mut owner: HashMap<String, String> = HashMap::new(); // folder → project note
        let mut st = self.conn().prepare("SELECT path FROM documents WHERE note_type = 'project'")?;
        for p in st.query_map([], |r| r.get::<_, String>(0))? {
            let p = p?;
            let Some((dir, file)) = p.rsplit_once('/') else { continue };
            let folder_name = dir.rsplit('/').next().unwrap_or(dir);
            if file.trim_end_matches(".md") == folder_name {
                owner.insert(dir.to_owned(), p.clone());
            }
        }
        let mut derived = vec![];
        if !owner.is_empty() {
            let mut st = self.conn().prepare("SELECT path FROM documents WHERE kind = 'markdown'")?;
            for m in st.query_map([], |r| r.get::<_, String>(0))? {
                let m = m?;
                let mut dir = m.as_str();
                while let Some((parent, _)) = dir.rsplit_once('/') {
                    dir = parent;
                    let Some(p) = owner.get(dir) else { continue };
                    if p != &m && !explicit_project.contains(&(m.as_str(), p.as_str())) {
                        derived.push((m.clone(), p.clone()));
                    }
                }
            }
        }
        for (m, p) in derived {
            if seen.insert((m.clone(), p.clone(), "folder".into())) {
                edges.push(GraphEdge { source: m, target: p, kind: "folder".into(), origin: "derived".into() });
            }
        }
        Ok(edges)
    }

    fn node_rows(&self) -> Result<NodeRows> {
        let mut st = self
            .conn()
            .prepare("SELECT path, title, COALESCE(note_type, 'note'), mtime FROM documents WHERE kind = 'markdown'")?;
        let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, (r.get(1)?, r.get(2)?, r.get(3)?))))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn assemble(&self, keep: &HashSet<String>, rows: &NodeRows, edges: Vec<GraphEdge>) -> Graph {
        let edges: Vec<GraphEdge> =
            edges.into_iter().filter(|e| keep.contains(&e.source) && keep.contains(&e.target)).collect();
        let mut degree: HashMap<&str, usize> = HashMap::new();
        for e in &edges {
            *degree.entry(e.source.as_str()).or_default() += 1;
            *degree.entry(e.target.as_str()).or_default() += 1;
        }
        let nodes = rows
            .iter()
            .filter(|(id, _)| keep.contains(*id))
            .map(|(id, (title, note_type, mtime))| GraphNode {
                id: id.clone(),
                title: title.clone(),
                note_type: note_type.clone(),
                degree: degree.get(id.as_str()).copied().unwrap_or(0),
                mtime: *mtime,
                project: None,
                area: None,
                folder: id.split_once('/').map(|(f, _)| f.to_owned()).unwrap_or_default(),
                tags: vec![],
                created: *mtime,
            })
            .collect();
        let mut g = Graph { nodes, edges };
        let _ = self.annotate_groups(&mut g);
        g
    }

    /// Fill project / area / tags for every node (bulk queries; project lookups cached).
    fn annotate_groups(&self, g: &mut Graph) -> Result<()> {
        let titles: HashMap<String, String> = self
            .conn()
            .prepare("SELECT path, title FROM documents")?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let area_links: HashMap<String, String> = self
            .conn()
            .prepare("SELECT path, target_path FROM links WHERE kind = 'property' AND property IN ('area', 'areas') AND target_path IS NOT NULL ORDER BY ord DESC")?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .collect::<rusqlite::Result<_>>()?; // DESC + collect: the first (lowest ord) wins
        let mut tags: HashMap<String, Vec<String>> = HashMap::new();
        let mut st = self.conn().prepare("SELECT path, lower(tag) FROM tags ORDER BY path, COALESCE(line, 0), tag")?;
        for row in st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
            let (p, t) = row?;
            let list = tags.entry(p).or_default();
            if list.len() < 3 && !list.contains(&t) {
                list.push(t);
            }
        }
        let created: HashMap<String, i64> = self
            .conn()
            .prepare("SELECT path, properties FROM documents WHERE kind = 'markdown' AND properties IS NOT NULL")?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .filter_map(|row| {
                let (path, props) = row.ok()?;
                let map: serde_json::Map<String, serde_json::Value> = serde_json::from_str(&props).ok()?;
                ["created", "date", "captured"].iter().find_map(|k| {
                    let s = map.get(*k)?.as_str()?;
                    let d = synapse_core::Date::parse(s.get(..10)?)?;
                    Some((path.clone(), d.to_days() * 86_400_000))
                })
            })
            .collect();
        // project membership, same rules as `project_of` (own note > `project:` link > enclosing
        // project folder) but from three bulk queries instead of several queries per note
        let project_notes: HashSet<String> = self
            .conn()
            .prepare("SELECT path FROM documents WHERE note_type = 'project'")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let project_links: HashMap<String, String> = self
            .conn()
            .prepare("SELECT path, target_path FROM links WHERE kind = 'property' AND property IN ('project', 'projects') AND target_path IS NOT NULL ORDER BY ord DESC")?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let title_of = |p: &str| titles.get(p).cloned().unwrap_or_else(|| p.to_owned());
        let project_for = |id: &str| -> Option<(String, String)> {
            if project_notes.contains(id) {
                return Some((title_of(id), id.to_owned()));
            }
            if let Some(t) = project_links.get(id) {
                return Some((title_of(t), t.clone()));
            }
            let mut dir = id;
            while let Some((parent, _)) = dir.rsplit_once('/') {
                dir = parent;
                let name = dir.rsplit('/').next().unwrap_or(dir);
                let candidate = format!("{dir}/{name}.md");
                if project_notes.contains(&candidate) {
                    return Some((title_of(&candidate), candidate));
                }
            }
            None
        };
        for n in &mut g.nodes {
            let project = project_for(&n.id);
            let area_path =
                area_links.get(&n.id).or_else(|| project.as_ref().and_then(|(_, pp)| area_links.get(pp))).cloned();
            n.area = area_path.map(|a| titles.get(&a).cloned().unwrap_or(a));
            n.project = project.map(|(t, _)| t);
            n.tags = tags.remove(&n.id).unwrap_or_default();
            if let Some(c) = created.get(&n.id) {
                n.created = Some(*c);
            }
        }
        Ok(())
    }

    /// The whole vault (filtered).
    pub fn global_graph(&self, f: &GraphFilter) -> Result<Graph> {
        let rows = self.node_rows()?;
        let edges = self.all_edges()?;
        let mut keep: HashSet<String> = rows
            .iter()
            .filter(|(id, (_, t, _))| {
                (f.types.is_empty() || f.types.contains(t)) && !(f.hide_archived && id.starts_with("Archive/"))
            })
            .map(|(id, _)| id.clone())
            .collect();
        if f.hide_orphans {
            let connected: HashSet<&String> = edges
                .iter()
                .filter(|e| keep.contains(&e.source) && keep.contains(&e.target))
                .flat_map(|e| [&e.source, &e.target])
                .collect();
            keep.retain(|id| connected.contains(id));
        }
        Ok(self.assemble(&keep, &rows, edges))
    }

    /// Notes within `depth` hops of `center` (edges in either direction).
    pub fn local_graph(&self, center: &str, depth: usize) -> Result<Graph> {
        let rows = self.node_rows()?;
        if !rows.contains_key(center) {
            return Ok(Graph::default());
        }
        let edges = self.all_edges()?;
        let mut adj: HashMap<&str, Vec<&str>> = HashMap::new();
        for e in &edges {
            adj.entry(e.source.as_str()).or_default().push(e.target.as_str());
            adj.entry(e.target.as_str()).or_default().push(e.source.as_str());
        }
        let mut keep: HashSet<String> = HashSet::from([center.to_owned()]);
        let mut queue = VecDeque::from([(center, 0usize)]);
        while let Some((node, d)) = queue.pop_front() {
            if d == depth {
                continue;
            }
            for next in adj.get(node).into_iter().flatten() {
                if keep.insert((*next).to_owned()) {
                    queue.push_back((next, d + 1));
                }
            }
        }
        Ok(self.assemble(&keep, &rows, edges))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::VaultSession;

    fn session(files: &[(&str, &str)]) -> (tempfile::TempDir, VaultSession) {
        let root = tempfile::tempdir().unwrap();
        for (p, t) in files {
            let abs = root.path().join(p);
            std::fs::create_dir_all(abs.parent().unwrap()).unwrap();
            std::fs::write(abs, t).unwrap();
        }
        let mut s = VaultSession::open(root.path(), true).unwrap();
        s.refresh().unwrap();
        (root, s)
    }

    fn vault() -> (tempfile::TempDir, VaultSession) {
        session(&[
            ("Areas/Eng.md", "---\ntype: area\n---\n"),
            ("Projects/Syn/Syn.md", "---\ntype: project\narea: \"[[Eng]]\"\n---\nsee [[Idea]]\n"),
            ("Projects/Syn/notes.md", "in folder, embeds ![[Idea]]\n"),
            ("Projects/Syn/linked.md", "---\nproject: \"[[Syn]]\"\n---\n"),
            ("Idea.md", "links [[Far]] and [[Missing]]\n"),
            ("Far.md", "---\ncreated: \"2026-01-15T09:00:00+05:30\"\n---\nfar away\n"),
            ("Lonely.md", "no links\n"),
            ("Archive/Old.md", "[[Idea]]\n"),
            ("pic.png", "PNG"),
        ])
    }

    #[test]
    fn global_graph_with_explicit_and_derived_edges() {
        let (_r, s) = vault();
        let g = s.index.global_graph(&GraphFilter::default()).unwrap();
        assert_eq!(g.nodes.len(), 8, "markdown only, attachments excluded");
        let has = |s: &str, t: &str, k: &str| g.edges.iter().any(|e| e.source == s && e.target == t && e.kind == k);
        assert!(has("Projects/Syn/Syn.md", "Areas/Eng.md", "property:area"));
        assert!(has("Projects/Syn/notes.md", "Projects/Syn/Syn.md", "folder"), "derived membership");
        assert!(has("Projects/Syn/notes.md", "Idea.md", "embed"));
        assert!(has("Projects/Syn/linked.md", "Projects/Syn/Syn.md", "property:project"));
        assert!(!has("Projects/Syn/linked.md", "Projects/Syn/Syn.md", "folder"), "explicit link wins over derived");
        assert!(g.edges.iter().all(|e| e.origin == if e.kind == "folder" { "derived" } else { "explicit" }));
        let idea = g.nodes.iter().find(|n| n.id == "Idea.md").unwrap();
        assert_eq!(idea.degree, 4); // Syn, notes(embed), Far, Archive/Old
        // grouping annotations
        let notes = g.nodes.iter().find(|n| n.id == "Projects/Syn/notes.md").unwrap();
        assert_eq!(notes.project.as_deref(), Some("Syn"));
        assert_eq!(notes.area.as_deref(), Some("Eng"), "inherited from its project");
        assert_eq!(notes.folder, "Projects");
        assert_eq!(idea.folder, "");
        let far = g.nodes.iter().find(|n| n.id == "Far.md").unwrap();
        let expected = synapse_core::Date::parse("2026-01-15").unwrap().to_days() * 86_400_000;
        assert_eq!(far.created, Some(expected), "frontmatter created wins over mtime");
        assert!(idea.created.is_some(), "falls back to mtime");
    }

    #[test]
    fn filters_orphans_archive_and_types() {
        let (_r, s) = vault();
        let g = s
            .index
            .global_graph(&GraphFilter { hide_orphans: true, hide_archived: true, ..Default::default() })
            .unwrap();
        let ids: Vec<&str> = g.nodes.iter().map(|n| n.id.as_str()).collect();
        assert!(!ids.contains(&"Lonely.md") && !ids.contains(&"Archive/Old.md"));
        let g = s
            .index
            .global_graph(&GraphFilter { types: vec!["project".into(), "area".into()], ..Default::default() })
            .unwrap();
        assert_eq!(g.nodes.len(), 2);
        assert_eq!(g.edges.len(), 1);
    }

    #[test]
    fn local_graph_by_depth() {
        let (_r, s) = vault();
        let one: HashSet<String> = s.index.local_graph("Idea.md", 1).unwrap().nodes.into_iter().map(|n| n.id).collect();
        assert_eq!(
            one,
            HashSet::from(
                ["Idea.md", "Projects/Syn/Syn.md", "Projects/Syn/notes.md", "Far.md", "Archive/Old.md"]
                    .map(String::from)
            )
        );
        let two = s.index.local_graph("Idea.md", 2).unwrap();
        assert!(two.nodes.iter().any(|n| n.id == "Areas/Eng.md"), "two hops reaches the area");
        assert!(s.index.local_graph("Nope.md", 2).unwrap().nodes.is_empty());
    }
}
