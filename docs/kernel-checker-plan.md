# Kernel C shapes for the checker — a plan

Date: 2026-12-22. Base: `kernel-leak-shapes` at 34b4b7b (PR 3). This is the
follow-up roadmap for the C-side refinement of `borrir-core`, written after
recon of the xtcp2 harness and of what PR 3 left open.

## Where the plan comes from

Two sources, both already adjudicated against real code:

1. **PR 3's own "Not covered" list** — the two shapes the kernel scans still
   report as false leaks: the local whose address is passed to a callee and then
   NULL-tested through a reload (`rt6_insert_exception()`, net/ipv6/route.c:1718
   at the 7.4-rc4 pin), and the guard re-read from memory
   (`udp_tunnel_nic_register()`, net/ipv4/udp_tunnel_nic.c:790).

2. **The old xtcp2 postfilter** — `nix/borrir/driver/postfilter.py` as it stood
   at xtcp2 commit `92ee5a2da` (`git show 92ee5a2da:nix/borrir/driver/postfilter.py`)
   is ~1200 lines of Python that re-parses the `.ll`, rebuilds the CFG (`FnIr`),
   and _refutes_ borrIR findings: a path-sensitive leak refuter with null and
   IS_ERR guard facts, dedicated-slot value chains, same-module aggregate
   consumers, phi-constant facts and correlated re-tested guards. Every rule in
   that file is a checker-level fix with a hand-adjudicated false-positive
   corpus behind it (the branches `685cd1445`, `0e8b93c58`, `abcec5d63`,
   `24913bda4`, `92ee5a2da` record how the queues were brought down to size).

