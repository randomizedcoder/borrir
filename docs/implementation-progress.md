# Implementation progress — kernel C shapes

The tracker for `docs/kernel-checker-plan.md`. One row per work item below, one
log entry per session that changes something. Update this file as the first
thing after any change to a work item's state, and before opening a PR; the log
is the reason this file exists, so an entry should record what was measured,
not what was intended.

Statuses: `todo` → `reproduced` → `in-progress` (branch exists) →
`in-review` (PR open) → `done` (merged to main) — plus `blocked` and `dropped`
with a reason.

## Item status

| Item | What                                                          | Status    | Branch                                                                                                                                                                                                                                                             | PR      | Notes                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| ---- | ------------------------------------------------------------- | --------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | ------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| S1   | clang-compiled fixture suite (seeds from `docs/probes/`)      | todo      | —                                                                                                                                                                                                                                                                  | —       | first item; enables the rest                                                                                                                                                                                                                                                                                                                                                                                                                                                                         |
| K1   | IS_ERR / ZERO_OR_NULL_PTR error-band guard edges              | in-review | `kernel-err-bands`                                                                                                                                                                                                                                                 | #4      | PR open; netlink scan measured, see 2026-12-22 log                                                                                                                                                                                                                                                                                                                                                                                                                                                   |
| K2a  | captured slot hands off its contents (`rt6_insert_exception`) | in-review | `kernel-slot-handoff`                                                                                                                                                                                                                                              | #5      | PR open; see 2026-12-23 log                                                                                                                                                                                                                                                                                                                                                                                                                                                                          |
| K2b  | frees-through-memory (`destroy(&w)`, NFS `rsi_free`)          | in-review | `kernel-frees-through`                                                                                                                                                                                                                                             | #6      | PR open; see 2026-12-23 log                                                                                                                                                                                                                                                                                                                                                                                                                                                                          |
| K2c  | same-module frees hop (`destroy` → inner free)                | todo      | —                                                                                                                                                                                                                                                                  | —       | decide after K2b; may stay a harness-rules concern                                                                                                                                                                                                                                                                                                                                                                                                                                                   |
| K3   | heap-field flag guards (`udp_tunnel_nic_register`)            | in-review | `kernel-field-flag`                                                                                                                                                                                                                                                | #7      | fix + tests; 12 fixture rows in xtcp2                                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| K4   | W0001 only when the synthesized pointer is dereferenced       | in-review | `kernel-w0001-deref`                                                                                                                                                                                                                                               | #9      | `Severity::Note`; W0001 split measured on all 4 scans                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| K5   | E0005 families → the E0007 publish residue (15 mechanisms)    | in-review | `kernel-stack-field-slots`, `kernel-asm-elementtype-args`, `kernel-postfree-publish`, `kernel-inline-stmt-key`, `kernel-region-handoff`, `kernel-tagged-image`, `kernel-errout-phi`, `kernel-pub-after-borrow`, `kernel-walk-phi-facts`, `kernel-callee-publishes` | #10–#25 | #10: sysctl family measured clear (44 E0007 rows); #11: the atomics family was a parser bug — 9 E0007 rows; #12: the post-free publish, 2 rows + the quiet gate; #19: the inline-chain statement key — 54 rows; #20: the region hand-off — 6 rows; #21: the tagged image — 4 rows; #22: the errout merge — 2 rows; #23: the publish after the borrow — 2 rows; #24: the leak walk's register-arm facts — 1 row (nstat); #25: the callee publish — 6 allocations (3 families); see 2026-12-26/27 logs |
| K6   | E0003/E0004/E0006 aggregate idioms                            | todo      | —                                                                                                                                                                                                                                                                  | —       | reconcile against `feat/c-ownership-refinements` first                                                                                                                                                                                                                                                                                                                                                                                                                                               |
| S2   | checker facts on the diagnostic (JSON `facts` / `--explain`)  | todo      | —                                                                                                                                                                                                                                                                  | —       | after K1–K3                                                                                                                                                                                                                                                                                                                                                                                                                                                                                          |
| S3   | clippy in CI                                                  | todo      | —                                                                                                                                                                                                                                                                  | —       | any time                                                                                                                                                                                                                                                                                                                                                                                                                                                                                             |

Cross-branch context at the time of writing: PR 3 (`kernel-leak-shapes`) is
open; PRs 1–2 are drafts; `feat/c-ownership-refinements` (15 commits) and its
rework `local/review-fixes-pre-rebase` are unmerged and off-plan-subject, so
none of the K-items collide with them.

## Reproducer matrix

Behaviour of every probe in `docs/probes/`, at `kernel-leak-shapes` 34b4b7b,
verified 2026-12-22 with clang 21.1.8 / opt 22.1.8 through the exact xtcp2
pipeline (`clang -O0 -Xclang -disable-O0-optnone -gline-tables-only` →
`opt inferattrs,function(sroa,mem2reg),cgscc(function-attrs)` →
`ownership.py` annotate → `borrir check --escape-on-call
--assume-external-reads`).

| Probe (function)                             | Item    | Behaviour at 34b4b7b          | Target                             |
| -------------------------------------------- | ------- | ----------------------------- | ---------------------------------- |
| `shapes.c` `uaf_via_container_of`            | control | E0002 ×2 (correct)            | unchanged — must stay found        |
| `shapes.c` `reload_null_test`                | K2a     | **E0007 (false)**             | clean since `kernel-slot-handoff`  |
| `slot.c` `f`                                 | K2b     | **E0007 (false)**             | clean since `kernel-frees-through` |
| `guard.c` `register_thing`                   | K3      | **E0007 (false)**             | clean since `kernel-field-flag`    |
| `iserr.c` `f`                                | K1      | **E0007 (false)** at 34b4b7b  | clean since `kernel-err-bands`     |
| `w0001.c` `err_ptr`/`untag`/`ptv`/`tag`      | K4      | W0001 ×4                      | note-severity W0001                |
| `w0001.c` `ret_const_err`                    | control | silent (constant `inttoptr`)  | unchanged                          |
| `retphi.c` `f`, `g`                          | control | clean (per-edge return views) | unchanged                          |
| `retphi.c` `g` early `return 0` + phi return | control | clean                         | unchanged                          |

Re-verify the whole matrix after each item lands; the controls are the
regression half of the suite. To re-run:

```console
$ cd docs/probes
$ cp ~/Downloads/xtcp2/nix/borrir/driver/ownership.py .   # once
$ for F in shapes slot guard iserr w0001 retphi; do
    clang -S -emit-llvm -O0 -Xclang -disable-O0-optnone -gline-tables-only -w $F.c -o $F.o0.ll
    opt -passes='inferattrs,function(sroa,mem2reg),cgscc(function-attrs)' -S $F.o0.ll -o $F.ssa.ll
    python3 -c "import ownership; rules=ownership.load_rules('rules.json'); open('$F.ll','w').write(ownership.annotate(open('$F.ssa.ll').read(),rules))"
    borrir check --escape-on-call --assume-external-reads $F.ll
  done
```

## Scan baselines (to re-measure per item)

From PR 3's body, post-PR-3 numbers; each K-item's definition of done includes
a before/after run of the affected scan, run with the adjudicated postfilter at
xtcp2 `92ee5a2da` recovered if the branch has moved on.

| Scan                             | Files | E0007 | W0001 | Queue |
| -------------------------------- | ----- | ----- | ----- | ----- |
| net/ipv4, net/ipv6 (borrir-inet) | 227   | 147   | 599   | 13    |
| NFS                              | 170   | 241   | 1041  | 11    |
| netlink surface                  | 155   | 131\* | 550   | 9     |

(\*) re-measured on this branch's `roots.nix`: 169 E0007 / 833 W0001 at
`kernel-leak-shapes` 34b4b7b before K1, 127 E0007 after (see the log).
Re-measured again for K2a (2026-12-23): 129 E0007 both before and after —
byte-identical reports. The 2 extra rows against the recorded 127 are the
xtcp2 working tree's untracked `rules/kernel.json` gaining `vmalloc`/
`kmalloc_array` coverage since the K1 run, not a checker change: both rows
appear in the K1-tip build too.

Queue rows to watch: `rt6_insert_exception()` and `udp_tunnel_nic_register()`
(the PR 3 not-covered shapes), the `rsi_free()`/`free_svc_cred()` family (K2b),
and the "only reachable with the value an ERR_PTR" rows (K1).
`rt6_insert_exception()` is clear since `kernel-slot-handoff` (2026-12-23);
its two E0007s were the bucket allocation, not the exception.
`udp_tunnel_nic_register()` is clear since `kernel-field-flag` (2026-12-24),
but only on the whole `net/` + `drivers/net/` surface — the canonical roots
regex does not reach `net/ipv4/udp_tunnel_nic.c` (`net/ipv4` is built for the
ipmr pair). Its callee's own two E0007s (`udp_tunnel_nic_alloc`, the
`err_free_prev_entries` loop) are a different shape and stay.

The NFS surface is measurable again: the compile DB
(`/nix/store/lyw6zll...-xtcp2-linux-borrir-compile-db-nfs`, 170 files) and the
rules (`92ee5a2da:nix/borrir/driver/rules/nfs.json`, 26 rows) both recover from
the pre-postfilter branch; the tree's `sockptr.h` needs clang 22.1.8 (the
`__builtin_infer_alloc_token` builtin), so that clang leads the PATH. At the
K2b branch: 1740 findings, 211 E0007, 1041 W0001 — byte-identical before and
after K2b.

## Work log

### 2026-12-26 — K5's ninth PR: the region hand-off (a stack-struct publish)

