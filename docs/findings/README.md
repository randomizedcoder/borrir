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

| finding                                                                             | corpus                                      | status                                                                    | where                                                                                                                                                                                                           |
| ----------------------------------------------------------------------------------- | ------------------------------------------- | ------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `mesh_path_move_to_queue()` drops frames it cannot move (BN1)                       | kernel `net/` (borrir-net scan, 2026-12-22) | **posted** — RFC to linux-wireless 2026-12-23                             | xtcp2 branch [`docs/mesh-rfc-sent`](https://github.com/randomizedcoder/xtcp2/blob/docs/mesh-rfc-sent/docs/netlink/upstream/kernel-mesh-gate-queue-move-drops-frames.md): the note, the VM evidence, the posting |
| `x25_accept()` leaves through `out2` without freeing the skb (BN2)                  | kernel `net/` (borrir-net scan, 2026-12-22) | **closed as not a bug, never sent** — analysis kept                       | xtcp2 branch [`docs/mesh-rfc-sent`](https://github.com/randomizedcoder/xtcp2/blob/docs/mesh-rfc-sent/docs/netlink/upstream/kernel-x25-accept-skb-not-freed.md)                                                  |
| `netlink_dump` stores its frame extack into the heap callback (E0005 family)        | kernel `net/`+`drivers/net/`                | family-FP (read) — note written                                           | [kernel-netlink-dump-extack.md](kernel-netlink-dump-extack.md)                                                                                                                                                  |
| ss/tc parser leaks: the partial filter tree on syntax error                         | iproute2                                    | **verified, reproduced** — posting candidate                              | [iproute2-ssfilter-parse-leaks.md](iproute2-ssfilter-parse-leaks.md)                                                                                                                                            |
| ss.c: the follow-request store, freecon wrappers, the render pool                   | iproute2                                    | read — family-FP (one is D3's real leak)                                  | [iproute2-ss-rows.md](iproute2-ss-rows.md)                                                                                                                                                                      |
| devlink: the `@.str.N` rows (230) and five container hand-offs                      | iproute2                                    | read — family-FP; fixes the K6 mechanism                                  | [iproute2-devlink-rows.md](iproute2-devlink-rows.md)                                                                                                                                                            |
| the global-filter flush buffer: four E0005 stores                                   | iproute2                                    | family-FP (read)                                                          | [iproute2-flush-buffer-rows.md](iproute2-flush-buffer-rows.md)                                                                                                                                                  |
| netdev_rx_queue_reconfig: the swap phi-pair (the one plain kernel E0002)            | kernel `net/`                               | family-FP (read) — swap either-or                                         | [kernel-netdev-rxq-reconfig.md](kernel-netdev-rxq-reconfig.md)                                                                                                                                                  |
| the E0007 container hand-off inventory: nine mechanisms, first PR (sysctl) measured | kernel `net/`+NFS                           | family-FP (read) — mechanism 8 measured clear in #10; mechanisms 4/1 next | [kernel-e0007-container-family.md](kernel-e0007-container-family.md)                                                                                                                                            |
| the leads below                                                                     | all four corpora                            | `lead` / `family-FP`                                                      | [leads.md](leads.md)                                                                                                                                                                                            |

The two verified findings came from the all-of-`net/` scan (1,451 files,
borrIR `kernel-leak-shapes` at `0895840`, 2026-12-22). Its report was not
kept, but the scan is no longer lost work: xtcp2 branch `n3-adjudication`
lands it as the `borrir-net` nix target (`nix/borrir/net.nix`) beside the
net-leak VM harness (four kernels, kmemleak and failslab) that adjudicated
BN1/BN2. That this record was written while the four current scans'
reports were still fresh is the lesson the first scan paid for.
