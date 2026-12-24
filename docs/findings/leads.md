# The lead queue

Every scan row that is not (yet) a named false-positive family, with the
first source read where one has happened. Reads are against the pin
(v7.4-rc4 `b6a9fa34ce41` for kernel corpora; iproute2 at the compile DB).
A lead's status column uses [README.md](README.md)'s taxonomy; `family-FP
(read)` means the source read is done and recorded here, pending only the
family's formal slot.

## Kernel (`net/` + `drivers/net/`, netlink canonical)

| row                                                  | function                                | status                             | the first read                                                                                                                                                                                                                                                                                                       |
| ---------------------------------------------------- | --------------------------------------- | ---------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `net/core/netdev_rx_queue.c:147` E0002 — double free | `netdev_rx_queue_reconfig`              | **family-FP (read)**               | [kernel-netdev-rxq-reconfig.md](kernel-netdev-rxq-reconfig.md): the swap phi-pair — `%.0119`/`%.0118` have inverse predecessor maps, each buffer kvfree'd once per path; the lattice reads the phis as independent may-sets. The same either-or family as lockd; swap-pair recognition is the K-item.                |
| `net/netlink/af_netlink.c:2364` E0005 — stack store  | `netlink_dump`                          | **family-FP (read), note written** | [kernel-netlink-dump-extack.md](kernel-netlink-dump-extack.md): the store is revoked in-frame (`:2377`, no exit between); the family across `net/` is guarded three ways, one documented as a use-after-free hazard by `c54876cd5961` (taprio). The checker shape — a revoking store — is candidate K-item material. |
| `net/mptcp/pm_kernel.c:1343-1344` E0005 ×2           | `mptcp_pm_nl_flush_addrs_doit`          | family-FP (read)                   | `free_list.prev->next = &free_list` — the netns list detached onto a stack head and consumed in-frame (`mptcp_nl_flush_addrs_list`, `__flush_addrs`). Benign by construction; the shape (a stack sentinel handed into heap objects) is a family worth a checker rule, not a bug.                                     |
| `net/core/net_test.c:1813` E0005                     | `netmem_ref_test_tcp_devmem_recv`       | family-FP (read)                   | A KUnit case storing a stack binding into its global fixture. Test code; benign.                                                                                                                                                                                                                                     |
| `net/ipv4/udp_tunnel_nic.c:779` E0007 ×2             | `udp_tunnel_nic_alloc`                  | family, read-owed                  | The `err_free_prev_entries` unwind: a loop of `kzalloc_obj` entries freed by walking the array again on error — the loop merge loses the per-iteration free. Stays until the array-unwind family has a slot.                                                                                                         |
| `net/ipv4/sysctl_net_ipv4.c:255` E0007 ×24           | `proc_tcp_available_congestion_control` | family (container hand-off)        | `kstrdup` cached into the netns, freed at teardown. The store-into-container escape; K2b's machinery is the building block.                                                                                                                                                                                          |
| the E0007 remainder (129 canonical / 180 broad)      | spread                                  | family, read-owed by concentration | `net/core/dev.c` 8, `net/sched/em_text.c` 6, `cls_api.c` 6, `act_api.c` 6, `tcp_fastopen.c` 6, `igmp.c` 6, `net-sysfs.c` 6 — read 2026-12-24: the RPS hand-off (`queue->rps_map` at `:1024` via plain store, `queue->rps_flow_table` at `:1146` via `xchg` of a _tagged_ pointer — `tag_ptr                          | = (ilog2(mask)+1)`, and the OR breaks provenance so the ownership store never names the root; the queue frees on replacement, `kfree_rcu`/`kvfree_rcu_mightsleep`), the container-hand-off family like devlink's — `devmem.c`6 read 2026-12-24: [kernel-net-devmem-rows.md](kernel-net-devmem-rows.md) — the registry hand-off (three kvmalloc statements × two arms into the binding's fields,`xa_alloc_cyclic` `:341`, teardown frees `:76/:86/:87`), plus the two `@.str` E0004s (K6) and the xarray id-out E0003 (rxq's sibling). |

## NFS

| row                                                                                                                                                            | function                 | status                                  | the first read                                                                                                                                                                                                                                                                                                                                       |
| -------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------ | --------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `fs/lockd/clntproc.c:123` E0002 — use after free                                                                                                               | `nlmclnt_find_lockowner` | **family-FP (IR-confirmed)**            | [kernel-lockd-double-lookup.md](kernel-lockd-double-lookup.md): the either-or move — `res` (`%.0191`) names root `%137` only on the takeover edge, `new` (`%.0190`) only on the orphan edges, `new = NULL` is the revoking store. Correlated phi pair at one merge; the K-item's second witness after the rxq swap.                                  |
| `fs/lockd/svclock.c:369` E0002                                                                                                                                 | `nlmsvc_find_lockowner`  | **family-FP (IR-confirmed)**            | Same note; the server twin reproduces line-for-line (`%.0189`/`%.0188`, `.ll:1149-1154`).                                                                                                                                                                                                                                                            |
| `fs/nfs/inode.c:1184` E0002                                                                                                                                    | `nfs_get_lock_context`   | **family-FP (IR-confirmed)**            | Same note, plus the `ERR_PTR(-EBADF)` arm (`inttoptr -9`, `.ll:8063`) — still edge-disjoint. `%.0168` is a phi, not the root.                                                                                                                                                                                                                        |
| `fs/nfs/nfs4file.c:184` E0002 + :181 E0008 + :189 E0007 ×2                                                                                                     | `__nfs4_copy_file_range` | **family-FP (IR-confirmed), loop-join** | [kernel-nfs-retry-loops.md](kernel-nfs-retry-loops.md): the retry loop carries the freed `cn_resp` (and stale `nss`/`cnrs` GEPs) through the head; the re-guard is an opaque same-args predicate. Sub-shape 2 — a corpus-flag decision, not a rule.                                                                                                  |
| `fs/nfsd/nfs4xdr.c:3020-3021` E0002 + E0008 ×2                                                                                                                 | `nfsd4_encode_pathname4` | **family-FP (IR-confirmed), loop-join** | Same note: the krealloc growth edge frees the old root and replaces the variable on the same edge; the head phi `%.0` mixes them across iterations. Sub-shape 1 — "reassignment retires the stale flow"; K-item material, adjacent to PR #3's failed-realloc work.                                                                                   |
| NFS E0005 non-list rows (8 sites: `nfs3_proc_symlink`, `_nfs42_proc_fallocate` ×2, `_nfs42_proc_clone` ×2, `_nfs4_proc_symlink`, `rpcb_register_call`, `nfsd`) | —                        | **family-FP (read), three sub-shapes**  | [kernel-nfs-sync-rpc-args.md](kernel-nfs-sync-rpc-args.md): every read of the stored stack pointer happens inside the storing frame — (1) heap request freed in-frame (D4 render-pool), (2) caller-provided stack `rpc_message` (interprocedural, harness-rules), (3) per-thread `rq_private` (D6 reader-confined). No new K-item; all eight closed. |
| NFS E0007 ×211, concentrations `nfs4proc.c` 33, `cache.c` 14, `svcauth_gss.c` 14, `auth_gss.c` 14, `xprtrdma/verbs.c` 12, `sched.c` 10                         | —                        | family (async + refcount), read-owed    | The NFS plan's stated expectation: async lifetimes at a higher rate than netlink. The `rsi_free()`/`free_svc_cred()` same-module hop (K2c's decision) is in here.                                                                                                                                                                                    |