The deferred triage slice from #19: `br_switchdev_mdb_notify`
(net/bridge/br_switchdev.c:692, six E0007 rows). The function stores
`complete_info = kmalloc_obj(...)` into the stack struct field
`mdb.obj.complete_priv` (checker.rs:2890's escape-on-call branch looked up
the argument in `slot_contents`, but that table only carries plain
`alloca ptr` slots — K2a — so the stored pointer never escaped; the
argument was `&mdb.obj`, an ancestor gep of the struct, and `kfree` runs
only on `switchdev_port_obj_add`'s failure path (br_switchdev.c:711).

The stack-struct fields already have place keys (`field_slot_key`, #10),
and `field_contents` names the one pointer each such field holds. A
callee that may keep a region may keep, free, or replace what any slot
within it holds, so those pointers go with it the way the slot's own
address does: `build` now records, per call position, the one pointer
each covered field slot carries (`region_handoff`, position-indexed like
`frees_through`), and the capture branch of the Transfer escapes each
with `contents=true`. The ancestor test is the field-slot key's
comma-boundary prefix (`region_covers`: `&mdb.obj` — `…#0,1` — covers
`mdb.obj.complete_priv` — `…#0,1,0`); the exact form passes the field's
own address and is covered by equality — passing a struct-field slot's
address directly did not hand off before either.

Measured against #19 (48df3d9) over the four scans: E0007 25→19 (nl3),
31→25 (nlb), 83→83 (nfs3), 50→50 (ipr3); findings 3138→3132, 4291→4267,
1642→1642, 4057→4057. The only rows gone are the six
`br_switchdev_mdb_notify` rows, every other code byte-identical, zero
new rows; the six adjudicated at source — the add call publishes
`mdb.obj.complete_priv` on success and only the failure path frees.

What I may have wrong: the map is position-insensitive like
`slot_contents` — the hand-off fires at a call that runs before the store
whose pointer it carries, so the ordering this corpus shows (store, then
publish) is what makes it true in practice; and `region_covers` speaks
only for the _stack_ fields' places (a heap object's region hand-off is
the pre-existing `contents=true` cascade through `escape`). The
`may_capture` gate keeps the rule off `nocapture`/`readonly` arguments.

Gates: `cargo test --workspace` 73 green (was 72, `region_handoff`),
`nix fmt`, `nix flake check`, xtcp2 selftests 22/0 + 12/0 against this
tree.

### 2026-12-26 — the inline-chain statement key: one statement's arms, two distinct locations

The K5 per-row triage reached `flow_limit_cpu_sysctl` (net/core/sysctl_net_core.c:276,
six E0007 rows). The kzalloc there expands into **six** calls — the
alloc-profiling `if` times the size split — and #15's same-statement rule
compares raw `!dbg` ids, which never group them: the arms' locations differ per
inline line (`_kmalloc_node_noprof`'s large/cache/plain arms at their own
lines), and LLVM emits the outermost `DILocation` **twice**, a `distinct` copy
per profiling arm with identical content — same statement, different ids. The
merge phi's null test was therefore refused, and the loop carried the merge
as live at the return (`other=true` under `BORRIR_DEBUG_NT=1`).

The fix keys sameness on the statement the inline chain ends at. The parser
now keeps the module's `!DILocation` entries (`Module.di_locs`), and
`resolve_stmt` walks each arm's `inlinedAt` chain to the outermost frame's
`(line, column, scope)`; `same_statement` groups arms by key, falling back
to the raw-id rule when the chain does not resolve (no metadata table — the
pre-resolution behavior). The guard, the refinement, and the either-or kill
all read the widened map, so the failed-allocation arm now proves the arms'
roots never happened.

The widening surfaced a **pre-existing** false positive, verified on the
stashed tree before any of this PR's code: a child stored into a container
whose defining block re-executes is claimed on the container's
failed-allocation arm because `held_roots` counts a NULL parent as never
having been there — but the parent's register is NULL _this iteration_ while
the child sits in the earlier iteration's object, which that path handed off
(`unix_domain_find`'s kstrdup under the auth-domain loop; `auth_domain_lookup`
never returns NULL after a successful insert, so the abstract path is
unreachable). The guard: when every parent is NULL at the view and a parent's
defining block is on a CFG cycle, the join cannot say the child lost its
holder, so no leak is claimed from the NULL alone. Distilled probe
(`%c` under `@take`): claimed pre-change, clean after, and the
never-stored control keeps its row.

Fixtures: `tests/ir/inline-arms.ll` (`@inline_arms_loop` — the two `distinct`
copies of one statement — clean; `@inline_arms_leak` — an exit from the body
before the publish — keeps all four rows; `@inline_two_statements` — the
second group chained to a different line — keeps its rows) and
`tests/ir/stale-parent-child.ll` (`@stale_parent_child` clean,
`@stale_parent_live_child` keeps its row).

Measured vs #18 (`/tmp/*-k7-m8` → `/tmp/*-k7-m9`, scan script
`/tmp/m9-scans.sh`): E0007 nl3 37→25, nlb 49→31, nfs3 107→83, ipr3 50→50;
every other code byte-identical; zero new rows. The first nfs3 run showed one
new row — `unix_domain_find`'s `%293`, the stale-parent shape above — and the
guard removed it, taking nfs3 to −24. All 54 cleared rows adjudicated against
source — every path discharges the root its own way:
`flow_limit_cpu_sysctl` (`rcu_assign_pointer(sd->flow_limit, cur)` or the
NULL arm), `br_multicast_list_adjacent` (`list_add` to the caller's list or
the NULL arm), `sf_setstate` (`rcu_assign_pointer(pmc->tomb, dpsf)` or
`continue`), `test_fs_location_for_trunking` (the `xprt_args` slot hand-off
plus `kfree`, or the NULL arm — the either-or walk's third arm now decides),
`gss_stringify_acceptor` (returned, `kfree` on the retry and ctx-gone paths,
or the NULL arm), `rpcrdma_mrs_create` (`rpcrdma_mr_push` into the caller's
buffer, `kfree`, or the NULL arm), `unix_domain_find` (`auth_domain_lookup`
hand-off, the release, or the NULL arm).

What I may have wrong: the statement key assumes one allocation statement per
`(line, column, scope)` — a macro expansion whose arms collapse to the
invocation site could share a key and over-refine; the corpora compile with
one statement per line, verified for every cleared row, but a new corpus
should re-check. The stale-parent guard speaks only for all-NULL parents (a
stale child whose parent reads Freed or MaybeFreed still claims) and anchors
on the parent's re-execution, not the store's; a child defined outside the
cycle and stored inside it is guarded via the parent anchor, which is the
sound direction (the register's per-iteration state is exactly what makes the
NULL untrustworthy) but is not the tightest possible condition.

Gates: `cargo test --workspace` 72 green (was 70), `nix fmt`, `nix flake
check`, xtcp2 selftests 22/0 + 12/0 against this tree, probe matrix unchanged
outside the adjudicated files.

### 2026-12-26 — the deferred either-or PR: discharged on every path

Mechanism 2, the family K5 kept deferring: `join(Escaped, Freed) →
MaybeFreed` reported as a leak at return. The witnesses all survived
the #15 re-measure on nl3/nlb — `bpf_xdp_link_attach` (dev.c:11128,
prime-fail `kfree` vs `dev_xdp_attach_link` publish),
`netdev_core_stats_alloc` (dev.c:12281, cmpxchg-loser `free_percpu` vs
winner's publish), `mptcp_mib_alloc` (mib.c:116, the same cmpxchg) —
and the join is correct as a lattice rule (a freed path and an escaped
path both keep the maybe-use guards). The wash is at the return: every
path discharged the root its own way, and the merge cannot say so.

The refinement extends the #14 crossed-publish walk, which already
answers "does every path pass an escape block" for a `Live` root. For
a `MaybeFreed` root, `discharged_on_every_path` asks whether every
path from the allocation to this return passes a block where a hand-off
**or a frees rule** fired, or takes the side of a branch whose condition
a sound NULL test of the root decided — the `p == NULL` arm of
`if (p && cmpxchg(...))` proved the allocation never happened, so it
is a discharge too, not a leak path. The free sites are recorded beside
the escape sites (a `free_sites` cell the same sweep fills); the NULL
arm reads the existing `null_tests` map, so the same guards decide
which tests are discharges: the phi-merge form
(`%.0 = phi [%9,%22],[%30,%29]` null-tested) is the witnessed shape and
passes because #15's same-statement rule already treats the arms as one
allocation. A first cut that killed the NULL arm of _any_ prov carrier's
null test was unsound — a gep or a mixed phi (`phi [%p,%use],[null,%reset]`)
can be NULL while the root it carries is live — and measured the same
−26 before the tightening, so the sound version (the `null_tests`
map, not provenance) is what shipped.

Fixture `tests/ir/either-or-publish.ll`: `@either_or_publish` (the
witness shape, publish/free/null arms) and `@either_or_carrier_null`
(the phi-merged same-statement arms) are clean; `@either_or_leak`
(one arm discharges nowhere) keeps its row; `@either_or_edge_view`
pins that a `ret` a per-edge view covers never sees the merge — the
witness merges because `return READ_ONCE(dev->core_stats)` loads in
the return block. The `escape_table` case "freed on one path after a
hand-off on the other" now expects only its E0008: the shape is the
either-or, the use at the join is the defect, and the E0007 on top was
the merge artifact this PR discharges.

Measured vs #17 (`/tmp/*-k7-m7` → `/tmp/*-k7-m8`, scan script
`/tmp/m8-scans.sh`): E0007 nl3 63→37, nlb 81→49, nfs3 126→107, ipr3
54→50; every other code byte-identical; zero new rows. All 55 cleared
rows adjudicated against source — the family at scale: the named six
plus `br_add_bridge`/`teql_init` (register_netdevice vs free_netdev),
`parse_gate_list` (kfree vs list_add_tail), `qfq_change_class`
(destroy_class vs qfq_add_to_agg), `fl_change` (error kfrees vs
rhashtable insert), `__netlink_kernel_create` (rcu_assign_pointer vs
kfree), `netlink_alloc_large_skb` (__build_skb vs kvfree),
`pneigh_create` (rcu_assign_pointer vs kfree), `nbp_vlan_add`,
`sock_map_link_create` (the prime shape), `nlm_lookup_file` (the
classic hash-or-free race), `nfs4_callback_offload` (list_add_tail vs
kfree), `pnfs_layoutcommit_inode`/`pnfs_report_layoutstat` (error kfree
vs nfs4_proc hand-off), `nfsd_getxattr`/`nfsd_listxattr` (`*bufp = buf`
vs kfree), `rpc_sysfs_xprt_dstaddr_store` (saved_addr + call_rcu),
`__inet_bhash2_update_saddr` (the tb2 race), `inetdev_init`
(rcu_assign_pointer(dev->ip_ptr) vs out_kfree), `tcp_bpf_sendmsg`'s
tmp (sk_psock_queue_msg vs kfree), `svc_rdma_get_rw_ctxt` (cache-or-alloc),
and iproute2's `rtnl_talk` buf (`*answer = buf` vs free), `names.c` /
`bpf_legacy.c` hash entries, `nstat`'s table entries.

