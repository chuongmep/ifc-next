# Scaling results

Machine: Windows 11, 20 logical cores, 64 GB RAM, NVMe SSD. Release build.
Files are made with `cargo run --release --example gen -- out.ifc CELLS`. Each
cell has a wall with two openings, a mapped column, a slab and a triangulated
furniture item, at about 61 bytes per entity. Measurements come from
`bench/scale.ps1` (wall time, plus peak private memory and peak working set
sampled by `bench/measure.ps1`).

* **Private memory** is what the process itself owns: the index and the heap.
* **Working set** also counts pages of the memory-mapped file. The OS shares
  and reclaims those pages, so they are cache, not a requirement.

Other sessions were compiling on the same machine during these runs, so
times are conservative.

## Old engine (`b2c64a1`, whole file read into RAM) vs new engine, 1 GB file

| Step | Old: time / private | New: time / private |
|---|---|---|
| `info` | 2.08 s / 1784 MB | 0.52 s / 312 MB |
| `query #id` | 1.04 s / 1728 MB | 0.53 s / 311 MB |
| `query #id` with saved index | n/a | 0.08 s / 1 MB |
| `convert` to STL (1.48 M products, 113 M triangles) | 57.9 s / 2001 MB | 54.1 s / 334 MB |

The two STL files are byte-identical (same SHA-256). The old engine needs about
1.7× the file size in RAM, so it cannot open files larger than RAM. The new
engine needs about 12 bytes per entity of index while scanning, and almost
nothing once the index is saved.

## Editing a 1 GB file

`ifcnext edit` on the same kind of file (370 000 cells, 16.3 M entities,
1.09 GB): rename a wall, add a property set to another and delete a third
(with its openings), saved to a new file.

| Step | Time / private |
|---|---|
| `edit` (3 operations, save to a new path) | 2.36 s / 312 MB |
| `validate` of the result | 1.20 s / 312 MB |

Private memory is the same index the read-only commands build. Unchanged
entities are streamed from the memory-mapped original, so the edits
themselves cost almost nothing, and the file is never held in memory.

## New engine by file size

| Step | 1.0 GB (16.3 M entities) | 10.4 GB (163 M entities) | 35.8 GB (550 M entities) |
|---|---|---|---|
| `info`, scan without saved index | 0.52 s / 312 MB | 10.5 s / 1108 MB | 77.2 s / 1157 MB |
| `query #id`, scan | 0.53 s / 311 MB | 11.0 s / 1108 MB | 80.2 s / 1158 MB |
| `index` (scan + save `.ifcx`) | 0.70 s / 311 MB | 23.7 s / 1107 MB | 69.7 s / 1158 MB (index 6.6 GB) |
| `info` with saved index | 0.07 s / 4 MB | 0.07 s / 26 MB | 0.07 s / 0 MB |
| `query #id` with saved index | 0.08 s / 1 MB | 0.09 s / 0 MB | 0.08 s / 1 MB |
| `elements -t IfcWall --count` | 0.48 s / 64 MB ¹ | 0.10 s / 0 MB | 0.09 s / 1 MB |
| `elements` walls, name filter, `--limit 5` | 0.23 s / 9 MB | 0.75 s / 56 MB | 4.89 s / 183 MB ² |
| `elements -g type` (all objects) | 1.34 s / 83 MB ¹ | 0.07 s / 26 MB | 0.07 s / 86 MB |
| `validate` (decode every entity) | 0.82 s / 6 MB | 10.9 s / 28 MB | 56.0 s / 88 MB |

¹ Measured before counts and type groups were answered from the index. On
10 GB the same two steps took 6.3 s and 17.5 s before that change.

² The first five matches lie further into the 36 GB file, so more of it is
paged in from a cold cache before the limit is reached.

Times are wall clock; MB is peak private memory. Per GB, the scan steps are
slower on 35.8 GB than on 10 GB: the 36 GB file no longer fits in the OS page
cache, so the scan reads from disk.

## The same on cloud Linux, 2027-01-01

`dev` at 1a52b74 (0.10.0 with four geometry fixes), 4 cores, 16 GB RAM, files from the same generator. Measured with
`paper/experiments/scale.py` (median of 5 runs on 1 GB and 3 on 10 GB). This is another machine than that above, so
compare the steps, not the two tables. MB is the peak of the private memory.

