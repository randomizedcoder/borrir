# The NFS retry loops: iteration-indexed correlation, IR-confirmed

Two functions, seven rows, one mechanism — and a mechanism that is
**not** the lockd partition pair: the mixing happens in a loop-head
join, where one back-edge carries different values on different
iterations. The K-item from
[kernel-lockd-double-lookup.md](kernel-lockd-double-lookup.md) would
not clear these rows; they belong to a separate family.

| row                                 | function                 | IR names (report)  |
| ----------------------------------- | ------------------------ | ------------------ |
| `fs/nfs/nfs4file.c:181:8` E0008     | `__nfs4_copy_file_range` | `%.175`            |
| `fs/nfs/nfs4file.c:184:2` E0002     | `__nfs4_copy_file_range` | `%.2` (root `%63`) |
| `fs/nfs/nfs4file.c:189:1` E0007 ×2  | `__nfs4_copy_file_range` | `%63`, `%88`       |
| `fs/nfsd/nfs4xdr.c:3020:8` E0008 ×2 | `nfsd4_encode_pathname4` | `%.0`, `%167`      |
| `fs/nfsd/nfs4xdr.c:3021:2` E0002    | `nfsd4_encode_pathname4` | `%.0` (root `%53`) |

Verdict: **family-FP**, the loop-join family. (The leads entry listed
only the E0002+E0008 on nfs4file; the function has two more rows, the
E0007 pair — covered here.)

## `__nfs4_copy_file_range` — the retry loop with an opaque re-guard

Source `fs/nfs/nfs4file.c:159-188`: on inter-server copy, allocate
`cn_resp` (`:163`), call the copy, `out: kfree(cn_resp)` (`:184`), and
on `-EAGAIN` `goto retry` (`:187`). The second iteration re-enters the
same `!nfs42_files_from_same_server(...)` guard; if the guard again
takes the inter branch, `cn_resp` is reassigned (`:163`) before any
use.

The IR (driver-identical regeneration, `/tmp/lockd-ir/`): the loop
head `%35` (the `retry:` landing) carries `%.073`/`%.074`/`%.077`/
`%.078` — after the first iteration's `out:` kfree, `%.077` is the
**freed** root and `%.074`/`%.078` are the stale `nss`/`cnrs` GEPs
into it. At the pre-call merge (`.ll` block `%105`):

```
%.175 = phi ptr [ %.074, %35 ], [ %103, %102 ]   ; nss: stale GEP or fresh
%.179 = phi ptr [ %.078, %35 ], [ %104, %102 ]   ; cnrs: ditto
%.1   = phi ptr [ %.073, %35 ], [ %.077, %102 ]  ; cn_resp: NULL or freed
call nfs42_proc_copy(..., %.175, %.179, ...)     ; E0008 at :181
...
%.2 = phi ptr [ %.1, %105 ], [ %.077, %101 ]    ; cn_resp at out:
kfree(%.2)                                       ; E0002 at :184
br -EAGAIN → %110 → %35                          ; the back-edge
```

The checker's reading: `nfs42_proc_copy` may receive a pointer into
freed memory, and the `kfree` may free an already-freed root. The
truth: the stale values reach a use only if the second iteration
takes the **same-server** path (skipping the reassignment) — and
`nfs42_files_from_same_server(file_in, file_out)` is a pure function
of a loop-invariant file pair, so after an inter-server iteration the
same-server path is unreachable. The guard is opaque from IR: the
predicate is an external call with the same arguments, and the
checker cannot prove it stable across calls.

The E0007 pair names `%63` and `%88` — the two arms of the one
`kzalloc_obj` statement at `:163` (the constant-size arm and the
generic arm, both owned via clang's `noalias` — the kernel's
`__malloc` attribute — not, as first written, "modeled by the
rules"; see
[kernel-net-dev-rows.md](kernel-net-dev-rows.md)), so each
arm gets its own report. Every reachable inter-path exit passes
through the `out:` kfree; the leak claims ride the same unreachable
same-server-flip path.

## `nfsd4_encode_pathname4` — the realloc growth loop

Source `fs/nfsd/nfs4xdr.c:2985-3025`: `components` starts NULL, the
collect loop grows it with `krealloc` every 16 components
(`:2987-2990`, `if (!new) goto out_free; components = new;`), and the
unwind walks it (`dput(components[--ncomponents])`, `:3019-3020`,
`kfree(components)` `:3021`).

The IR: the loop head `%18` is the whole mechanism —

```
%.0 = phi ptr [ null, %17 ], [ %.0, %33 ], [ %.1, %86 ]   ; components
```

- `%33` back-edge: no growth — `components` carries itself
- `%86` back-edge: growth — `krealloc` freed the old root and
  `components = new` replaced it (the store feeding `%.1`)

`%.1` at the head can only be the current buffer; the freed root
`%53` (the first growth's result, `krealloc_node_align_noprof`,
`.ll` call at the collect loop) is in `%.0`'s may-set only through
the no-growth paths — the paths where it was not freed. The join
makes the two facts independent: `%.0` may be `%53` (true on early
iterations) and `%53` may be freed (true on later iterations), so the
unwind's `%167 = GEP %.0, %166` (`:3020`) and `kfree(%.0)`
(`:3021`) read as possibly-freed / double-free. No single path does
both: the growth edge that frees `%53` is the same edge that removes
it from the variable.

## The mechanism, and why it is not the partition pair

The lockd trio's property is **per-edge** disjointness at one merge
block: on each incoming edge, the root is in at most one of the two
phis, so a per-edge-aware checker could verify it locally. Here the
correlation is **iteration-indexed**: the back-edge is one edge that
carried `%53` on iteration 5 and the fresh buffer on iteration 21. A
correlated-phi K-item keyed on edge maps cannot see this; the
families are related (both lose path/iteration correlation in a
join) but need different treatments:

1. **nfsd4xdr sub-shape**: the free and the reassignment are on the
   same edge (`krealloc` + `components = new`) — a "reassignment
   retires the stale flow" principle would clear it; PR #3's
   failed-realloc work (`1c650a9`) is adjacent machinery.
2. **nfs4file sub-shape**: the reassignment is guarded by an
   opaque same-args predicate — clearing it soundly needs either a
   purity assumption (documented corpus flag, like
   `--assume-external-reads`) or it stays a lead.

The honest consequence: only sub-shape 1 is K-item material today.
Sub-shape 2 would be a corpus-flag decision, not a checker rule, and
that decision is the user's to make — nothing here posts anything.

## What I may have wrong

- The same-server-flip unreachability rests on
  `nfs42_files_from_same_server` being pure for a fixed file pair; I
  read it as a server-pointer comparison, but if any path can change
  what a file's server is mid-copy, the E0008 would be real. The
  function is small and the file pair is loop-invariant, but I did
  not audit its callees.
- The two E0007s' exact derivation through the loop I did not fully
  reconstruct (which exit path the lattice claims holds `%63`/`%88`);
  the verdict above rests on the source-level fact that every
  inter-path exit passes `out:`'s kfree, plus both arms being one
  statement. If a path exists that skips `out:` while owning a root,
  one E0007 could be real.
- `nfsd4_encode_pathname4`'s second krealloc call site (`.ll` two
  `krealloc_node_align_noprof` calls) I did not trace to its source
  line; the reported root `%53` is the first, and the second behaves
  identically by shape.
- Both units were confirmed in isolation (same names/roots as the
  scan), but the loop-head analysis above is my reading of the IR,
  not an execution: no bounded model-checking was run.
