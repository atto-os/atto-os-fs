//! `attos-fs` — bounded VFS foundation for the Atto OS.
//!
//! A flat node table with parent links, path resolution handling
//! `.`/`..` segments, and quota accounting. Fail-closed everywhere:
//! duplicate creates, missing parents, non-dir parents and
//! over-quota writes all reject; nothing overwrites.

/// Largest number of nodes (root included).
pub const MAX_NODES: usize = 16;

/// What a node is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeKind {
    Dir,
    File,
}

/// One VFS node. Directories account 0 bytes; files account `size`.
#[derive(Debug, Clone)]
pub struct Node<'a> {
    pub kind: NodeKind,
    pub size: u64,
    pub parent: Option<u16>,
    pub name: &'a str,
}

/// Why an operation rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FsError {
    NotFound,
    NotDir,
    Duplicate,
    OverQuota,
    TableFull,
}

/// A bounded virtual filesystem. Node 0 is always the root directory.
#[derive(Debug)]
pub struct Vfs<'a> {
    nodes: [Option<Node<'a>>; MAX_NODES],
    used: u64,
    quota: u64,
}

impl<'a> Vfs<'a> {
    /// A fresh VFS with root at node 0 and a byte `quota` (> 0).
    pub fn new(quota: u64) -> Option<Self> {
        if quota == 0 {
            return None;
        }
        let mut nodes: [Option<Node<'a>>; MAX_NODES] =
            core::array::from_fn(|_| None);
        nodes[0] = Some(Node {
            kind: NodeKind::Dir,
            size: 0,
            parent: None,
            name: "",
        });
        Some(Self {
            nodes,
            used: 0,
            quota,
        })
    }

    /// Borrow a node by id.
    pub fn get(&self, id: u16) -> Option<&Node<'a>> {
        self.nodes.get(id as usize)?.as_ref()
    }

    /// Bytes accounted against the quota.
    pub fn used(&self) -> u64 {
        self.used
    }

    /// The quota bound.
    pub fn quota(&self) -> u64 {
        self.quota
    }

    fn find_child(&self, parent: u16, name: &str) -> Option<u16> {
        self.nodes.iter().enumerate().find_map(|(i, slot)| {
            let n = slot.as_ref()?;
            (n.parent == Some(parent) && n.name == name)
                .then_some(i as u16)
        })
    }

    fn check_slot(&self, parent: u16, name: &str) -> Result<(), FsError> {
        let p = self.get(parent).ok_or(FsError::NotFound)?;
        if p.kind != NodeKind::Dir {
            return Err(FsError::NotDir);
        }
        if self.find_child(parent, name).is_some() {
            return Err(FsError::Duplicate);
        }
        Ok(())
    }

    fn alloc(&mut self, node: Node<'a>) -> Result<u16, FsError> {
        self.nodes
            .iter()
            .position(|s| s.is_none())
            .map(|i| {
                self.nodes[i] = Some(node);
                i as u16
            })
            .ok_or(FsError::TableFull)
    }

    /// Create a child directory. Rejects `NotDir` (bad parent),
    /// `Duplicate` (name taken in that parent) and `TableFull`.
    pub fn mkdir(&mut self, parent: u16, name: &'a str) -> Result<u16, FsError> {
        self.check_slot(parent, name)?;
        self.alloc(Node {
            kind: NodeKind::Dir,
            size: 0,
            parent: Some(parent),
            name,
        })
    }

    /// Create a child file accounting `bytes` against the quota.
    /// Rejects `OverQuota` before any table slot is consumed.
    pub fn write_file(
        &mut self,
        parent: u16,
        name: &'a str,
        bytes: u64,
    ) -> Result<u16, FsError> {
        self.check_slot(parent, name)?;
        if self.used + bytes > self.quota {
            return Err(FsError::OverQuota);
        }
        let id = self.alloc(Node {
            kind: NodeKind::File,
            size: bytes,
            parent: Some(parent),
            name,
        })?;
        self.used += bytes;
        Ok(id)
    }

