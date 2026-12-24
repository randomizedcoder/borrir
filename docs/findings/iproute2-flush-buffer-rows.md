# The global-filter flush buffer: four E0005 rows, one idiom

**Status:** read 2026-12-24 (D6 of [net-dig-plan.md](net-dig-plan.md));
all four rows closed family-FP.

**Found:** the iproute2 scan (borrIR `kernel-field-flag` `b026d0c`):
`ipaddress.c:1997`, `iproute.c:1762`, `ipneigh.c:609`,
`tcp_metrics.c:457` — E0005, a stack pointer escaping via store.

**Code checked:** `ip/ipaddress.c`, `ip/iproute.c`, `ip/ipneigh.c`,
`ip/tcp_metrics.c` at the checkout `ee771593` (the flush machinery's
line numbers match the pin's rows).

## The idiom

The flush machinery of `ip` commands — one shape in all four places:

```c
static int ipaddr_flush(void)
{
        int round = 0;
        char flushb[FLUSH_BUF_SIZE];   /* the frame's buffer */

        filter.flushb = flushb;        /* into the global filter */
        filter.flushp = 0;
        filter.flushe = sizeof(flushb);

        for (;;) {                     /* dump rounds */
                ... rtnl_dump_filter(&rth, ipaddr_flush_cb, NULL) ...
                ... rtnl_send_check(&rth, filter.flushb, filter.flushp) ...
        }
}
```

The dump callback (`ipaddr_flush_cb` `:1558-1587`, `iproute`'s `:787-823`,
`ipneigh`'s sibling, `tcp_metrics`' `:230-248`) appends each received
message into the buffer through `filter.flushb`, and the loop's
`rtnl_send_check` deletes them. `tcp_metrics.c` is the tame variant: its
`f` is a _local_ struct (`:457`), so the store never leaves the frame at
all.

## Verdict

Every reader of `filter.flushb` runs inside the flush loop, i.e. inside
the storing frame. After `ipaddr_flush` (and siblings) return, the
global filter retains a dangling stack pointer — there is no
`filter.flushb = NULL` anywhere (grep confirms) — but no reader can
run afterwards: the remaining readers are all dump callbacks, and `ip`
executes one command per process, so `filter` is dead by exit. The
class is D4's `rth_for_killing` member of D1's family: _stored for the
duration, never read stale_ — with the same hygiene observation (a
clearing store would make the guarantee local instead of global).

This adds the third witness shape to D1's K-item material: an explicit
revoke (`netlink_dump`), a single reader confined to the frame
(`rth_for_killing`, `flushb`), and a refresh-at-entry (`genl_dumpit_info`).

## What I may have wrong

- "One command per process" is from the `ip` main dispatch structure; a
  scripted batch mode that reused `filter` within one process was not
  excluded by code walk (no such mode is known).
- The four rows were closed on the idiom + reader map, not by
  enumerating each callback's every access; the reader greps cover
  `flushb` occurrences in each file, which is where the accesses live.