Honest boundary: `br_vlan_add`'s pcpu roots and two
`svc_rdma_get_rw_ctxt` rows stay — `-O0` reloads the field
(`if (!vlan->stats)` tests the load, not the phi), so no sound NULL arm
exists for them and the walk refuses to discharge. Gates: 70 tests
(+`either_or_publish`), `nix fmt`, `nix flake check`, probe matrix vs
the #17 worktree (`/tmp/pr17`) identical outside the four adjudicated
corpus files, xtcp2 selftests 22/0 + 12/0.

### 2026-12-26 — K5's eighth PR: the `proc_do*` field-stability fact

Mechanism 8's own residue: `proc_tcp_fastopen_key`'s 6 rows
(sysctl_net_ipv4.c:363). The sibling shapes cleared in #10 because a
fill callee's argument escaped the roots before `proc_dostring(&tbl)`;
this function has no fill callee, so the only always-taken hand-off was
the `kfree(tbl.data)` reload — which the whole-struct call blocked (a
callee that sees `&tbl` may rewrite the field). The fix is the fact the
note named: **the `proc_do*` handlers take the table `const struct
ctl_table *`** (kernel/sysctl.c:179 `proc_dostring` — it reads and
writes through `tbl.data`'s pointee but never stores to the field), so
the rule grants the table parameter the real LLVM `readonly`
attribute (`ownership.py`'s new `"readonly": [N]` rule key) and the
calls-over-the-address collections skip an argument the callee
receives read-only — a store into `tbl.data` survives `proc_dostring(&tbl)`
and the reload names it.

Scoping: the skip fires only for callees **whose body this module does
not carry** (`!has_body` — a rules fact about an external callee). An
in-module callee is left out on purpose: LLVM's function-attrs infers
`readnone` on internal helpers (list.h's `list_is_head`), and honoring
it unblocked the `ctx.names` loads in the list-walk shapes — measured
+11/+12 rows on nfs3 (`nfsd4_list_rec_dir`: E0002/E0008 built on the
initializer's self-pointer reaching the walk phis). The scoping keeps
this PR to one shape.

Fixtures (`tests/ir/field-stable-call.ll`): the struct field and the
plain slot each gain a read-only callee between the store and the
reload (clean) beside the plain-callee controls (E0007, the existing
`field_slot_struct_call_between`/`call_before_load_still_blocks`
pins). 69 tests, `nix fmt`, `nix flake check`, the probe matrix
(identical to #16), and both xtcp2 selftests (22/0, 12/0) green.

Measured (vs #16's state): netlink broad **87 → 81** (the 6 rows),
netlink canonical / NFS / iproute2 **byte-identical** — zero new rows.

What I may have wrong:

- The rule's member list is hand-checked against kernel/sysctl.c's
  `proc_do*` family (all take `const struct ctl_table *` as parameter
  0); a future member that writes the table would be mis-trusted by
  the regex.
- The skip trusts the declare's `readonly` wherever it appears for an
  external callee — including one some other tooling might add — but
  no corpus declare carries it today outside the rules rewrites
  (clang does not emit `readonly` on external declares).
- The **enclosing-object reach is still unmodeled** (a known boundary,
  see the findings record): `iterate_dir(&ctx.ctx)` — a call over a
  sub-object — can rewrite `ctx.names` through `container_of` but is
  recorded only for overlapping paths. It stayed masked in the corpus
  because the list walk's own `list_is_head(&ctx.names)` guard overlaps
  the field and blocks. I measured closing it (blocking all fields of
  the struct alloca): it clears nfs3's 6 pre-existing `nfsd4_list_rec_dir`
  E0008 rows but costs 7 new E0007 rows (the `nfs4_call_sync(...,
&res.seq_res, ...)` family — the callee sees a sibling sub-object and
  does not actually write the pointer field), net +1 on nfs3. Deferred
  as its own item; fixtures drafted in `/tmp/m7w/subobject-fixtures.ll`.

### 2026-12-26 — K5's seventh PR: the tagged-pointer publish

Mechanism 6, the integer-typed container field. The witness was
`net/sched/em_text.c` `em_text_change` (6 rows — one `kmalloc`
statement's profiling × size-class inline arms) plus
`em_canid.c` `em_canid_change` (2): the publish is
`m->data = (unsigned long) tm` — the pointer rides the match's integer
`data` field, freed later through the `inttoptr` in the destroy path.
The store's value is a `ptrtoint` result, and the Store case of the
transfer only judged pointer-typed values, so the hand-off was invisible
and the allocation stayed Live at the `return 0`.

The fix is the provenance half the note asked for: **a `ptrtoint` of a
root-carrying pointer keeps its provenance** — the integer image still
names its allocation — and the Store case accepts a value that carries
provenance, so the image stored into memory that outlives the frame is
a hand-off exactly like a pointer store, with the same destination
analysis (escape into foreign memory, containment into an owned heap
object). Arithmetic on the image — tag bits ORed in — is not derived;
provenance dies there and the row stays.

Fixtures (`tests/ir/tagged-field.ll`): the tagged publish is clean, the
direct pointer store stays the control, the image stored into a local
frame slot keeps its row (the frame dies), the masked image keeps its
row, and the image stored into an owned heap object is containment
(the holder's leak claims, the contained root does not). 67 tests,
`nix fmt`, `nix flake check`, the probe matrix (identical to #14/#15),
and both xtcp2 selftests (22/0, 12/0) green.

Measured (vs #15's state):

| scan | #15 | now | delta |
| ---- | --- | --- | ----- |
| nl3  | 71  | 63  | −8    |
| nlb  | 95  | 87  | −8    |
| nfs3 | 126 | 126 | 0     |
| ipr3 | 54  | 54  | 0     |

Both cleared functions adjudicated: `em_text_change` (em_text.c:88,
`m->data = (unsigned long) tm`, `em_text_destroy` kfrees the
`inttoptr` reload) and `em_canid_change` (em_canid.c:182, same idiom,
`em_canid_destroy` kfrees it). Zero new rows on all four; every
non-E0007 code is byte-identical — the destroy side's six `W0001`s on
`em_text` stay as the reminder that the reader side is unchecked.

What I may have wrong:

- The hand-off is claimed for any outliving destination, not just
  fields the reader reloads as a pointer: a `ptrtoint` image stored
  into a caller's integer is treated as a publish even if the reader
  only ever reads it as a number. That is the same may-answer
  `--escape-on-call` gives a call argument.
- The masked form (`| 1`) keeps its row: the kernel's real tag bits
  would need the reader's mask seen through, which is the K6-adjacent
  other half the note deferred.
- The `inttoptr` reload side (`EM_TEXT_PRIV(m)`) still reports `W0001`
  and the destroy path's free is not modeled — this PR only makes the
  publish side honest.

### 2026-12-26 — K5's sixth PR: the loop-carried same-statement arms

Mechanism 3, the loop-carried maybe-alloc. The witness was
`net/core/dev.c` `__netif_set_xps_queue` (2 rows): the kernel's alloc
profiling (`CONFIG_MEM_ALLOC_PROFILING`) expands one `kzalloc` statement
into two calls — the tagged one behind `mem_alloc_profiling_enabled()`,
the plain one on the other arm — that share the statement's `!dbg`
location and merge into one `phi`. The map loop carries that `phi`
around its backedge, which makes each arm's block CFG-reachable from the
other, so `null_tested_roots`' "another value after the allocation"
guard refused the exit test of the loop-carried `phi` (and the merge's
own null test at the `-ENOMEM` return), and one allocation statement
kept two leak rows.

The fix is the plan's own shape: **same-statement arms count as one
allocation for the reachability guard.** The parser now keeps an
instruction's `!dbg !N` reference (`Instruction::dbg_loc`, equality of
the id is equality of the `(scope, line)` pair — the metadata table
itself is not parsed), and the guard does not count a leaf from an arm
that shares the root's location: the arms cannot both be live, and on
every path that runs one the `phi` under test was already non-NULL, so
the other arm never re-runs.

Fixtures (`tests/ir/same-statement-arms.ll`, `llvm-as`-valid with the
metadata table): the one-statement loop is clean, the same loop with
the two calls at different locations keeps both rows, and the
one-statement loop without the publish keeps its rows. 66 tests,
`nix fmt`, `nix flake check`, the `/tmp/k5-probe/` matrix (identical to
#14), and both xtcp2 selftests (22/0, 12/0) green.

Measured (vs #14's state, the four scans' base dirs):

| scan | #14 | now | delta |
| ---- | --- | --- | ----- |
| nl3  | 79  | 71  | −8    |
| nlb  | 103 | 95  | −8    |
| nfs3 | 136 | 126 | −10   |
| ipr3 | 54  | 54  | 0     |

Every cleared pair is one statement's arms sharing a `!dbg` location,
and each was adjudicated at the source: `__netif_set_xps_queue`
(dev.c:2986, the witness), `genl_allocate_reserve_groups`
(genetlink.c:424), `tcf_gate_copy_entries` (act_gate.c:250),
`parse_sched_list` (sch_taprio.c:1220), `nlm_alloc_call`
(clntproc.c:211), `ext_tree_insert` (extent_tree.c:302),
`__nfs4_copy_file_range` (nfs4file.c:169),
`pnfs_layout_collect_deviceid_refs_byserver` (pnfs.c:3082), and
`xprt_alloc` (xprt.c:1927) — on every path each allocation is either
handed off (`list_add` into a container, a publish, a return) or the
exit owns nothing (the allocation failed). Zero new rows on all four
scans; every non-E0007 code is byte-identical.

What I may have wrong:

- The grouping is a source-level claim the CFG cannot verify: a path
  that re-enters the allocation region around the loop backedge after
  one arm succeeded is CFG-feasible (the loop-carried `phi`'s own null
  test gates it, and pure reachability cannot read the value), so the
  refinement treats it as the statement never re-running. A source
  line that hand-writes two distinct allocations merged into one
  null-tested `phi` would be over-refined the same way — no such line
  in the scanned corpora, and the different-location control pins that
  two statements keep their rows.
- `dbg_loc` equality is `(scope, line)` at `-gline-tables-only`
  granularity: two statements written on one physical line share a
  location and would be grouped. The corpora compile with one
  statement per line.
- `defining_dbg_loc` scans the function for each root the guard asks
  about, so `null_tested_roots` is quadratic in the worst case. The
  four scans' wall time did not move measurably.

### 2026-12-24 — K5's fifth PR: the crossed publish

Mechanism 5's note blamed the `DEBUG_LIST` add-valid guard
(`__list_add_valid_or_report`), and that diagnosis is now corrected: the
guard is real (the WARN-and-skip `include/linux/list.h:69` shape), but it
is not what held the witness rows. The `returns: "true"` rules fact is
implemented end-to-end and folds correctly — `BORRIR_DEBUG_FOLD` showed
`%312 = Some(true)`, the false edge never joins — yet
`tcf_chain0_head_change_cb_add` kept all 6 rows without the guard.
Bisecting shapes (the plain phi publish, phi-of-phis, multi-block arms,
two-level phis — all clean) isolated the real mechanism, the **crossed
publish** (`net/sched/cls_api.c:928-971`):

```c
mutex_lock(&block->lock);
if (chain0) tcf_chain_hold(chain0);
else        list_add(&item->list, &block->chain0.filter_chain_list);
mutex_unlock(&block->lock);
if (chain0) { ... list_add(&item->list, &chain0->filter_chain_list); ... }
```

Both arms publish, but they publish around the join: the first arm's
hand-off and the second arm's not-yet state merge at the `if (chain0)`
join (`join(Escaped, Live) = Live` — correct per-may semantics), so the
first hand-off is washed out of the merged state; the second arm's
hand-off covers only its own arm; the return join then sees (Live,
Escaped) → Live → E0007. Every concrete path publishes. `/tmp/m5-shape10.ll`
(a 6-block repro) fires; with the second publish dropped it is a real
leak and still fires.

The fix is an E0007 refinement, not a lattice change — `join(Escaped,
Live) = Live` is the honest per-may answer, and making the hand-off
sticky would hide real leaks. `escaped_on_every_path` asks the path
question the merged state cannot: _does every path from the allocation to
this return edge pass a block where `escape` actually handed the root
off?_ Three pieces make it sound:

- **The sites are the checker's own decisions** — `escape` records its
  block when it fires (`escape_sites`); the fixpoint gets a throwaway
  cell, and `check` first sweeps the converged states so the set is
  complete before any return is judged. A publish the checker refused —
  the quiet gate (#12), a hand-off through a NULL phi — is not a site,
  so #12's pinned rows stay.
- **The claim is per return edge, not per return block** — `return_views`
  already splits a `ret`'s state per incoming edge; the walk ends at the
  Live view's own edge (`via`), so a return's ENOMEM edge (where the
  null test zeroed the roots and no leak is claimed) cannot supply the
  leak path.
- **The walk takes only hops a concrete execution could** — a `br` whose
  condition is a `PtrNullCmp` decides the tested pointer's NULL-ness, so
  the spurious CFG path (the `chain0 != NULL` arm of the first test, the
  `chain0 == NULL` arm of the second) is refused: both tests read the
  same SSA register `%297`, and one value cannot be NULL and non-NULL.
  Correlation is exact-register null tests only (no copies, no integer
  tests — documented limitation); the walk is budgeted (8192 states)
  and past the budget reports _reachable_, so a row fires rather than
  being suppressed on a guess.

Fixtures: `tests/ir/crossed-publish.ll` (the re-tested-pointer publish
clean; the second-publish-dropped and two-different-pointers controls
keep their rows) and `tests/ir/true-guard.ll` (the `borrir.true` fold
clean; the same shape without the attribute keeps its row). 65 tests,
`nix fmt`, `nix flake check` green; probes unchanged; both xtcp2
selftests pass with the local borrir overridden in (kernel 22/0 — the
`returns: "true"` rows are pinned there too — iproute2 12/0 — the
iproute2 selftest must run as its nix derivation,
`nix build .#borrir-selftest-iproute2 --override-input borrir
path:…`; a hand-run clang-21 compile of `cases.c` misses
`printed_leak`'s row for environment reasons, not checker ones).

Measured (all four scans, new binary + the 13-row rules with the
`returns: "true"` fact; base = #9 `556de63`):

| scan | #13 state | now | delta                                             |
| ---- | --------- | --- | ------------------------------------------------- |
| nl3  | 85        | 79  | −6: exactly the witness's 6 rows                  |
| nlb  | 109       | 103 | −6: the same 6 rows (`net/` is nl3's subset here) |
| nfs3 | 137       | 136 | −1: `bl_open_path` — see below                    |
| ipr3 | 54        | 54  | 0                                                 |

0 new rows on all four. `bl_open_path`'s row (`fs/nfs/blocklayout/dev.c:387`)
cleared as a true positive of the refinement: `devname` is passed to
`bdev_file_open_by_path` on both `tsk_is_kthread` arms (each arm's call is
a site), and the `__free(kfree)` cleanup frees it at scope exit anyway —
`include/linux/cleanup.h`. The remaining list-family rows (the note's
`br_switchdev_mdb_notify`, `br_multicast_list_adjacent`,
`cache_do_upcall`, …) are not this mechanism — triage per row in a
follow-up.

## "What I may have wrong"

- The walk counts paths through recorded escape blocks at block
  granularity: a block where `escape` fired for the _merged_ state is
  counted for every path through it, including a path whose own state at
  that point was Null. Such a path claims no leak either way, so the
  unsound direction needs a path where the root is Live, the checker
  fired, and the hand-off still didn't discharge it — I cannot construct
  one, but the granularity is coarser than the state logic.
- Recording happens per converged sweep; the fixpoint deliberately
  records nothing (its states are intermediate). If a hand-off fires only
  under a pre-convergence state, it would not be recorded — that costs a
  suppression (a row fires), never a false clear.
- Correlation covers `PtrNullCmp` conditions on the same SSA register
  only. `icmp eq ptr`-style or copy-chained re-tests fold nothing, and
  the crossed rows behind those keep firing — the nfs3 family table in
  the findings note has candidates for exactly that.
- The `returns: "true"` rules fact has no measured rows of its own in
  this PR: with the crossed-publish fix in place the witness clears
  _without_ the rule (the skip edge's state, not its existence, is what
  the join washes), so the fact is pinned by fixtures (`true-guard.ll`)
  and the folded-IR probe only. If a later triage finds it inert on the
  corpus, dropping the rules row is a rules-file change, not a checker
  change.

### 2026-12-24 — K5's fourth PR on `kernel-container-teardown`

Mechanism 7 (container teardown: the err-path free of a parent or of a
loaded field must release what this function put in the parent). The
witnesses: `tcf_idr_create` (6 rows: the action's `tcf_t`, freelist and
stats children are heap phis of the `kzalloc_obj` arms — the machinery
never gave them field identity), `net_devmem_bind_dmabuf` (6 rows:
freelist and `tx_vec` freed through the field loads the same registers
store into), and `alloc_netdev_mqs` (2 rows: the percpu `dev->pcpu_refcnt`
child, freed through a `ptr addrspace(256)` field load).

The fixes, each trace-verified on the witness files: `parse_load` and
`parse_ptr_null_cmp` take the `ptr addrspace(N)` qualifier (percpu field
loads and their NULL guards — the plain-load recurrence on an addrspace
operand stopped the earlier round at the devmem boundary); a `phi` all
of whose arms this one statement allocated is a _heap phi_ with field
identity — the field map, the store gate and `may_write` all accept it
(`one_statement_phis()`, same `!dbg` no longer required); the join keeps
a field entry while the defining register dominates the load (the `%.0455`
brand and its freelist survive the direct/aborted branches, `entry_values()`);
and frees are scoped, never wiped: a frees-rule callee with a foreign
argument may name any _captured_ object, whose fields are only maybe gone
(clobber, like a clobbering call), and a store through a foreign pointer
clobbers the fields of the captured object it may name — the object whose
address never left cannot be written that way at all. Two rewrite-adjacent
pieces: `may_overlap` is root-first (a nested member store no longer
clobbers the sibling field `[[0,15]]` of the same struct), and the E0007
lattice gets a fresh-test shape from the field slots: the C guard after
`parent->field = alloc()` reads the field back (the pre-pass
`field_key`/`followed_slots` copies make the load name the stored heap
phi), so the take the `kfree(parent)` path leaves the child `Null` —
the allocation failed there, nothing leaked (nfs_alloc_server's io_stats,
svc_export_alloc's ex_stats, rpcrdma_regbuf_alloc_node's rg_data).

- **Measured** against the `556de63` baseline worktree and #12's
  `/tmp/{nl3,nlb,nfs3,ipr3}-k7-new`: the code alone **113 → 97** netlink
  canonical, **138 → 121** net broad, **198 → 137** NFS, **54 → 54**
  iproute2 — **zero new rows on all four scans**. Removed: `mptcp_mib_alloc`,
  `netdev_core_stats_alloc`, `metadata_dst_alloc_percpu`, `qdisc_alloc`
  (%403/%424), `net_devmem_bind_dmabuf` ×6, `vxlan_vni_alloc`, and (net
  broad only) `udp_pernet_table_alloc`.
- The **NFS −61** is the same field-identity family at scale, not a second
  mechanism — spot-verified three of the removed functions against the
  kernel source (the `kfree(parent)` on a path where the guard just
  proved the child allocation failed); also covered:
  the join keeping a stored field while its defining register dominates.
- **Rules fact** (xtcp2 side): `free_percpu` frees parameter 0. Without it
  the code-only build's escape-on-call approximation — not this PR's
  modeling — had cleared two rows by accident; with it the frees take the
  guided semantics, giving the final state (code + rule): **nl3 85, nlb
  109, NFS 137 identical rows, iproute2 54** — all-time net-link 115 → 85
  and net 140 → 109, **zero new rows against the #11 tip baseline on all
  four**. The rule turns the failed-swap class (netdev_core_stats_alloc
  2, mptcp_mib_alloc 2 — the `if (p && cmpxchg(&f, NULL, p)) free_percpu(p)`
  shape) back into visible rows: the deferred mechanism-2
  (either-or correlated phis) had hidden them by that same escape accident,
  not by a rule; both rows are base-present, documented, deferred. The
  kernel harness commit carries the free-side fact and its fixture
  (20 rows: the 18 plus `percpu_freed` clean / `percpu_leak` E0007);
  `nfs.json` carries the same row (measured row-identical on the NFS
  corpus — the two in-scope callers sit on paths the E0007 rows never
  covered).
- Fixtures: `heap_field_reload_table` gains the four shapes: a nested
  member store must not clobber the sibling field (clean), an
  addrspace-qualified NULL guard reloads the stored phi (clean), a
  storing-def path keeps the field through the join (clean), and two
  paths storing different registers name nothing after the join — the
  load follows neither, so the uncaptured object's children leak (2
  E0007, the join's honest boundary). The unknown-store row splits by
  capture: an uncaptured object's fields survive a store this function
  cannot name (clean), a captured object's are clobber-marked (clean). 64
  tests, `nix fmt`, `nix flake check`, regressions clean.
- Probes (`/tmp/k5-probe`, base worktree vs new binary): `childfield-as`
  1 → 0 and `cf-loadas` 1 → 0 (the two mechanism-7 shapes, freed through
  `libir_free` so no rule is involved); `rps.ll`/`rps.ssa.ll` 1 → 0 and
  `xtc.ssa` 2 E0007 → 1 (`postfree_publish`'s row — #12's shapes, the
  base predates it, no regression); `rps.o0` stays 1 (the slot-held-two-
  values boundary), `plain`/`childfield` 1 = 1, `cf-storeas` 0 = 0,
  `v8`/`v9` 2 = 2 (E0007+E0008), `uaf` 2 = 2 (E0002) — unchanged.

### 2026-12-24 — K5's third PR on `kernel-postfree-publish`

Mechanism 1 (the post-free publish, `rps.c`'s
`netdev_rx_queue_set_rps_mask`):

```c
map = kzalloc(...);
if (i) map->len = i; else { kfree(map); map = NULL; }
rcu_assign_pointer(queue->rps_map, map);
```

The freed path feeds the merge `phi` NULL, so the paths that put the root
in that `phi` still own it — but the publish's hand-off was refused twice:
`escape()` judged ownership by the root's own state, which joins the freed
path in (MaybeFreed), and `null_tested_roots` refused the null test because
its NULL leaf is fed by a block reachable after the allocation. Three
changes, each pinned: `escape()` now judges through `state_through(val,
root)` — the `phi`'s own entry decides; the hand-off speaks for the root
only while the root's own register goes quiet after it (a use of the root,
or of a copy, past the publish is a use of freed memory on the path that
freed it — those shapes keep their E0008+E0007 rows, found and pinned via a
probe before shipping); and `null_tested_roots` accepts a NULL leaf fed by
the block that frees the root — that edge is the freed path itself — plus a
first-tuple freshness fix (the tested `phi` is fresh at a test in its own
block when that block is not the allocating one; the intermediate-phi
refusals and the phi-in-the-allocating-block one are untouched).

- **Measured** against a `556de63` baseline worktree build
  (`/tmp/{nl3,nlb,nfs3,ipr3}-k7-{base,new}`): E0007 netlink canonical
  **115 → 113**, net broad **140 → 138** (`netdev_rx_queue_set_rps_mask`
  `%463`/`%937` — the two `kzalloc` arms of the profiler guard, read and
  verified at net-sysfs.c:997-1036); NFS and iproute2 **byte-identical**;
  **zero new rows on all four scans**. The `%.0244` publish goes through
  `ptrtoint`/`inttoptr` — the `#11` round-trip copy chain reaches it.
- The findings note's "igmp share unverified" is resolved: `sf_setstate`'s
  6 rows are **not** this mechanism (they stay).
- Fixtures: `tests/ir/postfree-publish.ll` — the publish clean, the
  stale-alias-after-publish shape (E0008+E0007, the quiet gate's boundary),
  the guarded-alias shape (the same two rows — liveness is path-insensitive
  there, and the rows stay) — + `postfree_publish`; verified to pin (the
  parent reports the publish as an E0007 the test does not expect). xtcp2's
  kernel fixture gains the same shapes as C (`postfree_publish` clean,
  `postfree_stale_alias` E0007+E0008): 18 rows, all PASS, pin verified
  against the parent binary. 64 tests, `nix fmt`, `nix flake check`,
  regressions clean, probes: only `rps.ssa` moved (1 → 0, the mechanism-1
  pin); `rps.o0` stays 1 (the slot-held-two-values boundary, documented in
  the K5 first-PR entry), everything else unchanged.

### 2026-12-24 — K5's second PR on `kernel-asm-elementtype-args`

Mechanism 4 (the atomics family) turned out to be a **parser bug**. The
kernel's `xchg()`/`cmpxchg()` lower to inline assembly on x86, not
`atomicrmw`, and their operand lists carry `elementtype(...)`, e.g.
`tcp_fastopen_reset_cipher`'s
`%342 = call ptr asm sideeffect "xchgq ${0:q}, $1", "=r,=*m,0,*m,~…"
(ptr elementtype(ptr) %316, ptr %.0204, ptr elementtype(ptr) %316)`.
`parse_asm_call` found the argument list by taking the last `(` outside
quotes — with `elementtype(…)`, that lands inside the last one, the real
list never parsed, and no operand reached the checker: `--escape-on-call`'s
Read-and-may-capture hand-off could not see the publish (verified: a
minimal xchg publish is clean under the flag once the args parse; the
pre-fix binary reports it). The fix takes the first `(` after the template
and constraint strings close — `tcp_fastopen_reset_cipher`'s 6 rows clear
with no new modeling at all.

- **The two rows that survive are not mechanism 4**, read at source and
  IR after the fix: `netdev_core_stats_alloc`'s 2 (`cmpxchg` under
  `if (p && cmpxchg(...)) free_percpu(p)`) — the escape now fires, but
  the NULL guard's skip edge joins the publish edge and the lattice's
  `(Escaped, Live) → Live` keeps the row: mechanism 2's either-or
  family, reclassified in the findings note. And the earlier claim that
  `proc_tcp_fastopen_key`'s 6 were "the atomics shape" was wrong —
  read in IR they are mechanism 8's residue: the only always-taken
  hand-off would be the `kfree` reload, which the whole-struct
  `proc_dostring(&tbl)` call blocks (it may rewrite the field), and the
  `snprintf(tbl.data+off)` escapes are maybe-path (the loop's iteration
  count is opaque) — the named-callee `proc_do*` fact the errata removed
  is what this one function would need. The note's mechanism-8 row and
  the #10 PR text are corrected alongside.
- **Measured** against a `kernel-stack-field-slots` `5176901` baseline
  worktree build (`/tmp/{nl3,nlb,nfs3,ipr3}-k6-{base,new}`): net broad
  E0007 **148 → 140** — `tcp_fastopen_reset_cipher` 6 plus the unplanned
  but same-shape `cipso_v4_req_setattr` 2 (`opt = kzalloc(…)` …
  `unrcu_pointer(xchg(&req_inet->ireq_opt, opt))`, old freed by
  `kfree_rcu`, failure label frees both — read and verified), NFS
  **199 → 198** — `nfs_netns_identifier_store`'s `kmemdup_nul` published
  by `xchg(&c->identifier, p)` with the old identifier freed — read and
  verified; netlink canonical and iproute2 byte-identical. **Zero new
  rows on all four scans** — the other effects an asm arg could carry
  (aliasing is readonly, no mutation, no frees) do not fire.
- Fixtures: `tests/ir/asm-elementtype.ll` (the unconditional xchg
  publish clean under the flag; the cmpxchg-under-NULL-guard maybe row
  staying; the plain-args control) + `asm_elementtype` — verified to pin
  (fails on the parent). xtcp2's kernel fixture gains the same two
  shapes as C (`asm_xchg_publish` clean, `asm_cmpxchg_maybe` E0007 —
  clang 22 emits the kernel's exact "=r,=*m,0,*m" / "={ax},=*m,r,0,*m"
  shapes): 16 rows, all PASS. 63 tests, `nix fmt`, `nix flake check`,
  regressions clean, probes unchanged (xps 0, xps2 0, rps 1 — mechanism
  1 still pinned, sysctl 0, xchg 0, cmpxchg 0).
- A gap recorded for later: `memory_access_values` still does not seed an
  asm operand, so an `inttoptr` whose only memory use is an asm `*m`
  operand demotes to a note (no such row in today's corpora — W0001
  counts unchanged on all four scans).

### 2026-12-24 — K5's first PR implemented on `kernel-stack-field-slots`

The sysctl family (mechanism 8) as two commits: the position-aware
call guard (`d981107` — a call over a slot's address blocks a load
only when it can execute before it: same block only at an earlier
position, and cross-block only on a path that need not pass the
store's block, since the store overwrote whatever the callee wrote),
then the stack-struct-field slots (`89a2c4b`). A field is keyed on
`<alloca>#<idx>,<idx>,…` — constant `getelementptr` indices walked from
a non-`ptr` alloca through pointer bit casts — so every per-statement
re-materialized address of the field is one slot; a field with two
stored pointers, or a non-pointer store covering its bytes, is
ambiguous and not followed (the plain-slot rule); a call over the
whole struct marks every field of that struct. `slot_load_names_last_store`
is generic over the key, so field slots and plain slots share every
guard.

- **Two boundaries the first cut got wrong, both found by the xtcp2
  `cases.c` row, both now fixture-pinned**
  (`tests/ir/field-slots.ll`, 9 functions, 4 expected rows): a field
  overlaps only within its own struct — the `store i32 0` that
  initializes a plain scalar `alloca` beside the struct (the kernel
  handlers' `pos` counter) made `tbl.data` opaque, because the
  whole-struct key's empty path prefix-matched every path of every
  struct; and a call over another struct's address marked this
  struct's fields the same way. Calls over struct addresses also
  collect after the stores now, so a call that runs before the first
  store — the entry `memset` — is still recorded (a one-pass
  collection keyed on store-seen fields dropped it).
- **Measured, honestly, against a `def8d2b` baseline worktree build**
  (same DBs, rules, PATH per scan; `/tmp/{nl3,nlb,nfs3,ipr3}-k5-{base,new}`):
  netlink canonical E0007 **129 → 115**, `net/`+`drivers/net/` **180 → 148**
  (sysctl_net_ipv4 18 + mptcp/ctrl 12 + `gred_change` 2 — the guard
  half: `prealloc`'s two kzalloc-arm stores, with `gred_change_vq(&prealloc)`
  unable to reach the `kfree` without passing them, so the reload
  names the last store; both real paths are leak-free, the callee
  takes the allocation or the error label frees it), NFS **211 → 199**
  (12 rows of the same stack-struct mechanism in the RPC arg structs —
  `nfs3_proc_link`'s `res.fattr = nfs_alloc_fattr()` …
  `nfs_free_fattr(res.fattr)` read and verified), iproute2 byte-identical
  (54 → 54). The `proc_tcp_fastopen_key` six stay (mechanism 4, atomics),
  and `sysctl_net_core`'s seven stay — `flow_limit_cpu_sysctl` is a
  loop-carried maybe-alloc (mechanism 3) and `rps_sock_flow_sysctl`
  publishes a tagged pointer (mechanism 9-adjacent), read at source:
  not mechanism 8.
- **Eight new rows in NFS, both sites root-caused to known deferred
  families**: `write_filehandle` E0003+E0006 — the guard makes the
  `dname` load name the parameter, so the real alias of `dname` and
  `path` (both read-only pointers into one buffer, handed to a
  tracepoint) is reported — the K6 two-args-one-buffer idiom,
  invisible while loads after calls named nothing;
  `nfsd4_list_rec_dir` E0008 ×6 — the field identity makes the stack
  `list_head ctx.names`'s loads name the init stores, so the
  `list_for_each_entry_safe` walk reports maybe-freed at the merge —
  the same `include/linux/list.h` family as the E0005 backlink.
  Both are recorded as leads in the findings note; neither is this
  PR's shape to fix.
- Fixtures: `field-slots.ll` (9 functions — rematerialized addresses,
  the entry memset, the sibling `i32` field, a whole-struct call
  before/after the load, two stored pointers, the other-alloca and
  other-struct boundaries, the whole-struct `i64` store) and
  `field_slots`; verified to pin — 8 rows on the parent, 4 on the
  branch. The C probe `/tmp/k5-probe/sysctl.c` stays a fused negative
  (0 both ways). xtcp2's kernel fixture gains two rows
  (`sysctl_table_handoff` clean — it needed the fill callee reading
  `tbl.data` before `proc_dostring`, mirroring the kernel, and it is
  what caught the two boundary bugs — and `sysctl_table_leak` E0007):
  14 rows, all PASS. 62 tests; `nix fmt`, `nix flake check` green;
  regressions and the probe matrix unchanged (xps 0, xps2 0, rps 1,
  sysctl 0).

### 2026-12-24 — K5 investigated on `kernel-stack-field-slots`

The plan's directive for K5 was "collect fresh reproducers first". Done,
and it reshaped the item: the E0005 families are a 11/11/16/5-row tail of
which seven rows are exactly the intrusive-list backlink in `include/linux/list.h`'s
inlined arms (the shape the plan wanted kernel reproducers for — now have
seven); the publish families that dominate the E0007 remainder are a
different and larger set. Full inventory in the fork-local findings record,
`findings/kernel-e0007-container-family.md` (the nine mechanisms, IR
anchors, reproducer bank, ordering); this entry records what the item now
is and the first PR's shape.

- **Reproducer bank** (`/tmp/k5-probe/`, freestanding, clang 22 through
  the exact pipeline): `rps.c` — malloc, in-loop `free(map); map = NULL;
break;`, then `dev->slot = map` at the ret — **reproduces** E0007
  maybe-freed (`escape()` only hands off Live/Contained roots; the
  post-free null is refused by `null_tested_roots`). `xps.c` (loop-carried
  maybe-alloc + plain publish) and `xps2.ll` (ptrtoint→inttoptr round
  trip + volatile store) are **clean** — they pin the join-flip and
  loop-backedge mechanisms separately.
- **Instrumentation** (baseline worktree `/tmp/borrir-k7-base`, never
  committed): `BORRIR_TRACE_ESCAPE=1` now prints the E0007 push state per
  root, per-block out states, and per-pred views at chosen ret blocks.
  Root causes so read: dev.c `__netif_set_xps_queue` (the kzalloc's two
  arms CFG-reachable through the loop backedge refuse the null test,
  join flips Escaped→Live), cls_api `tcf_chain0_head_change_cb_add`
  (the publish guarded by `__list_add_valid_or_report`'s opaque i1 —
  both arms publish, the skip edge keeps Live), and the sysctl family
  below.
- **The sysctl family** (the first PR, ≈43 net rows — sysctl_net_ipv4 24,
  mptcp/ctrl 12, sysctl_net_core 7 — the single largest E0007
  concentration): `tbl.data = kmalloc(); if (!tbl.data) return -ENOMEM;
…; proc_dostring(&tbl, …); kfree(tbl.data);` — six roots per function
  (the inline kmalloc arms, identical register numbering across all
  seven functions). Both views at the ret are Live: the `if (!tbl.data)`
  test can't register and `kfree(tbl.data)` frees nothing, because the
  slot machinery keys on `alloca ptr` registers only
  (`checker.rs:1013-1022`) — a gep of a struct alloca (`tbl.data`) is
  outside `clean_slots` entirely, so the store is never recorded in
  `slot_store_pos` and no load of the field names the stored phi.
- **Fix shape** (corrected same day — see the findings note's errata):
  stack-struct-field slots — track `(alloca, gep-path)` the way K3
  tracks heap fields, so per-statement gep re-materialization stops
  mattering — **plus a position-aware call guard**: `slot_load_names_last_store`
  today rejects any call over the address sharing the load's block or
  reachable to it, regardless of order, and in this shape every load
  and every call share block `%283`. The sound refinement: same-block
  calls block only at an earlier position (`ci < ii`). With those two
  pieces the null test registers (ENOMEM view → Null) and the fill
  callee's argument (`tcp_get_available_ulp(tbl.data)`, before
  `proc_dostring`) escapes the roots (freed view → Escaped) — every
  view clears with no named-callee rules fact. Upstreamable as pure
  machinery.
- **Order after that** (impact over effort): plain atomics
  (`cmpxchg`/`xchg`, ~8 rows), the post-free publish (`rps.c`, 2
  verified rows, zero soundness risk), then container-teardown,
  DEBUG_LIST guard, loop-backedge, tagged fields; the either-or
  correlated-phi family stays the deferred K-item it already was.

### 2026-12-24 — K4 implemented on `kernel-w0001-deref`

- W0001 stays a warning only where the synthesized pointer is used for a
  memory access in the function; everything else demotes to `Severity::Note`
  (the first user of the new variant). Same code, same span, so the harness's
  `by-check.txt` keys and the selftest's code comparison cannot move — only
  the review queue shrinks. The gate is `memory_access_values()`: seeded with
  every load/store pointer, every call argument the `CallSite` table says is
  freed or moved, and the aggregate-copy intrinsics (`memcpy`/`memmove` dest
  _and_ src, `memset` dest — C's `*a = *b` and `memset(a, ...)`, which a
  strict load/store reading would wrongly demote), then closed backwards
  through the value-preserving producers: `phi`, `select`, `getelementptr`,
  bit casts, the `ptrtoint`/`inttoptr` round trip, and — conservatively —
  every operand of an unmodelled instruction, so `inttoptr; add; inttoptr;
load` chains keep their warning. Over-approximation keeps warnings; that is
  the safe direction.
- `deny_warnings` escalates a real warning, never a note: a demoted row is
  informational and cannot fail a build.
- Measured, honestly, against a `kernel-field-flag` `b026d0c` baseline build
  (same DBs, rules, PATH per scan): the **non-W0001 rows are byte-identical on
  all four scans**. W0001 splits: `net/` + `drivers/net/` 972 → **310 warnings
  - 707 notes**; netlink canonical 833 → **286 + 589**; NFS 1041 → **459 +
    604**; iproute2 1 → **1 + 0** (its only W0001, `em_meta.c` `dump_value`,
    genuinely loads through the synthesized pointer). Spot-checks of the
    survivors agree with the gate: `dst_metric_raw` (`include/net/dst.h:170`,
    `return p[metric-1]`) and `in_x32_syscall` both load through theirs.
- One harness arithmetic to know when reading `by-check.txt`: the driver
  keys rows by file:line:col:severity:message, so the 45 net-broad positions
  that hold both a kept and a demoted `inttoptr` (the two-arm allocators'
  inline paths again) split one deduplicated warning row into a warning row
  plus a note row — 972 keys become 1017. Nothing new is reported: 0 base keys
  lost, 0 new warning keys, all 972 accounted for as kept or demoted.
- Fixtures: `tests/ir/w0001-deref.ll` (10 functions — the four never-deref'd
  shapes as notes, and the seven dereference ways: load, store, `free`,
  memcpy, phi, select, gep, integer chain) and `w0001_deref_gate`, which pins
  severities both ways and the `deny_warnings` behavior. The probe
  `docs/probes/w0001.c` gained the negative (`loaded_through`) and verifies
  through the documented pipeline: 4 notes + 1 warning. xtcp2's kernel fixture
  gained both rows (12 now, still all PASS; iproute2's 12 unchanged — its
  selftest is code-keyed, so the severity split is borrir's own suite's
  job). 60 tests; `nix fmt`, `nix flake check` green; the probe matrix's
  clang-21 note gained a wrinkle: `shapes.c` compiles under 21.1.8 but not
  22.1.8 (a prototype-scoped `struct obj` tag became a default error), so
  the README's version line is now load-bearing, not a record.

### 2026-12-24 — K3 implemented on `kernel-field-flag`

- A NULL test of a field of one object is a flag the way an integer parameter
  is: `Flag::FieldLoad { base, path }`, and the guarded-allocation join is
  unchanged — the allocation guarded by one test owns nothing on the edge that
  takes the other's other side. What is new is the interval check (`FieldFlag`):
  the field holds one value between the two loads only while nothing on a path
  between them can write it.
- **The plan's writer check needed one generalization.** It modeled the field's
  place as an `Address` — a root plus a path — but the real
  `udp_tunnel_nic_register()` loads its base: `info = dev->udp_tunnel_nic_info`,
  and every load of `info->shared` geps off a load result, which no `address()`
  walk resolves. The place is the base register plus the path, and the writer
  check follows the checker's alias discipline (the one `HeapFields` clobbers
  by): a register names one object; two loaded pointers name the same object
  only when they load the same slot; a store through one object never writes
  another's; a fresh `noalias` allocation is no object a register held before
  it (the `node->dev` store in the interval writes the node, not `info` — the
  load that defined the base dominates the allocation, so the object it read
  predates it). What the discipline does not model — a different slot made to
  hold the same pointer, a store through a call result — counts as a writer.
- The interval is all pairs: which pair of loads a join needs is not known when
  the truth table is built, so one writer between any two of the field's tested
  loads retires the flag for all of them. Two loads in one block are their own
  pair whose interval is the whole block — the short way from one load to the
  other and the long way through a loop are not told apart, which the first
  netlink scan made expensive to forget: 13 files crashed on a slice index
  (`starts at 8 but ends at 5`) before the pair order was handled, and the
  scans were re-run from scratch after the fix.
- **The flag is corpus-flag-dependent, honestly.** The
  `__SCT__WARN_trap(ptr)` call in the alloc-tag path takes a pointer computed
  by inline asm, unresolvable in the model — only `--assume-external-reads`
  reads it as a reader, which is what the plan's "an external call only breaks
  the interval when it receives a pointer that reaches the object" relies on.
  The probe's `utn_alloc(info, n)` likewise. Without the flags the interval is
  broken and the probe keeps its E0007 — pinned by the compiled fixture's
  flagless row.
- Measured, honestly: the canonical netlink surface is **byte-identical**
  (3200 findings, 129 E0007); so are iproute2 (48 E0007) and NFS (211 E0007).
  The whole `net/` + `drivers/net/` tree (370 files, the compile DB has
  `net/ipv4` whole) goes 4379 → 4377 findings, 182 → 180 E0007: **exactly the
  two `udp_tunnel_nic_register()` rows** (`%201`, `%223` — the alloc-tag macro
  splits the one `kzalloc_obj` into two calls merged by a phi), nothing else.
- Fixtures: `flag-field.ll` (11 functions — the guard.c shape, the two
  fresh-allocation and phi-merged allocations, the plan's four negatives, the
  same-slot re-load writer, the different-slot reader, and the same-block
  pair both ways) and `clang-guard.ll` (the compiled probe: E0007 flagless,
  clean under the corpus flags). 59 tests; `nix flake check` green; both
  xtcp2 selftests pass unchanged; clippy is broken in the toolchain for the
  base tree too (rustup update — `check-cfg` needs `-Z unstable-options`),
  so no clippy run this time.

### 2026-12-23 — K2b implemented on `kernel-frees-through`

- A frees-rule argument can name the memory that holds the allocation, not the
  allocation itself. `frees_through` (built in `Analysis::build`, keyed by the
  call's block and index) records, per such argument:
  - the stack slot case — the argument resolves through the gep/bitcast chain
    to a plain-pointer slot, and `slot_load_names_last_store` names what the
    slot holds at the call. That is exactly the reading a load of the slot
    gets, so the shared guard comes free: a call that may have written the slot
    between the last store and the frees call kills the naming, and the frees
    call itself is excluded from those calls (a call at the query position
    cannot have written the slot before its own entry — the one change
    `slot_load_names_last_store` needed).
  - the heap-object-field case — a constant-path `getelementptr` into an owned
    heap object, whose contents the `HeapFields` dataflow names at the call
    (`frees_field_contents`; the entry-value fixpoint is now shared with
    `loads`). A field a callee may have written (`clobbered`) is released, not
    freed: whoever replaced it had to free the old value — the same reading
    `maybe_replaced` gives the value form. The argument must name a field one
    step into the object: `kfree(obj)` frees the object, not what its first
    member happens to hold — the first draft missed that, and four existing
    table tests (containment-chain, escape, return-merge, failed-realloc)
    caught it by clearing findings that must stay.
- The contents are claimed once: after a first frees-through-slot call the slot
  may hold anything, so a second call naming it frees nothing the checker can
  see (`@freed_twice_claims_once`, which also pins the pre-existing claim each
  call makes on the slot's own root).
- **The plan's model of the queue rows was wrong, again.** The NFS family
  (`rsi_free()` / `free_svc_cred()`) never goes through a frees-rule argument:
  the survey of every frees-rule call site in the NFS E0007 files (400+ sites —
  `kfree`, `kmem_cache_free`, `kvfree_call_rcu`, `rpc_put_task`, ...) shows all
  of them taking a plain register, none naming a slot or a field. The family is
  the same-module hop the plan split off as K2c: the caller hands a stack
  aggregate (`rsi_free(&rsikey)`) or an object field
  (`free_svc_cred(&rsci->cred)`) to a same-module static that loads the field
  and calls `kfree` on the value. K2b's direct shape is the checker-grade
  building block, not a queue answer.
- Measured, honestly: **0 marginal rows on every surface** — netlink (canonical
  roots: 3200 findings, 129 E0007; and the whole `net/` + `drivers/net/` tree:
  370 files, 4379 findings), iproute2 (48 E0007) and NFS (211 E0007) all
  byte-identical between the `kernel-slot-handoff` tip and this branch. K2b's
  payoff is the frees-rule semantics: an address-taking freer annotated
  `frees: 0` used to free the wrong object (the container a field argument
  names); now it frees what the memory holds, so a rules author can annotate
  `gss_delete_sec_context`-style freers correctly.
- `slot.c`'s probe now checks clean (compiled and hand-written). Fixtures:
  `frees-through.ll` (9 functions — the slot and field positives, the
  two-values, non-frees-callee, capture-before-free and freed-twice
  negatives) and `clang-frees-through.ll` (the compiled probe); 57 tests,
  `nix flake check` green, both xtcp2 selftests pass unchanged (10/12 rows —
  no rules changed, so no fixture row needed adjudicating).

### 2026-12-23 — K2a implemented on `kernel-slot-handoff`

- The captured slot hands off its contents in three connected pieces
  (checker `build`/`Transfer`):
  - `slot_contents` — the one pointer a plain-pointer stack slot ever holds,
    computed like `unique_slot_value` but without the not-passed-on filter
    (a slot may be both passed on and uniquely filled). When
    `--escape-on-call` and a call may capture such a slot's address, the
    stored value's roots escape with the slot (`escape(val, contents=true)`),
    the exact analogue of what the flag does for a direct pointer argument.
  - tracked reloads — a load of a passed-on slot names the stored pointer
    while this function can still see the store: the closest earlier store
    in the same block, or (cross-block) the unique-value every-path rule for
    one-valued slots, or — the shape `rt6_insert_exception` actually has —
    for a multi-valued slot, the one store block every path to the load
    passes, with no other store able to sit between it and the load and no
    call over the slot's address able to reach the load. A call over the
    address anywhere it can reach the load kills the tracking: the callee may
    have written the slot.
  - The boundary these two leave alone: a load after a capture names nothing
    (the callee may have replaced the slot), a load on a path with no store
    before it names nothing (uninitialised), and the hand-off through a
    captured call needs `--escape-on-call` exactly like the direct-argument
    escape. The hand-off through a store into memory that outlives the frame
    needs no flag — that is the pre-existing rule for direct stores.
- The plan's minimal version (contents-escape only, reloads untracked)
  clears nothing by itself, not even its own clang-compiled probe: the C NULL
  guard right after the assignment reads the slot _before_ the capturing call,
  and that read alone keeps the NULL edge from clearing anything. The reload
  tracking above is load-bearing, not a follow-on.
- The real `rt6_insert_exception` (`net/ipv6/route.c`): its two E0007s are
  the `kzalloc_objs` bucket. The slot first receives the old bucket read
  from `nh->rt6i_exception_bucket` (possibly NULL), then the freshly
  allocated one, and the hand-off is `rcu_assign_pointer` — the `ptrtoint`/
  `inttoptr` round trip, a reload of the slot, and a store into the field of
  the external `nh`. The multi-valued last-store rule lets the reload name
  the allocation; the pre-existing store-into-external escape does the rest.
  The capture rules do not fire there at all — opt's `function-attrs` marks
  the internal `__rt6_find_exception_spinlock` `captures(none)` — so the
  plan's model of the row (a captured slot) was wrong; the fix reaches it
  anyway. Both rows clear: 14 → 12 E0007 on the compiled file, the remaining
  12 all in `rt6_probe` (a different shape).
- Netlink scan, honest reading: **0 marginal rows** — the K1-tip build and
  this branch produce byte-identical reports (3200 findings, 129 E0007,
  833 W0001). The netlink queue's captured-slot rows were already cleared
  by the K1 lift; the shapes this item fixes live in the ipv6 and iproute2
  surfaces. The 129-vs-127 footnote above is a rules drift in the xtcp2
  working tree, not a checker change.
- iproute2 scan: 49 → 48 E0007, the diff exactly one row —
  `em_ipset.c:182 parse_dirs()`, the textbook minimal shape: `saved =
strdup(...)` stored once into the `tmp` slot, `strsep(&tmp, ...)` may
  capture it, `free(saved)` on every path. Everything else byte-identical
  (167 E0008, 1 W0001).
- Both selftests pass (kernel 10 rows, iproute2 12 rows, no failures);
  `nix flake check` green. Fixtures: `captured-slot.ll` (12 functions: the
  capture positives and the after-capture, before-store, ambiguous-slot,
  nocapture and intervening-store negatives), `clang-captured-slot.ll` (the
  compiled probe), table-pinned under default and `escape_on_call` options.

### 2026-12-22 — K1 scan-measured on the netlink surface

- Ran `borrir-kernel-netlink` with the borrir input overridden to a worktree
  of `kernel-leak-shapes` (before) and this branch (after): E0007 169 → 127,
  W0001 833 unchanged, and the report diff is exactly 42 removed rows and
  nothing else — no new findings, no other code moved. `borrir-iproute2`
  before/after: byte-identical reports. Both selftests (kernel 10 rows,
  iproute2 12) pass unchanged, so no fixture row needed adjudicating.
- Per-file mechanism check (each affected file compiled through the exact
  harness pipeline — check.py's `keep_flags`, `opt`, `uncallbr`, kernel
  rules — and run under two variant builds, band-only and lift-only): all 42
  removed rows are the **zero-test lift**, not the band. The shape, in
  `gro_cells_destroy()`: one `kmalloc_obj` expands twice under the
  `mem_alloc_profiling_enabled` conditional, giving six alternative roots
  merged through three phis into `defer`, and `if (likely(defer))` lowers to
  `icmp ne` → `xor true` → `xor true` → `zext` → `icmp ne i64 .., 0` — the
  branch condition is the end of that chain, which nothing recognized before.
  On its NULL edge nothing was allocated; each root merged Live and reported
  at the closing `}`. The same shape in `br_multicast_new_group()` and the
  `act_*` family.
- The band itself removed 0 marginal rows on this corpus (its `uge -4095`
  sites exist — 28 of them across the affected files — but those paths'
  reports were already cleared by the lifted NULL tests). Honest reading: on
  the netlink surface the lift is the whole win; the band's payoff is the
  NFS/inet corpora, where the postfilter's `err_guard` corpus came from, and
  those scans need roots this xtcp2 branch does not carry yet (K1's table
  tests and `clang-err-band.ll` pin the band meanwhile).
- The per-finding validation recipe, for the log: build
  `.#borrir-compile-db-kernel-netlink`, then per file run clang with
  check.py's `keep_flags` on the DB entry (`-S -emit-llvm -O0 -Xclang
-disable-O0-optnone -gline-tables-only -w`), `opt` with the harness
  passes, `ownership.annotate` + `check.uncallbr` with `rules/kernel.json`,
  then `borrir check --escape-on-call --assume-external-reads`.

### 2026-12-22 — K1 implemented on `kernel-err-bands`

- The error-band fact is the same shape as a NULL fact (`(tested roots,
fact_when_true)` keyed by the condition register), so it joins the existing
  `null_tests` map: an `IntCmp` whose integer resolves to a `ptrtoint` of a
  heap root, with `uge`/`ult` on `-4095`/`-4096` (IS_ERR, `-4096` the older
  spelling) or `ule`/`ugt` on `16` (ZERO_OR_NULL_PTR), insert
  `null_tested_roots(ptr)` with the band's polarity. `refine_null_edge`,
  `return_views` and the realloc restore all apply unchanged — an
  ERR_PTR-returning reallocator restores the old root on the error edge, the
  same way a NULL return does.
- The parser already folds the C condition-operator lifts (`xor i1 %c, true`,
  a widening, `icmp ne i64 %x, 0`) into `ZeroTest`s, so a fixpoint loop carries
  both NULL and band facts along those chains, flipping the side on an
  inverted link — the shape the old postfilter's `null_guard`/`err_guard`
  walked in Python. This also newly refines lifted NULL tests, which nothing
  pinned before.
- Scope decisions taken: the four band spellings are hardcoded (the two
  standard C sentinels, exactly the set the postfilter's corpus proved), a
  constant on the left is not accepted (LLVM keeps the register first for the
  macros), and the integer must resolve through value-preserving casts only.
  A rules-file spelling of the bands stays open as a follow-up if a scan ever
  needs a private band.
- Tests: `tests/ir/iserr-band.ll` (7 clean shapes incl. the xor lift, a
  widened comparison and a failed realloc; 4 negatives that must keep E0007:
  a wrong constant, constant-first, the band of a foreign pointer, and a phi
  whose NULL leaf is reachable after the allocation — the `null_tested_roots`
  guard, not the band, decides that one). `examples/regressions/`
  `clang-err-band.ll` is the compiled `is_err_guard`/`sentinel_guard` C,
  regenerated through the harness pipeline (plain `-O0` also leaves the return
  spelled through a two-value stack slot, which is the return-through-slot
  hole, not the band: `sroa`/`mem2reg` is the spelling this fix targets).
- Measured: `cargo test --workspace` 56 green (was 52), `nix fmt`, `nix flake
check` all pass, clippy clean for the change (2 pre-existing warnings in
  untouched files, which is the S3 story — see below). The whole probe matrix
  re-verified: `iserr.c` clean, every other row unchanged.
- Clippy needs the devshell's driver, not the rustup shim: `nix develop -c
bash -c 'export PATH=<devshell clippy>/bin:$PATH; export CARGO_HOME=$(mktemp -d);
cargo clippy --workspace --all-targets'` — cargo always prepends
  `~/.cargo/bin` for subcommands, and the rustup clippy (1.77) cannot parse
  the flags the nix cargo (1.99) passes. This is why PR 3's "cargo clippy was
  not run": recorded for S3.

### 2026-12-22 — recon, no code changes

- Read PR 3 (branch `kernel-leak-shapes`, 11 commits over main), the xtcp2
  harness (`nix/borrir/`), the old adjudicated postfilter at xtcp2 `92ee5a2da`
  (~1200 lines: `FnIr`, the E0007 path-sensitive DFS refuter, `err_guard`,
  `_dedicated_slots`, `_module_releases`, `_e0005`), and the kernel tree at the
  flake's pin (net-next 7.4-rc4, `d61ae230f2f0`).
- Built the probe set now in `docs/probes/` and ran it through the exact
  harness pipeline. Four false E0007s and the W0001 noise class confirmed
  (matrix above); the controls (container_of→gep, constant `inttoptr`,
  return-through-phi) verified already-correct at this commit, so they are the
  regression half of the suite.
- Wrote `docs/kernel-checker-plan.md` (items K1–K6, S1–S3, sequencing,
  definition of done). No changes to `crates/`, `libir/` or the harness yet.
- Open question recorded for K1: hardcode the two standard error bands vs
  rules-declared bands. Open question for K2c: same-module frees hop in the
  checker vs leaving multi-hop wrappers to the harness rules.
