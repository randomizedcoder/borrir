# The corpora: scans, pins and family inventory

Every scan is a driver run ([xtcp2 `nix/borrir/driver/check.py`] —
`--rules <file> <compile-db> <outdir> <include-regex> <exclude-regex>`) over
a content-addressed compile database, with a rules file whose state is
recorded here. The kernel corpora are all one pin: torvalds/linux
**v7.4-rc4 `b6a9fa34ce41`** (the xtcp2 flake's single `linux-src` input); the
iproute2 corpus is pinned by its compile DB. Clang leads the PATH at 22.1.8
for kernel corpora (the tree's `sockptr.h` needs
`__builtin_infer_alloc_token`), 21.1.8 for iproute2.

**The kernel corpora are two pins, not one** (corrected 2026-12-24, after a
line-number discrepancy sent the reads to the wrong tree): the netlink
canonical and `net/`+`drivers/net/` scans read net-next
**`d61ae230f2f0` (v7.4-rc5)** — the inet-diag series' net-next pin, which
is what the compile DB builds from — while NFS reads torvalds
**`b6a9fa34ce41` (v7.4-rc4)**, the flake's `linux-src`. Files that differ
between the two pins show it as a line-number shift (the E0005 in
`netlink_dump` is `:2364` at the scan's pin, `:2358` at the NFS pin).

All numbers below are at borrIR **`kernel-field-flag` `b026d0c`**
(2026-12-24, post-K3) unless the row says otherwise. Two K-items
moved a number since: **K4** (`kernel-w0001-deref` `def8d2b`, 2026-12-24)
splits every W0001 row into a warning (the pointer is used for a memory
access) or a note (everything else) — net broad 972 → 310 + 707, netlink
canonical 833 → 286 + 589, NFS 1041 → 459 + 604, iproute2 1 → 1 + 0;
the non-W0001 rows are byte-identical on all four scans, so the rest of
this file's inventories stand — and **K5's first PR**
(`kernel-stack-field-slots` `5176901`, 2026-12-24) makes stack-struct
fields slots: E0007 netlink canonical 129 → 115, broad 180 → 148, NFS
211 → 199, iproute2 54 → 54 (byte-identical) — the sysctl family, the
NFS RPC-arg-struct rows, and `gred_change`; eight new NFS rows appear
in two already-tracked families (K6's two-args-one-buffer in
`write_filehandle`, the `list.h` merge family in `nfsd4_list_rec_dir`).
A third K-item moved a number — **K5's second PR**
(`kernel-asm-elementtype-args` `556de63`, 2026-12-24) fixes the asm
operand-list parse (`elementtype(…)` used to cut the list short, so
`--escape-on-call` never saw the `xchg` publish): E0007 net broad
148 → 140, NFS 199 → 198, netlink canonical and iproute2
byte-identical, zero new rows. A fourth — **K5's third PR**
(`kernel-postfree-publish`, 2026-12-24) judges the post-free publish
through the `phi` it stores: E0007 netlink canonical 115 → 113, net
broad 140 → 138, NFS and iproute2 byte-identical, zero new rows.
Every K-item in
[docs/kernel-checker-plan.md](../kernel-checker-plan.md) re-measures the
affected scan against a baseline build of its parent tip; the deltas are in
[docs/implementation-progress.md](../implementation-progress.md), this file
records the state.

## The scans

| scan                                                                 | files                        | functions | compile DB (nix store)                                                   | rules                                                                     |
| -------------------------------------------------------------------- | ---------------------------- | --------- | ------------------------------------------------------------------------ | ------------------------------------------------------------------------- |
| netlink canonical                                                    | 220                          | 21,940    | `040ianpvhckb9cw77yg3wdqnh227fpi9-linux-netlink-compile-db-d61ae230f2f0` | xtcp2 `nix/borrir/rules/kernel.json` (working tree)                       |
| `net/` + `drivers/net/`                                              | 370                          | 32,468    | same DB as netlink canonical                                             | same                                                                      |
| NFS (`fs/nfs`, `fs/nfsd`, `fs/nfs_common`, `fs/lockd`, `net/sunrpc`) | 170                          | 17,597    | `lyw6zll833ify8xjdn446568k0069s7y-xtcp2-linux-borrir-compile-db-nfs`     | 26 rows recovered from xtcp2 `92ee5a2da:nix/borrir/driver/rules/nfs.json` |
| iproute2                                                             | 258 (236 checked, 22 failed) | 4,323     | `9xhaiy99v75f8jlibqqqvrlmbgklx599-iproute2-compile-db`                   | xtcp2 `nix/borrir/rules/iproute2.json`                                    |
| all of `net/` (borrir-net, 2026-12-22)                               | 1,451                        | —         | `nix/borrir/net.nix` on xtcp2 branch `n3-adjudication`                   | —                                                                         |

Roots regexes (complete, `re.match` against the DB-relative path):

- netlink canonical:
  `^(?:net/netlink|net/core|net/sched|net/bridge|net/l2tp|net/mptcp|net/ipv6/ila|drivers/net/vxlan)/[^/]+\.c$|^net/ipv4/ipmr[a-z_]*\.c$`
- `net/` + `drivers/net/`: `^(?:net/|drivers/net/)` excluded
  `(^|/)(?:scripts|samples|tools|selftests)/` (the DB has all of `net/ipv4`
  built, which is what the roots regex above cannot reach)
- NFS: `^(?:fs/nfs|fs/nfsd|fs/nfs_common|fs/lockd|net/sunrpc)/.*\.c$` excluded
  `(^|/)[a-z0-9_]+_gen\.c$` (xdrgen output; the specification, not the code,
  is the target)
- iproute2:
  `^(?:ip|tc|bridge|devlink|dcb|dpll|genl|lib|misc|netshaper|rdma|tipc|vdpa)/[^/]+\.c$`

The 22 iproute2 failures: 21 are glibc 2.40's `math-vector.h`
(`__SVFloat32_t`) under clang-21 — clang-22 compiles them, the NFS scans
prove it — and `misc/arpd.c` (`db_185.h` absent). Nothing is hidden by this:
the rows simply are not in the report, and the coverage file records them.

## What each check claims

| code  | the claim borrIR makes                                                                    |
| ----- | ----------------------------------------------------------------------------------------- |
| E0002 | use after free / second free (across a CFG merge: the two frees may be on disjoint paths) |
| E0003 | two live borrows conflict (aliasing through a call)                                       |
| E0004 | a mutation through an immutable borrow                                                    |
| E0005 | a stack pointer escapes the frame (stored into heap memory or a global, or returned)      |
| E0006 | a mutation while a loan on the same root is live                                          |
| E0007 | an owned allocation is neither freed nor handed off at return                             |
| E0008 | a possibly-moved/possibly-freed pointer used after a merge                                |
| W0001 | a pointer synthesized from a computed integer (provenance lost)                           |

## The inventory at `b026d0c`

| code      | netlink canonical | `net/`+`drivers/net/` | NFS       | iproute2  |
| --------- | ----------------- | --------------------- | --------- | --------- |
| E0002     | 1                 | 1                     | 5         | 2         |
| E0003     | 519               | 710                   | 111       | 98        |
| E0004     | 329               | 383                   | 161       | 3,174     |
| E0005     | 11                | 11                    | 16        | 5         |
| E0006     | 1,378             | 2,120                 | 192       | 236       |
| E0007     | 129               | 180                   | 211       | 48        |
| E0008     | —                 | —                     | 3         | 167       |
| W0001     | 833               | 972                   | 1,041     | 1         |
| **total** | **3,200**         | **4,377**             | **1,740** | **3,731** |

## The families

First-pass classification, honest about what is read and what is sampled.
"Tracked" points at the plan item or postfilter slot that owns the family.

### E0005 — stack escapes

- **`include/linux/list.h:174` list backlink** (7 rows canonical, 7 broad, 8
  NFS): `list_for_each_entry_safe` walks with the address of the loop cursor;
  the store into the work item is the cursor's backlink. Tracked: K5. Read:
  the cursor never outlives the walk.
- **stack list-head sentinel** (mptcp `pm_kernel.c:1343-1344`, broad):
  `free_list.prev->next = &free_list` — detaching a netns list onto a stack
  head before freeing it in-frame. Read: benign by construction, but the
  shape is exactly what a real dangling-sentinel bug looks like; a candidate
  family rule ("store of `&stack` used as a list head consumed before
  return"), not a bug.
- **test-fixture global** (`net/core/net_test.c:1813`): a KUnit case storing
  a stack binding into its global fixture. Read: test code, benign.
- **synchronous-RPC args** (NFS: `nfs3_proc_symlink`, `_nfs42_proc_fallocate`
  ×2, `_nfs42_proc_clone` ×2, `_nfs4_proc_symlink`, `rpcb_register_call`,
  `nfsd`): pointers to stack args stored into the request struct handed to
  `rpc_call`-family helpers. Sampled: the calls are synchronous, so the frame
  outlives the read. One confirming read per site is owed before the family
  is closed (see [leads.md](leads.md)).
- **iproute2 global filter** (`ipaddr_flush`, `iproute_flush`,
  `do_show_or_flush`, `tcpm_do_cmd`, `ss`'s `handle_follow_request`): a
  stack pointer stored into the tool's global `filter` object. Not yet read;
  queued.
- **scoped store, cleared in-frame** (`net/netlink/af_netlink.c:2364`
  `netlink_dump`): `cb->extack = &extack` into the heap `nlk_cb`, cleared at
  the call's return. Read at source; the lead is in [leads.md](leads.md).

### E0002 / E0008 — free-state claims

- **either-or free across a CFG merge** (NFS `__nfs4_copy_file_range`,
  `nfsd4_encode_pathname4`; iproute2 `ematch_parse`, `yyparse`): two frees on
  disjoint error paths that the merge lattice sees as both taken. Sampled:
  the error unwind chains free once per path. This is a checker-lattice
  question (the same value freed on mutually exclusive edges), not a bug
  family yet — each site gets one confirming read before it is called one.
- **generated bison parser** (iproute2 `ssfilter.tab.c`, `emp_ematch.tab.c`,
  167 of the 169 E0008 rows and the mass of iproute2 E0002/E0007): the
  parser's semantic stacks and `%destructor` unwinds through the checker's
  merge. One honest read is owed — iproute2 has had real leaks in this exact
  code (`ss` filter parsing) — before the family is closed.
- **not yet classified** (the E0002 leads): `netdev_rx_queue_reconfig`
  (kernel), `nlmclnt_find_lockowner`, `nlmsvc_find_lockowner`,
  `nfs_get_lock_context` (NFS). All four are read-owed leads, the highest
  true-positive-rate codes on their corpora.

### E0007 — leaks

- **async hand-off**: the allocation is freed in a callback or a worker the
  checker cannot see (`net/sunrpc` task machinery, NFSv4 procedure async
  calls, `udp_tunnel_nic`'s own `err_free_prev_entries` loop). The NFS plan
  predicted this surface's rate ([xtcp2 `docs/nfs/analysis-plan.md`](https://github.com/randomizedcoder/xtcp2)):
  NFS's lifetime is asynchronous at a higher rate than netlink's. The
  concentrations — `nfs4proc.c` 33, `cache.c` 14, `svcauth_gss.c` 14,
  `auth_gss.c` 14, `xprtrdma/verbs.c` 12 — are where the reads start.
- **refcount pairs** (`svc_xprt_get/put`, `gss_mech_get/put`): borrIR has no
  refcount model; the NFS rules decision was to leave them unannotated and
  let the queue adjudicate. By design, they stay in review.
- **container hand-off** (`net/ipv4/sysctl_net_ipv4.c:255`
  `proc_tcp_available_congestion_control`, 24 rows; `mptcp/ctrl.c` 12): the
  allocation is stored into a per-netns cache and freed at teardown. The
  checker needs the store-into-container escape (K2b's `frees-through`
  machinery is the building block); until then, family.
- **same-module free hop** (NFS `rsi_free()` / `free_svc_cred()` family): the
  free happens one callee away in the same module — K2c's decision, pending.
- **K2a/K2b/K3 shapes** are gone: `rt6_insert_exception`, the captured-slot
  and frees-through shapes, and `udp_tunnel_nic_register` are clear since
  `kernel-field-flag`.

### E0003 / E0004 / E0006 — borrow-conflict mass (K6)

- **mutate a struct while a derived pointer is live** (kernel `net/core/
filter.c` alone: 776 E0006 + 332 E0003 — the BPF verifier's
  `convert_ctx_access` rewriting its instruction buffer; `tcp_input.c` 223,
  `tcp_output.c` 154: per-socket metric updates while headers are borrowed).
  Tracked: K6, the aggregate idioms.
- **statics and policy arrays** (`rtnetlink.c`'s `@ifla_policy`-family E0004,
  the bitops headers' E0003): a global treated as mutated through an
  immutable borrow. Tracked: K6.
- **iproute2 `@.str.N` global buffers** (3,174 E0004 — `devlink.c` 230,
  `ipaddress.c` 167, `link.c` 158, `dpll.c` 121, `iplink_can.c` 117): static
  string buffers mutated in place (tokenizers, `getenv` overwrites).
  Tracked: K6.
- **argv cursor aliasing** (`devlink.c` `dl_argv_parse` E0003 ×~100): the
  cursor and the struct it fills both derive from one base. Tracked: K6.

### W0001 — synthesized pointers (K4)

833 + 972 + 1,041 + 1 rows: `inttoptr` of computed values — the plan's K4
(only where the synthesized pointer is dereferenced) owns the whole family.

## Re-measurement discipline

Every checker change re-runs the affected scan against a baseline build of
the parent tip (a git worktree), diffs `report.txt` byte for byte, and
records the delta — see [docs/implementation-progress.md](../implementation-progress.md).
The numbers above move only through that gate; nothing here is hand-corrected.