The direction: **port the refutation into `borrir-core`** so the Python layer
can shrink to zero. Every K-item below has a reproducer in `docs/probes/`
compiled through the exact harness pipeline, is implemented in the checker with
table-driven tests, and lands with fixture rows on both sides (borrir's own
suite and xtcp2's `nix/borrir/fixtures/<target>/{cases.c,expected.json}`) so a
checker change cannot silently reclassify a scan.

Why this is worth it beyond the kernel: the same shapes are the C noise that the
iproute2, ROCm and FRR harnesses postfilter today, and every shape moved into
the checker shows up in `borrir check` for any user and in the playground.

## Verified baseline (2026-12-22, before any of this work)

Already correct at `kernel-leak-shapes` — these are controls that the K-items
must not regress (`docs/probes/retphi.c`, `docs/probes/shapes.c`):

- `container_of` lowers to a plain `getelementptr` at -O0; provenance is kept,
  and a use-after-free through the container_of result is found (E0002).
- `inttoptr` of a compile-time constant does not warn (only a computed integer
  triggers W0001).
- Returning an allocation through a phi, including a phi that merges null and an
  early `return 0`, is clean — the per-edge `return_views` work holds.
- `cargo test --workspace`: 52 tests, green.

PR 3's scan results for orientation (before → after PR 3):

| Scan                       | Files | E0007     | W0001       | Review queue |
| -------------------------- | ----- | --------- | ----------- | ------------ |
| net/ipv4, net/ipv6         | 227   | 461 → 147 | 1270 → 599  | 25 → 13      |
| NFS (fs/nfs, fs/nfsd, ...) | 170   | 905 → 241 | 1075 → 1041 | 11 → 11      |
| netlink surface            | 155   | 441 → 131 | 743 → 550   | 9 → 9        |

The queue counts are postfilter output (the current xtcp2 branch carries an
empty stub; the adjudicated rules live in branch history at `92ee5a2da`).

## Work items

Ordered by scan impact over effort. Line references are to `kernel-leak-shapes`
at 34b4b7b and will drift; the function names are the anchors.

### K1 — error-band guard edges (IS_ERR / ZERO_OR_NULL_PTR)

- **Shape** (`docs/probes/iserr.c`): a rules-annotated allocator returns an
  error pointer instead of allocating on the failure path; the caller tests
  `(unsigned long)p >= (unsigned long)-4095` (IS_ERR; `-4096` in older trees) or
  `(unsigned long)p <= 16` (ZERO_OR_NULL_PTR / the `malloc(0)` sentinel), lifted
  through the usual zext/sext/xor chains, and returns on the error edge.
  `borrir` models the alloc-rule call as an unconditional root, so the error
  return reports **E0007**.
- **Want**: on the error-band edge, the root was not allocated — the same
  treatment a NULL test gets. This is exactly what the postfilter's
  `err_guard` decides, band by band, polarity carried through the lifting chain.
- **Builds on**: `null_tested_roots` (checker.rs:3164) and `refine_null_edge`
  (checker.rs:3286) already walk guard tests per incoming edge; the parser's
  `IntCmp`/`ZeroTest` normalization already flattens the lifting chains (the
  same chains the postfilter re-implements in Python).
- **Scope decision to make at implementation**: hardcode the two standard bands
  (`[-4095, -1]` and `<= 16`), or declare them per-allocator in the rules file
  (`error-bands: [[-4095, -1]]`). The bands are C-level sentinels (Linux ERR_PTR
  and glibc ZERO_SIZE_PTR), so the default set is defensible; the rules-file
  spelling is the more general one and can carry both.
- **Only ever suppresses**: the refinement applies to the error band of the
  allocation's own value chain (`copies`/provenance), never to unrelated
  integers, and it can only clear a report.
- **Tests**: `iserr.c` as the positive; negative cases — the compared value not
  being the allocation chain, a band that does not match, arithmetic on the
  integer — keep E0007.
- **Targets**: the "only reachable with the value an ERR_PTR" family; NFS's
  queue (241) and the inet and netlink queues.

### K2a — a captured slot hands off the slot's contents

- **Shape** (`docs/probes/shapes.c`, `reload_null_test`): the local's address is
  passed to a callee that may write it, then the local is reloaded, NULL-tested
  and freed. `followed_slots` (checker.rs:887) excludes every slot in
  `registers_passed_on` (checker.rs:2450) — the comment at checker.rs:871 names
  the hole ("a slot passed to a callee … can be written behind the checker's
  back") — so the reload is untracked, the `kfree` frees an untracked pointer,
  and the root stays live: **E0007**. This is `rt6_insert_exception()`, PR 3's
  first not-covered shape.
- **Want**: when `--escape-on-call` and a call may capture the address of a
  stack slot (or a heap field, the same one-value machinery as
  `HeapFields`/`unique_slot_value`), the root currently stored there is handed
  off: `escape(val, contents=true)` (checker.rs:1931) sets the state to
  `Escaped`, and E0007 stops — the callee may keep it, free it, or replace it,
  which is what "escaped" already means. `kfree` through a reload before the
  capture keeps working exactly as today.
- **Minimal version first**: loads after the capture stay untracked (today's
  behaviour) and only the contents-escape is added. The follow-on version can
  let the reload name the stored root so a later free through the reload marks
  it `Freed`; the state arithmetic works out (`Escaped` → `Freed`), but the
  first version is the FP fix on its own.
- **Soundness**: identical in kind to what `--escape-on-call` already does for a
  direct pointer argument — capture means "the callee may keep or free it". A
  callee that only reads the slot can mask a real leak, the same tradeoff the
  flag already makes everywhere.
- **Tests**: `reload_null_test` as the positive; negatives — the slot freed
  before the call must still be clean, a free of a _tracked_ reload before the
  capture must still mark the root freed, and the slot that is never passed on
  keeps today's tracking (that is `retphi.c`'s territory, do not regress it).

### K2b — frees-through-memory (`destroy(&w)`)

- **Shape** (`docs/probes/slot.c`): the frees-annotated argument names the
  _slot_ (or a heap field) that holds the allocation. The free applies to the
  slot's own roots (the alloca), the allocation root is never freed, and the
  return reports **E0007**. In the NFS queue this is the `rsi_free()` /
  `free_svc_cred()` family, which the postfilter answers with
  `_dedicated_slots` ("the -O0 local dedicated to this allocation") plus
  `_module_releases`.
- **Want**: a frees-rule argument that resolves to a stack slot (or an owned
  heap object's field, via the existing `HeapFields` loads) with a unique
  stored value frees _that value_'s roots. The "unique stored value" condition
  is `unique_slot_value` (checker.rs:883) — every store to the slot stores the
  same pointer or a sentinel — which is the checker-grade version of the
  postfilter's dedicated slot, minus its error-sentinel allowance (the
  `p = alloc(); ...; p = ERR_PTR(err); return p;` idiom).
- **Ordering**: after K2a, so the guard is shared: a slot captured by an earlier
  call must not be assumed to still hold the stored root when the frees-rule
  call arrives.
- **Follow-on (K2c, optional)**: the same-module hop the postfilter needs today
  (`destroy(&w)` → a _same-module_ static that frees through a constant gep
  path). Interprocedural in borrir means `build_callee_table` (checker.rs:529)
  — decide whether a one-hop, constant-path-only version is worth it after the
  direct shape is in; it may be better to leave multi-hop to the harness rules
  (`borrows`/`frees` on the outer wrapper).
- **Tests**: `slot.c` as the positive; negatives — a slot that receives two
  different pointers must not be freed by a call naming it; a non-frees callee
  taking `&w` must keep E0007.

### K3 — heap-field flag guards

- **Shape** (`docs/probes/guard.c`): the guard is loaded from memory
  (`info->shared`) where the allocation happens (load 1) and again where it is
  handed off (load 3). `FlagGuards` (checker.rs:3014) knows only integer
  _parameters_, so on the load-3-false edge the kzalloc root still owns:
  **E0007**. This is `udp_tunnel_nic_register()`, PR 3's second not-covered
  shape.
- **Want**: a load of a constant field path of one object is a _stable flag on
  the interval_ between the first test that guards the allocation and the
  second test that guards the free/hand-off, **iff nothing in that interval can
  write the field**: no store of the function to a place that `may_overlap`
  (checker.rs:2652) it, and no call whose `HeapFields::may_write`
  (checker.rs:2997) covers the object (`--assume-external-reads` already treats
  external reads as readonly, so an external call only breaks the interval when
  it receives a pointer that reaches the object). Two loads of the same
  constant gep path on the same base register are then one flag.
- **Mechanism**: `FlagGuards::truth` gains a second flag kind
  (`Flag::FieldLoad { place }`); the guarded-allocation construction
  (checker.rs:3068-) is unchanged — it already only joins a flag's
  non-allocating outcome edges. The new part is the interval validity check,
  which is positional (which instructions sit between the loads) and therefore
  a small graph over the CFG the way `null_tested_roots` builds one.
- **This is the shape PR 3 called "cannot be treated like a parameter"** — the
  plan's position is that it cannot be treated _unconditionally_ like a
  parameter, but a no-writer interval is sound and is what the real code relies
  on (`info->shared` is an immutable driver-supplied field).
- **Tests**: `guard.c` as the positive; negatives — a call between the loads
  that may write the object (an internal callee with a mutable non-readonly
  parameter it receives), or a store to the guard field between the loads, must
  keep E0007; a _different_ field or a variable index must not refine.

### K4 — W0001 only where the synthesized pointer is dereferenced

- **Shape** (`docs/probes/w0001.c`): ERR_PTR of a computed error, pointer
  tagging (`& ~1`, `| 1`), constant address math. The result is compared,
  stored or returned, never used for a memory access in the function. All of
  them warn today (`InstKind::IntToPtr { copy_of: None }`, checker.rs:1283).
- **Want**: W0001 stays a warning only when the untracked pointer is used for a
  memory access in that function — a load/store through it, or as the freed/
  moved argument of a call. Otherwise it is a note (same code, `Severity::Note`,
  so the harness's `by-check.txt` keys stay stable and the note still lands in
  `report.txt`).
  _Implemented on `kernel-w0001-deref`; one amendment from the read:_ the
  memory-access set also seeds the aggregate-copy intrinsics
  (`llvm.memcpy`/`memmove` dest and src, `llvm.memset` dest) — C's
  `*a = *b` lowers to those, so a strict load/store reading would wrongly
  demote real dereferences. The closure runs backwards through the
  value-preserving producers (`phi`/`select`/`gep`/casts/integer round
  trips), over-approximating toward kept warnings.
- **Evidence**: the old postfilter classified _every_ W0001 as informational
  ("inttoptr provenance note"), and W0001 is the single largest count in every
  scan (599 / 1041 / 550 rows after PR 3). The dereference gate is the sound
  version of that classification: an untracked pointer that is never
  dereferenced cannot produce an ownership finding.
- **Tests**: `w0001.c` as the positive (all four become notes); a negative —
  an `inttoptr` result that _is_ loaded through stays a warning.
- **Note**: the IR the gates read is already there in the parser's register
  uses; this is a use-position analysis in the same pass that emits the warning.

### K5 — the E0005 families (setup-object, list backlink)

_Amended 2026-12-24, after the reproducer collection the section asks for._
The reproducers reshaped the item. The E0005 remainder is a
11/11/16/5-row tail of which seven rows are exactly the intrusive-list
backlink (`include/linux/list.h`'s inlined arms — the kernel reproducers
this section wanted); the setup-object idiom is gone (K2a/K3 absorbed its
live instances). What dominates the E0007 remainder instead are the publish
mechanisms K3's container hand-off does not yet reach — nine distinct
mechanisms, inventoried with IR anchors and a reproducer bank in the
fork-local findings record (`findings/kernel-e0007-container-family.md`;
work-log entry 2026-12-24). First PR: the sysctl `struct ctl_table`
family (≈43 net rows, the largest single mechanism) — stack-struct-field
slots (track `(alloca, gep-path)` the way K3 tracks heap fields) plus a
position-aware same-block call guard in `slot_load_names_last_store`
(a call blocks a load only when it can execute before it); with those
two pieces every view of the sysctl shape clears — the null test
registers and the fill callee's argument escapes the roots — with no
named-callee rules fact.

_Amended 2026-12-24, after the first PR landed on `kernel-stack-field-slots`._
The sysctl family is measured clear: sysctl_net_ipv4 24 → 6 E0007
(the remainder is `proc_tcp_fastopen_key` — corrected below, after the
mechanism-4 read: it is the sysctl family's own residue, not the atomics
shape), mptcp/ctrl 12 → 0; sysctl_net_core's 7 rows are
other mechanisms (a loop-carried maybe-alloc and a tagged-pointer
publish) and stay. Two boundaries the machinery needed beyond the
first cut, both now pinned by fixtures: a field overlaps only within
its own struct (the scalar `alloca` beside `tbl` and calls over another
struct's address are not writes to `tbl`'s fields), and calls over
struct addresses collect after the stores so a call before the first
store is still recorded. The measurement on all four scans is in the
work-log entry for 2026-12-24.

_Amended 2026-12-24, after the second PR (`kernel-asm-elementtype-args`)._
The "plain atomics" family turned out to be a parser bug: the kernel's
`xchg()`/`cmpxchg()` lower to inline assembly whose operand lists carry
`elementtype(…)`, and `parse_asm_call` cut the list at the last
`elementtype(` instead of the opener, so no operand reached the checker
and `--escape-on-call` never saw the publish. Taking the opener as the
first `(` after the template and constraint strings close clears every
unconditional `xchg` publish with no new modeling — 9 E0007 rows measured
(`tcp_fastopen_reset_cipher` 6, `cipso_v4_req_setattr` 2, NFS's
`nfs_netns_identifier_store` 1), zero new rows, canonical and iproute2
byte-identical. What remains of the mechanism: the `cmpxchg`-under-a-
NULL-guard shape (`netdev_core_stats_alloc`'s 2 rows) is the either-or
correlated-phi family — the escape fires, the skip edge joins, the
lattice keeps the row — and the tagged `xchg` share stacks with the
integer-field item. The corrected ordering after it by impact over
effort: ~~the post-free publish (`rps.c`)~~ **done in #12**
(`kernel-postfree-publish`: the freed path feeds the merge `phi` NULL,
so the hand-off is judged through the `phi`'s entry — and only while
the root's own register goes quiet after it, keeping the stale-alias
rows — 2 E0007 rows measured, zero new), then ~~container
teardown~~ **done** in #13 (`kernel-container-teardown`: field identity
for the heap phis a container's children are — the `addrspace(N)` field
load and its NULL guard parse, the join keeps an entry while its definer
dominates the load, and a freed parent or an unknown free clobbers the
fields of a captured object instead of wiping them — 3 witnesses cleared,
the NFS −61 removed, zero new rows on all four scans), then ~~the
DEBUG_LIST guard~~ **done in #14** (`kernel-crossed-publish`: the guard
fact is real and folds — `returns: "true"` on the declare — but the
witness rows were not the guard; they were the crossed publish, both
`if (chain0)` arms handing off around the join that washes the first
hand-off out of the merged state. The fix asks, per return edge, whether
every path from the allocation passes a block where `escape` fired,
refusing CFG paths that decide one pointer's NULL-ness both ways —
6 rows cleared on nl3 and nlb, 1 on nfs3, zero new on all four), then ~~the
loop-backedge null test~~ **done in #15**
(`kernel-same-statement-arms`: the witness was not the backedge itself
but the alloc-profiling arms — one `kzalloc` statement expands into
tagged/untagged calls that share its `!dbg` location, and the loop
backedge made each arm's block CFG-reachable from the other, so the
null-test guard refused both the loop-carried phi's exit test and the
merge's own null test. The parser keeps the `!dbg` reference and the
guard does not count a same-statement leaf as another value — 8 rows on
nl3/nlb, 10 on nfs3, every cleared pair adjudicated at the source, zero
new), then ~~tagged fields~~ **done in #16**
(`kernel-tagged-field`: the publish is `m->data = (unsigned long) tm` —
the pointer rides the container's integer field. A `ptrtoint` of a
root-carrying pointer now keeps its provenance, and the Store case
accepts a value that carries it, so the image stored into outliving
memory is a hand-off like a pointer store — em_text 6 + em_canid 2
rows cleared, both adjudicated, zero new; the masked form and the
`inttoptr` reload side stay as the deferred K6 half), then the
~~`proc_do*` field-stability fact for `proc_tcp_fastopen_key`~~ **done in
#17** (`kernel-procdo-readonly`: the `proc_do*` handlers take the table
`const struct ctl_table *`, so the rule grants the table parameter the
real `readonly` attribute and the calls-over-the-address collections
skip an argument the callee receives read-only — a store into
`tbl.data` survives `proc_dostring(&tbl)`. The skip is declare-only
(`!has_body`): honoring LLVM's inferred `readnone` on internal helpers
unblocked the list-walk shapes' `ctx.names` loads, measured +12 on
nfs3, so in-module callees stay out. nlb 87→81 — the 6
`proc_tcp_fastopen_key` rows — everything else byte-identical, zero
new rows). ~~The either-or correlated-phi family stays a separate
deferred item — the crossed publish's walk is its partial cousin (a
two-pointer correlate, not the either-or publish).~~ **Done as the
mechanism-2 PR on `kernel-either-or`** (`discharged_on_every_path`):
for a MaybeFreed root at return, every path must pass a hand-off
block, a frees-rule block, or the side of a branch a sound NULL test
of the root decided — the `p == NULL` arm of `if (p && cmpxchg(...))`
proves the allocation never happened. The NULL arm reads the
`null_tests` map (a prov-carrier first cut was unsound and equally
cheap to measure — a gep or a mixed phi can be NULL while the root is
live — so the sound guards decide). Measured vs #17: E0007 nl3
63→37, nlb 81→49, nfs3 126→107, ipr3 54→50 — the named six
(`bpf_xdp_link_attach`, `netdev_core_stats_alloc`, `mptcp_mib_alloc`)
plus the family at scale (register-vs-free_netdev, list_add-vs-kfree,
rcu_assign_pointer-vs-kfree, the hash-or-free races, `*bufp = buf`),
every one of the 55 cleared rows adjudicated against source, zero new
rows. The `-O0` field-reload rows (`br_vlan_add`'s pcpu roots, two
`svc_rdma` rows) stay: the null test sees the load, not the phi.

