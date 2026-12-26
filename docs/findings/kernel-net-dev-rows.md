# dev.c rows: the container hand-off, four publish variants

The largest concentration file (`net/core/dev.c`, 8 E0007 rows = four
functions × two roots each). All eight close **family-FP** — the
container hand-off — with four different publish mechanisms. The
file's other rows in the broad scan (the `@.str.N` E0004s, the
`%0 and %N both alias %0` E0003/E0006 pairs) are the already-recorded
K6 families, not re-read here.

Reproduced in isolation (netlink compile DB, driver-identical; IR at
`/tmp/lockd-ir/`) — all eight roots, same lines.

| function                             | roots         | statement                                       | publish                                                         |
| ------------------------------------ | ------------- | ----------------------------------------------- | --------------------------------------------------------------- |
| `bpf_xdp_link_attach` (`:11128`)     | `%35`/`%57`   | `kzalloc_obj(*link)` `:11088`                   | `bpf_link_prime(&link->link, ...)` `:11099`                     |
| `netdev_core_stats_alloc` (`:12281`) | `%30`/`%9`    | `alloc_percpu_gfp(...)` `:12274`                | `cmpxchg(&dev->core_stats, NULL, p)` `:12278`                   |
| `alloc_netdev_mqs` (`:12607`)        | `%112`/`%133` | `dev->pcpu_refcnt = alloc_percpu(int)` `:12502` | the store; `dev` returned `:12593`                              |
| `__netif_set_xps_queue` (`:3131`)    | `%127`/`%150` | `kzalloc(maps_sz)` `:2986`                      | `rcu_assign_pointer(dev->xps_maps[type], new_dev_maps)` `:3048` |

Every reader of the stored pointer is outside the storing frame; every
free is too — the link dies at detach (`bpf_link_cleanup` /
`bpf_xdp_link_release`), the core stats at `free_netdev`
(`free_percpu(dev->core_stats)` `:12670`), `pcpu_refcnt` at
`free_netdev` (`:12601`), the xps maps on replacement
(`kfree_rcu(old_dev_maps)` `:3107`) or `reset_xps_maps`. The loser
path of the cmpxchg frees in-frame (`free_percpu(p)` `:12279`) —
which is why only the publish path leaks per the lattice.

## The two-arms mechanism, corrected

Each statement reports **twice** because each kernel allocation macro
emits **two** `noalias` calls at -O0 — `kmalloc_obj`/`kzalloc` split
into the constant-size arm and the generic arm (`__kmalloc_cache_noprof`
/ `__kmalloc_noprof`), `alloc_percpu` into two `pcpu_alloc_noprof`
calls — and borrIR reads `noalias` (clang's rendering of the kernel's
`__malloc` attribute) as an owned allocation. This is a
**checker-model fact that supersedes an error in two earlier notes**:
the ownership of these arms does not come from the rules JSON, and
the "unmodeled fallback arm" parenthetical in
[kernel-lockd-double-lookup.md](kernel-lockd-double-lookup.md) was
wrong (its erratum is appended there). Practical consequence for K5:
a container hand-off fix must expect paired roots per statement — the
devmem note's wrinkle, now understood mechanically.

## The four publish variants, for the record

1. **external prime call** (`bpf_link_prime`) — the object goes into
   the fd/idr via an opaque call; the escape-on-call model already
   transfers the `link` itself, but the frame keeps... in this case
   the link is the root and it still reports — the primer stores
   `&link->link` (an interior pointer), and the frame-owned root
   leaves through an argument borrIR may-read: the store the model
   cannot name. Same shape as devlink's `ifname_map_alloc`
   either-or-return sibling.
2. **cmpxchg** — the atomic publish; the returned old value is
   checked, the winner's pointer lives in `dev->core_stats`. The
   net-sysfs tagged-`xchg` cousin: atomics break the ownership
   store's naming of the root.
3. **plain store into the returned object** — `pcpu_refcnt` into
   `dev`, `dev` returned. The net-sysfs `queue->rps_map` shape.
4. **rcu_assign_pointer** — a plain store with release semantics
   through a param-derived container field.

## What I may have wrong

- The teardown claims (`:12601`, `:12670`, `:3107`, the bpf link
  release) are source reads; I did not audit every unregister path
  that reaches them.
- The `bpf_link_prime` interior-pointer reading (`&link->link` into
  the primer) is from the call shape; the primer's implementation
  was not read.
- `alloc_netdev_mqs`'s `%112`/`%133` I mapped to `:12502` by size
  (`pcpu_alloc` of 4 bytes = `int`) and order; I did not decode the
  two arms' dbg anchors to the exact statement.
- The K6 rows (E0004/E0003/E0006 in this file) are assumed covered
  by the recorded families; no per-row read was done.
