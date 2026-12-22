# VFS Model

`attos-fs` is a bounded virtual filesystem foundation: a flat node
table with parent links, path resolution, and quota accounting. All
operations fail closed — nothing overwrites, nothing truncates.

## Nodes

- Fixed capacity: `MAX_NODES = 16` slots, root included. Node 0 is
  always the root directory. A full table rejects with
  `FsError::TableFull`.
- Each node is `Dir` or `File` with a parent link and a name. A child
  name must be unique within its parent (`FsError::Duplicate`); the
  same name under a different parent is fine.
- Parent checks: creating under a missing id is `NotFound`, under a
  file is `NotDir`.

## Quota

- `Vfs::new(quota)` rejects `quota == 0` (fail-closed construction).
- File creation accounts its byte size; a write that would exceed the
  quota rejects with `OverQuota` *before* consuming a table slot, so
  rejected writes leave `used()` untouched. Directories account 0.

## Path resolution

`resolve` walks `/`-separated segments from the root:

- Empty segments and `.` are skipped.
- `..` climbs one level, clamped at the root (never escapes).
- A missing segment is `NotFound`; the empty path resolves to root.

## Status

Model checks only, not implementation proofs. Zero external
dependencies; `cargo test` runs fully offline.