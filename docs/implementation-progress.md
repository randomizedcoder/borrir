# Implementation progress — kernel C shapes

The tracker for `docs/kernel-checker-plan.md`. One row per work item below, one
log entry per session that changes something. Update this file as the first
thing after any change to a work item's state, and before opening a PR; the log
is the reason this file exists, so an entry should record what was measured,
not what was intended.

Statuses: `todo` → `reproduced` → `in-progress` (branch exists) →
`in-review` (PR open) → `done` (merged to main) — plus `blocked` and `dropped`
with a reason.

## Item status

| Item | What                                                          | Status      | Branch             | PR  | Notes                                                                 |
| ---- | ------------------------------------------------------------- | ----------- | ------------------ | --- | --------------------------------------------------------------------- |
| S1   | clang-compiled fixture suite (seeds from `docs/probes/`)      | todo        | —                  | —   | first item; enables the rest                                          |
| K1   | IS_ERR / ZERO_OR_NULL_PTR error-band guard edges              | in-progress | `kernel-err-bands` | —   | fix + tests on the branch; see 2026-12-22 log                         |
| K2a  | captured slot hands off its contents (`rt6_insert_exception`) | reproduced  | —                  | —   | probe `shapes.c`/`reload_null_test`; false E0007 confirmed 2026-12-22 |
| K2b  | frees-through-memory (`destroy(&w)`, NFS `rsi_free`)          | reproduced  | —                  | —   | probe `slot.c`; false E0007 confirmed 2026-12-22                      |
| K2c  | same-module frees hop (`destroy` → inner free)                | todo        | —                  | —   | decide after K2b; may stay a harness-rules concern                    |
| K3   | heap-field flag guards (`udp_tunnel_nic_register`)            | reproduced  | —                  | —   | probe `guard.c`; false E0007 confirmed 2026-12-22                     |
| K4   | W0001 only when the synthesized pointer is dereferenced       | reproduced  | —                  | —   | probe `w0001.c`; 4 warnings, none dereferenced                        |
| K5   | E0005 families (setup-object, list backlink)                  | todo        | —                  | —   | collect fresh reproducers first                                       |
| K6   | E0003/E0004/E0006 aggregate idioms                            | todo        | —                  | —   | reconcile against `feat/c-ownership-refinements` first                |
| S2   | checker facts on the diagnostic (JSON `facts` / `--explain`)  | todo        | —                  | —   | after K1–K3                                                           |
| S3   | clippy in CI                                                  | todo        | —                  | —   | any time                                                              |

Cross-branch context at the time of writing: PR 3 (`kernel-leak-shapes`) is
open; PRs 1–2 are drafts; `feat/c-ownership-refinements` (15 commits) and its
rework `local/review-fixes-pre-rebase` are unmerged and off-plan-subject, so
none of the K-items collide with them.

## Reproducer matrix

Behaviour of every probe in `docs/probes/`, at `kernel-leak-shapes` 34b4b7b,
verified 2026-12-22 with clang 21.1.8 / opt 22.1.8 through the exact xtcp2
pipeline (`clang -O0 -Xclang -disable-O0-optnone -gline-tables-only` →
`opt inferattrs,function(sroa,mem2reg),cgscc(function-attrs)` →
`ownership.py` annotate → `borrir check --escape-on-call
--assume-external-reads`).

| Probe (function)                             | Item    | Behaviour at 34b4b7b          | Target                         |
| -------------------------------------------- | ------- | ----------------------------- | ------------------------------ |
| `shapes.c` `uaf_via_container_of`            | control | E0002 ×2 (correct)            | unchanged — must stay found    |
| `shapes.c` `reload_null_test`                | K2a     | **E0007 (false)**             | clean                          |
| `slot.c` `f`                                 | K2b     | **E0007 (false)**             | clean                          |
| `guard.c` `register_thing`                   | K3      | **E0007 (false)**             | clean                          |
| `iserr.c` `f`                                | K1      | **E0007 (false)** at 34b4b7b  | clean since `kernel-err-bands` |
| `w0001.c` `err_ptr`/`untag`/`ptv`/`tag`      | K4      | W0001 ×4                      | note-severity W0001            |
| `w0001.c` `ret_const_err`                    | control | silent (constant `inttoptr`)  | unchanged                      |
| `retphi.c` `f`, `g`                          | control | clean (per-edge return views) | unchanged                      |
| `retphi.c` `g` early `return 0` + phi return | control | clean                         | unchanged                      |

