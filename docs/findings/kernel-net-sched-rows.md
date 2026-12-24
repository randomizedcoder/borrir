# net/sched rows: the ematch/classifier/action hand-offs, eighteen rows

Three files, three functions, 18 E0007 rows — all the container
hand-off, family-FP, three publish variants. Reproduced in isolation
(netlink compile DB, driver-identical; IR at `/tmp/lockd-ir/`).

## `em_text.c:106` ×6 — `em_text_change`

One statement, six roots: `tm = kmalloc_obj(*tm)` (`:90`) — the
`_kmalloc_noprof` inline's three arms (`__kmalloc_large_noprof`,
`__kmalloc_cache_noprof`, `__kmalloc_noprof`, slab.h `:988`/`:991`/
`:995`) × two inline paths, all `noalias` (the kernel's `__malloc`),
so 2–6 roots per alloc statement depending on the arm structure —
the dev.c note's "two arms" is the common case, this is the
three-arm one. The publish is `m->data = (unsigned long) tm` (`:105`)
with `m->datalen = sizeof(*tm)` (`:104`) — the ematch protocol's
container field is an **integer**, so the ownership store cannot name
the root at all (the tagged-`xchg` story's cousin: provenance
destroyed by the store's type, not by arithmetic). `em_text_destroy`
(`:108-113`) frees it: `textsearch_destroy(EM_TEXT_PRIV(m)->config)`
then `kfree(EM_TEXT_PRIV(m))`. The `ts_conf`
(`textsearch_prepare`, `:70-71`) rides inside `tm->config` (`:99`) —
one container, two ownership layers.

## `cls_api.c:970` ×6 — `tcf_chain0_head_change_cb_add`

Same statement shape: `item = kmalloc_obj(*item)` (`:936`), six
roots. Publish: `list_add(&item->list, &block->chain0.filter_chain_list)`
(`:949` when no chain0 exists yet, `:962` after creating it) — the
`list_add` hand-off (K5's list backlink). Freed at
`tcf_chain0_head_change_cb_del`: `list_del` `:985`, `kfree(item)`
`:988`.

## `act_api.c:855` ×6 — `tcf_idr_create`

Three statements, two roots each (`pcpu_alloc_noprof` pairs):
`p->cpu_bstats` (`:815`), `p->cpu_bstats_hw` (`:818`), `p->cpu_qstats`
(`:821`) — stored into the action object's fields. The container
itself is handed to the caller through the out-param `*a = p`
(`:841`), which is why `p`'s own `kzalloc(ops->size)` (`:804`) is
**not** among the roots — a direct store through a param out-slot
names the hand-off. Freed at action teardown
(`act_api.c:117-119`) and on this function's error unwind
(`:847-851`).

## The pattern, stated once

The six-roots-per-statement arithmetic (inline arms × inline paths)
is now confirmed across three files; a K5 fix must expect it. The
three publish variants add to dev.c's four: integer-typed container
field (`(unsigned long) tm`), `list_add`, out-param store of the
container. Everything the checker needs is in the existing families
— none of the eighteen rows is a lead.

## What I may have wrong

- The teardown anchors are source reads (`em_text_destroy`, the del
  path, `act_api.c:117-119`); I did not audit every unregister path
  that reaches them.
- The arm-count reading (3 arms × 2 paths) is from the dbg anchors
  decoded in the IR; I did not read slab.h's inline structure line by
  line to say why two paths exist.
- `tcf_idr_create`'s `kzalloc(ops->size)` being root-free I explain
  by the `*a = p` store; if `a` were read-only in some caller's
  contract the story would differ — the out-param reading is from
  the call shape.
- These files' other scan rows (E0004 `@.str.N`, E0003/E0006 pairs)
  are the recorded K6 families, not re-read here.