    /// Resolve a `/`-separated path from the root. Empty and `.`
    /// segments are skipped; `..` climbs one level, clamped at the
    /// root. Any missing segment is `NotFound`.
    pub fn resolve(&self, path: &str) -> Result<u16, FsError> {
        let mut cur = 0u16;
        for seg in path.split('/') {
            match seg {
                "" | "." => {}
                ".." => {
                    if let Some(parent) = self.get(cur).and_then(|n| n.parent)
                    {
                        cur = parent;
                    }
                }
                name => match self.find_child(cur, name) {
                    Some(id) => cur = id,
                    None => return Err(FsError::NotFound),
                },
            }
        }
        Ok(cur)
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_quota_rejected_fail_closed() {
        assert!(Vfs::new(0).is_none());
        assert!(Vfs::new(100).is_some());
    }

    #[test]
    fn resolves_nested_paths_and_dots() {
        let mut vfs = Vfs::new(1000).unwrap();
        let a = vfs.mkdir(0, "a").unwrap();
        let b = vfs.mkdir(a, "b").unwrap();
        vfs.write_file(b, "f", 10).unwrap();
        assert_eq!(vfs.resolve("a"), Ok(a));
        assert_eq!(vfs.resolve("/a/b/f"), Ok(b + 1)); // id order: a=1,b=2,f=3
    }

    #[test]
    fn dotdot_climbs_and_clamps_at_root() {
        let mut vfs = Vfs::new(100).unwrap();
        let a = vfs.mkdir(0, "a").unwrap();
        // "a/.." is the root; ".." at the root stays at the root.
        assert_eq!(vfs.resolve("a/.."), Ok(0));
        assert_eq!(vfs.resolve("../../.."), Ok(0));
        // A missing segment rejects.
        assert_eq!(vfs.resolve("a/nope"), Err(FsError::NotFound));
        assert_eq!(vfs.resolve(""), Ok(0));
        assert_eq!(vfs.resolve("/./a/./"), Ok(a));
    }

    #[test]
    fn duplicate_create_rejected() {
        let mut vfs = Vfs::new(100).unwrap();
        vfs.mkdir(0, "a").unwrap();
        assert_eq!(vfs.mkdir(0, "a"), Err(FsError::Duplicate));
        // Same name under a different parent is fine.
        let a = 1u16;
        assert_eq!(vfs.mkdir(a, "a"), Ok(2));
    }

    #[test]
    fn quota_over_limit_rejected_atomically() {
        let mut vfs = Vfs::new(50).unwrap();
        assert_eq!(vfs.write_file(0, "big", 51), Err(FsError::OverQuota));
        assert_eq!(vfs.used(), 0); // rejected write consumes no slot
        assert_eq!(vfs.write_file(0, "ok", 50), Ok(1));
        assert_eq!(vfs.used(), 50);
        assert_eq!(vfs.write_file(0, "one-more", 1), Err(FsError::OverQuota));
    }

    #[test]
    fn file_parent_is_not_a_dir() {
        let mut vfs = Vfs::new(100).unwrap();
        vfs.write_file(0, "f", 1).unwrap();
        assert_eq!(vfs.mkdir(1, "sub"), Err(FsError::NotDir));
        assert_eq!(vfs.write_file(1, "g", 1), Err(FsError::NotDir));
        assert_eq!(vfs.mkdir(99, "x"), Err(FsError::NotFound));
    }

    #[test]
    fn table_fills_then_rejects() {
        let mut vfs = Vfs::new(u64::MAX).unwrap();
        let names: Vec<String> = (0..MAX_NODES).map(|i| i.to_string()).collect();
        // Root occupies slot 0, so only MAX_NODES - 1 children fit.
        for (i, name) in names.iter().take(MAX_NODES - 1).enumerate() {
            assert_eq!(vfs.mkdir(0, name), Ok(i as u16 + 1));
        }
        assert_eq!(vfs.mkdir(0, "overflow"), Err(FsError::TableFull));
    }
}
