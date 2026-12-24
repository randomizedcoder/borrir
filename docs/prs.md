# PR log — summary and severity

Fork-local like the findings record: this file is never PR'd upstream
itself. One section per open PR, in merge order (the branches stack;
review from #3 down). Severity is about what the PR fixes, not its
diff size:

| severity | meaning                                                            |
| -------- | ------------------------------------------------------------------ |
| critical | the checker panics, or unsoundly clears a real finding             |
| high     | a false-positive family at corpus scale (100+ rows before → after) |
| medium   | a bounded family with a named real-code witness                    |
| docs     | no behavior change                                                 |

The findings-side severities (what the scans _found_) are the findings
record's own statuses — [findings/README.md](findings/README.md).

## Summary

| PR  | branch → base               | severity | fixes                                                                          | rows (before → after)                                                                                                         |
| --- | --------------------------- | -------- | ------------------------------------------------------------------------------ | ----------------------------------------------------------------------------------------------------------------------------- |
| #3  | `kernel-leak-shapes` → main | high     | three clang shapes on the leak check (E0007)                                   | net/ipv4+6 E0007 461 → 147; NFS 905 → 241; netlink 441 → 131                                                                  |
| #4  | `kernel-err-bands` → #3     | high     | error-band guards: an alloc that lands in an `IS_ERR`-style band is not a leak | netlink canonical E0007 169 → 127                                                                                             |
| #5  | `kernel-slot-handoff` → #4  | medium   | a captured slot hands its contents off with the slot                           | `rt6_insert_exception` 2 rows; iproute2 49 → 48; netlink byte-identical                                                       |
| #6  | `kernel-frees-through` → #5 | medium   | a frees-rule argument frees what its memory holds (`destroy(&w)`)              | probe clean; NFS byte-identical (real `rsi_free` needs K2c)                                                                   |
| #7  | `kernel-field-flag` → #6    | medium   | two loads of one heap field are one flag; a writer between them retires it     | broad `net/`+`drivers/net/` 4379 → 4377, E0007 182 → 180 — exactly the `udp_tunnel_nic_register` pair; netlink byte-identical |
| #8  | `findings-record` → #7      | docs     | the findings record: corpora, families, leads, six read notes                  | —                                                                                                                             |

## #3 `kernel-leak-shapes` → main — high

Three shapes clang emits for ordinary kernel code were all reported as
leaks; each is now handled:

- **Pointer cast to an integer and back** (`rcu_assign_pointer` casts
  through `uintptr_t`): a full-width `ptrtoint`→`inttoptr` round trip is
  a copy that keeps provenance, not a borrow. Narrower or arithmetic'd
  integers still warn W0001.
- **Allocation made only under a flag**
  (`new = on ? kmalloc(...) : NULL`): a root allocated only under one
  outcome of an integer parameter (or a comparison of one with a
  constant, e.g. `sel >= 0`) owns nothing on the other outcome's edge.
- **Failed-realloc alternatives and stale phi values** (also: phi edges
  kept through lossless pointer copies, target layouts honored).

Carries the fixture hardening: `llvm-as` verifies the fixtures' bitcode
and diagnostics are compared, so a malformed fixture can't pass silently.

Linux v7.4-rc4 allmodconfig, xtcp2 harness, before → after:

| scan                   | files | E0007     | W0001       | queue   |
| ---------------------- | ----- | --------- | ----------- | ------- |
| `net/ipv4`, `net/ipv6` | 227   | 461 → 147 | 1270 → 599  | 25 → 13 |
| NFS                    | 170   | 905 → 241 | 1075 → 1041 | 11 → 11 |
| netlink surface        | 155   | 441 → 131 | 743 → 550   | 9 → 9   |

## #4 `kernel-err-bands` → #3 — high

**K1.** The kernel's error-band tests (`IS_ERR(p)`,
`ZERO_OR_NULL_PTR(p)`, `p == ERR_PTR(-ENOMEM)`) treat the value an
allocation landed in as the test of whether it exists at all: a pointer
reachable only with the value an `ERR_PTR` takes owns nothing, so the
band edge is non-allocating. Netlink canonical re-measured at the
xtcp2 `roots.nix`: E0007 169 → 127, exactly the error-band family (the
±2 rows against the recorded numbers are xtcp2 rules drift, documented
in [findings/scans.md](findings/scans.md)). Also carries
`docs/kernel-checker-plan.md` and the `docs/probes/` corpus (the
probes' matrix is the K-items' definition of done).

## #5 `kernel-slot-handoff` → #4 — medium

