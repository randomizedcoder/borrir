# PR log — summary and severity

Fork-local like the findings record: this file is never PR'd upstream
itself. One section per open PR, in merge order (the branches stack;
review from #3 down). Severity is about what the PR fixes, not its
diff size:

| severity | meaning                                                            |
| -------- | ------------------------------------------------------------------ |
| critical | the checker panics, or unsoundly clears a real finding             |
| high     | a false-positive family at corpus scale (100+ rows before → after) |
| medium   | a bounded family with a named real-code witness                    |
| docs     | no behavior change                                                 |

The findings-side severities (what the scans _found_) are the findings
record's own statuses — [findings/README.md](findings/README.md).

## Summary

| PR  | branch → base                       | severity | fixes                                                                                                                                                                                      | rows (before → after)                                                                                                                                                  |
| --- | ----------------------------------- | -------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| #3  | `kernel-leak-shapes` → main         | high     | three clang shapes on the leak check (E0007)                                                                                                                                               | net/ipv4+6 E0007 461 → 147; NFS 905 → 241; netlink 441 → 131                                                                                                           |
| #4  | `kernel-err-bands` → #3             | high     | error-band guards: an alloc that lands in an `IS_ERR`-style band is not a leak                                                                                                             | netlink canonical E0007 169 → 127                                                                                                                                      |
| #5  | `kernel-slot-handoff` → #4          | medium   | a captured slot hands its contents off with the slot                                                                                                                                       | `rt6_insert_exception` 2 rows; iproute2 49 → 48; netlink byte-identical                                                                                                |
| #6  | `kernel-frees-through` → #5         | medium   | a frees-rule argument frees what its memory holds (`destroy(&w)`)                                                                                                                          | probe clean; NFS byte-identical (real `rsi_free` needs K2c)                                                                                                            |
| #7  | `kernel-field-flag` → #6            | medium   | two loads of one heap field are one flag; a writer between them retires it                                                                                                                 | broad `net/`+`drivers/net/` 4379 → 4377, E0007 182 → 180 — exactly the `udp_tunnel_nic_register` pair; netlink byte-identical                                          |
| #8  | `findings-record` → #7              | docs     | the findings record: corpora, families, leads, six read notes                                                                                                                              | —                                                                                                                                                                      |
| #9  | `kernel-w0001-deref` → #7           | high     | W0001 demotes to a note unless the synthesized pointer is used for a memory access in the function (the new `Severity::Note`)                                                              | non-W0001 byte-identical on all four scans; W0001 splits — net broad 972 → 310 warnings + 707 notes, netlink 833 → 286 + 589, NFS 1041 → 459 + 604, iproute2 1 → 1 + 0 |
| #10 | `kernel-stack-field-slots` → #9     | high     | stack-struct fields are slots; the call guard over a slot's address is position-aware (sysctl family, mechanism 8)                                                                         | E0007: netlink canonical 129 → 115, net broad 180 → 148, NFS 211 → 199, ipr unchanged — 44 cleared, +8 new NFS rows in two root-caused deferred families               |
| #11 | `kernel-asm-elementtype-args` → #10 | medium   | the asm operand list opens after the constraint string — `elementtype(…)` operands used to cut the list short, so `--escape-on-call` never saw the `xchg` publish                          | E0007: net broad 148 → 140, NFS 199 → 198, canonical and ipr byte-identical — 9 cleared, zero new rows                                                                 |
| #12 | `kernel-postfree-publish` → #11     | medium   | the post-free publish is judged through the `phi` it stores (and only while the root's own register goes quiet after it); `null_tested_roots` accepts a null leaf fed by the freeing block | E0007: netlink canonical 115 → 113, net broad 140 → 138, NFS and ipr byte-identical — 2 cleared, zero new rows; the guarded-alias FP family pinned                     |

## #3 `kernel-leak-shapes` → main — high

Three shapes clang emits for ordinary kernel code were all reported as
leaks; each is now handled:

- **Pointer cast to an integer and back** (`rcu_assign_pointer` casts
  through `uintptr_t`): a full-width `ptrtoint`→`inttoptr` round trip is
  a copy that keeps provenance, not a borrow. Narrower or arithmetic'd
  integers still warn W0001.
- **Allocation made only under a flag**
  (`new = on ? kmalloc(...) : NULL`): a root allocated only under one
  outcome of an integer parameter (or a comparison of one with a
  constant, e.g. `sel >= 0`) owns nothing on the other outcome's edge.
- **Failed-realloc alternatives and stale phi values** (also: phi edges
  kept through lossless pointer copies, target layouts honored).

Carries the fixture hardening: `llvm-as` verifies the fixtures' bitcode
and diagnostics are compared, so a malformed fixture can't pass silently.

Linux v7.4-rc4 allmodconfig, xtcp2 harness, before → after:

| scan                   | files | E0007     | W0001       | queue   |
| ---------------------- | ----- | --------- | ----------- | ------- |
| `net/ipv4`, `net/ipv6` | 227   | 461 → 147 | 1270 → 599  | 25 → 13 |
| NFS                    | 170   | 905 → 241 | 1075 → 1041 | 11 → 11 |
| netlink surface        | 155   | 441 → 131 | 743 → 550   | 9 → 9   |

## #4 `kernel-err-bands` → #3 — high

**K1.** The kernel's error-band tests (`IS_ERR(p)`,
`ZERO_OR_NULL_PTR(p)`, `p == ERR_PTR(-ENOMEM)`) treat the value an
allocation landed in as the test of whether it exists at all: a pointer
reachable only with the value an `ERR_PTR` takes owns nothing, so the
band edge is non-allocating. Netlink canonical re-measured at the
xtcp2 `roots.nix`: E0007 169 → 127, exactly the error-band family (the
±2 rows against the recorded numbers are xtcp2 rules drift, documented
in [findings/scans.md](findings/scans.md)). Also carries
`docs/kernel-checker-plan.md` and the `docs/probes/` corpus (the
probes' matrix is the K-items' definition of done).

