# iproute2: ss's filter parser and tc's ematch parser leak the partial tree on a syntax error

**Status:** verified, reproduced with LeakSanitizer (2026-12-24). Not fixed
upstream (`origin/main` fetched the same day: no `%destructor` in
`misc/ssfilter.y`, the same unfixed error path in `tc/m_ematch.c`).
A posting candidate — the posting decision goes through xtcp2's upstream
workflow, per [README.md](README.md).

**Found:** 2026-12-24, the iproute2 scan (258 files, borrIR
`kernel-field-flag` `b026d0c`) — the bison family's rows:
`ssfilter.tab.c:1632` E0002 and `:1635` E0007 ×26 (in `yyparse`),
`emp_ematch.tab.c:1371` E0002 plus E0008 ×39 (in `ematch_parse`). This is
D3 of [net-dig-plan.md](net-dig-plan.md): the one honest look the family
was owed, because iproute2 has had real leaks in exactly this code.

**Code checked:** the compile DB pin `a6af1156c9ae`; the local checkout
`ee771593` (built and measured — `misc/ssfilter.y`, `misc/ss.c`,
`tc/m_ematch.c`, `tc/emp_ematch.y` are byte-identical between the two revs);
upstream `origin/main` (2026-12-24). No prior leak fix in the history of
either grammar (the ssfilter commits are semantics fixes:
`6495bca9` inverted last expression, `7bd91885` bc filter support,
`14f4bda5` cgroup v2, `6af63cc7` SPDX).

## What leaks (measured on ASan builds of the checkout)

### ss — `ssfilter_parse`

| filter                                                     | LeakSanitizer at exit                                                                                                      |
| ---------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------- |
| `( sport = :1000 )` (good)                                 | 32 B in 2 objects — `ssfilter_bytecompile` (`misc/ss.c:1940`, the bytecode buffers built at `:2031`), one-shot per process |
| `( sport = :1000 and`                                      | 24 B — `alloc_node` (`misc/ssfilter.y:14`) called from `yyparse`                                                           |
| `( sport = :1000 or ( dport = :80 )` (missing close paren) | 24 B direct (`alloc_node`) + 304 B indirect (`parse_hostcond`, `misc/ssfilter.y:349` — the lexer's `yylval`) + 24 B        |

### tc — `parse_ematch`

`tc filter add dev lo pref 1 basic match 'meta(nfproto eq ipv4) and '`
(one bad ematch): **157 B in 9 allocations** — 40 B direct from
`ematch_parse` itself (the partial tree root) and 117 B from `bstr_alloc`
via `ematch_lex` (four token strings and their headers).

The accumulation, which is the posting-grade part — `tc -force -b` over
batch files of N malformed ematch lines:

| lines | leak                        |
| ----- | --------------------------- |
| 10    | 1,570 B in 90 allocations   |
| 100   | 15,700 B in 900 allocations |

Linear: every malformed line leaks its partial tree and tokens.

## Why

`ssfilter.y` (369 lines) has no `%destructor` and no frees;
`ssfilter_parse` (`misc/ssfilter.y:357`) returns −1 when `yyparse` fails
without freeing anything. `emp_ematch.y` (96 lines) has none either;
`parse_ematch` (`tc/m_ematch.c:352`) frees only the error _string_
(`free_ematch_err`), never `ematch_root`. The lexer's semantic values
(`parse_hostcond` results in ss, `bstr_alloc` tokens in tc) have no
error-path release. ss parses one filter per process, so its leak is
bytes-per-run; tc's `-b` batch mode parses one ematch per line and
accumulates without bound.

## The fix shape

Per the corpus convention, the fix belongs in the grammar sources, never
in the generated `.tab.c`: a `%destructor` per semantic value type, or an
explicit free of the partial tree in the wrapper (`ssfilter_parse` /
`parse_ematch`) on the error return. The tc one is worth a posting; the ss
one can ride along in the same series or stay a cleanup.

## What borrIR actually found here

The E0007 rows in this family were **true positives**: the generated
parsers' leak sites are what the rows point at. The E0002/E0008
merge-state rows (`:1632`, the 39 E0008s) are not explained by this leak
and remain merge-lattice questions for the checker side — the leak does
not close them.

## What I may have wrong

- The good-path `ssfilter_bytecompile` leak was measured as
  definitely-lost at exit; whether every `ss` invocation reaches it was
  not enumerated (the one-shot shape makes it minor either way).
- The ASan builds are of the local checkout (`ee771593`), one commit
  past the DB pin; the parser sources are identical between them, and the
  upstream `origin/main` check covers the "already fixed" question.
- A lore search now covers the report question (2026-12-24): the netdev
  walk of [kernel-netlink-dump-extack.md](kernel-netlink-dump-extack.md)
  (400,000 articles, 2023-03 → 2026-12) included `ssfilter|ematch` in
  its subject regex, and all 1,021 hits were fetched and grepped. The
  only prior-report candidate is the 2024 `get_ematch_kind()` dlopen
  descriptor leak (a different leak, same file); nobody has reported
  the parse-tree leak. The finding is novel at `origin/main`.

Erratum for the record's history: commit `cc36ee8`'s message is wrong —
it carries the D1 lore-section draft (the net-sysfs edit of that
session failed and the commit swept the staged draft); the net-sysfs
RPS hand-off edit is `c4798a2`. The record is append-only; this line
is the correction.
