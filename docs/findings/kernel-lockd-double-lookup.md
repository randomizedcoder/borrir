# The double-lookup trio: the either-or move, IR-confirmed

Three rows, one idiom, all family-FP. The leads entry called the shape
before this read; the walk below confirms it at IR level, exactly as
[kernel-netdev-rxq-reconfig.md](kernel-netdev-rxq-reconfig.md) did for
its swap instance.

| row                                                             | function                 | IR names (report)      |
| --------------------------------------------------------------- | ------------------------ | ---------------------- |
| `fs/lockd/clntproc.c:123:2` E0002 — use after free              | `nlmclnt_find_lockowner` | `%.0191` (root `%137`) |
| `fs/lockd/svclock.c:369:2` E0002 — use after free               | `nlmsvc_find_lockowner`  | `%.0189` (root `%137`) |
| `fs/nfs/inode.c:1184:1` E0002 — use after free (source `:1183`) | `nfs_get_lock_context`   | `%.0168` (root `%149`) |

Verdict: **family-FP**. Same status for all three; same family as the
rxq swap-pair note — the merge lattice's either-or free/move.

## The idiom at source

Find under lock; on miss, allocate; re-lookup (the race check); then
either **take over** — publish the new object, `res = new; new = NULL`
— or **lose the race** — keep the other object as `res` and orphan the
allocation. The free and the moved value are on mutually exclusive
paths:

- client: `fs/lockd/clntproc.c:100-124` (`kfree(new)` `:122`,
  `return res` `:123`)
- server twin: `fs/lockd/svclock.c:344-370` (`kfree(new)` `:368`,
  `return res` `:369`)
- NFS lock contexts: `fs/nfs/inode.c:1155-1186` — with a third arm:
  `get_nfs_open_context()` failure makes `res = ERR_PTR(-EBADF)`
  (`:1181` still orphans `new`; `return res` `:1183`)

## The IR confirm

Each unit regenerated exactly as the driver builds it (compile-DB
entry, `keep_flags`, `PASSES`, `ownership.annotate`, `borrir check
--escape-on-call --assume-external-reads`, the 26-rule `nfs.json`
recovered from xtcp2 `92ee5a2da`); IR kept at `/tmp/lockd-ir/`. All
three reproduce in isolation with the same phi names and roots as the
scan rows — the reports are self-contained, not cross-unit artifacts.

`nlmclnt_find_lockowner` is the exemplar:

- `%137 = __kmalloc_cache_noprof(...)` — the root (`kmalloc_obj`'s
  constant-size arm). The fallback arm `%139 = __kmalloc_noprof`
  (`.ll:3328`) is unmodeled by the rules (no ownership claim, no
  report); both arms feed `%.0187` (`.ll:3332`), so the partition
  below holds for either root.
- Block `%305` (`.ll:3664-3665`): `res` (`%.1192`) and `new` (`%.1`)
  are phis over the **same three edges**:
  - `%304` (takeover): `res = %.0186` (→ `%137`), `new = null` — the
    `new = NULL` revoking store, the same primitive as
    [netlink_dump's `cb->extack = NULL`](kernel-netlink-dump-extack.md)
  - `%280`/`%276` (race lost / alloc failed): `res = %278`
    (re-lookup), `new = %.0186` (→ `%137`)
- `kfree(%.0190)` frees `new`'s phi (`.ll:3673`); `ret ptr %.0191`
  returns `res`'s (`.ll:3674`).

`nlmsvc_find_lockowner` is line-for-line the same
(`%.1189`/`%.1188` at `.ll:1149-1150`, kfree `.ll:1153`, ret
`.ll:1154`). `nfs_get_lock_context` adds the EBADF arm — `%.2`/`%.1`
at `.ll:8067-8068` (`res = inttoptr -9` `%307` at `.ll:8063`), merged
into `%.1169`/`%.0167` at `.ll:8072-8073`, kfree `.ll:8076` — and an
early `ERR_PTR(-ENOMEM)` return that exits before the merge.

## The mechanism

The lattice reads `kfree`'s operand as a may-set containing `%137`
(true on the orphan edges) and the returned value as a may-set
containing `%137` (true on the takeover edge) — two independent
may-sets, so the return reads as a use after the free. But **on every
incoming edge, the root is in at most one of the two phis**: the
takeover edge that puts `%137` in `res` is the edge that nulls `new`
(`kfree(NULL)` is a no-op), and the edges where `kfree` really frees
`%137` are edges where `res` is the other object. Path-disjoint facts,
merged into independent may-sets — the same lattice root cause as the
rxq swap.

## The K-item: correlated phi pairs at one merge

Family instances so far, both IR-confirmed:

1. **swap** (`kernel-netdev-rxq-reconfig.md`): two phis with inverse
   predecessor maps — each buffer moves to the other variable; a
   genuine exchange, both roots alive
2. **move-out** (this note): `res` takes the root, `new` nulls it (the
   revoke), `new` freed on the complement edges

The generic property: phis `P` (later used) and `Q` (later freed) over
a common merge block, whose maps for a root `R` are **edge-disjoint**
(`R ∈ P` on edge set `E`, `R ∈ Q` on `E'`, `E ∩ E' = ∅`). Then no path
through the merge uses and frees `R` together. The per-slot may-set
join cannot see a property of two phis at once; that is the item.

## Erratum (2026-12-24, from the dev.c read)

The parenthetical above — "the fallback arm `%139 = __kmalloc_noprof`
(`.ll:3328`) is unmodeled by the rules (no ownership claim, no
report)" — is **wrong in mechanism**. Both arms carry clang's
`noalias` (the kernel's `__malloc` attribute) and borrIR reads
`noalias` returns as owned allocations, so both `%137` and `%139` are
roots; the E0002 simply reports one root (`%137`) for the use site.
The partition claim is unaffected — both arms feed the same phi
`%.0187`, so the edge-disjointness holds for either root, exactly as
the caveat below anticipated. See
[kernel-net-dev-rows.md](kernel-net-dev-rows.md) for the mechanism.

## What I may have wrong

- Edge-disjointness is verified here at the three merge points I read,
  all single-entry acyclic merges. A K-item implementation must check
  the per-edge disjointness, not assume it — a checker that cleared
  the report without the check would hide genuine double-frees (the
  rxq note's caveat, repeated).
- If a merge sits inside a loop, per-edge disjointness needs the
  back-edges too; none of the three instances does, but the family's
  definition should say it.
- The `%.0168` name in the inode row is a phi (`res` at return), not
  the root — the same lattice tell as rxq's `%.0119`.
- The unmodeled `__kmalloc_noprof` arm is a rules fact; if the rules
  gain it, each report's root set doubles and the partition property
  holds identically for both arms.
- The scan row's `:1184` is the span's closing brace; the statement is
  `:1183`.
