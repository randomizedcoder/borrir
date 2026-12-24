# The findings record

What the borrIR scans found in the kernel, iproute2 and NFS: one record per
corpus inventory, one queue of leads to investigate, and one note per finding
that gets investigated. The convention is the netlink corpus's
([xtcp2 `docs/netlink/upstream/`](https://github.com/randomizedcoder/xtcp2),
`README.md` there): find a row, read the source at a pinned revision, decide
false positive or bug, and only then does anything leave the repo.

**This directory is fork-local.** It rides the fork's branches and is never
part of an upstream borrIR PR. Postings, drafts and verify logs stay in xtcp2
(`docs/netlink/upstream/`, `docs/nfs/upstream/`); this record links them and
holds the scan-side inventory and the triage.

The three parts:

- [scans.md](scans.md) — every corpus: how it is scanned, at which pin, with
  which rules and borrir build, what it reported, and the first-pass
  classification of every check-code family.
- [leads.md](leads.md) — the investigation queue: every row that is not a
  known false-positive family, with the first source read where one has
  happened, and what remains to be read.
- [net-dig-plan.md](net-dig-plan.md) — the deep-dive plan for the
  networking leads (`netlink_dump`'s extack, `arpd`, the iproute2 rows),
  with the anchors already gathered and the order of reads.
- one `*.md` per finding that gets investigated in full, named like the
  netlink corpus names them (`kernel-…`, `nfs-…`, `iproute2-…`), following the
  anatomy below.

## The anatomy of a finding note

Mirrors `kernel-x25-accept-skb-not-freed.md` in xtcp2:

- **Status** — where the investigation stands (see taxonomy below), what has
  and has not been reproduced.
- **Found** — the scan, the borrir build (branch, sha), the report row.
- **Code checked** — the pin (`v7.4-rc4 b6a9fa34ce41` for kernel corpora;
  compile-DB store paths for iproute2), and whether net-next / torvalds HEAD
  was checked before any posting.
- **Summary** — what the code does, at `file:line`, enough that a reader who
  has never seen borrIR output can check the claim against the source.
- **Impact** — what happens if the branch is reachable; what was measured.
- **What I may have wrong** — the honest section: paths not read, lore not
  searched, assumptions unverified.

## The status taxonomy

A scan row moves through:

| status       | meaning                                                                                                                                                                               |
| ------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `unreviewed` | in a report, not yet read at source                                                                                                                                                   |
| `family-FP`  | read, and it matches a named false-positive family (families live in [scans.md](scans.md); each is either covered by a plan K-item, a postfilter slot, or recorded as accepted shape) |
| `lead`       | read as plausible at source; queued in [leads.md](leads.md) for the full investigation                                                                                                |
| `verified`   | pinned at source or reproduced (the note exists, with evidence)                                                                                                                       |
| `posted`     | left the repo through xtcp2's postings; the note links the thread                                                                                                                     |

A finding already fixed upstream is still recorded — the note is how the
corpus's tolerance for the row is justified. A family classification is
recorded the same way: the family's evidence (three example rows, the IR
shape, why the source is safe) goes in the family's row in scans.md, not in
the lead queue.

## When a row is owed

The first pass over a corpus reads **every** E0002, E0005 and E0008 row at
source — those are the use-after-free, stack-escape and merge-state claims,
the codes with the highest true-positive rate — and samples the E0003/E0004/
E0006 mass by concentration until the family is named. E0007 and W0001 rows
are read when they are not covered by a family. Every read lands in
[leads.md](leads.md) the same session; promotion to a note happens when the
read says "plausible" or when a posting is drafted.

## Findings recorded

| finding                                                            | corpus                                      | status                                | where                                                                                                                                                                                                                             |
| ------------------------------------------------------------------ | ------------------------------------------- | ------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `mesh_path_move_to_queue()` drops frames it cannot move (BN1)      | kernel `net/` (borrir-net scan, 2026-12-22) | verified, drafted                     | [xtcp2: kernel-mesh-gate-queue-move-drops-frames.md](https://github.com/randomizedcoder/xtcp2/blob/main/docs/netlink/upstream/kernel-mesh-gate-queue-move-drops-frames.md), draft in `kernel-postings/3-mesh-gate-queue-requeue/` |
| `x25_accept()` leaves through `out2` without freeing the skb (BN2) | kernel `net/` (borrir-net scan, 2026-12-22) | verified (looks unreachable), drafted | [xtcp2: kernel-x25-accept-skb-not-freed.md](https://github.com/randomizedcoder/xtcp2/blob/main/docs/netlink/upstream/kernel-x25-accept-skb-not-freed.md), draft in `kernel-postings/4-x25-accept-free-skb/`                       |
| the leads below                                                    | all four corpora                            | `lead` / `family-FP`                  | [leads.md](leads.md)                                                                                                                                                                                                              |

The two verified findings came from a one-off scan of all of `net/`
(1,451 files, borrIR `kernel-leak-shapes` at `0895840`, 2026-12-22) whose
report was never preserved — the reason this record exists now, while the
four current scans' reports are fresh.
