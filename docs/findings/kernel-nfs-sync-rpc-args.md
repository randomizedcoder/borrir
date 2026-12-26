# The NFS sync-RPC args: eight E0005 rows, three sub-shapes

The leads entry sampled these safe; this read confirms each site. All
eight rows are **family-FP**, and the eight list.h:174 E0005 rows in
the same report are a different family (the list backlink, K5's
material, not covered here).

| row                             | function                | sub-shape |
| ------------------------------- | ----------------------- | --------- |
| `fs/nfs/nfs3proc.c:580:26`      | `nfs3_proc_symlink`     | 1         |
| `fs/nfs/nfs4proc.c:5294:28`     | `_nfs4_proc_symlink`    | 1         |
| `fs/nfs/nfs42proc.c:63:16`      | `_nfs42_proc_fallocate` | 2         |
| `fs/nfs/nfs42proc.c:64:16`      | `_nfs42_proc_fallocate` | 2         |
| `fs/nfs/nfs42proc.c:1288:16`    | `_nfs42_proc_clone`     | 2         |
| `fs/nfs/nfs42proc.c:1289:16`    | `_nfs42_proc_clone`     | 2         |
| `net/sunrpc/rpcb_clnt.c:423:16` | `rpcb_register_call`    | 2         |
| `fs/nfsd/nfssvc.c:945:20`       | `nfsd`                  | 3         |

## Sub-shape 1 — stack page into a heap request freed in-frame

`nfs3_proc_symlink` (`:580`): `data->arg.symlink.pages = &page` —
the stack `page` stored into the heap `nfs3_createdata`
(`nfs3_alloc_createdata`). `_nfs4_proc_symlink` (`:5294`) is the
same with `nfs4_createdata`. Both requests run synchronously
(`nfs3_do_create` `:321` / `nfs4_do_create` `:5235` through
`nfs4_call_sync` `fs/nfs/nfs4proc.c:1184` → `rpc_call_sync`) and are
freed before return (`nfs3_free_createdata` `:432` /
`nfs4_free_createdata` `:5271`). The stored stack pointer dies with
its container — D4's render-pool shape (the tcp_show_info
`buf_chunk_new` family), E0005-side.

## Sub-shape 2 — stack args into a caller-provided `rpc_message`

`_nfs42_proc_fallocate` (`:63-64`) and `_nfs42_proc_clone`
(`:1288-1289`): `msg->rpc_argp = &args; msg->rpc_resp = &res` where
`msg` is a **parameter** — from the callee alone the store escapes
into unknown memory. The callers hold `msg` on their own stacks
(`nfs42_proc_fallocate` `:141`, `nfs42_proc_clone` `:427`,
`struct rpc_message msg = {...}`) and the call chain bottoms out at
`rpc_call_sync` (`nfs4_call_sync` `:81`/`:485`/`:710`/`:829`) —
synchronous, no retention. `rpcb_register_call` (`:423`) is the same
shape with `&result`: `rpc_call_sync(clnt, msg, flags)` `:425`.

A single-TU checker cannot clear these: the store fires before any
call, into a param-derived location whose stackness only the caller
knows. Interprocedural, or a param annotation — not a K-item; the
harness-rules concern.

## Sub-shape 3 — per-thread object into the per-thread request

`nfsd` (`:945`): `rqstp->rq_private = &ntli` — the stack
`nfsd_thread_local_info ntli` (`:929`) stored into the per-thread
`svc_rqst`. The main request loop (`:950`+) runs on this thread
inside this frame; `rq_private`'s readers are the request-processing
path on the same thread, and the request dies with the thread. The
author's `static_assert(sizeof(...) < 256)` (`:943`) shows the
stackness is deliberate. Reader-confined-to-frame — D6's
flush-buffer family, third witness shape already recorded there.

## The unifying fact and what it means for the checker

Every read of every stored stack pointer happens inside the storing
frame — the synchronous call chain runs within it, the per-thread
loop runs within it. The per-store escape model cannot see the
confinement; that is the family's checker-side fact. But no new K-item
is needed: sub-shape 1's shape (container dies in-frame) and
sub-shape 3's (reader confined) already have their K-item candidates
recorded at D4 and D6; sub-shape 2 is interprocedural and stays a
harness-rules concern. The read closes all eight rows.

## What I may have wrong

- Sub-shape 1 rests on the request being freed on every exit;
  `nfs3_proc_symlink`'s `out:` frees (`:432`), and I read the nfs4
  twin the same way, but did not enumerate every goto path in either.
- Sub-shape 2 rests on the callers' `msg` being stack; I checked
  `nfs42_proc_fallocate` and `nfs42_proc_clone`, not every caller of
  `rpcb_register_call` (its callers pass `&msg` built in-frame in
  `rpcb_getport_async`'s synchronous fallback paths — sampled, not
  enumerated).
- Sub-shape 3: if any `rq_private` reader runs off-thread (a workqueue
  handed the request), the row would be real; I read the svc loop's
  thread confinement but did not audit `svc_recv`'s internals.
- The E0005s fire at the store, so `--assume-external-reads` and the
  `rpc_call_sync` rules do not change these rows either way.