Re-verify the whole matrix after each item lands; the controls are the
regression half of the suite. To re-run:

```console
$ cd docs/probes
$ cp ~/Downloads/xtcp2/nix/borrir/driver/ownership.py .   # once
$ for F in shapes slot guard iserr w0001 retphi; do
    clang -S -emit-llvm -O0 -Xclang -disable-O0-optnone -gline-tables-only -w $F.c -o $F.o0.ll
    opt -passes='inferattrs,function(sroa,mem2reg),cgscc(function-attrs)' -S $F.o0.ll -o $F.ssa.ll
    python3 -c "import ownership; rules=ownership.load_rules('rules.json'); open('$F.ll','w').write(ownership.annotate(open('$F.ssa.ll').read(),rules))"
    borrir check --escape-on-call --assume-external-reads $F.ll
  done
```

## Scan baselines (to re-measure per item)

From PR 3's body, post-PR-3 numbers; each K-item's definition of done includes
a before/after run of the affected scan, run with the adjudicated postfilter at
xtcp2 `92ee5a2da` recovered if the branch has moved on.

| Scan                             | Files | E0007 | W0001 | Queue |
| -------------------------------- | ----- | ----- | ----- | ----- |
| net/ipv4, net/ipv6 (borrir-inet) | 227   | 147   | 599   | 13    |
| NFS                              | 170   | 241   | 1041  | 11    |
| netlink surface                  | 155   | 131\* | 550   | 9     |

(\*) re-measured on this branch's `roots.nix`: 169 E0007 / 833 W0001 at
`kernel-leak-shapes` 34b4b7b before K1, 127 E0007 after (see the log).

Queue rows to watch: `rt6_insert_exception()` and `udp_tunnel_nic_register()`
(the PR 3 not-covered shapes), the `rsi_free()`/`free_svc_cred()` family (K2b),
and the "only reachable with the value an ERR_PTR" rows (K1).

## Work log

### 2026-12-22 — K1 scan-measured on the netlink surface

- Ran `borrir-kernel-netlink` with the borrir input overridden to a worktree
  of `kernel-leak-shapes` (before) and this branch (after): E0007 169 → 127,
  W0001 833 unchanged, and the report diff is exactly 42 removed rows and
  nothing else — no new findings, no other code moved. `borrir-iproute2`
  before/after: byte-identical reports. Both selftests (kernel 10 rows,
  iproute2 12) pass unchanged, so no fixture row needed adjudicating.
- Per-file mechanism check (each affected file compiled through the exact
  harness pipeline — check.py's `keep_flags`, `opt`, `uncallbr`, kernel
  rules — and run under two variant builds, band-only and lift-only): all 42
  removed rows are the **zero-test lift**, not the band. The shape, in
  `gro_cells_destroy()`: one `kmalloc_obj` expands twice under the
  `mem_alloc_profiling_enabled` conditional, giving six alternative roots
  merged through three phis into `defer`, and `if (likely(defer))` lowers to
  `icmp ne` → `xor true` → `xor true` → `zext` → `icmp ne i64 .., 0` — the
  branch condition is the end of that chain, which nothing recognized before.
  On its NULL edge nothing was allocated; each root merged Live and reported
  at the closing `}`. The same shape in `br_multicast_new_group()` and the
  `act_*` family.
- The band itself removed 0 marginal rows on this corpus (its `uge -4095`
  sites exist — 28 of them across the affected files — but those paths'
  reports were already cleared by the lifted NULL tests). Honest reading: on
  the netlink surface the lift is the whole win; the band's payoff is the
  NFS/inet corpora, where the postfilter's `err_guard` corpus came from, and
  those scans need roots this xtcp2 branch does not carry yet (K1's table
  tests and `clang-err-band.ll` pin the band meanwhile).
- The per-finding validation recipe, for the log: build
  `.#borrir-compile-db-kernel-netlink`, then per file run clang with
  check.py's `keep_flags` on the DB entry (`-S -emit-llvm -O0 -Xclang
