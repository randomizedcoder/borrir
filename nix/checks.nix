# `nix flake check`: verifies the borrow checker, zero-libc binaries, bitcode
# package verification, WASM module execution, and static site assembly.
{
  pkgs,
  self,
  system,
  borrir,
  wasm,
  site,
}:
let
  inherit (pkgs) lib;
in
{
  inherit borrir wasm site;

  # Verify libir, ir-hash, and every intentional bug example.
  borrow-checks = pkgs.runCommand "borrir-borrow-checks" { nativeBuildInputs = [ borrir ]; } ''
    borrir check ${../libir} ${../packages/ir-hash/src/hash.ll}

    # Each fixture states its diagnostics in its own header comment, so the gate asserts exactly
    # that set: a missing code and an extra one are both failures. Asserting "at least E0008" let
    # branch-free.ll and mutable-alias.ll drift away from their headers unnoticed. A code counts as
    # reported under either severity, because W0001 prints as `warning[W0001]` without --strict.
    check_bug() {
      local file="$1"
      local expected="$2"
      local diag_out code
      if diag_out=$(borrir check --no-color "$file" 2>&1); then
        echo "FAIL: $file unexpectedly passed"
        exit 1
      fi
      for code in $expected; do
        if ! echo "$diag_out" | grep -Eq "(error|warning)\[$code\]"; then
          echo "FAIL: $file did not report $code"
          echo "$diag_out"
          exit 1
        fi
      done
      for code in E0001 E0002 E0003 E0004 E0005 E0006 E0007 E0008 W0001; do
        case " $expected " in
          *" $code "*) continue ;;
        esac
        if echo "$diag_out" | grep -Eq "(error|warning)\[$code\]"; then
          echo "FAIL: $file reports $code, which its header does not claim"
          echo "$diag_out"
          exit 1
        fi
      done
    }

    check_bug ${../examples/bugs/use-after-move.ll} "E0001"
    check_bug ${../examples/bugs/double-free.ll} "E0002"
    check_bug ${../examples/bugs/mutable-alias.ll} "E0003 E0006"
    check_bug ${../examples/bugs/dangling-stack.ll} "E0005"
    check_bug ${../examples/bugs/heap-leak.ll} "E0007"
    check_bug ${../examples/bugs/branch-free.ll} "E0007 E0008"
    check_bug ${../examples/bugs/loop-free.ll} "E0002 E0008"
    check_bug ${../examples/bugs/switch-handler.ll} "E0001 E0007"
    check_bug ${../examples/bugs/cxx-new-delete.ll} "E0002 E0007"

    # The other half of the contract: real clang output must stay clean. These fixtures are
    # what false positives look like in practice (phantom leaks for pointers returned through a
    # stack slot, phantom aliasing for pointer copies through phis), so a regression here is as
    # much a bug as a missed error above.
    clean_out=$(borrir check --no-color ${../examples/regressions}/*.ll 2>&1) || {
      echo "$clean_out"
      echo "FAIL: examples/regressions must check cleanly"
      exit 1
    }
    echo "$clean_out"

    touch $out
  '';

  # The Rust tests assert exact diagnostics for these modules. LLVM also
  # verifies the SSA, and disassembly may change line breaks and comments.
  ownership-ir =
    pkgs.runCommand "borrir-ownership-ir"
      {
        nativeBuildInputs = [
          borrir
          pkgs.llvmPackages.llvm
          pkgs.jq
        ];
      }
      ''
        diagnostics() {
          # Fixtures with intentional ownership errors exit with status 1.
          borrir check "$1" --format json > result.json || test "$?" = 1
          jq -e '[.diagnostics[] | {function, code, severity, message}]' result.json
        }
        for file in ${../crates/borrir-core/tests/ir}/*.ll; do
          echo "Checking $file"
          llvm-as "$file" -o fixture.bc
          diagnostics "$file" > source.json
          diagnostics fixture.bc > bitcode.json
          diff -u source.json bitcode.json
        done
        touch $out
      '';

  # Drive the real compiled WebAssembly module from Node to verify the browser engine.
  wasm-check = pkgs.runCommand "borrir-wasm-check" { nativeBuildInputs = [ pkgs.nodejs ]; } ''
    node --input-type=module - <<'EOF'
    import fs from "node:fs";

    const bytes = fs.readFileSync("${wasm}/pkg/borrir_wasm.wasm");
    const { instance } = await WebAssembly.instantiate(bytes, {});
    const { memory, borrir_alloc, borrir_dealloc, borrir_check_json } = instance.exports;
    const enc = new TextEncoder();
    const dec = new TextDecoder();

    function check(src) {
      const b = enc.encode(src);
      const p = borrir_alloc(b.length);
      new Uint8Array(memory.buffer, p, b.length).set(b);
      const packed = borrir_check_json(p, b.length, 0);
      borrir_dealloc(p, b.length);
      const op = Number(packed >> 32n);
      const ol = Number(packed & 0xffffffffn);
      const out = new Uint8Array(memory.buffer, op, ol).slice();
      borrir_dealloc(op, ol);
      return JSON.parse(dec.decode(out));
    }

    const bad = check(`define ptr @f() { entry:\n %x = alloca i64\n ret ptr %x\n}`);
    if (bad.ok || bad.diagnostics[0]?.code !== "E0005") {
      console.error("unexpected bad result:", bad);
      process.exit(1);
    }
    const good = check(`define i64 @g(ptr readonly %p) { entry:\n %v = load i64, ptr %p\n ret i64 %v\n}`);
    if (!good.ok) {
      console.error("unexpected good result:", good);
      process.exit(1);
    }
    console.log("wasm-check ok:", bad.diagnostics[0].code, "and ok=true");
    EOF
    touch $out
  '';

  # Verify the static site tree assembled and that vendored Graphviz WASM renders real DOT.
  site-check =
    pkgs.runCommand "borrir-site-check"
      {
        nativeBuildInputs = [
          pkgs.nodejs
          borrir
        ];
      }
      ''
        test -f ${site}/index.html
        test -f ${site}/style.css
        test -f ${site}/js.*/app.js
        test -f ${site}/vendor/viz.mjs
        test -f ${site}/pkg/borrir_wasm.wasm

        borrir graph ${../examples/bugs/loop-free.ll} > loop.dot
        node --input-type=module - <<'EOF'
        import fs from "node:fs";
        import { instance } from "${site}/vendor/viz.mjs";

        const dot = fs.readFileSync("loop.dot", "utf8");
        const viz = await instance();
        const svg = viz.renderString(dot, { format: "svg" });
        if (!svg.includes("<svg") || !svg.includes("loop_head")) {
          console.error("unexpected svg output");
          process.exit(1);
        }
        console.log("viz.mjs rendered loop-free CFG to", svg.length, "bytes of SVG");
        EOF
        touch $out
      '';
}
// lib.optionalAttrs (system == "x86_64-linux") {
  # Build, run, and verify real zero-libc x86_64 static ELF binaries + .bc packaging!
  e2e-x86_64 = pkgs.runCommand "borrir-e2e-x86_64" { nativeBuildInputs = [ borrir ]; } ''
    cp -r ${self} tree
    chmod -R u+w tree
    cd tree

    out_hello=$(borrir run examples/hello-world)
    echo "$out_hello"
    echo "$out_hello" | grep -q "hello from borrow-checked LLVM IR! pid="

    out_hash=$(borrir run examples/hash-demo)
    echo "$out_hash"
    echo "$out_hash" | grep -q 'fnv1a("vibe-coded-in-ir") = 08ce89a27d984c1f'

    out_sieve=$(borrir run examples/prime-sieve)
    echo "$out_sieve"
    echo "$out_sieve" | grep -q 'primes <= 10000000 = 664579'

    borrir pkg pack packages/ir-hash
    borrir pkg verify packages/ir-hash/dist/ir-hash-0.1.0.bc

    # borrir.lock pins dependency hashes. Build the same project through two spellings of its
    # path: the hash must not depend on how it is written (llvm-as embeds the input path in the
    # module, which is why path dependencies hash their source). Then perturb the dependency —
    # a comment would not change the source hash, so change a constant — and require the build to
    # refuse until --update-lock accepts it.
    borrir build examples/hash-demo --emit-bc
    (cd examples/hash-demo && borrir build --emit-bc .)
    sed -i 's/1099511628211/1099511628213/' packages/ir-hash/src/hash.ll
    if borrir build examples/hash-demo --emit-bc 2>/dev/null; then
      echo "FAIL: build accepted a dependency that changed under borrir.lock"
      exit 1
    fi
    borrir build examples/hash-demo --emit-bc --update-lock
    borrir build examples/hash-demo --emit-bc

    touch $out
  '';
}
