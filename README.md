<p align="center">
  <img src="docs/img/mark.svg" width="64" height="64" alt="" />
</p>

<h1 align="center">borrIR</h1>

<p align="center">
  <b>A borrow checker, zero-libc stdlib, and bitcode package manager for raw LLVM IR.</b>
</p>

<p align="center">
  <a href="#quickstart">Quickstart</a> ·
  <a href="#what-it-checks">What it checks</a> ·
  <a href="#libir">libir</a> ·
  <a href="#bitcode-packages">Bitcode packages</a> ·
  <a href="#playground">Playground</a> ·
  <a href="#hacking">Hacking</a>
</p>

<p align="center">
  <a href="https://github.com/fzakaria/borrir/actions/workflows/ci.yml"><img src="https://github.com/fzakaria/borrir/actions/workflows/ci.yml/badge.svg?branch=main" alt="ci" /></a>
</p>

High-level syntax exists for human ergonomics. If an LLM is writing the code
and you are not reading the diffs anyway, why pay for a frontend parser, macro
expansion, and a 40-second `rustc` build?

`borrIR` takes that premise to its logical (and slightly absurd) conclusion:

- **`borrir check`** — an affine ownership and Non-Lexical Lifetimes (NLL)
  borrow checker operating directly on LLVM IR (`.ll` and `.bc`), emitting
  rustc-style diagnostics so an LLM can loop on errors until the pass is green.
- **`libir`** — a pure-LLVM-IR standard library (`sys`, `alloc`, `io`, `str`)
  wrapping raw Linux x86_64 syscalls via inline assembly. Zero `glibc`, zero
  `crt0`.
- **`borrir build` / `borrir pkg`** — a bitcode package manager (`borrir.toml`
  and SHA-256 `borrir.lock`) that verifies `.ll` and `.bc` dependencies, links
  them with `llvm-link`, optimizes with `opt`, and emits ~1 KB static ELF
  binaries via `llc` and `ld.lld`.
- **Browser playground** — the exact same Rust engine (`borrir-core`) compiled
  to WebAssembly, with live diagnostics and CFG ownership graphs. Nothing runs
  on a server.

## Quickstart

```console
$ nix run github:fzakaria/borrir -- run examples/hash-demo
borrir: built examples/hash-demo/.borrir/hash-demo (1016 bytes, zero-libc static ELF)
fnv1a("vibe-coded-in-ir") = 08ce89a27d984c1f
```

Catch a use-after-move directly in `.ll`:

```console
$ nix run github:fzakaria/borrir -- check examples/bugs/use-after-move.ll
error[E0001]: use of moved pointer `%buf` (root `%buf`)
  --> examples/bugs/use-after-move.ll:10:3 (in @use_after_move)
   |
 9 |   call void @consume(ptr %buf)
   |   ---------------------------- ownership of `%buf` moved into `@consume` here
   |
10 |   %x = load i64, ptr %buf
   |   ^^^^^^^^^^^^^^^^^^^^^^^ value used here after move
   |
   = help: borrow `%buf` with `readonly` instead of moving it, or finish reads before calling `@consume`
```

## What it checks

`borrir-core` parses each function into a control-flow graph, tracks pointer
provenance through `alloca`, allocators (`noalias ptr` / `@libir_alloc`),
`getelementptr`, `bitcast`, `phi`, `select`, and `load` through a single-assignment
stack slot or a field of a heap object the function allocated. It computes
backward SSA liveness for Non-Lexical Lifetimes and runs a forward fixed-point
dataflow analysis over the CFG.

A direct `ptrtoint` followed by `inttoptr` copies the pointer without creating
a loan when both pointers use the same integral address space and the integer
is at least as wide as the pointer. The checker reads pointer widths from
`target datalayout` and defaults to 64 bits. Truncation, arithmetic on the
integer, and changes of address space still produce W0001.

| Code    | Rule                         | Description                                                            |
| ------- | ---------------------------- | ---------------------------------------------------------------------- |
| `E0001` | Use after move               | Reading, writing, or freeing a pointer after ownership transfer        |
| `E0002` | Use after free / double free | Accessing or freeing an allocation after `@libir_free` / `@sys_munmap` |
| `E0003` | Mutable aliasing (`noalias`) | Overlapping mutable borrows in a call or live loan conflict            |
| `E0004` | Write through `readonly`     | Storing into a `readonly` parameter or `constant` global               |
| `E0005` | Dangling stack escape        | Returning a local `alloca` pointer or storing it into escaping memory  |
| `E0006` | Mutate while borrowed (NLL)  | Mutating, moving, or freeing an owner while a derived borrow is live   |
| `E0007` | Owned heap leak              | Returning from a function without freeing or returning a heap root     |
| `E0008` | CFG merge ownership conflict | Using a pointer moved or freed on only one incoming branch             |
| `W0001` | Provenance lost (`inttoptr`) | Synthesizing an untracked pointer from an integer (`!borrir.unsafe`)   |

Export any function's CFG and ownership events as Graphviz DOT:

```console
$ borrir graph examples/bugs/branch-free.ll | dot -Tsvg > cfg.svg
```

## libir

Without C or Rust there is no `libc`. `libir/` lives inside this repo and is
embedded as a built-in package (`libir = { builtin = true }`):

- `libir/sys.ll` — `@_start` entry point and raw x86_64 Linux syscalls
  (`@sys_read`, `@sys_write`, `@sys_mmap`, `@sys_munmap`, `@sys_getpid`,
  `@sys_exit`)
- `libir/alloc.ll` — `@libir_alloc` / `@libir_free` page-backed owned heap
  allocator
- `libir/io.ll` — `@libir_write`, `@libir_println`, `@libir_eprintln`,
  `@libir_write_i64`
- `libir/str.ll` — `@libir_strlen`, `@libir_streq`, `@libir_memcpy` (marked
  `nobuiltin` so LLVM's `LoopIdiomRecognize` cannot re-introduce `libc`)

Every module in `libir/` passes `borrir check` itself.

## Bitcode packages

Projects declare dependencies in `borrir.toml`:

```toml
[package]
name = "hash-demo"
version = "0.1.0"
kind = "bin"
entry = "src/main.ll"

[dependencies]
libir = { builtin = true }
ir-hash = { path = "../../packages/ir-hash" }
```

`borrir build` records each resolved dependency's SHA-256 in `borrir.lock` and
fails if a dependency no longer matches it — a changed library, a new one, or
one removed from the manifest. `--update-lock` accepts the new hashes and
rewrites the file.

The hash covers all module sources together for a builtin package, the entry
source file for a path dependency, and the `.bc` artifact for a bitcode
dependency. A `borrir.lock` written by an earlier borrir pinned path
dependencies by their assembled `.bc`, so a project with a path dependency needs
`--update-lock` on the first build after upgrading.

Package a pure-IR library into a verified `.bc` artifact and check its SHA-256
and ownership invariants later:

```console
$ borrir pkg pack packages/ir-hash
borrir: packed packages/ir-hash/dist/ir-hash-0.1.0.bc (1992 bytes, sha256:...)
$ borrir pkg verify packages/ir-hash/dist/ir-hash-0.1.0.bc
borrir: verified packages/ir-hash/dist/ir-hash-0.1.0.bc (2 functions, 1992 bytes, sha256:...)
```

## Playground

Build and preview the static WebAssembly playground locally:

```console
$ nix run .#serve
```

## Hacking

```console
$ nix develop
$ cargo test --workspace
$ nix fmt
$ nix flake check -L
```

## License

MIT — see [LICENSE](LICENSE).