-disable-O0-optnone -gline-tables-only -w`), `opt` with the harness
  passes, `ownership.annotate` + `check.uncallbr` with `rules/kernel.json`,
  then `borrir check --escape-on-call --assume-external-reads`.

### 2026-12-22 — K1 implemented on `kernel-err-bands`

- The error-band fact is the same shape as a NULL fact (`(tested roots,
fact_when_true)` keyed by the condition register), so it joins the existing
  `null_tests` map: an `IntCmp` whose integer resolves to a `ptrtoint` of a
  heap root, with `uge`/`ult` on `-4095`/`-4096` (IS_ERR, `-4096` the older
  spelling) or `ule`/`ugt` on `16` (ZERO_OR_NULL_PTR), insert
  `null_tested_roots(ptr)` with the band's polarity. `refine_null_edge`,
  `return_views` and the realloc restore all apply unchanged — an
  ERR_PTR-returning reallocator restores the old root on the error edge, the
  same way a NULL return does.
- The parser already folds the C condition-operator lifts (`xor i1 %c, true`,
  a widening, `icmp ne i64 %x, 0`) into `ZeroTest`s, so a fixpoint loop carries
  both NULL and band facts along those chains, flipping the side on an
  inverted link — the shape the old postfilter's `null_guard`/`err_guard`
  walked in Python. This also newly refines lifted NULL tests, which nothing
  pinned before.
- Scope decisions taken: the four band spellings are hardcoded (the two
  standard C sentinels, exactly the set the postfilter's corpus proved), a
  constant on the left is not accepted (LLVM keeps the register first for the
  macros), and the integer must resolve through value-preserving casts only.
  A rules-file spelling of the bands stays open as a follow-up if a scan ever
  needs a private band.
- Tests: `tests/ir/iserr-band.ll` (7 clean shapes incl. the xor lift, a
  widened comparison and a failed realloc; 4 negatives that must keep E0007:
  a wrong constant, constant-first, the band of a foreign pointer, and a phi
  whose NULL leaf is reachable after the allocation — the `null_tested_roots`
  guard, not the band, decides that one). `examples/regressions/`
  `clang-err-band.ll` is the compiled `is_err_guard`/`sentinel_guard` C,
  regenerated through the harness pipeline (plain `-O0` also leaves the return
  spelled through a two-value stack slot, which is the return-through-slot
  hole, not the band: `sroa`/`mem2reg` is the spelling this fix targets).
- Measured: `cargo test --workspace` 56 green (was 52), `nix fmt`, `nix flake
check` all pass, clippy clean for the change (2 pre-existing warnings in
  untouched files, which is the S3 story — see below). The whole probe matrix
  re-verified: `iserr.c` clean, every other row unchanged.
- Clippy needs the devshell's driver, not the rustup shim: `nix develop -c
bash -c 'export PATH=<devshell clippy>/bin:$PATH; export CARGO_HOME=$(mktemp -d);
cargo clippy --workspace --all-targets'` — cargo always prepends
  `~/.cargo/bin` for subcommands, and the rustup clippy (1.77) cannot parse
  the flags the nix cargo (1.99) passes. This is why PR 3's "cargo clippy was
  not run": recorded for S3.

### 2026-12-22 — recon, no code changes

- Read PR 3 (branch `kernel-leak-shapes`, 11 commits over main), the xtcp2
  harness (`nix/borrir/`), the old adjudicated postfilter at xtcp2 `92ee5a2da`
  (~1200 lines: `FnIr`, the E0007 path-sensitive DFS refuter, `err_guard`,
  `_dedicated_slots`, `_module_releases`, `_e0005`), and the kernel tree at the
  flake's pin (net-next 7.4-rc4, `d61ae230f2f0`).
- Built the probe set now in `docs/probes/` and ran it through the exact
  harness pipeline. Four false E0007s and the W0001 noise class confirmed
  (matrix above); the controls (container_of→gep, constant `inttoptr`,
  return-through-phi) verified already-correct at this commit, so they are the
  regression half of the suite.
- Wrote `docs/kernel-checker-plan.md` (items K1–K6, S1–S3, sequencing,
  definition of done). No changes to `crates/`, `libir/` or the harness yet.
- Open question recorded for K1: hardcode the two standard error bands vs
  rules-declared bands. Open question for K2c: same-module frees hop in the
  checker vs leaving multi-hop wrappers to the harness rules.
