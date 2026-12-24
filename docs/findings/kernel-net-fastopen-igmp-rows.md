# fastopen and igmp rows: xchg and tomb-head publishes, twelve rows

The last two concentration files — twelve E0007 rows, all the
container hand-off, family-FP, two more publish variants. Lines
cited at the scan's net-next pin (`d61ae230f2f0`, v7.4-rc5).
Reproduced in isolation (netlink compile DB, driver-identical).

## `tcp_fastopen.c:179` ×6 — `tcp_fastopen_reset_cipher`

One statement, six roots (the `_kmalloc_noprof` inline's three arms ×
two paths, all `noalias`): `ctx = kmalloc_obj(*ctx)` (`:151`).
Publish: `xchg(&q->ctx, RCU_INITIALIZER(ctx))` (`:168`) or
`xchg(&net->ipv4.tcp_fastopen_ctx, ...)` (`:171`) — **the untagged
`xchg` variant** of net-sysfs's tagged-pointer story: the atomic
exchange is the store the ownership model cannot name. The displaced
context is freed deferred (`call_rcu(&octx->rcu,
tcp_fastopen_ctx_free)` `:176`, the callback at `:117`); the new one
lives in the socket's or net's field until the next reset.

## `igmp.c:2260` ×6 — `sf_setstate`

One statement, six roots: `dpsf = kmalloc_obj(*dpsf, GFP_ATOMIC)`
(`:2248`), inside the `for_each_psf_mclock` loop. Publish: the
tombstone list head — `rcu_assign_pointer(pmc->tomb, dpsf)`
(`:2255`) after linking `dpsf->sf_next` to the old head (`:2253`) —
the plain-store-with-release variant (dev.c's #4). The tomb is
drained by `ip_mc_clear_src` (`:2336`, detaches at `:2342`) and
records are freed through it; replaced tombstones go via
`kfree_rcu(dpsf, rcu)` (`:2231`).

`sysctl_net_ipv4.c:363` ×6 — `proc_tcp_fastopen_key` — rides the
same mechanism (the cipher reset through the sysctl write path); it
is the fastopen row's caller-side sibling, same verdict.

## The concentration queue, closed

With this note the E0007 concentration list is fully read:
`net-sysfs.c` (RPS, tagged `xchg`), `devmem.c` (registry),
`dev.c` (four variants), `em_text.c` (integer-typed field),
`cls_api.c` (`list_add`), `act_api.c` (out-param container),
`tcp_fastopen.c` (`xchg`), `igmp.c` (tomb head). Eight files, seven
publish variants, one family — the container hand-off — and its
checker-side item is K5, already recorded. The
2–6-roots-per-statement arithmetic (inline arms × inline paths,
`noalias` from the kernel's `__malloc`) is confirmed across all of
them.

## What I may have wrong

- The teardown anchors (`tcp_fastopen_ctx_free` `:117`,
  `ip_mc_clear_src` `:2336`) are source reads; the socket teardown
  paths that reach them were not audited.
- `proc_tcp_fastopen_key`'s six rows share the mechanism by call
  graph, not by IR reproduction — its own unit was not rebuilt.
- igmp's tomb lifecycle (add in `sf_setstate`, drain in
  `ip_mc_clear_src` and the query paths) I read only at the anchors;
  a full tomb audit was not done.
