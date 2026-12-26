# The E0007 container-family residue: mechanism inventory

Record of the K5 investigation phase (see `kernel-checker-plan.md` K5).
Frame: after K1–K4 the broad-scan E0007 remainder is
180 (net) / 129 (netlink) / 211 (NFS) / 54 (iproute2) rows. K3's
container hand-off (`escape` on publish) clears the bulk; what is left
is not one family but **nine distinct mechanisms**, each verified in
IR with the instrumented baseline worktree (`/tmp/borrir-k7-base`,
`BORRIR_TRACE_ESCAPE=1`; never committed). This note fixes the map so
the fixes can be taken one at a time, ordered by rows over effort.

Reproducer bank: `/tmp/k5-probe/` — `xps.c` (loop-carried
maybe-alloc + plain publish) **clean**; `xps2.ll` (round trip +
volatile store) **clean**; `rps.c` (in-loop `free(map); map = NULL;
break;` then `dev->slot = map` at the ret) **reproduces** E0007
maybe-freed — the `rps.ll` there is the minimal pin.

| #   | mechanism                                                                                                                                                                                                                                                                                                                                                                                                                                                      | rows (net)                                                                                                                                            | evidence                                                                                                                                                                                                   | fix shape                                                                                                                                                                                                                                                                               |
| --- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 1   | ~~post-free publish: `escape()` only hands off Live/Contained roots, so a store-after-`free` leaves the root MaybeFreed; the post-free null (`map = NULL`) is refused by `null_tested_roots`~~ **Resolved in #12**: the hand-off is judged through `state_through` (the `phi`'s own entry), `null_tested_roots` accepts a null leaf fed by the block that freed the root, and the hand-off speaks for the root only while its own register goes quiet after it | **measured clear in #12: net-sysfs rps 2** (`%463`/`%937`); igmp share resolved **not** this mechanism (`sf_setstate` 6 stay — corrected in part 10: they were the inline-chain arms, cleared by #19)                         | `netdev_rx_queue_set_rps_mask` — the freed path feeds `%.0244` NULL, the publish goes through the `ptrtoint`/`inttoptr` round trip                                                                         | the quiet gate is the new boundary: a use of the root (or a copy) past the publish keeps the E0008+E0007 rows — the guarded-alias shape's 2 rows are a pinned FP family (liveness is path-insensitive)                                                                                  |
| 2   | ~~either-or / correlated phi pair: `join(Escaped, Freed) → MaybeFreed` reported as leak at ret (and the publish-edge-vs-skip-edge form: `join(Escaped, Live) → Live` keeps a maybe-publish's skip edge live)~~ **resolved in the mechanism-2 PR: every path from the allocation to the return must pass a hand-off block, a frees-rule block, or the side a sound NULL test of the root decided — the `p == NULL` arm proves no allocation. Measured clear part 9.**
| 3   | ~~loop-carried maybe-alloc: the two inline arms of one `kzalloc` are CFG-reachable from each other through the loop backedge, so `other_value_after_alloc` refuses the null test and the unrefined Live edge wins the join~~ **Resolved in #15 — the arms are the alloc-profiling expansion, not two allocations**: one `kzalloc` statement expands into a tagged call (behind `mem_alloc_profiling_enabled()`) and a plain one that share the statement's `!dbg` location; the loop backedge made each arm's block CFG-reachable from the other, so the guard refused both the loop-carried phi's exit test and the merge's own null test at the ENOMEM return                                                                                                                                                                                                                                       | **measured clear in #15: 8 on nl3/nlb + 10 on nfs3** (dev.c `__netif_set_xps_queue` 2, genetlink `genl_allocate_reserve_groups` 2, act_gate `tcf_gate_copy_entries` 2, sch_taprio `parse_sched_list` 2, lockd `nlm_alloc_call` 2, blocklayout `ext_tree_insert` 2, nfs4file `__nfs4_copy_file_range` 2, pnfs `pnfs_layout_collect_deviceid_refs_byserver` 2, sunrpc `xprt_alloc` 2 — every pair one statement's arms, every path adjudicated)                                                                                                                       | `%.0224` loop-carried phi, null test `%198` at block 197 refused; out 400 escaped → join 401 live → ret 538 via pred 474; the arms `%127`/`%150` both `!dbg !2694`                                                                                                         | same-statement arms count as one allocation for the reachability guard — the parser keeps the `!dbg !N` reference (`Instruction::dbg_loc`, id equality = `(scope, line)` equality) and the guard skips same-location leaves                                                                                                                                                                                                                  |
| 4   | ~~atomics publish: `cmpxchg`/`xchg` stores are not modeled as hand-offs~~ **Resolved in #11 — it was a parser bug**: the kernel's `xchg()`/`cmpxchg()` lower to inline asm whose operand lists carry `elementtype(…)`, and `parse_asm_call` cut the list at the last `elementtype(` instead of the opener, so no operand reached the checker and `--escape-on-call` never saw the publish                                                                      | **measured clear in #11: tcp_fastopen 6 + cipso_ipv4 2 + NFS sysfs 1** (dev.c's 2 reclassified to mechanism 2; net-sysfs tagged share is mechanism 6) | `tcp_fastopen_reset_cipher` `%342`, `cipso_v4_req_setattr`'s xchg, `nfs_netns_identifier_store`'s xchg                                                                                                     | the opener is the first `(` after the template and constraint strings close — no new modeling; `memory_access_values` still does not seed an asm operand (an inttoptr used only as an asm `*m` operand would demote to a note — no such row in today's corpora, W0001 counts unchanged) |
| 5   | ~~`CONFIG_DEBUG_LIST` valid-guard edge~~ **Corrected — the guard is real but not the cause; resolved in #14 as the crossed publish**: the two `if (chain0)` arms of `cls_api.c:928-971` publish around the join between them, so the first arm's hand-off is washed by `join(Escaped, Live) → Live` at the second test and the second arm's hand-off covers only its own arm — every concrete path publishes                                                                                                                                                                                                                                                                       | cls_api `tcf_chain0_head_change_cb_add` 6                                                                                                             | block `%300`: `%305 = call i1 @__list_add_valid_or_report`, `%312 = and(true, %305)`, br → `%314` (the four list_add stores) / `%313` (skip); VIEW-TRACE blk=363: pred=286 all `null`, pred=362 all `live` | ~~a rules fact that the valid-or-report callee returns true, or treat the `and(true, …)` guard as always-taken~~ **superseded**: the fact shipped anyway (`returns: "true"` — `rules/kernel.json`, the fold drops the report edge) but clears nothing by itself; the fix is the per-return-edge site-cover walk that refuses paths deciding one pointer's NULL-ness both ways                                                                                                                                                                            |
| 6   | ~~integer-typed container field: the published pointer rides an integer field (tagged pointer), so provenance dies~~ **Resolved in #16 — the provenance half**: a `ptrtoint` of a root-carrying pointer keeps its provenance, and the Store case accepts a value that carries it, so the image stored into outliving memory is a hand-off like a pointer store | **measured clear in #16: em_text 6 + em_canid 2** (the publish `m->data = (unsigned long) tm`; `em_text_destroy`/`em_canid_destroy` kfree the `inttoptr` reload) | em_textdata maps | ~~K6-adjacent; provenance half first~~ done — the masked form (tag bits ORed in) and the `inttoptr` reload side (the destroy path's free, its W0001s) stay as the deferred other half |
| 7   | contained child vs freed parent: the error path frees the parent object while the child root is Contained in it; Contained reports at ret                                                                                                                                                                                                                                                                                                                      | devmem 6, act_api 6, dev.c `alloc_netdev_mqs` 2                                                                                                       | the child rides in the container; the free-of-parent frees both in reality                                                                                                                                 | the frees-through composition: a parent free releases its Contained children                                                                                                                                                                                                            |
| 8   | sysctl `struct ctl_table` stack struct: `tbl.data = kmalloc(); …; proc_dostring(&tbl, …); kfree(tbl.data)`                                                                                                                                                                                                                                                                                                                                                     | **measured clear in #10: 18 + 12 + NFS 12** (was estimated 24 + 12 + 7)                                                                               | see below                                                                                                                                                                                                  | the stack-struct-field slot extension + the position-aware guard (the `proc_do*` rules fact was **not** needed — errata)                                                                                                                                                                |
| 9   | everything else: the long tail (one-off shapes, live views not yet triaged)                                                                                                                                                                                                                                                                                                                                                                                    | remainder                                                                                                                                             | —                                                                                                                                                                                                          | per-row reads                                                                                                                                                                                                                                                                           |

## Mechanism 8 in full: the sysctl family (≈43 net rows, largest bucket)

The six roots per function (`%25/%132/%134/%166/%273/%275` — the
inline `kmalloc` arms, identical register numbering across all seven
functions, e.g. `proc_tcp_available_ulp`, `proc_tcp_available_congestion_control`,
`proc_allowed_congestion_control`, `proc_tcp_fastopen_key` in
`net/ipv4/sysctl_net_ipv4.c` and both `proc_available_*` in
`net/mptcp/ctrl.c:165,271`) come from one statement:

```c
struct ctl_table tbl = { .maxlen = TCP_CA_BUF_MAX, };
tbl.data = kmalloc(tbl.maxlen, GFP_USER);
if (!tbl.data) return -ENOMEM;
tcp_get_available_ulp(tbl.data, TCP_ULP_BUF_MAX);
ret = proc_dostring(&tbl, write, buffer, lenp, ppos);
kfree(tbl.data);
```

IR (`/tmp/lockd-ir/net_ipv4_sysctl_net_ipv4.final.ll`,
`@proc_tcp_available_ulp`): the arms merge to `%.0134`, then

```
%278 = gep(%struct.ctl_table %6, 0, 1)     ; tbl.data — four separate
        store %.0134, %278                  ; geps per statement (…%278/%279/%284/%287)
%280 = load %279 ; if (!tbl.data) test → br → %282 (ret -12) / %283
%283:  tcp_get_available_ulp(ptr %285 …), proc_dostring(ptr %6, …),
        %288 = load %287; kfree(%288) → %289 ret
```

VIEW-TRACE blk=289: **pred=282 and pred=283 both `live`** for all six
roots. Root cause, in the slot machinery:

- `ptr_slots` collects only `alloca ptr` registers
  (`checker.rs:1013-1022`, main chain `kernel-field-flag` numbering);
  `tbl` is `alloca %struct.ctl_table`, so the gep `%278` that addresses
  `tbl.data` is in no `clean_slots` set.
- Therefore the store is never recorded in `slot_store_pos`
  (`checker.rs:1079-1083`), `unique_slot_value`'s entry for the slot
  is discarded (`slot_contents`/`followed_slots` require
  `ptr_slots.contains(slot)`, `checker.rs:1047-1059`), and the loads
  `%280`/`%288` name nothing (`copies` at `checker.rs:1128-1156`).
- Consequences: the `if (!tbl.data)` test on the load `%280` cannot
  register (`null_tested_roots` sees neither root nor phi), so the
  ENOMEM edge carries Live; and `kfree(%288)` frees nothing, so the
  freed edge carries Live. Both views live → six rows per function.

Two halves, both needed to clear a row:

1. **Stack-struct-field slots** (sound on its own): track
   `(alloca, gep-path)` slots the way K3 tracks heap fields
   (`FieldValues` keyed on root+path, immune to per-statement
   re-materialization of the gep). This registers the null test
   (clears the ENOMEM view).
2. ~~The free path needs a proc_do* rules fact~~ **Corrected — see
   the errata below: no rules fact is needed.** The fill callee's
   argument (`tcp_get_available_ulp(tbl.data, …)`, the load `%285`,
   which sits _before_ `proc_dostring`) escapes the roots once loads
   name the field, so the freed view reports Escaped, not Live. What
   makes that possible is a **position-aware** call guard — today both
   `slot_load_names_last_store` guards reject any call over the
   address sharing the load's block (same-block arm: `called.iter()
.any(|&(cb, _)| cb == bi)`) or reachable to the load's block,
   regardless of order; in this shape every load and every call live
   in the same block `%283`, so all of them are blocked. The sound
   refinement: a call blocks a load only when it can execute before
   it — same block only at an earlier position (`ci < ii`),
   cross-block unchanged.

`tcp_get_available_ulp(tbl.data, …)` is _not_ over the address (it
takes the loaded buffer pointer), so it does not block once the
machinery keys on fields.

## Ordering (impact over effort, the plan's criterion)

1. Mechanism 8 (sysctl family) — ≈43 net rows on one mechanism, the
   single largest E0007 concentration; the fix has a sound core (field
   slots) plus one named-callee rules fact.
2. Mechanism 4 (plain atomics) — ~8 rows untagged (`cmpxchg`,
   `xchg`), the tagged `xchg` share stacks with mechanism 6.
3. Mechanism 1 (post-free publish) — 2 verified rows, reproducer
   banked, zero soundness risk (only adds escapes).
4. Mechanisms 7, 5, 3, 6 — ~~container-teardown~~ (done, part 4),
   DEBUG_LIST guard, loop-backedge null test, tagged fields; each bounded
   and witnessed.
5. ~~Mechanism 2 — stays the deferred either-or K-item.~~ Done — measured clear part 9 (`kernel-either-or`).

## Errata (2026-12-24, same day, before any PR)

The "both halves" claim above over-stated the second half. The free
path does **not** need a proc_do* rules fact: the fill callee's
argument (`tcp_get_available_ulp(ptr %285, …)` in block `%283`, which
runs _before_ `proc_dostring`) escapes the roots as soon as field
loads name the stored phi, so the freed view reports Escaped rather
than Live. The reason today's loads name nothing is not only the
missing field identity — the call guards reject any call sharing the
load's block regardless of order, and in this shape every load and
call shares block `%283`. The fix is the field-slot identity plus a
position-aware same-block guard (`ci < ii`); no named-callee
knowledge anywhere.

## Measured clear (2026-12-24, after `kernel-stack-field-slots`)

Landed as PR #10 (two code commits): the guard, then the field slots.
Before/after against a `def8d2b` baseline worktree, same DBs, rules
and PATH per scan (`/tmp/{nl3,nlb,nfs3,ipr3}-k5-{base,new}`):

- netlink canonical E0007 **129 → 115**; `net/`+`drivers/net/`
  **180 → 148** — sysctl_net_ipv4 18 (the three handlers; fastopen's
  6 stay — corrected in the mechanism-4 read below: **not** the
  atomics shape, but mechanism 8's own residue), mptcp/ctrl 12, and
  `gred_change` 2 (unplanned, via the guard half: `prealloc`'s two
  kzalloc-arm stores, `gred_change_vq(&prealloc)` cannot reach the
  `kfree` without passing them — sound, both real paths leak-free).
- NFS **211 → 199**: 12 rows of the same stack-struct mechanism in
  the RPC arg structs (`nfs3_proc_link`'s
  `res.fattr = nfs_alloc_fattr()` … `nfs_free_fattr(res.fattr)`,
  read and verified) — **not** in the ≈43 estimate, which came from
  the netlink corpora only.
- iproute2 byte-identical (54 → 54). Total: 44 E0007 rows cleared.
- `sysctl_net_core.c`'s 7 rows are **not** mechanism 8 (read at
  source, correcting the row below): `flow_limit_cpu_sysctl` is a
  loop-carried maybe-alloc (mechanism 3) and `rps_sock_flow_sysctl`
  publishes a tagged pointer (mechanism 9's neighborhood). The
  family's real extent: netlink corpora + NFS's RPC-arg shapes.

Two boundary bugs the first cut had, both caught by the xtcp2
`cases.c` row (a scalar `alloca` beside `tbl` made every struct's
fields opaque, because the whole-struct key's empty path prefix-
matched every path of every struct; and calls over another struct's
address marked this struct's fields the same way) — fixed and pinned
in `tests/ir/field-slots.ll` before the scan. Call collection also
moved after the stores so a call before the first store is recorded.

Eight new rows in NFS, both sites root-caused and left as leads
(neither is the mechanism-8 shape):

- `fs/nfsd/nfsctl.c` `write_filehandle` E0003+E0006 — the guard
  makes the `dname` load name the parameter, so the real alias of
  `dname` and `path` (both read-only pointers into one buffer,
  handed to the `trace_nfsd_ctl_filehandle` tracepoint) is reported —
  the K6 two-args-one-buffer idiom, invisible while loads after
  calls named nothing.
- `fs/nfsd/nfs4recover.c` `nfsd4_list_rec_dir` E0008 ×6 — the field
  identity makes the stack `list_head ctx.names`'s loads name the
  init stores, so the `list_for_each_entry_safe` walk reports
  maybe-freed at the merge — the same `include/linux/list.h` family
  as the E0005 backlink (K5's deferred sibling).

## Measured clear, part 2 (2026-12-24, after `kernel-asm-elementtype-args` #11)

Mechanism 4 resolved as a **parser bug**: the kernel's `xchg()`/
`cmpxchg()` lower to inline assembly (not `atomicrmw`) whose operand
lists carry `elementtype(…)`, and `parse_asm_call` cut the list at the
last `elementtype(` instead of the opener — no operand reached the
checker, so `--escape-on-call` never saw the publish. Taking the opener
as the first `(` after the template and constraint strings close
cleared, with no new modeling: net broad E0007 **148 → 140**
(`tcp_fastopen_reset_cipher` 6, `cipso_v4_req_setattr` 2 — the same
`unrcu_pointer(xchg(&req_inet->ireq_opt, opt))` publish, read and
verified), NFS **199 → 198** (`nfs_netns_identifier_store`'s `kmemdup_nul`
published by `xchg(&c->identifier, p)`, read and verified); netlink
canonical and iproute2 byte-identical; zero new rows on all four scans.

Two reclassifications from that read, both corrections to this note:

- `netdev_core_stats_alloc`'s 2 rows move to **mechanism 2**: after the
  fix the escape fires through the parsed operand, but the
  `if (p && cmpxchg(...)) free_percpu(p)` NULL guard's skip edge joins
  the publish edge and `join(Escaped, Live) → Live` keeps the row.
- `proc_tcp_fastopen_key`'s 6 rows (left standing by #10) are **not**
  the atomics shape — they are mechanism 8's own residue: the only
  always-taken hand-off would be the `kfree` reload, which the
  whole-struct `proc_dostring(&tbl)` call blocks (it may rewrite the
  field), and the `snprintf(tbl.data+off)` escapes are maybe-path (the
  loop's iteration count is opaque). Clearing this one function needs
  the named-callee `proc_do*` field-stability fact the errata above
  removed for the other three — or the mechanism-2 maybe-escape
  refinement. **Resolved in #17 (`kernel-procdo-readonly`): the
  `proc_do*` handlers take the table `const struct ctl_table *`
  (kernel/sysctl.c:179), so the rule grants the table parameter the
  real `readonly` attribute and the calls-over-the-address collections
  skip an argument the callee receives read-only; the store into
  `tbl.data` survives `proc_dostring(&tbl)` and the `kfree` reload
  names it — nlb 87→81, zero new rows.**

## Measured clear, part 3 (2026-12-24, after `kernel-postfree-publish` #12)

Mechanism 1 resolved with three pieces: `escape()` judges a hand-off
through `state_through(val, root)` — the `phi`'s own entry decides, not
the root's own state, which joins the freed path in; `null_tested_roots`
accepts a NULL leaf fed by the block that frees the root (that edge is
the freed path itself, so the test is a not-freed guard on the other
edge; the tested `phi` is also fresh at a test in its own block when
that block is not the allocating one — the intermediate-phi refusals
and the phi-in-the-allocating-block one are untouched, `merged-null`'s
pins all hold); and the **quiet gate**: the hand-off speaks for the root
only while the root's own register (and its non-`phi` copies) goes
quiet after it. Measured: netlink canonical E0007 **115 → 113**, net
broad **140 → 138** (`netdev_rx_queue_set_rps_mask` `%463`/`%937`, the
two `kzalloc` arms of the mem-alloc-profiling guard, verified at
net-sysfs.c:997-1036); NFS and iproute2 byte-identical; zero new rows
on all four scans. The "igmp share unverified" from the original
inventory is resolved: `sf_setstate`'s 6 rows are not this mechanism.

The quiet gate was not in the original fix direction — it came from a
probe built to test the change: without it, `free(map); map = NULL;
publish; *alias` (a genuine UAF through the stale alias on the freed
path) went from 2 rows to 0. With it, that shape keeps E0008+E0007, and
the guarded variant (`if (!map) return;` before the publish, alias used
after it — the use is live-path only) also keeps 2 rows: those are a
**pinned false-positive family** (liveness is path-insensitive; a
future refinement could consult the null test that guards the use).
`rps.o0` (the -O0 slot shape) also stays: the slot holds two values, so
the publish's load names no root — the slot-held-two-values boundary
from the mechanism-8 work.

## Measured clear, part 4 (2026-12-24, after `kernel-container-teardown` #13)

Mechanism 7 resolved with a field-identity core and a clobber-not-wipe
periphery. The witnesses: `tcf_idr_create` 6 (`%.0217`/`%.0220`/`%.0213`
are heap phis of the per-arm `kzalloc_obj` calls — the checker never
gave a `phi` field identity, so the err unwind in 349/352/355 freed
registers the field map never owned), `net_devmem_bind_dmabuf` 6 (the
freelist `%.0457` and `tx_vec` `%.0456` live in the fields of the brand
`%.0455` — the value the err path frees), and `alloc_netdev_mqs` 2
(the percpu `dev->pcpu_refcnt` — a `ptr addrspace(256)` load).

The changes, each trace-verified on the witness files: `parse_load` and
`parse_ptr_null_cmp` take the `ptr addrspace(N)` qualifier (a percpu
field load and its NULL guard parse like any other); a `phi` all of whose
arms this one statement allocated is a *heap phi* with full field
identity (`one_statement_phis()` — same `!dbg` no longer required);
the field-map join keeps an entry while the defining register dominates
the load (`entry_values()`, `dominators()`); a frees-rule callee with a
foreign argument, and a store through a foreign pointer, clobber the
fields of a *captured* object — only maybe gone — instead of wiping the
whole map (an object whose address never left cannot be written that
way at all); `may_overlap` is root-first (a nested member store
`[[0,7],[0,0]]` no longer clobbers the sibling `[[0,15]]` — the last
two act_api rows); and the field-slot pre-pass follows heap-phi fields,
so the C guard after `parent->field = alloc()` reads the stored phi back
and its NULL arm marks the child `Null` — on the `kfree(parent)` path
the allocation failed, nothing leaked.

Measured (against #12's `/tmp/{nl3,nlb,nfs3,ipr3}-k7-new`): the code
alone netlink canonical **113 → 97**, net broad **138 → 121**, NFS
**198 → 137**, iproute2 **54 → 54** — zero new rows on all four.
Removed, kernel side: `mptcp_mib_alloc` `%9`/`%30`, `netdev_core_stats_
alloc` `%9`/`%30`, `metadata_dst_alloc_percpu` `%35`/`%80`, `qdisc_alloc`
`%403`/`%424`, `net_devmem_bind_dmabuf` ×6, `vxlan_vni_alloc` `%56`/`%77`,
and (net broad only) `udp_pernet_table_alloc` `%286`. The **NFS −61** is
the same field-identity family at scale — spot-verified at three
functions against the kernel source (`nfs_alloc_server`
fs/nfs/client.c:1106-1126, `svc_export_alloc` fs/nfsd/export.c:1575-1595,
`rpcrdma_regbuf_alloc_node` net/sunrpc/xprtrdma/verbs.c:1371-1383 — all
three are `parent->field = alloc()` + `if (!parent->field) kfree(parent)`,
the row fired on the path the guard proved the allocation failed).

**The `free_percpu` rules fact** (kernel.json, mirrored in nfs.json): a
frees rule for parameter 0. Without it, the heap-phi provenance had let
`escape_on_call` clear the failed-swap class (`if (p &&
cmpxchg(&f, NULL, p)) free_percpu(p)`) by accident. With it: netlink
canonical 97 → **85**, net broad 121 → **109** — 16 removed (the
`tcf_idr_create` 6 themselves, `alloc_netdev_mqs` `%112`/`%133`,
`qdisc_alloc` `%306`/`%327`, `basic_change`/`mall_change`/`u32_change` ×2
each — the `free_percpu(dev->field)` teardowns) and 4 back
(`netdev_core_stats_alloc` 2, `mptcp_mib_alloc` 2 — the deferred
either-or family, base-present, hidden until now by that escape
accident, visible again once `free_percpu` means free). NFS 137 → 137,
row-identical. Against the `556de63` baseline (base + rules fact):
netlink canonical 115 → 85, net broad 140 → 109, NFS 198 → 137,
iproute2 54 → 54 — **zero new rows on all four**.

## What I may have wrong

- The NFS −61 spot-checks cover three of the removed functions;
  the rest (nfsd/nfs4state.c 6, localio.c 6, nfs4proc.c 10 …) are the
  same `dev->field = alloc()` + null-guard + `kfree(parent)` shape by
  eye, not verified against the source function by function.
- The core claim — the child is `Null` on the parent's free path, not
  "freeing a parent releases its children" — depends on the guard
  being the load of the same field the store filled. `if (p = alloc(),
  !p) kfree(parent)` with no reload (an SSA p, never a field load) is a
  different shape the field-slot pre-pass does not claim to handle.
- The 4 rows back (`netdev_core_stats_alloc`, `mptcp_mib_alloc`) being
  "the deferred mechanism-2 family, previously hidden": the either-or
  judgement is the deferred item; the hidden state was real, and the
  current rows are the same FPs at a measured count.
- The `udp_pernet_table_alloc` removal is from the removed-row diff only
  (`udptable->hash` is `vmalloc_huge` — a `dev->field = alloc()` child of
  the `kmalloc_obj` parent, verified by eye, not through the fix stack
  piece by piece).
- Row counts are from the k4-new scans (`/tmp/nlb-k4-new`,
  `/tmp/nfs3-k4-new`, …) at `def8d2b`; the E0007 set is unchanged by
  the K4 W0001 split (verified by key diff), but other scans may
  differ in the tail.
- `sysctl_net_core.c`'s 7 rows are no longer unread — see the
  measured-clear section above: they are mechanisms 3 and 9, not 8
  (so the ≈43 estimate was ~11 high on the netlink side and missed
  the 12 NFS RPC-arg rows entirely).
- igmp's share of mechanism 1 is unverified (the drain is
  `kfree_rcu`, which may make it a deferred-free shape instead of
  post-free publish).
- ~~Mechanism 5's fix direction (a returns-true rules fact) is the least
  certain: `__list_add_valid_or_report` is `CONFIG_DEBUG_LIST`-gated
  and its false arm is a real (reporting) path upstream.~~ Confirmed and
  corrected: the fact folds but the rows were the crossed publish, not the
  guard (part 5).
- The register numbers and line anchors are clang 22 / the netlink
  compile DB (`040ianpvhckb9cw77yg3wdqnh227fpi9-…`); other DBs
  renumber everything.

## Measured clear, part 5 (2026-12-24, after `kernel-crossed-publish` #14)

Mechanism 5's diagnosis corrected and resolved. The `returns: "true"`
rules fact is real and folds (`__list_add_valid_or_report`'s false arm
never joins), but it clears nothing on its own — the witness's 6 rows
survived without the guard. The actual mechanism, isolated with the
shape bank (`/tmp/m5-shape{3,4,9,10}*.ll`, each row-identical to the
witness when it reproduces): the **crossed publish** — `cls_api.c:928-971`
publishes `item->list` under the `!chain0` arm and under the second
`if (chain0)` arm, with the arms rejoining *between* the publishes. The
first hand-off and the second arm's not-yet merge (`join(Escaped, Live)
→ Live`), the first hand-off is washed out of the merged state, and the
second covers only its own arm; the return join reads (Live, Escaped)
→ Live → 6 rows. Every concrete path publishes exactly once.

The fix (an E0007 refinement, not a lattice change): per *return edge*,
ask whether every path from the allocation passes a block where `escape`
actually fired, where the walk (a) ends at the Live view's incoming edge,
so a return's ENOMEM edge cannot supply the leak path, and (b) refuses
CFG paths that decide one pointer's NULL-ness both ways — the spurious
`chain0 != NULL` then `chain0 == NULL` path — since both tests read the
same SSA register `%297`. Sites are the checker's own `escape` decisions
(the quiet-gate refusals are not sites, so #12's pinned rows stay); the
walk is budgeted and past the budget keeps the row.

Measured (against #13's `/tmp/{nl3,nlb,nfs3,ipr3}-k7-mech7b`, all four
scans, new binary + the 13-row rules): netlink canonical **85 → 79**,
net broad **109 → 103**, NFS **137 → 136**, iproute2 **54 → 54** — the
netlink and net deltas are exactly the witness's 6 rows
(`%29, %136, %138, %167, %274, %276`); the NFS delta is
`bl_open_path` (`fs/nfs/blocklayout/dev.c:387`), a true positive of the
refinement: `devname` is handed to `bdev_file_open_by_path` on both
`tsk_is_kthread` arms and `__free(kfree)` frees it at scope exit anyway.
Zero new rows on all four.

## "What I may have wrong"

(as of part 5; parts 1-4's caveats stand) — the walk's escape sites are
block-granular records of the checker's merged-state decisions, so a
path through a recorded block whose own state there was Null is counted
as covered; such a path claims no leak either way, but the granularity
is coarser than the state logic. Correlation covers exact-register
`PtrNullCmp` re-tests only — copy-chained or `icmp eq`-style re-tests
do not fold, so a crossed publish behind those keeps firing. The
`returns: "true"` fact itself has no measured corpus rows yet: it is
pinned by fixtures (`true-guard.ll`) and the folded-IR probe; if later
triage finds it inert, dropping the rules row is a rules-file change.


## Measured clear, part 6 (2026-12-26, after `kernel-same-statement-arms` #15)

Mechanism 3 resolved, and wider than the witness. The backedge was never
the point by itself: the kernel's alloc profiling
(`CONFIG_MEM_ALLOC_PROFILING`) expands one `kzalloc` statement into two
calls — tagged and untagged — that share the statement's `!dbg`
location, and the *loop* carrying their merge around its backedge made
each arm's block CFG-reachable from the other. `null_tested_roots`'
"another value after the allocation" guard then refused the loop-carried
phi's exit test (and the merge's own null test at the ENOMEM return), so
one statement kept two rows. The fix keeps the `!dbg !N` reference on the
instruction and does not count a same-location leaf as another value:
the arms of one statement cannot both be live, and on every path that
runs one the phi under test was already non-NULL.

Measured (against #14's `/tmp/{nl3,nlb,nfs3,ipr3}-k7-m5`): netlink
canonical **79 → 71**, net broad **103 → 95**, NFS **136 → 126**,
iproute2 **54 → 54**. Every cleared pair was adjudicated at the source:
`__netif_set_xps_queue` (dev.c:2986), `genl_allocate_reserve_groups`
(genetlink.c:424), `tcf_gate_copy_entries` (act_gate.c:250),
`parse_sched_list` (sch_taprio.c:1220), `nlm_alloc_call`
(clntproc.c:211), `ext_tree_insert` (extent_tree.c:302),
`__nfs4_copy_file_range` (nfs4file.c:169),
`pnfs_layout_collect_deviceid_refs_byserver` (pnfs.c:3082), and
`xprt_alloc` (xprt.c:1927) — on every path each allocation is either
handed off (a `list_add` into a container, a publish, a return) or the
exit owns nothing. Zero new rows on all four; every non-E0007 code is
byte-identical.

Caveats (part 6): the grouping is a source-level claim the CFG cannot
verify — a path re-entering the allocation region around the backedge
after one arm succeeded is CFG-feasible (the loop-carried phi's own null
test gates it and pure reachability cannot read the value), so the
refinement treats the statement as never re-running; and `!dbg` equality
is `(scope, line)` granularity, so two statements on one physical line
would group. Both corners are pinned away by the fixture's
different-locations control; no such line exists in the scanned corpora.


## Measured clear, part 7 (2026-12-26, after `kernel-tagged-field` #16)

Mechanism 6's provenance half. The tagged-pointer publish
(`m->data = (unsigned long) tm`) stored the allocation's `ptrtoint` image
into the container's integer field, and the Store case only judged
pointer-typed values, so the hand-off was invisible. `ptrtoint` now
keeps the pointer's provenance and the store of a provenance-carrying
value is judged exactly like a pointer store (the same destination
analysis: escape into foreign memory, containment into an owned heap
object). Arithmetic on the image — tag bits ORed in — is not derived,
so the masked form keeps its row.

Measured (against #15's `/tmp/{nl3,nlb,nfs3,ipr3}-k7-m3`): netlink
canonical **71 → 63**, net broad **95 → 87**, NFS **126 → 126**,
iproute2 **54 → 54** — `em_text_change`'s 6 and `em_canid_change`'s 2,
both the same idiom and both adjudicated (the destroy paths kfree the
reloaded pointer). Zero new rows; the `em_text` destroy side's six
`W0001`s stay as the reminder that the reader half is unchecked.


## Known boundary, part 8 (2026-12-26, after `kernel-procdo-readonly` #17)

The **enclosing-object reach of a sub-object argument is unmodeled**:
a call that takes `&ctx.ctx` — a pointer to one field of the struct —
can rewrite any other field through `container_of` (this is how
`iterate_dir(&ctx.ctx)` comes to write `ctx.names` via the actor,
fs/nfsd/nfs4recover.c `nfsd4_list_rec_dir`), but the
calls-over-the-address collection records it only for paths that
overlap the argument's own bytes (`field_paths_overlap`,
`4.0` vs `4.1.0` → no hit).

Why nothing bites today: the list-walk shapes' own guard call
`list_is_head(&entry->list, &ctx.names)` overlaps the head field and
blocks its loads, and `list_is_head` is module-internal so #17's
declare-only `readonly` skip does not un-record it. The boundary was
*exposed* during #17 by the first cut (honoring `readonly` on
in-module callees too): LLVM's function-attrs infers `readnone` on
`list_is_head`, the guard stopped blocking, and `nfsd4_list_rec_dir`
grew E0002/E0008 rows built on the initializer's self-pointer
reaching the walk phis — measured +11/+12 on nfs3, reverted by the
declare-only scoping.

Measured cost of closing it properly (blocking all fields of the
struct alloca for any argument into it): nfs3's 6 pre-existing
`nfsd4_list_rec_dir` E0008 rows clear (they rest on the same
initializer leak), but 7 new E0007 rows appear —
`nfs4_call_sync(..., &res.seq_res, ...)` receives a sibling sub-object
of the `res` struct and does not actually write `res.fattr` /
`res.falloc_fattr`, so the `kfree(res.fattr)` reload stops naming the
store: `_nfs4_proc_link` (fs/nfs/nfs4proc.c:5164),
`_nfs42_proc_fallocate` (fs/nfs/nfs42proc.c:104), `_nfs42_proc_clone`
(:1335), `_nfs42_proc_removexattr` (:1430), `_nfs42_proc_setxattr`
(:1491), `_nfs41_proc_fsid_present` (fs/nfs/nfs4proc.c:8341),
`_nfs40_proc_fsid_present` (fs/nfs/nfs40proc.c:255) — net +1 on nfs3.
Same-shape callees, no discriminator single-TU: deferred as its own
item; fixtures drafted in `/tmp/m7w/subobject-fixtures.ll`.

## Measured clear, part 8 (2026-12-26, after `kernel-procdo-readonly` #17)

Mechanism 8's residue. `proc_tcp_fastopen_key` (net/ipv4/
sysctl_net_ipv4.c:293) — the sibling shapes cleared in #10 because a
fill callee's argument escaped the roots before `proc_dostring(&tbl)`;
this function has no fill callee, so the only always-taken hand-off
was the `kfree(tbl.data)` reload, blocked by the whole-struct
`proc_dostring(&tbl)` call. The fact: the `proc_do*` handlers take the
table `const struct ctl_table *` (kernel/sysctl.c:179 —
`_proc_do_string(table->data, table->maxlen, ...)` reads the fields,
never assigns them), so the rule grants the table parameter the real
`readonly` attribute (`ownership.py`'s `"readonly": [N]` rule key)
and the collections skip an argument the callee receives read-only —
declare-only (`!has_body`; in-module callees' writes are the checker's
own to judge).

Measured against #16's state: netlink broad **87 → 81** (the 6 rows:
%30/%137/%139/%171/%278/%280 — one `kmalloc` statement's
alloc-profiling arms), netlink canonical / NFS / iproute2
**byte-identical**, zero new rows.

## Measured clear, part 9 (2026-12-26, after `kernel-either-or`)

Mechanism 2 — the family this record kept deferring as its own K-item.
`join(Escaped, Freed) → MaybeFreed` reported as a leak at return: one
branch hands the root off, the other frees it, every path discharged
the root its own way, and the merge cannot say so. The witnesses
survived #15's re-measure: `bpf_xdp_link_attach` (dev.c:11128 —
prime-fail `kfree(link)` vs `dev_xdp_attach_link(dev, …, link)`),
`netdev_core_stats_alloc` (dev.c:12281 — `if (p && cmpxchg(&dev->
core_stats, NULL, p)) free_percpu(p)`: loser frees, winner's cmpxchg
asm publishes), `mptcp_mib_alloc` (mib.c:116 — the same cmpxchg on
`net->mib.mptcp_statistics`), plus `nlm_lookup_file` (lockd) — the
"lockd" witness of the original inventory.

The refinement (`discharged_on_every_path`, an extension of #14's
crossed-publish walk): for a MaybeFreed root at return, every path
from the allocation must pass a block where a hand-off or a frees rule
fired, or take the side of a branch whose condition a **sound NULL
test** of the root decided — `p == NULL` proved the allocation never
happened, so that arm is a discharge too. The NULL arm reads the
existing `null_tests` map, not provenance: a first cut that killed the
NULL arm of any prov carrier's test was unsound (a gep or a mixed phi
— `phi [%p,%use],[null,%reset]` — can be NULL while the root it
carries is live) and measured the same −26 before the tightening; the
sound guards (same-statement arms, other-value-after-alloc) decide.

Measured against #17 (`/tmp/*-k7-m7` → `/tmp/*-k7-m8`):

| corpus | E0007 | findings |
|---|---|---|
| netlink canonical | 63 → **37** | 3176 → 3150 |
| netlink broad | 81 → **49** | 4323 → 4291 |
| NFS | 126 → **107** | 1685 → 1666 |
| iproute2 | 54 → **50** | 4061 → 4057 |

Every other code byte-identical, zero new rows. All 55 cleared rows
adjudicated against source (sample at file:line): the named six;
`br_add_bridge` (br_if.c:802 — `register_netdevice` vs
`free_netdev`) and `teql_init` (sch_teql.c:608, same); `parse_gate_list`
(act_gate.c:320 — `kfree(entry)` vs `list_add_tail`); `qfq_change_class`
(sch_qfq.c:540 — `goto destroy_class: kfree` vs `qfq_add_to_agg`);
`fl_change` (cls_flower.c:2643 — error `kfree(fnew)` vs rhashtable
insert); `__netlink_kernel_create` (af_netlink.c:2102 — error `kfree`
vs `rcu_assign_pointer(nl_table[unit].listeners, listeners)` and the
else-branch kfree); `netlink_alloc_large_skb` (af_netlink.c:1221 —
`__build_skb(data)` vs `kvfree(data)`); `pneigh_create`
(neighbour.c:784 — constructor-fail `kfree` vs `rcu_assign_pointer`
into `phash_buckets`); `nbp_vlan_add` and `br_vlan_add`'s kzalloc roots
(br_vlan.c:844 — `__vlan_add` publish vs `kfree(vlan)`); the devinet
`inetdev_init` (devinet.c:275 — `rcu_assign_pointer(dev->ip_ptr)` vs
`out_kfree`); `tcp_bpf`'s tmp (tcp_bpf.c:41 — `sk_psock_queue_msg` vs
`kfree(tmp)`); `__inet_bhash2_update_saddr` (inet_hashtables.c:1023 —
the tb2 found-or-new race); `sock_map_link_create` (sock_map.c:1948 —
the prime shape); `nlm_lookup_file` (svcsubs.c:195 — `hlist_add_head`
vs `out_free: kfree`); `nfs4_callback_offload` (callback_proc.c:734 —
`list_add_tail` vs `kfree(copy)`); `pnfs_layoutcommit_inode`
(pnfs.c:3704) and `pnfs_report_layoutstat` (error `kfree(data)` vs the
`nfs4_proc_*` hand-off); `nfsd_getxattr`/`nfsd_listxattr`
(vfs.c:2702/2766 — `*bufp = buf` vs `kfree`); `rpc_sysfs_xprt_
dstaddr_store` (sysfs.c:423 — `saved_addr` + `call_rcu` vs the error
frees); `svc_rdma_get_rw_ctxt` (svc_rdma_rw.c:68 — cache-or-alloc);
iproute2's `rtnl_talk` buf (`*answer = buf` vs `free(buf)`), `names.c`
and `bpf_legacy.c` hash entries, `nstat`'s table entries.

Honest boundary (part 9): the `-O0` field-reload rows stay —
`br_vlan_add`'s pcpu roots (%82/%103, `if (!vlan->stats)` tests the
loaded field, not the merge phi) and `svc_rdma_get_rw_ctxt`'s
%353/%380. No sound NULL arm exists for them, so the walk refuses to
discharge. The `escape_table` fixture's "freed on one path after a
hand-off" case now expects only its E0008 (the use at the join was the
defect; the E0007 on top was this merge artifact).

Inventory rows resolved: mechanism 2 (part 1's row 2) — the named
witnesses and the publish-edge-vs-skip-edge form both discharge.

## Measured clear, part 10 (2026-12-26, after `kernel-inline-stmt-key` #19)

The per-row triage of the list-family remainder started at
`flow_limit_cpu_sysctl` (sysctl_net_core.c:276, 6 rows) and found the
third same-statement variant: #15 grouped arms that share one raw `!dbg`
id; an *inlined* statement's arms never share one. `kzalloc_node`
expands into six calls (the alloc-profiling `if` times the size split)
whose locations differ per inline line — `_kmalloc_node_noprof`'s
large/cache/plain arms — and LLVM emits the outermost `DILocation`
twice, a `distinct` copy per profiling arm with identical content, so
the raw ids never group. The merge phi's null test was refused
(`other=true` under `BORRIR_DEBUG_NT=1`), and the loop carried the
merge as live at the return. The rule now keys sameness on the
statement the inline chain ends at — the parser keeps the module's
`!DILocation` entries, `resolve_stmt` walks `inlinedAt` to the
outermost frame's `(line, column, scope)`, and no table falls back to
the raw-id rule.

Measured vs #18 (`/tmp/*-k7-m8` → `/tmp/*-k7-m9`): E0007 nl3 37→25,
nlb 49→31, nfs3 107→83, ipr3 50→50 — 54 rows, zero new, every other
code byte-identical. Cleared and adjudicated at source — every path
publishes, frees, or takes the NULL arm:

- `flow_limit_cpu_sysctl` (sysctl_net_core.c:276, 6 rows, the witness):
  `rcu_assign_pointer(sd->flow_limit, cur)` or the `if (!cur)` arm.
- `br_multicast_list_adjacent` (br_multicast.c:5026, 6): `list_add` to
  the caller's `br_ip_list` or the `if (!entry)` arm.
- `sf_setstate` (igmp.c:2236, 6): `rcu_assign_pointer(pmc->tomb, dpsf)`
  or `continue`; mechanism 1's note said these 6 stay — corrected
  below.
- `test_fs_location_for_trunking` (nfs4proc.c:4085, 6): the
  `xprt_args` stack slot hands the servername off with `&xprt_args`,
  then `kfree(servername)` — the either-or walk's NULL-arm kill now
  decides because the kmalloc arms group.
- `gss_stringify_acceptor` (auth_gss.c:1435, 6): returned, `kfree` on
  the retry and ctx-gone paths, or the NULL arm.
- `rpcrdma_mrs_create` (verbs.c:857, 6): `rpcrdma_mr_push` into the
  caller's buffer, `kfree(mr)`, or the NULL arm — the same kzalloc_node
  arms as the witness.
- `unix_domain_find` (svcauth_unix.c:59, 6): `auth_domain_lookup`
  hands `&new->h` off, the release path frees, or the NULL arm.

The widening surfaced a **pre-existing** false positive, verified on
the stashed tree before any of the PR's code: a child stored into a
container whose defining block re-executes is claimed on the
container's failed-allocation arm, because `held_roots` counts a NULL
parent as never having been there — but the parent's register is NULL
*this iteration* while the child sits in the earlier iteration's
object, which that path handed off. `unix_domain_find`'s kstrdup
(`%293`) was the corpus instance (`auth_domain_lookup` never returns
NULL after a successful insert, so the abstract path is unreachable);
a distilled probe (`%c` under `@take`) claimed pre-change and is the
fixture's clean case now. The guard: every parent NULL at the view and
a parent defined on a CFG cycle → the join cannot say the child lost
its holder, so no leak is claimed from the NULL alone. A
never-stored control keeps its row.

Honest boundary (part 10): `br_switchdev_mdb_notify`'s 6 rows stay —
its `kmalloc_obj` arms share the blocker elsewhere (the stack-struct
publish through `mdb.obj.complete_priv`, not the statement key), and it
is the next triage slice. The statement key assumes one allocation
statement per `(line, column, scope)`; macro expansions that collapse
to the invocation site could share a key and over-refine — the
adjudicated rows all compile one statement per line.

Inventory rows resolved: mechanism 9's tail takes the seven functions
above; mechanism 1's note ("`sf_setstate` 6 stay") is corrected —
they were the inline-chain arms, not the post-free publish.

Part 11 — the region hand-off (K5 slice 2, #20, 2026-12-26): the
deferred slice from part 10 is measured clear. `br_switchdev_mdb_notify`
(br_switchdev.c:692, 6 rows) stores `complete_info` into the stack-struct
field `mdb.obj.complete_priv` and hands `&mdb.obj` — an *ancestor* of the
field — to `switchdev_port_obj_add`, which may keep the region on
success; `kfree(complete_info)` runs only on the failure path
(br_switchdev.c:711). The escape-on-call hand-off looked up the exact
argument register in `slot_contents` (plain `alloca ptr` slots only), so
the stored pointer never escaped. The new rule: a callee that may keep a
region may keep, free, or replace what any slot within it holds — the
one pointer each covered stack-struct field slot carries (mechanism 4's
`field_contents`; the ancestor test is the field-slot key's
comma-boundary prefix) escapes with `contents=true` at the call.
Measured vs #19: E0007 25→19 (nl3), 31→25 (nlb), 83→83 (nfs3), 50→50
(ipr3) — exactly the six rows, adjudicated at source (the add call
publishes on success, the failure path frees), zero new rows. Boundary:
the map is position-insensitive like `slot_contents` (a publish before
the store would wrongly clear — the corpus's order is store, then
publish), and it covers stack fields only; a heap region's contents
cascade through `escape` as before.

The E0007 remainder after this slice (nl3: 19): the
`store_rps_dev_flow_table_cnt` tail (4), the 2-row families
(`em_meta_change`, `u32_change`, `ila_add_mapping`, `pktgen_add_device`,
`bpf_convert_filter`, `br_vlan_add`), and the 1-row leftovers
(`rps_sock_flow_sysctl`, `rtnl_create_link`,
`ptr_ring_resize_multiple_bh_noprof`). nlb adds `udp_tunnel_nic_alloc`,
`fib_trie_unmerge`, `fib_create_info` (2 each).

Part 12 — the tagged image (K5 slice 3, #21, 2026-12-26): the
`store_rps_dev_flow_table_cnt` tail (net/core/net-sysfs.c:1151, 4
rows) is measured clear. The function tags its allocation
(`tag_ptr |= (ilog2(mask) + 1)`, an `or` on the `ptrtoint` image) and
publishes through `xchg(&queue->rps_flow_table, tag_ptr)` — inline
assembly on x86. Three links each broke #16's tagged-pointer publish:
the tag `or` (derived when exactly one side carries provenance — the
tag fits bits the allocation's alignment keeps zero, the RPS publish
runtime-checks that and bails; two images or-ed mix pointers), the
integer phis the tagged value rides (the `Phi` provenance arm dropped
its `is_ptr` gate — an incoming without provenance contributes
nothing, like a pointer phi's `null` arm), and the asm's integer
operand (the Call case's capture branch reads it; a frees or moves
rule still names a pointer). Measured vs #20: E0007 19→15 (nl3),
25→21 (nlb), 83→83 (nfs3), 50→50 (ipr3) — exactly the four rows,
adjudicated at source (the `xchg` publishes, the tag-misaligned arm
`kvfree`s, the NULL arm skips), zero new rows. Honest boundary: the
tag `or` has no size bound — a corpus that tags into bits the
alignment does not keep zero would hand off a value no reader can
un-tag, and would need the rules to carry an alignment fact instead.

`rps_sock_flow_sysctl`'s one row (net/core/sysctl_net_core.c:215)
stays: its publish is guarded by `tag_ptr != o_tag_ptr`, and the skip
edge (a fresh tag equal to the previously-loaded one) cannot be
excluded without allocation-freshness value reasoning — the same join
`@asm_cmpxchg_maybe` pins for the pointer form. That row is the
follow-up this mechanism leaves.

The E0007 remainder after this slice (nl3: 15): the 2-row families
(`em_meta_change`, `u32_change`, `ila_add_mapping`, `pktgen_add_device`,
`bpf_convert_filter`, `br_vlan_add`) and the 1-row leftovers
(`rps_sock_flow_sysctl`, `rtnl_create_link`,
`ptr_ring_resize_multiple_bh_noprof`). nlb adds `udp_tunnel_nic_alloc`,
`fib_trie_unmerge`, `fib_create_info` (2 each).

Part 13 — the errout merge (K5 slice 4, #22, 2026-12-26): the
`em_meta_change` tail (net/sched/em_meta.c:956, 2 rows) is measured
clear. The function is the kernel's `goto errout` pattern: the error
arms merge their error codes into one `phi` (`%.055`) and the merge
block branches on it before the return (`if (err && meta)
meta_delete(meta)`). The join reads (Live, Escaped, Null) for the
kzalloc, settles on Live, and the err==0 edge to the return carries it —
an edge only the published arm (`m->data = (unsigned long)meta`) can
take, since every other arm's error code is nonzero. The every-path-cover
walk is CFG-level, so the error arm's spurious hop onto the success
edge kept the claim alive. The walk now tracks a constant-arms `phi`'s
zero-ness the way it tracks a pointer's NULL-ness (crossing an edge
into the `phi`'s block records the incoming's zero-ness; `null` and
integer literals count, a register is an unknown value), and a `ZeroTest`
branch on such a `phi` refuses the edges its recorded arm cannot take.
Measured vs #21: E0007 15→13 (nl3), 21→19 (nlb), 83→83 (nfs3), 50→50
(ipr3) — exactly the two rows, adjudicated at source (the publish,
`meta_delete`, or the kzalloc NULL arm), zero new rows. Boundary: only
`ZeroTest` branches are refined (`!= 0` / `== 0`); an err==(-22)
comparison stays conservative, and a `phi` forwarding another records
nothing.

The E0007 remainder after this slice (nl3: 13): the 2-row families
(`u32_change`, `ila_add_mapping`, `pktgen_add_device`,
`bpf_convert_filter`, `br_vlan_add`) and the 1-row leftovers
(`rps_sock_flow_sysctl`, `rtnl_create_link`,
`ptr_ring_resize_multiple_bh_noprof`). nlb adds `udp_tunnel_nic_alloc`,
`fib_trie_unmerge`, `fib_create_info` (2 each).

Part 14 — the publish after the borrow (K5 slice 5, #23, 2026-12-27):
the `u32_change` family (net/sched/cls_u32.c:1239, 2 rows) is measured
clear. The rows are the percpu `n->pf = __alloc_percpu_gfp(...)`
registers, only implicitly published: `rcu_assign_pointer(*ins, n)`
hands the container over, field and all. Two independent links each
broke the discharge and the rows only cleared together. First, the
flex-array copy — `unsafe_memcpy(&n->sel, s, sel_size)` lowers to an
`llvm.memcpy` into one field, and the intrinsic-Write branch of the
heap-field copy dataflow removed every field's entry of the named
object (`may_write` is object-granular): the errout path's reload of
`n->pf` then named nothing, `free_percpu(n->pf)` discharged nothing,
and `kfree(n)` could not release what the node held. The intrinsic now
removes only the written field's entry (a constant path is one field
alone under the alias discipline). Second, the publish after the
borrow — `tcf_exts_init(&n->exts, ...)` is a capturing call that only
borrows the object (the container is handed off without its contents,
because a caller that later frees the object would leak them), so the
container root is Escaped long before the publish; the publish's
`escape(..., contents=true)` built its cascade worklist only from
roots it newly escaped, so the percpu pointer stayed Contained and the
join read it as live. A hand-off with contents speaks for what the
object holds now, so the cascade also runs through a root handed off
before (freed or moved roots take nothing with it). Measured vs #22:
E0007 13→11 (nl3), 19→17 (nlb), 83→83 (nfs3), 50→50 (ipr3) — exactly
the two rows, adjudicated at source (the publish carries `n->pf`, the
errout path frees it, or the NULL arm never allocated), zero new rows.
Boundary: the contents cascade through an already-escaped root fires
for every `contents=true` escape; a pointer replaced between two
hand-offs of the same object is not re-examined. The per-field
intrinsic removal trusts the constant path; a variable index keeps the
whole-object removal.

The E0007 remainder after this slice (nl3: 11): the 2-row families
(`ila_add_mapping`, `pktgen_add_device`, `bpf_convert_filter`,
`br_vlan_add`) and the 1-row leftovers (`rps_sock_flow_sysctl`,
`rtnl_create_link`, `ptr_ring_resize_multiple_bh_noprof`). nlb adds
`udp_tunnel_nic_alloc`, `fib_trie_unmerge`, `fib_create_info` (2 each).