**Amended 2026-12-26: the per-row triage reached the list-family rows,
and its first slice is done as the inline-chain statement key on
`kernel-inline-stmt-key`** (#19). #15's same-statement rule compared raw
`!dbg` ids, which never group an _inlined_ statement's arms — `kzalloc_node`
expands into six calls whose locations differ per inline line, and LLVM
emits the outermost `DILocation` twice, a `distinct` copy per profiling arm
with identical content. Sameness now keys on the statement the inline chain
ends at (the parser keeps `!DILocation` entries; `resolve_stmt` walks
`inlinedAt` to the outermost frame's `(line, column, scope)`; no table → the
raw-id rule as before), so the merge phi's null test decides the arms'
roots. The widening surfaced a **pre-existing** stale-parent false positive
(verified on the stashed tree): a child stored into a container whose
defining block re-executes is claimed on the container's failed-allocation
arm because `held_roots` counts a NULL parent as never having been there —
but the parent's register is NULL this iteration while the child sits in
the earlier iteration's object. Guarded: all parents NULL and a parent
defined on a cycle → no claim. Measured vs #18: E0007 nl3 37→25, nlb
49→31, nfs3 107→83, ipr3 50→50 — `flow_limit_cpu_sysctl` (the triage's
start), `br_multicast_list_adjacent`, `sf_setstate`,
`test_fs_location_for_trunking`, `gss_stringify_acceptor`,
`rpcrdma_mrs_create` and `unix_domain_find`'s kmalloc arms, every one of
the 54 cleared rows adjudicated against source (publish, free, or NULL arm
on every path), zero new rows. `br_switchdev_mdb_notify`'s 6 rows stayed
— its blocker is not the statement key — and became the next slice:
mechanism 10 (`kernel-region-handoff`, #20). The function stores
`complete_info` into the stack-struct field `mdb.obj.complete_priv` and
hands `&mdb.obj` — an ancestor of the field — to `switchdev_port_obj_add`,
which may keep the region on success, so the pointer goes with it the
way the slot's own address does. The escape-on-call hand-off looked up
the exact argument register in `slot_contents` (plain `alloca ptr` slots
only, K2a); the region rule records, per call position, the one pointer
each covered stack-struct field slot carries (`field_contents`, #10's
place keys; the ancestor test is the key's comma-boundary prefix,
`region_covers`) and escapes it with `contents=true`. Measured vs #19:
E0007 nl3 25→19, nlb 31→25, nfs3 83→83, ipr3 50→50 — exactly the six
`br_switchdev_mdb_notify` rows, adjudicated at source (the add call
publishes, the failure path frees), zero new rows.

Mechanism 11 (`kernel-tagged-image`, #21), the third triage slice:
`store_rps_dev_flow_table_cnt`'s four rows — the allocation is tagged
(`tag_ptr |= (ilog2(mask) + 1)`) and published through an inline-asm
`xchg`. Three links each broke #16's tagged-pointer publish: the tag
`or` killed provenance (now derived when exactly one side carries it —
the tag fits bits the allocation's alignment keeps zero; two images
or-ed together mix pointers and derive nothing); the tagged value rode
integer phis (the `Phi` arm's `is_ptr` requirement dropped — an
incoming without provenance contributes nothing, like a pointer phi's
`null` arm); and the asm's publishing operand is an integer the Call
case skipped (a callee that may keep the image keeps the allocation —
the capture branch reads it; a frees or moves rule still names a
pointer). Measured vs #20: E0007 nl3 19→15, nlb 25→21, nfs3 83→83,
ipr3 50→50 — exactly the four rows, adjudicated at source (the `xchg`
publishes, the tag-misaligned arm `kvfree`s, the NULL arm skips), zero
new rows. `rps_sock_flow_sysctl`'s one row stays — the publish is
guarded by `tag != old` and the skip edge needs allocation-freshness
reasoning, the join `@asm_cmpxchg_maybe` pins for the pointer form.

Mechanism 12 (`kernel-errout-phi`, #22), the fourth triage slice:
`em_meta_change`'s two rows — the kernel's `goto errout` pattern. The
error arms merge their error codes into one `phi` and the merge block
branches on it before the return; the join reads (Live, Escaped, Null),
settles on Live, and the err==0 edge to the return carries it — an edge
only the published arm can take, since every other arm's error code is
nonzero. The walk now tracks a constant-arms `phi`'s zero-ness the way
it tracks a pointer's NULL-ness (crossing an edge records the incoming's
zero-ness; a register incoming is an unknown value), and a `ZeroTest`
branch on such a `phi` refuses the edges its recorded arm cannot take —
a hop no arm can take describes no concrete execution. Measured vs #21:
E0007 nl3 15→13, nlb 21→19, nfs3 83→83, ipr3 50→50 — exactly the two
rows, adjudicated at source (the publish, `meta_delete`, or the NULL
arm), zero new rows.

Mechanism 13 (`kernel-pub-after-borrow`, #23), the fifth triage slice:
`u32_change`'s two rows — the percpu `n->pf` pointer only implicitly
published (`rcu_assign_pointer(*ins, n)`). Two independent links each
broke the discharge, and the rows only cleared together: the flex-array
copy (`unsafe_memcpy(&n->sel, s, sel_size)` → `llvm.memcpy` into one
field) used to release every field's copy of the node at object
granularity — the errout path's reload of `n->pf` then named nothing —
so the intrinsic now removes only the written field's entry; and the
publish after the borrow (`tcf_exts_init(&n->exts, ...)` escapes the
container without its contents, so its root is Escaped long before the
publish) used to skip the contents cascade for a root it did not newly
escape — a hand-off with contents speaks for what the object holds now,
so the cascade also runs through a root handed off before. Measured vs
#22: E0007 nl3 13→11, nlb 19→17, nfs3 83→83, ipr3 50→50 — exactly the
two rows, adjudicated at source (the publish carries `n->pf`, the
errout path frees it, or the NULL arm never allocated), zero new rows.

Mechanism 14 (`kernel-walk-phi-facts`, #24), the sixth triage slice:
`load_good_table`'s one row (iproute2's nstat) — the leak walk has to
refute the second loop's exit (`%.1 == null`) on the paths that never
entered the publish block, and the exit's test is on a phi whose entry
arm is the list phi and whose backedge arm is the allocation register
`%50`. The walk used to refuse a register arm outright ("an incoming
that is a register names an unknown value; the arm records nothing"),
so the exit stayed walkable and the row fired. The arm resolution now
follows the facts the walk already records per path — the allocation's
own null test records `%50` NonZero on the only live arm, so crossing
the store's backedge records the list phi NonZero and the exit that
avoids the publish contradicts it. The same resolution follows constant
literals, the `inttoptr` images of constant errors (`ERR_PTR(-ENOMEM)`
is never zero), the selects that preserve a NULL-tested pointer's
zero-ness, and `PTR_ERR` on the IS_ERR edge (`ila_add_mapping`'s
`PTR_ERR_OR_ZERO` lowering). Those facts stay inside the walk. Measured
vs #23: E0007 nl3 11→11, nlb 17→17, nfs3 83→83, ipr3 50→49 — exactly
the one row, adjudicated at source (the second loop republishes every
node into `kern_db`, or the allocation never happened), zero new rows.
The surviving `ila_add_mapping` rows are the lookup's non-insert arm,
which no fact refutes.

Mechanism 15 (`kernel-callee-publishes`, #25), the seventh triage
slice: `br_vlan_add`'s two rows — the publish that hands the vlan
object over is inside the module-defined callee `__vlan_add` (the
inlined rhashtable insert's `store volatile`), and the caller only
sees a borrow; `pktgen_add_device` has the same shape one callee
deeper (`add_dev_to_thread` → `list_add_rcu` → `__list_add_rcu`), and
`nfsd4_insert_layout` publishes through `list_add_tail` the same way.
The `callee_publishes` summary is derived from the module before any
function is checked, so a caller may precede its callee: a callee
publishes a pointer parameter when its body stores a parameter-derived
pointer (the `gep`/`bitcast`/round-trip-copy/`phi`/`select` chain) into
memory it does not own — a store into its own stack or its own
allocations is containment, and a parameter the callee frees (a frees
rule on a parameter-derived argument) is not one it publishes. The
publish is transitive through module-defined callees to a fixed point,
and a call to a callee with no body in the module publishes the same
way a capture does (`may_capture`'s opt-outs, `nocapture` included). At
the call, a published parameter is a hand-off of the argument and
everything it holds — a parameter published on only some of the
callee's paths still publishes, and the either-or refinement covers the
paths that do not. Measured vs #24: E0007 nl3 11→7, nlb 17→13, nfs3
83→81, ipr3 49→49 — exactly those six allocations (the net corpus's
four rows and NFS's two), adjudicated at source, zero new rows. Three
more witnesses publish in the summary but keep their rows —
`cache_do_upcall` (`list_add_tail`), `fib_trie_unmerge`
(`fib_insert_alias`) and `fib_create_info` (`free_fib_info` →
`call_rcu_hurry`, transitively): the map is right, the E0007 walk
survives those hand-offs anyway, recorded as leads for the next slice.

Original text below.

The postfilter's `_e0005` refutes two shapes of "stack pointer escapes via
store into X": the intrusive-list backlink (`list_add(new, &local_head)`
writes the stack head into the heap node's prev/next — keyed on the
`__list_add_valid_or_report` debug call, so not yet a checker-grade rule), and
the setup-object idiom: a stack address stored into an aggregate that this
same function then passes to a callee, where the callee consumes it
synchronously — the memory-carried version of what `--escape-on-call` already
grants a direct argument. The second shape is the one worth porting; the first
needs a reproducer found in the kernel tree first (it was an iproute2/FRR
shape). **Start this item by collecting fresh reproducers, not by porting the
Python.**

### K6 — the E0003/E0004/E0006 aggregate idioms

From the same postfilter: the API-view idiom (the same SSA value in two
arguments — `setacls(inode, acl, acl)`), const globals and `__func__` handed to
unannotated-but-readonly sinks, the readonly parameter forwarded to another
callee, the compiler's self-assignment `memcpy(&c, &c, ...)`, the
`COMPLETION_INITIALIZER_ONSTACK` three-memcpy `swap()`, and the destination-
cursoring append. Some of these may already be answered by
`feat/c-ownership-refinements` ("Cut two C noise classes: reborrows and reads
by external functions"); reconcile against that branch's subjects before
starting, so the item is scoped to what is genuinely left. Reproducers first,
same as K5.

## Structural items

### S1 — a clang-compiled fixture suite in borrir

`docs/probes/` is the seed. The destination is a flake check (next to
`ownership-ir` in nix/checks.nix) that compiles a `tests/c/` directory with
`pkgs.llvmPackages.clang` the harness way, annotates with a borrir-side rules
file, and compares `borrir check --format json` output against per-function
expected codes — the borrir-grade version of xtcp2's `cases.c`/`expected.json`.
This pins the compiler's IR shapes (container_of as gep, the constant-inttoptr
folding, the `-4095` lifting chains) so the checker's model keeps matching what
clang emits, which the handwritten `.ll` tests cannot.

### S2 — publish the checker's facts on the diagnostic

The path-sensitive reasoning the Python refuter re-derives is reasoning the
checker already has or is gaining: the null tests, flag guards and error bands
per edge, the slot/field value chains. Emitting them on the diagnostic (a
`facts` array in the JSON, or `--explain`) lets the harness adjudicate on
borrIR's own output instead of re-parsing the `.ll` with `FnIr`, and turns any
_remaining_ false positive into a smaller, more mechanical adjudication. Do
this after K1–K3, when the fact vocabulary has settled.

### S3 — clippy in CI

PR 3's "cargo clippy was not run" should stop being possible: add clippy (the
flake dev shell already has it) to the CI workflow the README badge points at.

## Sequencing

```
PR 3 (kernel-leak-shapes) — in review
  └─ S1 (fixture suite, seeded from docs/probes)   [first: small, enables the rest]
      └─ K1 (IS_ERR bands)
          └─ K2a (captured slot → contents hand-off)
              └─ K2b (frees-through-memory)     [after K2a: shares the capture guard]
                  └─ K3 (heap-field flag guards)
                      └─ K4 (W0001 deref gate)
      K5, K6 (reproducers first, then port; independent of the chain)
  S2 after K1–K3; S3 any time.
```

None of K1–K4 overlaps the subjects in `feat/c-ownership-refinements` (15
commits, unrebased; `local/review-fixes-pre-rebase` is its rework) or the open
PRs 1–2, so the chain can go up independently. Keep the one-shape-per-PR
convention the branch history already uses.

## Definition of done, per K-item

1. A reproducer in `docs/probes/` (already there for K1–K4) moves into the
   fixture suite from S1, and a handwritten `.ll` table case with negative
   cases joins the existing suite (`crates/borrir-core/tests/ir`, `llvm-as`
   clean, `.ll`/`.bc` diagnostics compared).
2. The affected scan runs before/after — the row in question leaves the queue,
   no finding that was not in the baseline appears (W0001 aside).
3. xtcp2's postfilter rules that answered the same shape are deleted, and the
   harness fixture row (`nix/borrir/fixtures/<target>/{cases.c,expected.json}`)
   is added so a borrir bump cannot silently reclassify.
4. `cargo test --workspace`, `nix fmt`, `nix flake check` green.
