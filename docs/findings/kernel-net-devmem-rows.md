# devmem.c rows: the registry hand-off, nine rows

The first of the E0007 concentration reads (`devmem.c` first by the
async/callback ordering). All rows in the file close family-FP; none
is a lead.

| row                                                                             | check                                             | family                      |
| ------------------------------------------------------------------------------- | ------------------------------------------------- | --------------------------- |
| `net/core/devmem.c:520:1` E0007 ×6                                              | roots `%528`/`%550`, `%584`/`%606`, `%637`/`%659` | container/registry hand-off |
| `net/core/devmem.c:367:2` E0004 `@.str.3` (`net_devmem_bind_dmabuf`)            | K6 constant-global                                | already recorded            |
| `net/core/devmem.c:66:2` E0004 `@.str.44` (`net_devmem_dmabuf_binding_release`) | K6 constant-global                                | already recorded            |
| `net/core/devmem.c:488:8` E0003 (`xa_alloc_cyclic`)                             | param-mutability                                  | same family as rxq `:183`   |

Reproduced in isolation (driver-identical regeneration from the
netlink compile DB, the 11-rule `kernel.json`; IR at
`/tmp/lockd-ir/`) — same six roots, same line, plus the E0004/E0003
rows the scan also carries.

## The six E0007: three statements, two arms each

The roots are `__kvmalloc_node_noprof` calls — three source
statements, each emitting the kvmalloc macro's two arms (the size
check picks one at -O0's faithfulness):

- `binding->tx_vec = kvmalloc_objs(...)` (`:285`) → `%528`/`%550`
- `binding->freelist = kvmalloc_objs(...)` (`:293`) → `%584`/`%606`
- `binding->area.niovs = kvzalloc_objs(...)` (`:299`) → `%637`/`%659`

The `binding` itself (`kzalloc_node`, `:224`) is **not** among the
roots: it is returned (`:350`), and returning an owned root transfers
it. The three arrays are stored into the binding's fields and never
freed in this function — the checker keeps them frame-owned at the
`return binding`, hence the leak claim.

The truth: the binding is registered in the global xarray
(`xa_alloc_cyclic(&net_devmem_dmabuf_bindings, ..., binding, ...)`,
`:341`) and `list_add`'d into the socket's list (`:346`); teardown is
refcounted — `percpu_ref` release → `schedule_work` →
`__net_devmem_dmabuf_binding_free` kvfree's all three arrays
(`:76`, `:86`, `:87`) and the binding. The same registry-hand-off
family as net-sysfs's RPS rows and devlink's `dpipe_header_add`; the
error paths (the `err_free_*` unwinds, `:353`+) do free in-frame,
which is why only the success path leaks per the lattice.

The checker-side fact (unchanged from the family's other instances):
a root stored into a field of an object that is itself handed off and
returned stays frame-owned in the model. K5's container hand-off is
the recorded item; devmem adds the kvmalloc-two-arms wrinkle (each
statement reports twice) — a fix must expect paired roots.

## The E0003: the xarray id-out-param

`xa_alloc_cyclic(&net_devmem_dmabuf_bindings, &binding->id, binding,
xa_limit_32b, &id_alloc_next, GFP_KERNEL)` — borrir reads `&binding->id`
and `binding` as aliasing arguments to a call that may write both
(`%761` and `%.0455` both alias `%153`). The alias is real and
deliberate: the xarray writes the allocated index into `binding->id`
while storing `binding`. One writer, sound C — the param-mutability
family, the same shape as the rxq note's sibling `:183` E0003.

## The two E0004

`@.str.3` (`:367`, `NL_SET_ERR_MSG`'s format path in
`net_devmem_bind_dmabuf`) and `@.str.44` (`:66`, the WARN in
`net_devmem_dmabuf_binding_release`) are the D5 mechanism: constant
globals into may-write params of unmodeled externals. The K6 refiner
(writing a string literal is UB in C, so constant-global-rooted args
are exempt from the call's write model) is the recorded fix candidate;
these two rows ride it.

## What I may have wrong

- The teardown path I read as the arrays' owner
  (`__net_devmem_dmabuf_binding_free`); if any registration path
  forgets the put (e.g. `list_add` without a matching unbind), a
  leak would be real — I did not audit the netlink unbind path's
  refcount balance.
- The two-arm reading of each kvmalloc statement is from the IR call
  sites (three dbg anchors); I did not verify the macro's expansion
  source line-by-line.
- The E0003 verdict (one writer) assumes `xa_alloc_cyclic`'s
  documented behavior — writing `*id` and storing the entry; its
  internals were not audited.
- `net/core/net_test.c:1813` E0005 in the same file's neighborhood is
  the KUnit fixture row, already closed in the leads table; not
  re-read here.