## #5 `kernel-slot-handoff` → #4 — medium

**K2a.** A captured slot — a stack or heap cell whose address escaped,
so its contents are owned — hands its contents off with the slot
itself: `rt6_insert_exception()`'s bucket allocation stores into a
captured cell and later frees through the same cell, which the lattice
previously read as a leak. Witness: `rt6_insert_exception`'s two rows
clear (14 → 12 E0007 on the compiled file); iproute2 drops exactly one
row (49 → 48). The canonical netlink surface is byte-identical (3200
findings, 129 E0007) — the shape is narrow, as designed.

## #6 `kernel-frees-through` → #5 — medium

**K2b.** A frees-rule argument's memory holds objects; freeing through
the rule frees what the memory holds — `destroy(&w)` releases `w`'s
fields, not just the struct. Probe `slot.c f` (the shape distilled)
goes clean; `clang-frees-through.ll` pins the same shape compiled from
C. The NFS scan is byte-identical before and after (1740 findings, 211
E0007): the real `rsi_free`/`free_svc_cred` family hops through a
same-module helper, which is K2c's open decision (a harness-rules
question), so no real-corpus rows move yet — stated in the PR, not
hidden.

## #7 `kernel-field-flag` → #6 — medium (with a critical verification story)

**K3.** Two loads of one field of an owned heap object are one flag:
`udp_tunnel_nic_register()` allocates, stores the pointer into
`dev->udp_tunnel_nic_info`, reloads it later, and frees in between —
the reload was read as a fresh leak. Now a dominating writer between
any two tested loads of the field retires the flag (all-pairs
interval; writer place = base register + path). Witness: the broad
`net/` + `drivers/net/` scan drops exactly the two
`udp_tunnel_nic_register` rows (4379 → 4377 findings, E0007 182 →
180); netlink canonical and NFS and iproute2 byte-identical.

The verification story the log entry records: the first implementation
(a same-block pair skip) was **unsound** — a reverse same-block pair
can be a real loop back-edge path — and **panicked** on 13 kernel
files (`slice index starts at 8 but ends at 5`, `checker.rs:3534`). It
was replaced with the whole-block interval before the PR opened: the
short way between two loads and the long way through a loop are not
told apart, so soundness wins. The delivered PR contains neither
defect; the fixture `flag-field.ll` pins both directions (11
functions, 6 designed negatives). The capability is corpus-flag
dependent, honestly: it needs `--assume-external-reads` because the
alloc-tag `__SCT__WARN_trap(ptr)` passes an inline-asm pointer no model
resolves — pinned by `clang-guard.ll`'s flagless row.