## iproute2

| row                                                                                                 | function                  | status                                 | the first read                                                                                                                                                                                                                                                                                                                                                                                |
| --------------------------------------------------------------------------------------------------- | ------------------------- | -------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `ssfilter.tab.c:1632` E0002, `:1635` E0007 ×26, `emp_ematch.tab.c:1371` E0002 + E0008 ×39           | `yyparse`, `ematch_parse` | **verified — a real leak, reproduced** | [iproute2-ssfilter-parse-leaks.md](iproute2-ssfilter-parse-leaks.md): the E0007 rows were true positives — ss leaks the partial filter tree and the bytecode on every run; tc leaks 157 B per malformed ematch line, linearly in `-b` batch mode. No `%destructor` in either grammar; unfixed at `origin/main` (2026-12-24). Posting candidate. The E0002/E0008 merge rows stay checker-side. |
| `ss.c:5109` E0005                                                                                   | `handle_follow_request`   | lead, unread                           | Stack pointer into the follow-filter context; the ss-side twin of the global-filter family.                                                                                                                                                                                                                                                                                                   |
| `ipaddress.c:1997`, `iproute.c:1762`, `ipneigh.c:609`, `tcp_metrics.c:457` E0005 ×4                 | the flush/doit paths      | family-FP (read)                       | [iproute2-flush-buffer-rows.md](iproute2-flush-buffer-rows.md): the flush-buffer idiom — a stack buffer stored into the global filter (or `tcp_metrics`' local `f`), read only by the dump callbacks inside the storing frame; never cleared, never read stale. D1's third witness shape.                                                                                                     |
| `arpd.c:218` E0006                                                                                  | `send_probe`              | family-FP (read, scanned separately)   | arpd is in the corpus since 2026-12-24 (db 5.3.28's `db_185.h`): one row, the header-pointer-plus-walking-cursor idiom (`ah` into the stack buffer while `p` packs the tail) — K6's aggregate family. No lead; the daemon's other 18 functions scan clean.                                                                                                                                    |
| iproute2 E0007 remainder (`ss.c` 6, `devlink.c` 5, `vdpa.c`, `names.c`, `lnstat.c`, `libnetlink.c`) | —                         | read-owed                              | Small enough to read whole once the families above are settled.                                                                                                                                                                                                                                                                                                                               |

## The next session's reads, in order

Superseded for the net-corpus rows by [net-dig-plan.md](net-dig-plan.md),
which the user ordered (`netlink_dump`, `arpd`, the iproute2 leads); the
order below is the findings record's own priority for everything else.

Done from the earlier list (2026-12-24): `netdev_rx_queue_reconfig`
([kernel-netdev-rxq-reconfig.md](kernel-netdev-rxq-reconfig.md), the
swap phi-pair), the bison family's honest look
([iproute2-ssfilter-parse-leaks.md](iproute2-ssfilter-parse-leaks.md)
— a real, novel leak), `netlink_dump`'s history + lore
([kernel-netlink-dump-extack.md](kernel-netlink-dump-extack.md)), and
the lockd/nfs double-lookup trio
([kernel-lockd-double-lookup.md](kernel-lockd-double-lookup.md) — the
either-or move; the K-item now has two IR-confirmed witnesses), and
the NFS retry-loop pair
([kernel-nfs-retry-loops.md](kernel-nfs-retry-loops.md) — the
loop-join family, iteration-indexed, distinct from the partition
pair; only the realloc sub-shape is K-item material, the
opaque-re-guard sub-shape is a corpus-flag decision), and the
sync-RPC E0005 eight
([kernel-nfs-sync-rpc-args.md](kernel-nfs-sync-rpc-args.md) —
three sub-shapes, no new K-item), and devmem's nine rows
([kernel-net-devmem-rows.md](kernel-net-devmem-rows.md) — the
registry hand-off; devmem also closed the file's E0003/E0004 rows),
and dev.c's eight
([kernel-net-dev-rows.md](kernel-net-dev-rows.md) — four publish
variants of the same hand-off; the note also corrects the two-arms
mechanism, noalias not rules, with errata appended to the lockd and
retry-loop notes), and the net/sched trio
([kernel-net-sched-rows.md](kernel-net-sched-rows.md) — em_text's
integer-typed container field, cls_api's list_add, act_api's
out-param container; the six-roots-per-statement arithmetic
confirmed across files), and fastopen + igmp
([kernel-net-fastopen-igmp-rows.md](kernel-net-fastopen-igmp-rows.md)
— the untagged xchg and the tomb-head rcu_assign_pointer; the
concentration queue is closed: eight files, seven publish variants,
one family, K5 its checker-side item).
