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

| # | mechanism | rows (net) | evidence | fix shape |
| - | --------- | ---------- | -------- | --------- |
| 1 | post-free publish: `escape()` only hands off Live/Contained roots, so a store-after-`free` leaves the root MaybeFreed; the post-free null (`map = NULL`) is refused by `null_tested_roots` (the null's defining block is not the freeing block) | net-sysfs rps 2; igmp share unverified | `rps.c` reproduces; `netdev_rx_queue_set_rps_mask` `%463/%937` `_kzalloc_noprof`, `%.0244` post-free phi | `escape()` judges ownership through `state_through` (the stored pointer's own state — the phi already restricts the root to Live on the publishing path, which is why no E0008 fires at the store today); `null_tested_roots` accepts a null leaf fed by the block that freed the root |
| 2 | either-or / correlated phi pair: `join(Escaped, Freed) → MaybeFreed` reported as leak at ret | dev.c `bpf_xdp_link_attach` 2 | `%.060 = phi [%35,%48],[%57,%55]`, `bpf_link_prime` succeeds on one arm, kfree on prime-fail | the deferred either-or K-item (witnesses: rxq swap, lockd, bpf_xdp prime-fail) — **not** K5 |
| 3 | loop-carried maybe-alloc: the two inline arms of one `kzalloc` are CFG-reachable from each other through the loop backedge, so `other_value_after_alloc` refuses the null test and the unrefined Live edge wins the join | dev.c `__netif_set_xps_queue` 2 | `%.0224` loop-carried phi, null test `%198` at block 197 refused; out 400 escaped → join 401 live → ret 538 via pred 474 | same-statement arms count as one allocation for the reachability guard |
| 4 | atomics publish: `cmpxchg`/`xchg` (and tagged-pointer `xchg`) stores are not modeled as hand-offs | dev.c core_stats 2; net-sysfs flow 4; tcp_fastopen.c 6 | `cmpxchg(&dev->core_stats, NULL, p)`; the tagged forms need the tag/provenance half too | atomicrmw = store for `memory_access_values`/escape; tagged variants later |
| 5 | `CONFIG_DEBUG_LIST` valid-guard edge: the publish is guarded by `__list_add_valid_or_report`'s opaque `i1` return, and the skip edge keeps the roots Live; join `(Live, Escaped) → Live` | cls_api `tcf_chain0_head_change_cb_add` 6 | block `%300`: `%305 = call i1 @__list_add_valid_or_report`, `%312 = and(true, %305)`, br → `%314` (the four list_add stores) / `%313` (skip); VIEW-TRACE blk=363: pred=286 all `null`, pred=362 all `live` | a rules fact that the valid-or-report callee returns true, or treat the `and(true, …)` guard as always-taken |
| 6 | integer-typed container field: the published pointer rides an integer field (tagged pointer), so provenance dies | em_text 6 | em_textdata maps | K6-adjacent; provenance half first |
| 7 | contained child vs freed parent: the error path frees the parent object while the child root is Contained in it; Contained reports at ret | devmem 6, act_api 6, dev.c `alloc_netdev_mqs` 2 | the child rides in the container; the free-of-parent frees both in reality | the frees-through composition: a parent free releases its Contained children |
| 8 | sysctl `struct ctl_table` stack struct: `tbl.data = kmalloc(); …; proc_dostring(&tbl, …); kfree(tbl.data)` | **sysctl_net_ipv4 24 + mptcp/ctrl 12 + sysctl_net_core 7 (unverified shape)** | see below | the stack-struct-field slot extension + a `proc_do*` field-neutral rules fact |
| 9 | everything else: the long tail (one-off shapes, live views not yet triaged) | remainder | — | per-row reads |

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
   which sits *before* `proc_dostring`) escapes the roots once loads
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

`tcp_get_available_ulp(tbl.data, …)` is *not* over the address (it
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
4. Mechanisms 7, 5, 3, 6 — container-teardown, DEBUG_LIST guard,
   loop-backedge null test, tagged fields; each bounded and witnessed.
5. Mechanism 2 — stays the deferred either-or K-item.

## Errata (2026-12-24, same day, before any PR)

The "both halves" claim above over-stated the second half. The free
path does **not** need a proc_do* rules fact: the fill callee's
argument (`tcp_get_available_ulp(ptr %285, …)` in block `%283`, which
runs *before* `proc_dostring`) escapes the roots as soon as field
loads name the stored phi, so the freed view reports Escaped rather
than Live. The reason today's loads name nothing is not only the
missing field identity — the call guards reject any call sharing the
load's block regardless of order, and in this shape every load and
call shares block `%283`. The fix is the field-slot identity plus a
position-aware same-block guard (`ci < ii`); no named-callee
knowledge anywhere. Expected clear: available_ulp, both
congestion_control functions (≈18 rows in sysctl_net_ipv4 if
`proc_tcp_fastopen_key`'s 6 are the atomics shape), mptcp/ctrl 12,
sysctl_net_core's share once read.

## What I may have wrong

- Row counts are from the k4-new scans (`/tmp/nlb-k4-new`,
  `/tmp/nfs3-k4-new`, …) at `def8d2b`; the E0007 set is unchanged by
  the K4 W0001 split (verified by key diff), but other scans may
  differ in the tail.
- `sysctl_net_core.c`'s 7 rows are counted into mechanism 8 by shape
  from the concentration list, not yet read in IR — they may be the
  `proc_dointvec`/per-netns variant or something else.
- igmp's share of mechanism 1 is unverified (the drain is
  `kfree_rcu`, which may make it a deferred-free shape instead of
  post-free publish).
- Mechanism 5's fix direction (a returns-true rules fact) is the least
  certain: `__list_add_valid_or_report` is `CONFIG_DEBUG_LIST`-gated
  and its false arm is a real (reporting) path upstream.
- The register numbers and line anchors are clang 22 / the netlink
  compile DB (`040ianpvhckb9cw77yg3wdqnh227fpi9-…`); other DBs
  renumber everything.