**K2a.** A captured slot — a stack or heap cell whose address escaped,
so its contents are owned — hands its contents off with the slot
itself: `rt6_insert_exception()`'s bucket allocation stores into a
captured cell and later frees through the same cell, which the lattice
previously read as a leak. Witness: `rt6_insert_exception`'s two rows
clear (14 → 12 E0007 on the compiled file); iproute2 drops exactly one
row (49 → 48). The canonical netlink surface is byte-identical (3200
findings, 129 E0007) — the shape is narrow, as designed.

## #6 `kernel-frees-through` → #5 — medium

**K2b.** A frees-rule argument's memory holds objects; freeing through
the rule frees what the memory holds — `destroy(&w)` releases `w`'s
fields, not just the struct. Probe `slot.c f` (the shape distilled)
goes clean; `clang-frees-through.ll` pins the same shape compiled from
C. The NFS scan is byte-identical before and after (1740 findings, 211
E0007): the real `rsi_free`/`free_svc_cred` family hops through a
same-module helper, which is K2c's open decision (a harness-rules
question), so no real-corpus rows move yet — stated in the PR, not
hidden.

## #7 `kernel-field-flag` → #6 — medium (with a critical verification story)

**K3.** Two loads of one field of an owned heap object are one flag:
`udp_tunnel_nic_register()` allocates, stores the pointer into
`dev->udp_tunnel_nic_info`, reloads it later, and frees in between —
the reload was read as a fresh leak. Now a dominating writer between
any two tested loads of the field retires the flag (all-pairs
interval; writer place = base register + path). Witness: the broad
`net/` + `drivers/net/` scan drops exactly the two
`udp_tunnel_nic_register` rows (4379 → 4377 findings, E0007 182 →
180); netlink canonical and NFS and iproute2 byte-identical.

The verification story the log entry records: the first implementation
(a same-block pair skip) was **unsound** — a reverse same-block pair
can be a real loop back-edge path — and **panicked** on 13 kernel
files (`slice index starts at 8 but ends at 5`, `checker.rs:3534`). It
was replaced with the whole-block interval before the PR opened: the
short way between two loads and the long way through a loop are not
told apart, so soundness wins. The delivered PR contains neither
defect; the fixture `flag-field.ll` pins both directions (11
functions, 6 designed negatives). The capability is corpus-flag
dependent, honestly: it needs `--assume-external-reads` because the
alloc-tag `__SCT__WARN_trap(ptr)` passes an inline-asm pointer no model
resolves — pinned by `clang-guard.ll`'s flagless row.

## #8 `findings-record` → #7 — docs

The findings record (fork-local by design): [findings/scans.md](findings/scans.md)
(four corpora with provenance and by-check inventories),
[findings/leads.md](findings/leads.md) (the triage queue),
[findings/net-dig-plan.md](findings/net-dig-plan.md) (the networking
dives, D1–D6 all executed), and six read notes —
[kernel-netlink-dump-extack.md](findings/kernel-netlink-dump-extack.md)
(family-FP; lore walked),
[iproute2-ssfilter-parse-leaks.md](findings/iproute2-ssfilter-parse-leaks.md)
(**a real, novel leak** — the posting candidate),
[iproute2-ss-rows.md](findings/iproute2-ss-rows.md),
[iproute2-devlink-rows.md](findings/iproute2-devlink-rows.md) (fixes
the `@.str.N` mechanism — the K6 refiner is sound),
[iproute2-flush-buffer-rows.md](findings/iproute2-flush-buffer-rows.md),
and [kernel-netdev-rxq-reconfig.md](findings/kernel-netdev-rxq-reconfig.md)
(the swap phi-pair — the either-or lattice family's kernel instance).

## Drafts

- **#1 `fix/heap-field-reload`** (3 commits): follow a pointer through
  a field of an owned heap object. Superseded: K3's `HeapFields`
  machinery implements the load-following; the drafts' commits are not
  ancestors of the K-stack.
- **#2 `fix/phi-free-per-edge`** (1 commit): judge a merged pointer by
  what each incoming edge puts in it. Partly landed (per-edge return
  views — the `retphi.c` control is clean); the open remainder is
  exactly the either-or free/move family the rxq swap-pair note
  documents — K-item material, not a bug.

## Gates (every PR in the stack)

`cargo test --workspace` green (59 tests at #7), `nix fmt`,
`nix flake check`, `examples/regressions` clean with default options,
the xtcp2 selftests (kernel 10 rows, iproute2 12 rows), the probes
matrix re-verified (controls unchanged), and before/after scans with
baseline worktree builds of the parent commit. Clippy is broken in
the toolchain for base and branches alike (`check-cfg` needs
`-Z unstable-options`) — documented in the log entries, not papered
over.
