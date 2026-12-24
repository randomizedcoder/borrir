# Kernel-shape probes

Small C files that reproduce, through the exact pipeline the xtcp2
harness uses, one ownership shape each. They are the evidence behind
`docs/kernel-checker-plan.md` and the raw material for the clang-compiled
fixture suite (work item S1), where each becomes a pinned
expected-diagnostics row.

`ownership.py` (the annotator) is not copied here; it is xtcp2's
`nix/borrir/driver/ownership.py`. Everything else is self-contained.

## The pipeline

```console
$ nix develop                      # or any clang + opt of the same family
$ F=guard
$ clang -S -emit-llvm -O0 -Xclang -disable-O0-optnone -gline-tables-only \
      -w $F.c -o $F.o0.ll
$ opt -passes='inferattrs,function(sroa,mem2reg),cgscc(function-attrs)' \
      -S $F.o0.ll -o $F.ssa.ll
$ python3 -c "
import ownership
rules = ownership.load_rules('rules.json')
open('$F.ll', 'w').write(ownership.annotate(open('$F.ssa.ll').read(), rules))"
$ borrir check --escape-on-call --assume-external-reads $F.ll
```

With `ownership.py` copied (or symlinked) into this directory. The
settings match xtcp2's `driver/check.py`: `-O0 -Xclang
-disable-O0-optnone` so each C function stays its own IR function with
one function per block, `-gline-tables-only` for the line mapping, the
sroa/mem2reg passes for SSA, and the two checker flags the kernel and
iproute2 targets run with.

Verified with clang 21.1.8 / opt 22.1.8 and `kernel-leak-shapes` at
34b4b7b (PR 3) on 2026-12-22, re-verified with `kernel-w0001-deref` on
2026-12-24; see implementation-progress.md for what each probe produced
and what it should produce. **The clang version is load-bearing**:
`shapes.c` compiles under 21.1.8 but not 22.1.8 (its `struct obj` is
first named in a prototype, so the file-scope tag and the prototype tag
are distinct types — 21.1.8 only warns, which `-w` hides, while 22.1.8
makes the incompatible pointer an error).

## The files

| file       | shape                                                                                                                                                                                                    |
| ---------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `shapes.c` | the control that `container_of` lowers to `getelementptr` (use-after-free found, E0002) and the `rt6_insert_exception` shape: a slot handed to a callee, then NULL-tested through a reload (false E0007) |
| `slot.c`   | `destroy(&w)`: a frees-annotated argument names the slot that holds the allocation (false E0007)                                                                                                         |
| `guard.c`  | `udp_tunnel_nic_register`: a guard re-read from memory, allocation under load 1, hand-off under load 3 (false E0007)                                                                                     |
| `iserr.c`  | IS_ERR's `(unsigned long)p >= -4095` error band (false E0007)                                                                                                                                            |
| `w0001.c`  | ERR_PTR, pointer tagging, address math: untracked pointers that are never dereferenced (W0001), and the negative — one that is loaded through                                                            |
| `retphi.c` | controls: returning an allocation through a phi, with an early return, stays clean                                                                                                                       |

The rules for every file are combined in `rules.json`; `annotate()`
matches per callee, so one file serves all probes. For the harness's
real rule sets, see xtcp2's `nix/borrir/rules/{kernel,iproute2}.json`.

The kernel references named in the probes (if you want to read the real
code) are at xtcp2's net-next pin `d61ae230f2f0` (7.4-rc4):

- `net/ipv6/route.c:1718` `rt6_insert_exception()` — `bucket` is the local
- `net/ipv4/udp_tunnel_nic.c:790` `udp_tunnel_nic_register()` — `info->shared`
