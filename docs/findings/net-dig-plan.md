# Deep-dive plan: the networking leads

The leads the corpus work says to read first, ordered: `netlink_dump`'s
extack store, `arpd` (out of the corpus's failed list), and the iproute2
rows (`ssfilter`'s bison family, `ss`, `devlink`, the global-filter
family). This plan is the record's ([README.md](README.md)) execution
order for the net-lead queue in [leads.md](leads.md); NFS and the
`netdev_rx_queue_reconfig` E0002 stay where they are until these are
done.

Ground rules, as everywhere in this record: read at the pin
(kernel `v7.4-rc4 b6a9fa34ce41` = `~/Downloads/linux`, iproute2
`a6af1156c9ae` = the compile DB's pin, an ancestor of the local
checkout `ee771593`); every claim at `file:line`; a lead closes only
with a written note ([README.md](README.md) anatomy) or a named family
row in [scans.md](scans.md); postings go through xtcp2's
`docs/netlink/upstream/`; net-next and torvalds HEAD are re-checked
before anything is posted.

## D1 — `netlink_dump`'s `cb->extack` (kernel, E0005)

The row: `net/netlink/af_netlink.c` (report cites `:2364`, the store is
`:2358` at the pin — the note re-derives the line-table attribution),
`cb->extack = &extack` — the address of a frame-local `extack` stored
into the heap `nlk_cb`, cleared at `:2371` (`cb->extack = NULL`) in the
same frame.

**What is already anchored (2026-12-24):**

- The store was born scoped: `4a19edb60d02` (David Ahern, 2018-10-07,
  "netlink: Pass extack to dump handlers") adds the store and the clear
  together. No commit since touches `cb->extack` in `af_netlink.c`
  (`git log -S` both strings).
- There is a second store of the same shape in the same file:
  `__netlink_dump_start`'s `cb->extack = control->extack` (`:2465`,
  cleared `:2467`), from `5ab8c41cef30` ("netlink:
  support extack in dump ->start()"). Not in any report row: the caller's
  `control` is the _caller's_ frame, so that store is not a stack escape
  of this frame — but the note reads it to say so.
- The scoped-extack-into-heap-object shape is an idiom across `net/`:
  `sch_taprio.c:1571/1594` (store, then clear), `cls_api.c:803`
  (`bo->extack = extack`), `act_api.c:185` (`fl_action->extack`),
  `nf_tables_offload.c:198` (`common->extack`). Which of these clear —
  and on which paths — is the family's real question, and it is a better
  question than one site.

**The reads:** (a) every path between store and clear in
`netlink_dump` (the source admits no early return between `:2358` and
`:2371` at this pin — assert it against the block, and re-derive why the
IR's line table says `:2364`); (b) the same for the `->start()` store;
(c) the four `net/` siblings above: where each clears, and what happens
on their error paths (`tcf_block_offload` and the taprio offload are the
interesting ones — a failed offload that leaves `extack` pointing at a
caller frame); (d) can a registered dump handler _stash_ `cb->extack`
beyond the call (grep for `->extack =` and `extack)` in the dumpit
implementations); (e) lore over NNTP for `netlink_dump` extack or
UAF reports, the way BN1/BN2 did; (f) net-next HEAD.

**The verdict shape:** if no path leaves any of these set, this is
family-FP — "a stack pointer stored into a heap object for the duration
of one call" — and the family is K-item material: borrIR's E0005 fires
on the store alone; the revoking store before return is the family's
witness. If any path _does_ leave one set, that is a kernel bug and the
xtcp2 posting workflow starts.

Deliverable: `kernel-netlink-dump-extack.md`. Gate: every store site in
the family answered with a path citation, the lore result recorded, and
the note's "what I may have wrong" filled in honestly.

## D2 — `arpd`: the last iproute2 file out of the corpus

`misc/arpd.c` is one of the 22 failed files (`db_185.h` not found); it
is the corpus's only networking _daemon_ — 1996-era Kuznetsov code, a
fork/signal/sweep loop with a DBM neighbor cache — and unscanned.

**What is already anchored:** db 5.3.28 ships the 1.85 compat header;
`clang -fsyntax-only` over `arpd.c` is clean with
`/nix/store/hdm4bp3225nwgrcy50ra0jrqg4f8hszv-db-5.3.28-dev/include` on
`CPATH` (checked 2026-12-24).

**The run:** the iproute2 scan with a roots regex matching
`misc/arpd.c` alone, `CPATH` = db-5.3.28-dev + glibc-2.40-224-dev, and
the report recorded into [scans.md](scans.md) (the failed-22 row becomes
21 glibc-vector + 0, and arpd's row count joins the inventory). Then
the read: `arpd.c`'s cache entries, the DBM handles, the alarm-driven
sweep, and every E0007/E0005 row at source. The daemon's lifetime shapes
(cache insert/delete, sweep, SIGTERM) are exactly what its age predicts
has not been audited.

Deliverable: arpd's rows in [scans.md](scans.md) +
[leads.md](leads.md), one note if any row survives the read. Gate:
`failed=0` for the arpd-only run, every row classified.

## D3 — the bison family's one honest look: `ssfilter` (67 rows)

`ssfilter.tab.c`'s `yyparse` (26 E0007, 1 E0002) and
`emp_ematch.tab.c`'s `ematch_parse` (39 E0008, 1 E0002, 3 E0007) — the
generated-parser mass. iproute2 has had real leaks in exactly this code,
so the family is not closed on shape alone.

**What is already anchored:** `misc/ssfilter.y` (369 lines) has **no
`%destructor` and no frees** — the grammar's semantic values (the filter
blobs `ss` builds) have no error-path release. The grammar's history is
fixes to _semantics_ (`6495bca9` "ssfilter: Fix for inverted last
expression"), none to lifetime.

**The decisive test:** a userspace run, cheaper than any VM: build (or
use the local checkout's) `ss`, and run bad filter expressions that
parse part-way then fail (`ss '( sport = :1000 and sport'`,
`ss '( dport and'`, the truncated ones) under valgrind — error-path
leaks show directly. Then the good-filter path: does `ss` free the
parsed tree after use (read `ssfilter_parse`'s caller in `ss.c` and the
`expr_free`-equivalents, if any exist)? Then `ematch_parse`'s sibling
read in `tc`.

**The verdict shape:** a real error-path leak is an iproute2 posting
(the fix belongs in `ssfilter.y` — `%destructor` or an explicit free in
the wrapper — never in the generated `.tab.c`); the merge-lattice
double-free claims (`:1632`, `:1635`) are likely the either-or family
and close as checker-side.

Deliverable: `iproute2-ssfilter-parse-leaks.md` (or the family closure in
[scans.md](scans.md) if the valgrind run is clean and the sources read
safe). Gate: all 67 rows classified with the valgrind evidence attached.

## D4 — `ss.c`'s rows (E0005 + E0007 ×6)

`handle_follow_request` (`:5109`, E0005 — stack pointer into the
follow-filter context) and the six E0007s. Read at `a6af1156c9`:
`handle_follow_request`'s follow-callback registration, and the six
leak rows by function (the dump-time allocations `ss` makes for its
buffer pools are the likely family — `buf_free_all` at `ss.c:1176`
exists, which suggests the pools _are_ freed and the rows are merge
artifacts; say so or not with citations).

Deliverable: rows classified in [leads.md](leads.md). Gate: every row
lead-or-family with a citation.

## D5 — `devlink.c`'s rows (E0007 ×5, the `@.str.N` concentration)

One read of `devlink.c`'s `@.str.N` mutation sites names the family for
the single biggest E0004 file (230 of 3,174 rows) — the static string
buffers mutated in place (`getenv` overwrites, tokenizers). The five
E0007 rows read by function. If the `@.str` mechanism is what the whole
E0004 family rides on, this read is the K6 evidence for it; the note
says so with the site citations.

Deliverable: family evidence in [scans.md](scans.md) (the K6 anchor),
plus the five E0007 rows classified. Gate: the `@.str.N` mechanism
written down once, with three example sites.

## D6 — the global-filter family (four E0005 rows)

`ipaddr_flush` (`ipaddress.c:1997`), `iproute_flush` (`iproute.c:1762`),
`do_show_or_flush` (`ipneigh.c:609`), `tcpm_do_cmd`
(`tcp_metrics.c:457`): the stack-pointer-into-global-`filter` shape.
Expected reading: a stack filter struct stored into the tool's global
`filter` object for the duration of the flush, use bounded by the
function — family-FP with four citations. If any of them hands a _scope-
escaping_ stack pointer (the flush callbacks run after return), that is
a real iproute2 bug and the posting workflow starts.

Deliverable: family closed in [scans.md](scans.md). Gate: four `file:line`
citations, one verdict.

## Sequencing, costs, and what this plan does not cover

Order: **D1 → D3 → D2 → D4 → D5 → D6.** Progress 2026-12-24: **D1 done** —
[kernel-netlink-dump-extack.md](kernel-netlink-dump-extack.md) closes it
family-FP with the family read across `net/`, lore landed (400,000
netdev articles 2023-03 → 2026-12 walked, no dangling-extack report;
tbf May 2026 still applies the revoking store); **D3 done** —
[iproute2-ssfilter-parse-leaks.md](iproute2-ssfilter-parse-leaks.md)
verifies a real leak (ss per-run, tc linearly in batch) and opens the
posting question. **D2 done** — arpd scans clean of leads (18 functions, one E0006, the K6 aggregate idiom in `send_probe`); the db-5.3.28 recipe and the link-style DB entry note are in [scans.md](scans.md). D4 next — done the same day: [iproute2-ss-rows.md](iproute2-ss-rows.md) closes all 62 `ss.c` rows (the `:5109` E0005 is D1's never-read-stale class with no revoking store; the E0007s split into the opaque `freecon` wrapper, the render pool, exit-of-main, and D3's real leak). **D5 done** — [iproute2-devlink-rows.md](iproute2-devlink-rows.md) fixes the `@.str.N` mechanism (constant globals into may-write params; the K6 refiner — writing a string literal is UB — is sound) and closes the five E0007s as container hand-off. **D6 done** — [iproute2-flush-buffer-rows.md](iproute2-flush-buffer-rows.md): all four E0005s are the flush-buffer idiom, read only by dump callbacks inside the storing frame. D3 decides 67 rows with a cheap
userspace test; D2 is now mechanical (the db hunt is done) and the
user-named next; D4–D6 are read-and-close work. Every item updates
[leads.md](leads.md) and [scans.md](scans.md) in the same session as its
reads, and any checker-side family discovered (D1's revoking store, D3's
either-or merge) becomes a candidate K-item in
[docs/kernel-checker-plan.md](../kernel-checker-plan.md) — proposed
there only after the note closes it.

Not covered here, on purpose: the E0003/E0004/E0006 aggregate mass (K6
owns it), W0001 (K4), the NFS leads ([leads.md](leads.md)'s lower
queue), and `netdev_rx_queue_reconfig`'s IR walk (it stays first on
leads.md's next-reads list; this plan does not displace it — the
net-corpus items here are what the user ordered).

Estimated: D1 one session (the lore pass is the long part), D3 one
session including the valgrind matrix, D2 half (the scan) + one read,
D4–D6 together one session.
