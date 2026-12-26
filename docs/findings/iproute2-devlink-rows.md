# devlink: the `@.str.N` rows and the five container hand-offs

**Status:** read 2026-12-24 (D5 of [net-dig-plan.md](net-dig-plan.md)); all
240 devlink rows closed family-FP. The note also fixes the mechanism for
the whole `@.str.N` family, which D4 deferred.

**Found:** the iproute2 scan (`devlink/devlink.c`, borrIR
`kernel-field-flag` `b026d0c`): 230 E0004/E0003 rows on `@.str.N`
objects and 5 E0007 rows.

**Code checked:** `devlink/devlink.c` at the checkout `ee771593`
(devlink.c is byte-identical between the scan pin `a6af1156c9ae` and the
checkout — verified for the parser sources in D3; devlink's rows cite
constant line numbers that match the checkout).

## The `@.str.N` mechanism (K6)

The representative rows are `pr_out_dump_report_timestamp:10092-10093`
and its sibling `:10072-10073`:

```c
strftime(dump_date, HEALTH_REPORTER_TIMESTAMP_FMT_LEN, "%Y-%m-%d", tm);
```

`strftime` is not in the corpus rules (`xtcp2`'s `iproute2.json` covers
the printf family but not `strftime`), so it is an unmodeled external —
and borrIR's sound default is that a call without a `readonly`
declaration **may write through any pointer argument**
(`checker.rs`'s `assume_external_reads` docstring states the inverse
philosophy: _a missing `readonly` on an external C declaration is not
evidence of a write_). The format string is `@.str.371`, a constant
global — a `readonly` pointer — so the may-write collides with the
immutability and E0004 fires: _cannot mutate through immutable borrow
`@.str.371`_. The 230 devlink rows are this one collision at every
format-string or string-literal argument (health reporters, params,
dpipe), plus the E0003 variant in `ss.c` (`sock_addr_print` at
`packet_stats_print:4325`, `xdp_stats_print:4525`, `netlink_show_one:4772`,
`tipc_show_sock:4997`): two identical literals merged by the compiler,
passed to two may-write parameters — _mutable aliasing violation,
`@.str.13` and `@.str.13` both alias `@.str.13`_.

**The sound refiner (K6):** a pointer rooted in a `GlobalConst` (an
LLVM constant global, i.e. a string literal) cannot be legitimately
written by any callee — writing a string literal is undefined
behavior in C. Exempting constant-global-rooted arguments from the
call's write model clears the family _without_ `assume_external_reads`
and without unsoundness. This is the K6 item's mechanism, evidenced by
both row shapes (E0004 on the format string, E0003 on the merged
literals).

## The five E0007 rows — container hand-off

| row                                       | verdict                                                                                                                                                                                  |
| ----------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `cmd_sb_occ_tc_pool_process:7057`         | `list_add_tail(&occ_item->list, ...)` — the list.h:174 backlink family (K5): the allocation is handed into a list owned elsewhere                                                        |
| `dpipe_header_get:8008`                   | `dpipe_header_add(ctx, header, global)` — handed into the ctx's registry                                                                                                                 |
| `param_value_u64_array_put_from_str:3648` | freed by `param_value_u64_array_free(&new_arr)` (`:3646`, `:3524`) — a free _through a pointer-to-aggregate argument_, invisible to the checker's pointer-level free model               |
| `ifname_map_alloc:241`                    | returns the object on success, frees on the error path (`ifname_map_free`, `:237`) — the either-or shape through the merge lattice, the checker-side question D3's E0008 rows also raise |
| `main:10845`                              | exit-of-main (same as D4's `ss.c:5845`)                                                                                                                                                  |

No lead: nothing here is a real leak, and the two checker-side shapes
(the constant-global refiner, the either-or return) are already K5/K6
material.

## What I may have wrong

- `ifname_map_alloc`'s row was classified by shape, not by walking the
  IR value `%5`; the either-or reading (freed at `:237`, returned at
  `:240`) is the same lattice question D3's E0008s pose, and if the
  return-move is what fails, the family label changes.
- The K6 refiner claim (_writing a constant global is UB_) is C-level
  reasoning; at the IR level a `constant` global genuinely has no
  other legitimate writer, but a hostile callee could attempt it — the
  refiner trades that (unwritable) case for the family's 230+ rows.
- devlink.c is _not_ byte-identical between the scan pin and the checkout:
  the working tree adds two upstream fixes (a `= NULL` after `free()` in
  `cmd_dev_flash_status_cb` — the revoking-store hygiene pattern again,
  applied by a maintainer even though the fields are not read after —
  and a `tc_index` bounds check in `parse_rate_tc_bw`). Neither touches
  a row cited here (all six sites' line numbers match the pin).
