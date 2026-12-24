# Kernel: netlink_dump stores its frame's extack into the socket's heap callback — cleared in-frame (E0005 family)

**Status:** family-FP (read). The report row's store is scoped by construction,
and the family it belongs to is guarded in-tree three different ways, one of
them with a use-after-free hazard documented in the commit that built the
guard. No bug claimed here. The checker-side shape (a stack store revoked by a
later store before any return) is candidate K-item material — see
[the end](#the-checker-shape).

**Found:** 2026-12-24, the `net/`+`drivers/net/` scan (370 files, borrIR
`kernel-field-flag` `b026d0c`). The row: `net/netlink/af_netlink.c:2364:14`
E0005, "stack pointer `%3` escapes current function via store into `%110`
(in netlink_dump)".

**Code checked:** net-next `d61ae230f2f0` (v7.4-rc5 — the scan's pin; the
line-number correction that identified this pin is in
[scans.md](scans.md)). `af_netlink.c` is unchanged between that and torvalds
`v7.4-rc7`; the sibling files were read at both.

## Summary

`netlink_dump()` declares `struct netlink_ext_ack extack = {}` on its frame
and, around the one dump callback call, stores its address into the socket's
persistent callback object:

- the store, `af_netlink.c:2364`: `cb->extack = &extack;` where `cb =
&nlk->cb` — heap, part of the socket, outliving this frame across dump
  iterations;
- the callback, `:2366`: `nlk->dump_done_errno = cb->dump(skb, cb);`;
- the revoking store, `:2377`: `cb->extack = NULL;`.

Between store and revoke there is nothing but the callback call and the
EMSGSIZE adjustment (`:2374-2375`): no return, break, or goto. The escape is
scoped to one call. The same shape guards the `->start()` callback:
`cb->extack = control->extack` at `:2471`, revoked at `:2473`, again with no
exit between (that store is the _caller's_ pointer, not this frame's, so it
is not an E0005 — it is the same guard though).

The hazard this guard exists for is real and documented: the callback object
outlives the frame, and the dump machinery calls `cb->dump` again on later
`recvmsg` iterations. A missed clear would leave a pointer to a dead frame in
the socket. The clear is what makes the pattern safe; borrIR reports the
store without modeling the revoke.

## The family, read across net/

A pointer to a `netlink_ext_ack` stored into an object that outlives (or may
outlive) the frame the extack lives on — the net-next tree at the pin holds
every member of the shape:

| site                                                    | object                          | lifetime                          | the guard                                                           |
| ------------------------------------------------------- | ------------------------------- | --------------------------------- | ------------------------------------------------------------------- |
| `af_netlink.c:2364/:2377`                               | `nlk->cb` (socket)              | outlives the frame                | revoked in-frame, no exit between                                   |
| `af_netlink.c:2471/:2473`                               | `nlk->cb`                       | outlives the frame                | revoked in-frame, no exit between                                   |
| `sch_taprio.c:1712-1714` (and `offload->mqprio.extack`) | heap offload                    | **may be retained by the driver** | revoked at `:1735-1736` on every path (`goto done` and fallthrough) |
| `act_api.c:185`                                         | heap `fl_action`                | freed in-frame (`:287`)           | object death                                                        |
| `cls_api.c:803`                                         | stack `bo` in the callers       | dies with the frame               | object death                                                        |
| `nf_tables_offload.c:198`                               | caller's object, sync callbacks | dies with its frame               | object death                                                        |

(`nfnetlink.c:332` looks like the family but is a struct _copy_
(`nfnl_err->extack = *extack`), not a pointer store.)

The taprio member is the family's keystone, because its guard was added for
a stated use-after-free reason. `c54876cd5961` ("net/sched: pass netlink
extack to mqprio and taprio offload", Vladimir Oltean, 2023-04-11):

> the offload structure has a longer lifetime than the extack structure. The
> driver is supposed to populate the extack synchronously from
> ndo_setup_tc() and leave it alone afterwards. To not have any
> use-after-free surprises, we zero out the extack pointer when we leave
> taprio_enable_offload().

The in-tree comment at `sch_taprio.c:1731-1734` says the same ("The offload
structure may linger around via a reference taken by the device driver, so
clear up the netlink extack pointer so that the driver isn't tempted to
dereference data which stopped being valid"). The clear survives the tree's
evolution to `v7.4-rc7` (`:1571-1595` there).

The subtle member is generic netlink. `genl_start` allocates the heap
`genl_dumpit_info` that lives across the whole dump and stores `cb->extack`
into it (`genetlink.c:1000`); `genl_dumpit` _refreshes_ `info->extack` at
every iteration entry (`:1025`), and `genl_done` refreshes before the done
callback (`:1040`). Between iterations the stored pointer is stale — after
`netlink_rcv_skb`'s frame returns, `info->info.extack` dangles until the
first dump call — but every read site refreshes first, so nothing
dereferences it while stale. No bug; the shape is the family's, with
"refresh at use" as its guard, and it is the member most worth watching when
new code touches `genl_dumpit_info`.

## Can anything retain the pointer?

- The dump handlers do not retain `cb->extack`: every use in the tree is a
  synchronous read (`NL_SET_ERR_MSG`, a pass to `nlmsg_parse`-family
  helpers) inside the `dumpit` call — the grep across `net/` and
  `drivers/` at the pin shows no other store of `cb->extack` than the
  genl refresh chain above.
- The driver side of the taprio hazard is exactly the documented exception,
  and it is what the explicit revokes exist for.

## Lore search

Walked the netdev group on lore's NNTP server over the newest 400,000
articles (**2023-03-26 → 2026-12-24**, article 928,219 to 1,328,254 —
the newest article is two hours old; the pre-2023 window is unsearched,
see "What I may have wrong"), subject-matching
`extack|netlink[-: ].*dump|dump.*netlink|netlink_dump|use-after-free.*netlink|ssfilter|ematch`
(the last two serve D3). Two threads discuss the hazard:

- **The mqprio/taprio extack series** — Vladimir Oltean, v4 Apr 2023
  (`[PATCH v4 net-next 5/9] net/sched: pass netlink extack to mqprio
and taprio offload`; v5; the AUTOSEL 6.3 backport is the same text):
  the commit message of what became `c54876cd5961` states the hazard
  exactly — _"the offload structure has a longer lifetime than the
  extack structure. The driver is supposed to populate the extack
  synchronously from ndo_setup_tc() and leave it alone afterwards. To
  not have any use-after-free surprises, we zero out the extack
  pointer when we leave taprio_enable_offload()"_ — and the series was
  Acked by Jamal Hadi Salim. This is the guard the note's family read
  already cites: the zeroing IS the revoking store.
- **The genl_dumpit "use-after-free" patches** — Vasiliy Kovalev, Feb
  2024: about pernet-ops registration order in `genl_init()`, not the
  extack. The subject matches the walk's regex; the code does not.

No report of a dangling extack in a dump callback (`netlink_dump`'s or
genl's) exists in the walked window: 1,021 subject hits, all 1,021
articles fetched and grepped for `cb->extack`, dangling/stale/clear
phrasings, and use-after-free. The `cb->extack` mentions are
rtnetlink/devlink dump-implementation patches (the xarray iterator,
`RTNL_FLAG_DUMP_UNLOCKED`, `ndo_fdb_dump_context` — the sibling of
`5ab8c41cef30`'s →start(), which also threads extack into a dump
context), none a lifetime bug. Two adjacent threads fix _uninitialized_
extacks (nfnetlink's ACK path, `bf2ac490d28c` fallout, and
`nh_res_bucket_migrate`) — a different family (init, not lifetime).

The family's discipline is current: the newest member — tbf, May 2026
(`[PATCH net-next 1/3] net: sched: tbf: add extack to offload params`)
— sets `qopt.extack = NULL` before each offload command, the same
revoking store taprio documented in 2023. The guard the note's family
read found at every site is the one the subsystem itself maintains.

## Impact

None claimed. The row is a false positive by the family's rules; the
family's own history (`c54876cd5961`) is the evidence that the guard is
necessary and present.

## What I may have wrong

- The dump handlers number in the hundreds; the grep is textual
  (`cb->extack`). A handler could copy the pointer into its own object under
  a different name — the genl chain is the one that does (found, refreshed
  at use), but I have not audited every `dumpit` implementation for a
  hand-copied extack.
- `net-next` beyond torvalds `v7.4-rc7` is not checked (no netdev/net ref
  was fetched locally). Nothing here is being posted, so that check is not
  owed; it becomes owed if this note ever turns into one.
- The borrIR line `:2364:14` was attributed by the IR's line table and
  matched the net-next pin exactly; the column (`:14`) was not re-derived
  against the IR.

## The checker shape

Two of the family's three guards are the same witness: a later store to the
same field revokes the stack pointer before any return
(`cb->extack = NULL`, `offload->extack = NULL`). borrIR's E0005 reports the
store alone. A candidate K-item: a stack-pointer store into a heap field is
cleared when a later store to the same field (same base, same path) replaces
it on every path between the store and the function's return — the
`maybe_replaced` reading K2b used for frees-through slots, applied to the
store side. The fixture writes itself from `netlink_dump` and
`taprio_enable_offload`'s shapes.