| Step | 1.1 GB (17 M entities) | 11.3 GB (170 M entities) |
|---|---|---|
| `info --no-index`, scan | 678 ms / 263 MB | 6.4 s / 2613 MB |
| `info`, scan and save the index | 881 ms / 268 MB | 9.0 s / 2611 MB |
| `info` with saved index | 3 ms / 0 MB | 4 ms / 0 MB |
| `query #id` with saved index | 3 ms / 0 MB | 3 ms / 0 MB |
| `elements -t IfcWall --count` | 3 ms / 0 MB | 3 ms / 0 MB |
| `elements -g type` (all objects) | 3 ms / 0 MB | 3 ms / 0 MB |
| `elements` walls, name filter, `--limit 5`, first time ³ | 393 ms / 4 MB | 4.7 s / 29 MB |
| the same again ³ | 63 ms / 11 MB | 3.9 s / 29 MB |
| `validate` (decode every entity), no index | 2.2 s / 299 MB | 24.5 s / 2845 MB |
| `validate` with saved index | 1.5 s / 90 MB | 13.4 s / 913 MB |

³ Since 0.9.0 a list of elements also says which lines of the file cannot be read. That reads the line of every object
until the query table of the file exists, which a background process makes after the first query for files up to 2 GB.
Above that, every such list pays for it: with 0.7.0 these two steps took 69 and 60 ms on 1 GB, 143 and 145 ms on 10 GB.

### What makes this scale

* The file is memory-mapped, never copied. The working set stays near 2 GB
  even for a 36 GB file.
* The index packs offset and type into one `u64` per id, plus a `u32`
  per-type position. It is built in parallel batches, with no per-entity
  temporary vectors.
* A saved index (`ifcnext index`) is memory-mapped on open. Re-opening takes
  milliseconds whatever the file size, and the index itself is also paged
  by the OS.
* Queries only compute what they touch. Counts and type groups come from the
  index. Attributes, property sets, spatial structure, types and materials
  are decoded only when a field or filter needs them. Results stream in
  batches of 65,536.
* `convert` streams products in batches of 4,096 and overlaps geometry with
  writing. GLB output is split into parts below the 4 GiB format limit.

### Limits

* Files up to 1 TiB (40-bit offsets) and 16 M distinct type names.
* While indexing without a saved index, RAM is about 7–12 bytes per entity. A
  500 GB file (≈ 8 billion entities) needs about 60–90 GB of RAM to build its
  index once. After `ifcnext index`, opening it needs almost none.
* Geometry preparation (`Kernel::new`) still resolves all placements up front.
  Its memory grows with the number of placements; it is bounded on the
  1–10 GB files measured here but not yet out-of-core.
* The largest file measured on this machine is 35.8 GB. Only 52 GB of disk was
  free, and the saved index needs another ~6.6 GB. Larger sizes are projected
  from the linear scaling above, not measured.

## Validation rules

`ifcnext validate FILE --rules SET` with the sample rule sets of
`crates/ifcnext-validate/rules/` (release build, best of three runs). *Run* is
the engine's own time for the rule set, as the report gives it; *total* is the
whole command, opening the file included.

| Model | Rule set | Elements checked | Issues | Run | Total |
|---|---|---|---|---|---|
| Revit MEP sample (35 MB, 376 k entities) | Revit export hygiene (8 rules) | 13 707 | 26 | 193 ms | 0.22 s |
| | MEP systems (4 rules) | 2 445 | 1 320 | 61 ms | 0.10 s |
| | ISO 19650 basics (7 rules) | 490 | 439 | 34 ms | 0.08 s |
| | `basic.ids` (5 specifications) | 905 | 18 | 34 ms | 0.07 s |
| Generated, 20 000 cells (57 MB) | Revit export hygiene | 120 001 | 120 001 | 212 ms | 0.30 s |
| | ISO 19650 basics | 60 001 | 120 000 | 73 ms | 0.13 s |

Most of a run is building the indexes the rules need (properties, the
relation graph), once per run; each rule then checks its elements in
parallel.
