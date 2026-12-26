# ss.c: the follow-request store, freecon wrappers, and the render pool

**Status:** read 2026-12-24 (D4 of [net-dig-plan.md](net-dig-plan.md));
every non-`@.str` row in `ss.c` is closed by this note. No kernel- or
tool-bug lead survives; two rows sharpen known families.

**Found:** the iproute2 scan (`misc/ss.c`, borrIR `kernel-field-flag`
`b026d0c`): 62 rows — 1 E0005 (`handle_follow_request:5109`), 6 E0007
(`user_ent_hash_build_task:637` ×2, `parse_hostcond:2442`,
`tcp_show_info:3158` ×2, `main:5845`), the rest E0003/E0004/E0006
aggregates and the `@.str.N` family deferred to D5.

**Code checked:** `misc/ss.c`, `lib/selinux.c`, `include/selinux.h` at
the checkout `ee771593` (the parser-relevant sources are byte-identical
to the scan pin `a6af1156c9ae`); the `misc/ss` build of 2026-12-14.

## `handle_follow_request:5109` (E0005) — family-FP, single reader

`f->rth_for_killing = &rth2;` stores a frame-local `rtnl_handle` into
the global `current_filter` (declared `ss.c:366`; `f` is passed as
`&current_filter`). The field has exactly one reader —
`generic_show_sock:5051` (`inet_arg.rth = inet_arg.f->rth_for_killing`),
invoked only as the `rtnl_dump_filter` callback at `:5114`, i.e. inside
the storing frame. Unlike `netlink_dump`'s extack (D1), the field is
**never cleared** — after return, `current_filter.rth_for_killing`
dangles — but no code reads it later (grep is exhaustive: `ss.c:262`,
`:5051`, `:5109`, `:5120-5121`), and a re-entry overwrites it before
the reader can run again. Verdict class: the genl member of D1's
family — _never read while stale_. It is one `f->rth_for_killing =
NULL;` away from D1's revoking-store shape; that line is a
defensive-hygiene improvement, not a bug fix.

## The six E0007 rows — three families, one real (already D3)

| row                               | verdict             | why                                                                                                                                                                                                                                                                                                                                        |
| --------------------------------- | ------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `parse_hostcond:2442`             | **real leak**       | D3's finding — [iproute2-ssfilter-parse-leaks.md](iproute2-ssfilter-parse-leaks.md)                                                                                                                                                                                                                                                        |
| `user_ent_hash_build_task:637` ×2 | opaque free-wrapper | `task_context = strdup(no_ctx)` (`:578`, `getpidcon` returns −1 in the no-selinux stub) and `sock_context` (`:617`) are freed by `freecon()` (`:585/:632/:635`) — an unresolved external that is a two-line wrapper around `free()` (`lib/selinux.c:11`). From this translation unit nothing frees them; the checker has no cross-TU model |
| `tcp_show_info:3158` ×2           | render pool         | the rows point at `out()`'s buffer chunks (`buf_chunk_new`, `ss.c:988`): allocated inline, freed by `buf_free_all()` (`ss.c:1176`) at the render points (`ss.c:1394`, `:5073`, `:5842`) — pool ownership, freed by a distant consumer                                                                                                      |
| `main:5845`                       | exit-of-main        | whatever `%141` is, it is live at `main`'s return — after `user_ent_destroy()` (`:5836`), `render()` (`:5842`, which frees the pool). Process teardown reclaims it; the row is the checker flagging an allocation live at exit of `main`, where freeing is ceremony                                                                        |

## The aggregate rows — K6's shapes, one real

`ssfilter_bytecompile`'s five E0006 rows (`:1975/:1983/:2062/:2079`) are
the cursor-walk over the compiled bytecode in the function D3 already
verified leaks — same function, different family (the E0006s are the
borrow-vs-cursor aggregate idiom, the E0007 evidence is the leak).
`mptcp_subflow_info`'s seven rows (`:2923-2935`, `%.0`–`%.6`) are the
SROA-split of one aggregate: seven field accesses under a live loan.
`find_port:2249`, `inet_addr_print:1752`, `parse_hostcond:2377`,
`sock_state_print:1474`, `tcp_timer_print:2766` are the same idiom at
lower concentration. All K6 (`docs/kernel-checker-plan.md`), family.

## What I may have wrong

- `%141` in `main` was not decomposed to an allocation site; the
  exit-of-main classification is from the structure (everything with a
  real free got it: `user_ent_destroy`, `render`), not from reading the
  IR value.
- The freecon rows assume the no-selinux stub is what the DB build
  links — the DB entry has no `-DHAVE_SELINUX` and no `-lselinux`, and
  `lib/selinux.c` is the only implementation in the tree, so the
  assumption is direct, but the _runtime_ binary was not run under the
  selinux-enabled config.
- `handle_follow_request`'s re-entry argument covers `ss -K` runs that
  issue multiple follows; I did not enumerate the callers beyond
  `main`'s one call site.