## #8 `findings-record` → #7 — docs

The findings record (fork-local by design): [findings/scans.md](findings/scans.md)
(four corpora with provenance and by-check inventories),
[findings/leads.md](findings/leads.md) (the triage queue),
[findings/net-dig-plan.md](findings/net-dig-plan.md) (the networking
dives, D1–D6 all executed), and fourteen read notes —
[kernel-netlink-dump-extack.md](findings/kernel-netlink-dump-extack.md)
(family-FP; lore walked),
[iproute2-ssfilter-parse-leaks.md](findings/iproute2-ssfilter-parse-leaks.md)
(**a real, novel leak** — the posting candidate),
[iproute2-ss-rows.md](findings/iproute2-ss-rows.md),
[iproute2-devlink-rows.md](findings/iproute2-devlink-rows.md) (fixes
the `@.str.N` mechanism — the K6 refiner is sound),
[iproute2-flush-buffer-rows.md](findings/iproute2-flush-buffer-rows.md),
[kernel-netdev-rxq-reconfig.md](findings/kernel-netdev-rxq-reconfig.md)
(the swap phi-pair — the either-or lattice family's kernel instance),
[kernel-lockd-double-lookup.md](findings/kernel-lockd-double-lookup.md)
(the partition pair — K-item witness),
[kernel-nfs-retry-loops.md](findings/kernel-nfs-retry-loops.md) (the
loop-join family),
[kernel-nfs-sync-rpc-args.md](findings/kernel-nfs-sync-rpc-args.md),
[kernel-net-devmem-rows.md](findings/kernel-net-devmem-rows.md),
[kernel-net-dev-rows.md](findings/kernel-net-dev-rows.md) (also the
two-arms mechanism correction, with errata in the lockd and
retry-loop notes),
[kernel-net-sched-rows.md](findings/kernel-net-sched-rows.md), and
[kernel-net-fastopen-igmp-rows.md](findings/kernel-net-fastopen-igmp-rows.md)
(closes the E0007 concentration queue: eight files, seven publish
variants, one family — K5's item), and
[kernel-e0007-container-family.md](findings/kernel-e0007-container-family.md)
(the K5 investigation phase: the residue as nine distinct mechanisms,
the sysctl stack-struct family as the largest bucket at ≈43 net rows,
the reproducer bank in `/tmp/k5-probe/`, and the fix ordering).

## #9 `kernel-w0001-deref` → #7 — high

K4 of the plan: W0001 was the largest count in every scan, and most of it
was pointers that are only compared, stored or returned — `ERR_PTR`
arithmetic, pointer tagging, address math. `memory_access_values()`
seeds the values used for a memory access (every load/store pointer,
arguments the `CallSite` table says are freed or moved, and the
aggregate-copy intrinsics — C's `*a = *b` lowers to those) and closes
backwards through the value-preserving producers, over-approximating
toward kept warnings; the rest demotes to the new `Severity::Note`
(same code and span — `by-check` keys and the selftest's code
comparison cannot move). Non-W0001 rows byte-identical on all four
scans; net broad 972 → 310 warnings + 707 notes, netlink 833 → 286 +
589, NFS 1041 → 459 + 604, iproute2 1 → 1 + 0 (its one W0001 genuinely
loads through). Reading note: the driver keys rows by severity, so 45
positions holding both a kept and a demoted inttoptr split one deduped
row into two — 972 keys become 1017, nothing new. 60 tests, the probe
gains the loaded-through negative, xtcp2's kernel fixture gains both
rows (12, still PASS).

## #10 `kernel-stack-field-slots` → #9 — high

K5's first PR, the sysctl family (mechanism 8 of the E0007 container
inventory) as two code commits. **`d981107`** makes the call guard
position-aware: a call over a slot's address blocks a load only when
it can execute before it — same block only at an earlier position, and
cross-block only on a path that need not pass the store's block (the
store overwrote whatever the callee wrote; this also handles the
kernel's entry-block `memset` over the whole struct). **`89a2c4b`**
keys a stack-struct field as `<alloca>#<idx>,<idx>,…` — constant
`getelementptr` indices from a non-`ptr` alloca — so every
per-statement re-materialized address of the field is one slot;
`slot_load_names_last_store` is generic over the key and shares every
guard with plain slots. Two stored pointers, or a non-pointer store
covering the field's bytes, is ambiguous and not followed; a call
over the whole struct marks every field of that struct.

Measured honestly against a `def8d2b` baseline worktree build
(`/tmp/{nl3,nlb,nfs3,ipr3}-k5-{base,new}`): E0007 netlink canonical
**129 → 115**, `net/`+`drivers/net/` **180 → 148**, NFS **211 →
199**, iproute2 byte-identical — 44 rows cleared. The clear splits:
sysctl_net_ipv4 18 (the three handlers; `proc_tcp_fastopen_key`'s 6
stay for mechanism 4), mptcp/ctrl 12, `gred_change` 2 via the guard
half (`gred_change_vq(&prealloc)` must pass the kzalloc store blocks
before the `kfree`; both real paths leak-free), and NFS 12 in the
RPC arg structs (`nfs3_proc_link`'s `res.fattr = nfs_alloc_fattr()` …
`nfs_free_fattr(res.fattr)` — the same stack-struct mechanism, not in
the original estimate). Non-E0007 rows: nothing moved except 8 new
NFS rows in two root-caused deferred-family sites — `write_filehandle`
E0003+E0006 (the guard exposes the real `dname`/`path` alias into one
buffer, both read by the tracepoint — K6's idiom) and
`nfsd4_list_rec_dir` E0008 ×6 (the field identity roots the stack
`list_head`, so `list_for_each_entry_safe` reports maybe-freed at the
merge — the `list.h` family). Both left as leads in the container-family
note. The xtcp2 `sysctl_table_handoff` row caught two boundary bugs
before the scan (a scalar `alloca` beside the struct made every
struct's fields opaque; another struct's call marked this struct's
fields) — fixed and pinned in `tests/ir/field-slots.ll` (9 functions,
4 expected rows; 8 rows on the parent). 62 tests, xtcp2 kernel 14
rows, probes and regressions unchanged.

## #11 `kernel-asm-elementtype-args` → #10 — medium

K5's mechanism 4 (the atomics publish) was a **parser bug**. The
kernel's `xchg()`/`cmpxchg()` lower to inline assembly on x86 — not
`atomicrmw` — and the operand lists carry `elementtype(…)`:
`tcp_fastopen_reset_cipher`'s `"xchgq ${0:q}, $1", "=r,=*m,0,*m,~…"
(ptr elementtype(ptr) %316, ptr %.0204, ptr elementtype(ptr) %316)`.
`parse_asm_call` found the argument list by taking the last `(` outside
quotes; with `elementtype(…)` that lands inside the last one, the list
never parsed, and no operand reached the checker — so `--escape-on-call`'s
readonly-and-may-capture hand-off could not see the publish (a minimal
xchg probe is clean under the flag once the args parse; the pre-fix
binary reports it). The fix takes the opener as the first `(` after the
template and constraint strings close.

Measured against a `5176901` baseline worktree build
(`/tmp/{nl3,nlb,nfs3,ipr3}-k6-{base,new}`): net broad E0007 **148 → 140**
(`tcp_fastopen_reset_cipher` 6 plus `cipso_v4_req_setattr` 2 — the same
`unrcu_pointer(xchg(&req_inet->ireq_opt, opt))` publish, old freed by
`kfree_rcu`, failure label frees both — read and verified), NFS
**199 → 198** (`nfs_netns_identifier_store`'s `kmemdup_nul` published by
`xchg(&c->identifier, p)` — read and verified); netlink canonical and
iproute2 byte-identical; **zero new rows on all four scans** (an asm
operand is readonly — no aliasing, no mutation, no frees — so the other
effects an arg could carry do not fire).

The two surviving rows are not mechanism 4, read at source and IR after
the fix: `netdev_core_stats_alloc`'s cmpxchg now _does_ escape through
the parsed operand, but the `if (p && cmpxchg(...)) free_percpu(p)`
NULL guard's skip edge joins the publish edge and the lattice's
`(Escaped, Live) → Live` keeps the row — reclassified to mechanism 2
(either-or). And the earlier claim that `proc_tcp_fastopen_key`'s 6 were
the atomics shape was wrong: read in IR they are mechanism 8's residue
(the `kfree` reload blocked by the whole-struct `proc_dostring(&tbl)`
call, the `snprintf` escapes maybe-path) — the named-callee `proc_do*`
fact the mechanism-8 errata removed is what this one function needs.
Both corrections are recorded in the container-family note. Fixtures:
`tests/ir/asm-elementtype.ll` (the unconditional publish clean under the
flag, the cmpxchg-maybe row staying, a register-only paren-free control —
a paren-free `*m` control cannot be written, LLVM requires `elementtype`
on indirect constraints) + `asm_elementtype`; xtcp2 gains the same two
shapes as C (`asm_xchg_publish` clean, `asm_cmpxchg_maybe` E0007; clang
22 emits the kernel's exact constraint shapes): 16 rows PASS. 63 tests;
`memory_access_values` still does not seed asm operands — recorded as a
W0001-demotion gap with no row in today's corpora.

## #12 `kernel-postfree-publish` → #11 — medium

Mechanism 1, the post-free publish: `netdev_rx_queue_set_rps_mask`
(net-sysfs.c) kzallocs the fresh map, the empty-map arm frees it and
nulls the local, and `rcu_assign_pointer(queue->rps_map, map)` publishes
the merge `phi`. The freed path feeds the `phi` NULL, so the paths that
put the root in it still own it — but `escape()` judged the hand-off by
the root's own state (MaybeFreed after the join) and `null_tested_roots`
refused the null test (its NULL leaf fed from a block reachable after
the allocation — the freeing block). Three changes: `escape()` judges
through `state_through(val, root)` (the kernel's publish reaches it
through the `ptrtoint`/`inttoptr` round trip #11's copy chain follows);
the **quiet gate** — the hand-off speaks for the root only while the
root's own register and its non-`phi` copies go quiet after it; and
`null_tested_roots` accepts a NULL leaf fed by the block that frees the
root, plus a first-tuple freshness fix (the tested `phi` is fresh at a
test in its own block when that block is not the allocating one —
`merged-null`'s 7 pins all hold).

The quiet gate came from a probe built to test the change: without it,
`free(map); map = NULL; publish; *alias` — a genuine UAF through the
stale alias on the freed path — went from 2 rows to 0. With it that
shape keeps E0008+E0007, and the guarded variant keeps 2 rows too: a
**pinned FP family** (the use is live-path only, but liveness is
path-insensitive). Measured against a `556de63` baseline worktree
(`/tmp/{nl3,nlb,nfs3,ipr3}-k7-{base,new}`): E0007 netlink canonical
**115 → 113**, net broad **140 → 138**; NFS and iproute2 byte-identical;
zero new rows on all four scans. The "igmp share unverified" from the
inventory is resolved: `sf_setstate`'s 6 rows are not this mechanism.
Fixtures: `tests/ir/postfree-publish.ll` (publish clean, stale-alias and
guarded-alias both 2 rows) + `postfree_publish`, verified to pin (the
parent reports the publish as an E0007 the test does not expect); xtcp2
gains `postfree_publish` (clean) and `postfree_stale_alias` (E0007+
E0008): 18 rows PASS, pin verified against the parent binary. 64 tests;
probes: only `rps.ssa` moved (1 → 0 — the mechanism-1 pin); `rps.o0`
stays 1 (the slot-held-two-values boundary).

## Drafts

- **#1 `fix/heap-field-reload`** (3 commits): follow a pointer through
  a field of an owned heap object. Superseded: K3's `HeapFields`
  machinery implements the load-following; the drafts' commits are not
  ancestors of the K-stack.
- **#2 `fix/phi-free-per-edge`** (1 commit): judge a merged pointer by
  what each incoming edge puts in it. Partly landed (per-edge return
  views — the `retphi.c` control is clean); the open remainder is
  exactly the either-or free/move family the rxq swap-pair note
  documents — K-item material, not a bug.

## Gates (every PR in the stack)

`cargo test --workspace` green (64 tests at #12), `nix fmt`,
`nix flake check`, `examples/regressions` clean with default options,
the xtcp2 selftests (kernel 18 rows, iproute2 12 rows), the probes
matrix re-verified (controls unchanged), and before/after scans with
baseline worktree builds of the parent commit. Clippy is broken in
the toolchain for base and branches alike (`check-cfg` needs
`-Z unstable-options`) — documented in the log entries, not papered
over.
