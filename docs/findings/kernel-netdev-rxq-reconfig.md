# netdev_rx_queue_reconfig: the swap phi-pair and the one plain E0002

**Status:** read 2026-12-24; family-FP (checker-side). The row was the
only plain E0002 on the whole kernel surface of the broad scan, and it
closes as the swap either-or — the same lattice family as the lockd
double-lookups in [leads.md](leads.md).

**Found:** the broad kernel scan (`net/`+`drivers/net/`, borrIR
`kernel-field-flag` `b026d0c`): `net/core/netdev_rx_queue.c:147:2` —
_double free of `%.0118` (root `%100`)_, with `%100` "already freed by
`@kvfree`" one line above.

**Code checked:** `net/core/netdev_rx_queue.c:98-176` at the net-next
pin `d61ae230f2f0` (the scan's pin); the function's IR regenerated
exactly as the driver builds it (`clang -O0 -disable-O0-optnone` + the
`inferattrs,sroa,mem2reg,function-attrs` passes + the kernel rules) and
the diagnostic reproduced in isolation.

## The code

`netdev_rx_queue_reconfig` allocates two buffers (`new_mem` `:114`,
`old_mem` `:118`), hands them to driver callbacks, and on the
`!netif_running` path **swaps** them (`:141`) so that the unwind naming
stays uniform; the success path then does
`ndo_queue_mem_free(dev, old_mem); kvfree(old_mem); kvfree(new_mem)`
(`:144-147`) with the error unwind freeing each buffer once
(`:159-173`).

## The IR (regenerated, `/tmp/rxq/final.ll`)

```llvm
836: %.0119 = phi ptr [ %.0122, %128 ], [ %.0121, %131 ]   ; "old_mem" post-swap
837: %.0118 = phi ptr [ %.0121, %128 ], [ %.0122, %131 ]   ; "new_mem" post-swap
840: call void %134(ptr %0, ptr %.0119)                     ; ndo_queue_mem_free(old_mem)
841: kvfree(%.0119)
842: kvfree(%.0118)                                          ; <- the reported double free
```

`%.0122` is `old_mem`'s root (`%100`, the `:118` kvzalloc, merged
through its null check at `:774`), `%.0121` is `new_mem`'s. The two
phis' predecessor maps are **inverses** of each other — that is what a
`swap` compiles to. Per path the code is correct: on the running path
(`%128`, no swap) `kvfree(%.0119)` frees `old_mem` and `kvfree(%.0118)`
frees `new_mem`; on the swapped path (`%131`) the roles exchange. Root
`%100` is freed exactly once on each path.

The checker reads the phis as independent may-sets: `%.0119` may be
`%.0122` (running) and `%.0118` may be `%.0122` (swapped) — so `%.0122`
"may be freed by both kvfrees" — and the double free fires. The
exclusivity (if `%.0119` is `%.0122` then `%.0118` is `%.0121`) is
exactly what the lattice loses.

## Verdict and the checker material

Family-FP, checker-side: the swap either-or. This is the same shape as
the lockd double-lookup rows (two loads of the same field, either-or
through a compare) and now has its kernel instance at full IR evidence.
Candidate K-item: **swap-pair recognition** — when two phis at a merge
have inverse predecessor maps over the same two values, a free of one
and a free of the other cannot both free the same root on one path.
The `%.0118` name in the row (a phi, not the root) is the lattice's
tell.

The sibling row `netdev_rx_queue.c:183` (E0003,
`netdev_rx_queue_restart` passing `&qcfg` as both `qcfg_old` and
`qcfg_new`) is the param-mutability family: the reconfig only reads the
configs (they flow to driver callbacks), and `restart` passing one local
to both is safe by construction.

## What I may have wrong

- The two indirect callbacks (`ndo_queue_mem_free`, the `%134` call) are
  modeled as opaque; if a driver's `ndo_queue_mem_free` frees the _passed
  pointer itself_ (rather than driver internals), the kvfrees that
  follow would be genuine double frees — the in-tree drivers
  (netdevsim, mlxnse) were not audited for this; the struct
  (`ndo_queue_mem_free(struct net_device *, void *mem)`) and the
  kvzalloc'd buffers being freed by kvfree in the same function make
  the internals-only reading the natural one.
- The IR walk above is the regenerated unit at the pin's line table; the
  scan's own file was not diffed against it (same inputs, same passes —
  the reproduced diagnostic and line `:147`/`:842` match).
