//! Line-oriented textual LLVM IR parser tailored for opaque-pointer IR (LLVM 15-22)
//! and `borrIR` ownership attributes/metadata.

use crate::ast::{
    BasicBlock, CallArg, DiLoc, Function, FunctionDecl, Global, InstKind, Instruction,
    IntComparison, Module, Param, PointerLayout, PtrAttrs, Span,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    pub message: String,
    pub span: Span,
}

pub fn parse_module(source: &str) -> Result<Module, Vec<ParseError>> {
    let mut module = Module::default();
    let mut errors = Vec::new();
    let lines: Vec<&str> = source.lines().collect();
    let mut i = 0;

    while i < lines.len() {
        let raw = lines[i];
        let line_no = i + 1;
        let code = strip_comment(raw).trim();
        if code.is_empty() {
            i += 1;
            continue;
        }

        if let Some(layout) = code
            .strip_prefix("target")
            .and_then(|s| s.trim_start().strip_prefix("datalayout"))
            .and_then(|s| s.trim_start().strip_prefix('='))
        {
            module.pointers = parse_pointer_layout(layout.trim().trim_matches('"'));
            i += 1;
            continue;
        }

        if code.starts_with('@') && code.contains('=') {
            if let Some(global) = parse_global(code, line_no, raw) {
                module.globals.push(global);
            }
            i += 1;
            continue;
        }

        if code.starts_with("declare ") {
            let mut full = code.to_string();
            let start_line = line_no;
            let start_raw = raw;
            while !balanced_parens(&full) && i + 1 < lines.len() {
                i += 1;
                full.push(' ');
                full.push_str(strip_comment(lines[i]).trim());
            }
            match parse_signature(&full, false, start_line, start_raw) {
                Ok((decl, _)) => module.decls.push(decl),
                Err(e) => errors.push(e),
            }
            i += 1;
            continue;
        }

        if code.starts_with("define ") {
            let mut header = code.to_string();
            let start_line = line_no;
            let start_raw = raw;
            while body_brace(&header).is_none() && i + 1 < lines.len() {
                i += 1;
                header.push(' ');
                header.push_str(strip_comment(lines[i]).trim());
            }
            let sig_part = match body_brace(&header) {
                Some(b) => header[..b].trim(),
                None => header.trim(),
            };
            let (decl, fn_attrs) = match parse_signature(sig_part, true, start_line, start_raw) {
                Ok(v) => v,
                Err(e) => {
                    errors.push(e);
                    i += 1;
                    continue;
                }
            };

            let mut blocks: Vec<BasicBlock> = Vec::new();
            let mut current_block: Option<BasicBlock> = None;
            let mut next_inst_id = 0usize;
            i += 1;

            let mut closed = false;
            while i < lines.len() {
                let braw = lines[i];
                let bline = i + 1;
                let bcode = strip_comment(braw).trim();

                if bcode == "}" {
                    closed = true;
                    i += 1;
                    break;
                }
                if bcode.is_empty() {
                    i += 1;
                    continue;
                }

                // Multi-line switch, call, invoke, or inline asm support: join continuation lines
                // inside brackets/parens, after a trailing comma, or an `invoke` still missing its
                // `to label ... unwind label ...` tail, plus `landingpad` clause lines.
                let mut stmt = bcode.to_string();
                while (!balanced_parens(&stmt) || !balanced_brackets(&stmt) || stmt.ends_with(','))
                    && i + 1 < lines.len()
                {
                    i += 1;
                    let next_c = strip_comment(lines[i]).trim();
                    if next_c == "}" {
                        break;
                    }
                    stmt.push(' ');
                    stmt.push_str(next_c);
                }
                while i + 1 < lines.len() {
                    let next_c = strip_comment(lines[i + 1]).trim();
                    if next_c == "}" {
                        break;
                    }
                    // `landingpad` clause lines (`cleanup`, `catch ...`, `filter ...`) belong to
                    // the previous statement — unless the line is a block label of that name.
                    let is_clause = stmt.contains("landingpad")
                        && parse_block_label(next_c).is_none()
                        && (next_c.starts_with("cleanup")
                            || next_c.starts_with("catch ")
                            || next_c.starts_with("filter "));
                    let needs_invoke_tail = {
                        let rhs = split_assignment(&stmt).1.trim();
                        rhs.starts_with("invoke ")
                            && (!rhs.contains("to label") || !rhs.contains("unwind label"))
                    };
                    if is_clause || needs_invoke_tail {
                        i += 1;
                        stmt.push(' ');
                        stmt.push_str(next_c);
                    } else {
                        break;
                    }
                }

                if let Some(label) = parse_block_label(&stmt) {
                    if let Some(blk) = current_block.take() {
                        blocks.push(blk);
                    }
                    current_block = Some(BasicBlock {
                        label,
                        span: Span::from_line(bline, braw),
                        instructions: Vec::new(),
                    });
                    i += 1;
                    continue;
                }

                if current_block.is_none() {
                    current_block = Some(BasicBlock {
                        label: IMPLICIT_ENTRY_LABEL.to_string(),
                        span: Span::from_line(bline, braw),
                        instructions: Vec::new(),
                    });
                }

                match parse_instruction(&stmt, next_inst_id, bline, braw) {
                    Ok(inst) => {
                        next_inst_id += 1;
                        if let Some(ref mut blk) = current_block {
                            if blk
                                .instructions
                                .last()
                                .map(|prev| is_terminator(&prev.kind))
                                .unwrap_or(false)
                            {
                                errors.push(ParseError {
                                    message: format!(
                                        "unexpected instruction after terminator in block `{}` (expected a new block label or `}}`)",
                                        blk.label
                                    ),
                                    span: inst.span.clone(),
                                });
                            }
                            blk.instructions.push(inst);
                        }
                    }
                    Err(e) => errors.push(e),
                }
                i += 1;
            }

            if let Some(blk) = current_block {
                blocks.push(blk);
            }
            name_implicit_entry_in_phis(&decl.params, &mut blocks);

            if !closed {
                errors.push(ParseError {
                    message: format!("unterminated function definition `{}`", decl.name),
                    span: decl.span.clone(),
                });
            }

            module.functions.push(Function {
                name: decl.name,
                ret_is_ptr: decl.ret_is_ptr,
                ret_attrs: decl.ret_attrs,
                params: decl.params,
                fn_attrs,
                blocks,
                span: decl.span,
            });
            continue;
        }

        if let Some(rest) = code.strip_prefix('!')
            && let Some((id, loc)) = parse_di_location(rest)
        {
            module.di_locs.insert(id, loc);
            i += 1;
            continue;
        }

        if !is_valid_top_level_directive(code) {
            let tok = code.split_whitespace().next().unwrap_or(code);
            errors.push(ParseError {
                message: format!("unexpected top-level syntax `{tok}`"),
                span: Span::from_line(line_no, raw),
            });
        }

        i += 1;
    }

    if errors.is_empty() {
        Ok(module)
    } else {
        Err(errors)
    }
}

pub fn strip_comment(line: &str) -> &str {
    let mut in_str = false;
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if in_str {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_str = false;
            }
        } else if ch == '"' {
            in_str = true;
        } else if ch == ';' {
            return &line[..idx];
        }
    }
    line
}

fn balanced_parens(s: &str) -> bool {
    let mut depth = 0i32;
    let mut in_str = false;
    let mut esc = false;
    for ch in s.chars() {
        if in_str {
            if esc {
                esc = false;
            } else if ch == '\\' {
                esc = true;
            } else if ch == '"' {
                in_str = false;
            }
        } else {
            match ch {
                '"' => in_str = true,
                '(' => depth += 1,
                ')' => depth -= 1,
                _ => {}
            }
        }
    }
    depth <= 0
}

fn balanced_brackets(s: &str) -> bool {
    let mut depth = 0i32;
    let mut in_str = false;
    let mut esc = false;
    for ch in s.chars() {
        if in_str {
            if esc {
                esc = false;
            } else if ch == '\\' {
                esc = true;
            } else if ch == '"' {
                in_str = false;
            }
        } else {
            match ch {
                '"' => in_str = true,
                '[' => depth += 1,
                ']' => depth -= 1,
                _ => {}
            }
        }
    }
    depth <= 0
}

fn parse_global(code: &str, line: usize, raw: &str) -> Option<Global> {
    let (lhs, rhs) = code.split_once('=')?;
    let name = lhs.trim().to_string();
    if !name.starts_with('@') {
        return None;
    }
    let is_constant = rhs.split_whitespace().any(|t| t == "constant");
    Some(Global {
        span: Span::subspan(line, raw, &name),
        name,
        is_constant,
    })
}

fn parse_block_label(stmt: &str) -> Option<String> {
    if stmt.ends_with(':') && !stmt.contains('=') && !stmt.contains(' ') {
        let label = stmt.trim_end_matches(':').trim();
        if !label.is_empty() {
            return Some(label.to_string());
        }
    }
    None
}

fn parse_signature(
    sig: &str,
    is_define: bool,
    line: usize,
    raw: &str,
) -> Result<(FunctionDecl, PtrAttrs), ParseError> {
    let at_idx = sig.find('@').ok_or_else(|| ParseError {
        message: "expected function name starting with `@`".to_string(),
        span: Span::from_line(line, raw),
    })?;
    let open_paren = sig[at_idx..].find('(').ok_or_else(|| ParseError {
        message: "expected `(` after function name".to_string(),
        span: Span::from_line(line, raw),
    })? + at_idx;

    let close_paren = find_matching_paren(sig, open_paren).ok_or_else(|| ParseError {
        message: "unclosed `(` in function signature".to_string(),
        span: Span::from_line(line, raw),
    })?;

    let prefix = sig[..at_idx].trim();
    let name = sig[at_idx..open_paren].trim().to_string();
    let params_str = &sig[open_paren + 1..close_paren];
    let suffix = sig[close_paren + 1..].trim();

    let (ret_is_ptr, mut ret_attrs) = parse_return_type(prefix);
    let mut fn_attrs = parse_attrs_from_text(suffix);
    if fn_attrs.allocs {
        ret_attrs.allocs = true;
        ret_attrs.owned = true;
    }
    if is_define && suffix.contains("!borrir.unsafe") {
        fn_attrs.unsafe_ok = true;
    }

    let mut params = Vec::new();
    let mut anon_idx = 0usize;
    if !params_str.trim().is_empty() {
        for part in split_top_level(params_str, ',') {
            let p = part.trim();
            if p.is_empty() || p == "..." {
                continue;
            }
            let param = parse_param(p, &mut anon_idx, line, raw);
            params.push(param);
        }
    }

    Ok((
        FunctionDecl {
            span: Span::subspan(line, raw, &name),
            name,
            ret_is_ptr,
            ret_attrs,
            params,
        },
        fn_attrs,
    ))
}

fn parse_return_type(prefix: &str) -> (bool, PtrAttrs) {
    let attrs = parse_attrs_from_text(prefix);
    // An aggregate return (`{ ptr, i64 }`, `<{ ... }>`, `[2 x ptr]`) is not a
    // pointer even when it contains one.
    let aggregate = prefix.contains('{') || prefix.contains('[');
    let tokens: Vec<&str> = prefix.split_whitespace().collect();
    let ret_is_ptr = !aggregate
        && tokens
            .iter()
            .any(|t| *t == "ptr" || t.ends_with('*') || t.starts_with("ptr("));
    (ret_is_ptr, attrs)
}

fn parse_param(part: &str, anon_idx: &mut usize, line: usize, raw: &str) -> Param {
    let attrs = parse_attrs_from_text(part);
    let tokens = tokenize_preserving_quotes(part);
    let mut name = None;
    for tok in tokens.iter().rev() {
        if tok.starts_with('%') {
            name = Some(tok.clone());
            break;
        }
    }
    let name = name.unwrap_or_else(|| {
        let n = format!("%{}", *anon_idx);
        *anon_idx += 1;
        n
    });
    let is_ptr = tokens
        .iter()
        .any(|t| t == "ptr" || t.ends_with('*') || t.starts_with("ptr("));
    Param {
        span: Span::subspan(line, raw, &name),
        name,
        is_ptr,
        attrs,
    }
}

fn parse_attrs_from_text(text: &str) -> PtrAttrs {
    let mut attrs = PtrAttrs::default();
    let tokens = tokenize_preserving_quotes(text);
    for tok in tokens.iter() {
        match tok.as_str() {
            "noalias" => attrs.noalias = true,
            "readonly" | "readnone" => attrs.readonly = true,
            "writeonly" => attrs.writeonly = true,
            "nocapture" | "captures(none)" => attrs.nocapture = true,
            "\"borrir.own\"" | "!borrir.own" => attrs.owned = true,
            "\"borrir.move\"" | "!borrir.move" => attrs.moves = true,
            "\"borrir.free\"" | "!borrir.free" => attrs.frees = true,
            "\"borrir.true\"" | "!borrir.true" => attrs.returns_true = true,
            "\"borrir.alloc\"" | "!borrir.alloc" => {
                attrs.allocs = true;
                attrs.owned = true;
            }
            "\"borrir.ref\"" | "!borrir.ref" => {
                attrs.shared = true;
                attrs.readonly = true;
            }
            "\"borrir.mut\"" | "!borrir.mut" => attrs.mutable = true,
            "\"borrir.unsafe\"" | "!borrir.unsafe" => attrs.unsafe_ok = true,
            // Any other LLVM attribute or metadata reference (`noundef`, `align`, `!dbg` ...)
            // needs no rule and is ignored.
            _ => {}
        }
    }
    attrs
}

fn parse_instruction(
    stmt: &str,
    id: usize,
    line: usize,
    raw: &str,
) -> Result<Instruction, ParseError> {
    let (clean, meta_text) = strip_trailing_metadata(stmt);
    let meta = parse_attrs_from_text(meta_text);
    let dbg_loc = meta_text.split("!dbg !").nth(1).and_then(|rest| {
        rest.split(|c: char| !c.is_ascii_digit())
            .next()
            .and_then(|n| n.parse().ok())
    });

    let (result, rhs) = split_assignment(clean);
    let rhs = rhs.trim();
    let span = Span::from_line(line, raw);

    let kind = if let Some(rest) = rhs.strip_prefix("alloca") {
        let ty = rest.split(',').next().unwrap_or("").trim().to_string();
        if ty.is_empty() {
            return Err(ParseError {
                message: "`alloca` requires a type operand".to_string(),
                span,
            });
        }
        InstKind::Alloca { ty }
    } else if rhs.starts_with("load ") {
        parse_load(rhs)
    } else if rhs.starts_with("store ") {
        parse_store(rhs)
    } else if rhs.starts_with("getelementptr ") {
        parse_gep(rhs)
    } else if rhs.starts_with("bitcast ") || rhs.starts_with("addrspacecast ") {
        parse_cast(rhs)
    } else if rhs.starts_with("inttoptr ") {
        InstKind::IntToPtr {
            src: extract_cast_src(rhs),
            address_space: rhs.split_once(" to ").and_then(|(_, ty)| pointer_space(ty)),
            copy_of: None,
        }
    } else if rhs.starts_with("ptrtoint ") {
        InstKind::PtrToInt {
            src: extract_cast_src(rhs),
            address_space: rhs.strip_prefix("ptrtoint ").and_then(pointer_space),
            bits: extract_cast_int_bits(rhs),
        }
    } else if rhs.starts_with("select ") {
        parse_select(rhs)
    } else if rhs.starts_with("phi ") {
        parse_phi(rhs)
    } else if is_call_stmt(rhs) {
        parse_call(rhs, &meta)
    } else if rhs.starts_with("ret ") || rhs == "ret" {
        parse_ret(rhs)
    } else if rhs.starts_with("br ") {
        parse_br(rhs)
    } else if rhs.starts_with("switch ") {
        parse_switch(rhs)
    } else if rhs == "unreachable" {
        InstKind::Unreachable
    } else if let Some(k) = parse_ptr_null_cmp(rhs).or_else(|| parse_integer_test(rhs)) {
        k
    } else {
        let opcode = rhs.split_whitespace().next().unwrap_or("");
        if !is_valid_llvm_opcode(opcode) {
            return Err(ParseError {
                message: format!("unknown LLVM IR instruction `{opcode}`"),
                span,
            });
        }
        let operands = extract_arith_operands(rhs);
        InstKind::Other {
            opcode: opcode.to_string(),
            operands,
        }
    };

    Ok(Instruction {
        id,
        result,
        kind,
        meta,
        dbg_loc,
        span,
    })
}

fn is_terminator(kind: &InstKind) -> bool {
    match kind {
        InstKind::Ret { .. }
        | InstKind::Br { .. }
        | InstKind::Switch { .. }
        | InstKind::Unreachable => true,
        InstKind::Call { edges, .. } => !edges.is_empty(),
        _ => false,
    }
}

/// A `!N = [distinct] !DILocation(...)` entry: the inline frame a `!dbg`
/// reference names. Only the statement-key fields are kept; anything else in
/// the entry (or any other `!` metadata line) returns `None` and is skipped
/// as before.
fn parse_di_location(rest: &str) -> Option<(u32, DiLoc)> {
    let (id, rhs) = rest.split_once('=')?;
    let id = id.trim().parse().ok()?;
    let rhs = rhs.trim();
    let rhs = rhs.strip_prefix("distinct ").unwrap_or(rhs);
    let rhs = rhs.strip_prefix("!DILocation(")?;
    let rhs = rhs.strip_suffix(')')?;
    let mut line = None;
    let mut column = None;
    let mut scope = None;
    let mut inlined_at = None;
    for field in rhs.split(',') {
        let Some((key, value)) = field.split_once(':') else {
            continue;
        };
        let value = value.trim();
        match key.trim() {
            "line" => line = value.parse().ok(),
            "column" => column = value.parse().ok(),
            "scope" => scope = value.strip_prefix('!').and_then(|n| n.parse().ok()),
            "inlinedAt" => inlined_at = value.strip_prefix('!').and_then(|n| n.parse().ok()),
            _ => {}
        }
    }
    Some((
        id,
        DiLoc {
            line: line?,
            column,
            scope: scope?,
            inlined_at,
        },
    ))
}

fn is_valid_top_level_directive(code: &str) -> bool {
    code.starts_with("target ")
        || code.starts_with("source_filename")
        || code.starts_with("attributes ")
        || code.starts_with('!')
        || code.starts_with('%') && code.contains('=')
        || code.starts_with('$') && code.contains('=')
        || code.starts_with("module asm")
        || code.starts_with("uselistorder")
}

fn is_valid_llvm_opcode(op: &str) -> bool {
    matches!(
        op,
        "fneg"
            | "add"
            | "fadd"
            | "sub"
            | "fsub"
            | "mul"
            | "fmul"
            | "udiv"
            | "sdiv"
            | "fdiv"
            | "urem"
            | "srem"
            | "frem"
            | "shl"
            | "lshr"
            | "ashr"
            | "and"
            | "or"
            | "xor"
            | "extractelement"
            | "insertelement"
            | "shufflevector"
            | "extractvalue"
            | "insertvalue"
            | "fence"
            | "cmpxchg"
            | "atomicrmw"
            | "trunc"
            | "zext"
            | "sext"
            | "fptrunc"
            | "fpext"
            | "fptoui"
            | "fptosi"
            | "uitofp"
            | "sitofp"
            | "icmp"
            | "fcmp"
            | "freeze"
            | "va_arg"
            | "landingpad"
            | "catchpad"
            | "cleanuppad"
            | "resume"
            | "catchswitch"
            | "catchret"
            | "cleanupret"
            | "indirectbr"
            | "callbr"
    )
}

/// Split trailing instruction metadata off an instruction: `call void @f(ptr %p), !borrir.move !0`
/// becomes `("call void @f(ptr %p)", "!borrir.move !0")`. The tail is the text the attribute
/// vocabulary is read from, so instruction metadata and argument attributes are parsed by one
/// function instead of two.
fn strip_trailing_metadata(stmt: &str) -> (&str, &str) {
    // Ignore commas inside inline asm strings, call parentheses, and `switch`/`phi` brackets.
    let mut in_str = false;
    let mut esc = false;
    let mut paren = 0i32;
    let mut bracket = 0i32;
    for (idx, ch) in stmt.char_indices() {
        if in_str {
            if esc {
                esc = false;
            } else if ch == '\\' {
                esc = true;
            } else if ch == '"' {
                in_str = false;
            }
            continue;
        }
        match ch {
            '"' => in_str = true,
            '(' => paren += 1,
            ')' => paren -= 1,
            '[' => bracket += 1,
            ']' => bracket -= 1,
            ',' if paren == 0 && bracket == 0 => {
                let after = stmt[idx + 1..].trim_start();
                if after.starts_with('!') {
                    let tail = stmt.len() - after.len();
                    return (stmt[..idx].trim_end(), &stmt[tail..]);
                }
            }
            _ => {}
        }
    }
    (stmt, "")
}

fn split_assignment(s: &str) -> (Option<String>, &str) {
    if !s.starts_with('%') {
        return (None, s);
    }
    if let Some(eq) = s.find('=') {
        let lhs = s[..eq].trim();
        if lhs.starts_with('%') && !lhs.contains(' ') {
            return (Some(lhs.to_string()), s[eq + 1..].trim());
        }
    }
    (None, s)
}

fn parse_load(rhs: &str) -> InstKind {
    // load [atomic] [volatile] <ty>, ptr <pointer>[, align N]
    let parts = split_top_level(rhs, ',');
    // The type may be address-space qualified (`ptr addrspace(256)`, the
    // kernel's percpu pointers), so any token naming a pointer type counts —
    // the same test `parse_store` and `parse_select` apply to theirs.
    let loads_ptr = parts
        .first()
        .map(|p| {
            p.split_whitespace()
                .any(|t| t == "ptr" || t.ends_with('*') || t.starts_with("ptr("))
        })
        .unwrap_or(false);
    let ptr = parts
        .get(1)
        .and_then(|p| extract_operand_value(p))
        .unwrap_or_default();
    InstKind::Load { ptr, loads_ptr }
}

fn parse_store(rhs: &str) -> InstKind {
    // store [atomic] [volatile] <ty> <val>, ptr <pointer>[, align N]
    let parts = split_top_level(rhs, ',');
    let first = parts.first().map(|s| s.as_str()).unwrap_or("");
    let first_toks: Vec<&str> = first.split_whitespace().collect();
    let val = first_toks.last().copied().unwrap_or("").to_string();
    let val_is_ptr = first_toks
        .iter()
        .any(|t| *t == "ptr" || t.ends_with('*') || t.starts_with("ptr("));
    let ptr = parts
        .get(1)
        .and_then(|p| extract_operand_value(p))
        .unwrap_or_default();
    InstKind::Store {
        val_ty: store_value_ty(first),
        val,
        val_is_ptr,
        ptr,
    }
}

/// Brackets that open a vector, an array or a literal struct type, each with the bracket that
/// closes it.
const TYPE_BRACKETS: [(char, char); 3] = [('<', '>'), ('[', ']'), ('{', '}')];

/// The type of the value a `store` writes: the first operand without the opcode, its flags and
/// the value.
fn store_value_ty(first: &str) -> String {
    const FLAGS: [&str; 3] = ["store", "atomic", "volatile"];
    let rest = skip_leading_words(first, &FLAGS);

    // A bracketed type runs to the bracket that closes it; any other type is one word.
    let is_open = |c: char| TYPE_BRACKETS.iter().any(|(open, _)| *open == c);
    let is_close = |c: char| TYPE_BRACKETS.iter().any(|(_, close)| *close == c);
    if !rest.starts_with(is_open) {
        return rest.split_whitespace().next().unwrap_or("").to_string();
    }
    let mut depth = 0usize;
    for (at, c) in rest.char_indices() {
        if is_open(c) {
            depth += 1;
        }
        if is_close(c) {
            depth = depth.saturating_sub(1);
        }
        if depth == 0 {
            return rest[..at + c.len_utf8()].to_string();
        }
    }
    rest.to_string()
}

/// `text` without the words of `words` that `text` starts with.
fn skip_leading_words<'t>(text: &'t str, words: &[&str]) -> &'t str {
    let mut rest = text.trim();
    while let Some((word, tail)) = rest.split_once(' ') {
        if !words.contains(&word) {
            break;
        }
        rest = tail.trim_start();
    }
    rest
}

fn parse_gep(rhs: &str) -> InstKind {
    // getelementptr [inbounds] <ty>, ptr <base>, <idx_ty> <idx>, ...
    let parts = split_top_level(rhs, ',');
    let base = parts
        .get(1)
        .and_then(|p| extract_operand_value(p))
        .unwrap_or_default();
    let indices = parts
        .iter()
        .skip(2)
        .filter_map(|p| extract_operand_value(p))
        .collect();
    InstKind::GetElementPtr {
        source_ty: parts.first().map(|p| gep_source_ty(p)).unwrap_or_default(),
        base,
        indices,
    }
}

/// The type in the first operand of a `getelementptr`, without the opcode and its flags.
fn gep_source_ty(first: &str) -> String {
    const FLAGS: [&str; 4] = ["getelementptr", "inbounds", "nuw", "nusw"];
    skip_leading_words(first, &FLAGS).to_string()
}

fn parse_cast(rhs: &str) -> InstKind {
    // bitcast <ty1> <val> to <ty2>
    let (left, right) = rhs.split_once(" to ").unwrap_or((rhs, ""));
    let left_toks: Vec<&str> = left.split_whitespace().collect();
    let src = left_toks.last().copied().unwrap_or("").to_string();
    let src_is_ptr = left_toks.iter().any(|t| *t == "ptr" || t.ends_with('*'));
    let dst_is_ptr = right
        .split_whitespace()
        .any(|t| t == "ptr" || t.ends_with('*'));
    InstKind::BitCast {
        src,
        src_is_ptr,
        dst_is_ptr,
    }
}

fn extract_cast_src(rhs: &str) -> String {
    let (left, _) = rhs.split_once(" to ").unwrap_or((rhs, ""));
    left.split_whitespace().last().unwrap_or("").to_string()
}

fn parse_pointer_layout(layout: &str) -> PointerLayout {
    let mut pointers = PointerLayout::default();
    for spec in layout.split('-') {
        if let Some(spaces) = spec.strip_prefix("ni:") {
            pointers
                .non_integral
                .extend(spaces.split(':').filter_map(|s| s.parse::<u32>().ok()));
        } else if let Some((space, sizes)) = spec.strip_prefix('p').and_then(|s| s.split_once(':'))
        {
            // Unstable pointers and pointers with external state cannot be
            // reconstructed from the integer representation alone.
            let number = space.trim_start_matches(['u', 'e']);
            let Ok(id) = (if number.is_empty() { "0" } else { number }).parse::<u32>() else {
                continue;
            };
            if number != space {
                pointers.non_integral.insert(id);
            }
            if let Some(bits) = sizes.split(':').next().and_then(|s| s.parse().ok()) {
                pointers.widths.insert(id, bits);
            }
        }
    }
    pointers
}

/// Read the address space of a scalar pointer, excluding vectors and unknown types.
fn pointer_space(ty: &str) -> Option<u32> {
    let mut words = ty.split_whitespace();
    match words.next()? {
        "ptr" => match words.next() {
            Some(word) if word.starts_with("addrspace") => word
                .strip_prefix("addrspace(")?
                .strip_suffix(')')?
                .parse()
                .ok(),
            _ => Some(0),
        },
        word if word.ends_with('*') => Some(0),
        _ => None,
    }
}

/// Width of the integer a cast produces (`ptrtoint ptr %p to i64` is 64).
fn extract_cast_int_bits(rhs: &str) -> Option<u32> {
    let (_, right) = rhs.split_once(" to ")?;
    let ty = right.split([' ', ',']).next()?;
    ty.strip_prefix('i')?.parse().ok()
}

fn parse_select(rhs: &str) -> InstKind {
    // select i1 <cond>, <ty> <v1>, <ty> <v2>
    let parts = split_top_level(rhs, ',');
    let cond = parts
        .first()
        .and_then(|p| extract_operand_value(p))
        .unwrap_or_default();
    let tpart = parts.get(1).map(|s| s.as_str()).unwrap_or("");
    let fpart = parts.get(2).map(|s| s.as_str()).unwrap_or("");
    let is_ptr = tpart
        .split_whitespace()
        .any(|t| t == "ptr" || t.ends_with('*'));
    let true_val = extract_operand_value(tpart).unwrap_or_default();
    let false_val = extract_operand_value(fpart).unwrap_or_default();
    InstKind::Select {
        cond,
        true_val,
        false_val,
        is_ptr,
    }
}

/// Label a block gets when the IR gives the block none. Only an entry block can go without.
const IMPLICIT_ENTRY_LABEL: &str = "entry";

/// Make every `phi` name an unlabelled entry block by the label `blocks` stores for that block.
///
/// LLVM numbers an unlabelled entry block after the unnamed parameters (`%1` after `%0`), and a
/// `phi` names the block by that number. Clang leaves every entry block unlabelled, so without
/// this no `phi` operand that comes from an entry block is matched to its edge.
fn name_implicit_entry_in_phis(params: &[Param], blocks: &mut [BasicBlock]) {
    let unnamed_params = params.iter().filter(|p| is_unnamed_local(&p.name)).count();
    let number = unnamed_params.to_string();

    // A block that carries the number as its label shows that the entry block was labelled, or
    // that the function numbers its values another way.
    let entry_is_implicit = blocks
        .first()
        .is_some_and(|b| b.label == IMPLICIT_ENTRY_LABEL);
    if !entry_is_implicit || blocks.iter().any(|b| b.label == number) {
        return;
    }

    for inst in blocks.iter_mut().flat_map(|b| &mut b.instructions) {
        let InstKind::Phi { incoming, .. } = &mut inst.kind else {
            continue;
        };
        for (_, label) in incoming.iter_mut().filter(|(_, label)| *label == number) {
            *label = IMPLICIT_ENTRY_LABEL.to_string();
        }
    }
}

/// Whether `name` is a local that LLVM numbered because the IR gave no name (`%0`, `%12`).
fn is_unnamed_local(name: &str) -> bool {
    name.strip_prefix('%')
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

fn parse_phi(rhs: &str) -> InstKind {
    // phi <ty> [ <val1>, %bb1 ], [ <val2>, %bb2 ]
    let before_bracket = rhs.split('[').next().unwrap_or("");
    let is_ptr = before_bracket
        .split_whitespace()
        .any(|t| t == "ptr" || t.ends_with('*'));
    let mut incoming = Vec::new();
    let mut rest = rhs;
    while let Some(open) = rest.find('[') {
        rest = &rest[open + 1..];
        if let Some(close) = rest.find(']') {
            let inner = &rest[..close];
            let pair = split_top_level(inner, ',');
            if pair.len() >= 2 {
                let val = pair[0].trim().to_string();
                let lbl = pair[1].trim().trim_start_matches('%').to_string();
                incoming.push((val, lbl));
            }
            rest = &rest[close + 1..];
        } else {
            break;
        }
    }
    InstKind::Phi { is_ptr, incoming }
}

fn is_call_stmt(rhs: &str) -> bool {
    rhs.starts_with("call ")
        || rhs.starts_with("tail call ")
        || rhs.starts_with("musttail call ")
        || rhs.starts_with("notail call ")
        || rhs.starts_with("invoke ")
}

fn parse_call(rhs: &str, meta: &PtrAttrs) -> InstKind {
    // Check for inline assembly: `call <ret> asm [sideeffect] "..." , "..." (<args>)`
    let is_asm = rhs.contains(" asm ");
    if is_asm {
        // Find the last balanced `(...)` which holds the asm operand list.
        let (args, ret_is_ptr) = parse_asm_call(rhs);
        return InstKind::Call {
            callee: "asm".to_string(),
            is_asm: true,
            ret_is_ptr,
            ret_attrs: PtrAttrs::default(),
            args,
            attrs: meta.clone(),
            edges: Vec::new(),
        };
    }

    // Locate callee (`@name` or `%fn`) before the argument list `(...)`.
    // Note that function types like `void (ptr)` can appear before `@name`.
    let (callee, args_str, prefix, suffix) = split_call_parts(rhs);
    let (ret_is_ptr, ret_attrs) = parse_return_type(prefix);
    let mut attrs = parse_attrs_from_text(suffix);
    if meta.moves {
        attrs.moves = true;
    }
    if meta.frees {
        attrs.frees = true;
    }
    if meta.allocs {
        attrs.allocs = true;
        attrs.owned = true;
    }
    if meta.owned {
        attrs.owned = true;
    }
    if meta.unsafe_ok {
        attrs.unsafe_ok = true;
    }

    let mut args = Vec::new();
    if !args_str.trim().is_empty() {
        for part in split_top_level(args_str, ',') {
            let p = part.trim();
            if p.is_empty() {
                continue;
            }
            let arg_attrs = parse_attrs_from_text(p);
            let toks = tokenize_preserving_quotes(p);
            let is_ptr = toks
                .iter()
                .any(|t| t == "ptr" || t.ends_with('*') || t.starts_with("ptr("));
            let value = extract_operand_value(p).unwrap_or_default();
            args.push(CallArg {
                value,
                is_ptr,
                attrs: arg_attrs,
            });
        }
    }

    InstKind::Call {
        callee,
        is_asm: false,
        ret_is_ptr,
        ret_attrs,
        args,
        attrs,
        edges: if rhs.starts_with("invoke ") {
            extract_invoke_targets(rhs)
        } else {
            Vec::new()
        },
    }
}

/// Successor labels of `invoke ... to label %normal unwind label %lpad`.
fn extract_invoke_targets(rhs: &str) -> Vec<String> {
    let mut out = Vec::new();
    for key in ["to label ", "unwind label "] {
        if let Some(idx) = rhs.find(key) {
            let lbl: String = rhs[idx + key.len()..]
                .trim_start()
                .trim_start_matches('%')
                .chars()
                .take_while(|c| !c.is_whitespace() && *c != ',')
                .collect();
            if !lbl.is_empty() {
                out.push(lbl);
            }
        }
    }
    out
}

fn parse_asm_call(rhs: &str) -> (Vec<CallArg>, bool) {
    let before_asm = rhs.split(" asm ").next().unwrap_or("");
    let ret_is_ptr = before_asm
        .split_whitespace()
        .any(|t| t == "ptr" || t.ends_with('*'));
    // Find the argument list's '(': the first one after the template and constraint strings
    // have closed. The last '(' outside quotes is wrong once the operands carry
    // `elementtype(...)` — the last one of those would win instead.
    let mut last_open = None;
    let mut in_str = false;
    let mut esc = false;
    let mut closed_strings = 0;
    for (idx, ch) in rhs.char_indices() {
        if in_str {
            if esc {
                esc = false;
            } else if ch == '\\' {
                esc = true;
            } else if ch == '"' {
                in_str = false;
                closed_strings += 1;
            }
        } else if ch == '"' {
            in_str = true;
        } else if ch == '(' && closed_strings >= 2 {
            last_open = Some(idx);
            break;
        }
    }
    let mut args = Vec::new();
    if let Some(open) = last_open
        && let Some(close) = find_matching_paren(rhs, open)
    {
        let inner = &rhs[open + 1..close];
        for part in split_top_level(inner, ',') {
            let p = part.trim();
            if p.is_empty() {
                continue;
            }
            let attrs = parse_attrs_from_text(p);
            let toks = tokenize_preserving_quotes(p);
            let is_ptr = toks.iter().any(|t| t == "ptr" || t.ends_with('*'));
            let value = extract_operand_value(p).unwrap_or_default();
            args.push(CallArg {
                value,
                is_ptr,
                attrs,
            });
        }
    }
    (args, ret_is_ptr)
}

fn split_call_parts(rhs: &str) -> (String, &str, &str, &str) {
    // Find `@ident(` or `%ident(` outside quotes.
    let bytes = rhs.as_bytes();
    let mut in_str = false;
    let mut esc = false;
    let mut paren = 0i32;
    let mut callee_start = None;
    let mut open_paren = None;

    for (idx, ch) in rhs.char_indices() {
        if in_str {
            if esc {
                esc = false;
            } else if ch == '\\' {
                esc = true;
            } else if ch == '"' {
                in_str = false;
            }
            continue;
        }
        match ch {
            '"' => in_str = true,
            '(' => {
                if paren == 0 && callee_start.is_some() {
                    open_paren = Some(idx);
                    break;
                }
                paren += 1;
            }
            ')' => paren -= 1,
            '@' | '%' if paren == 0 => {
                // Verify this is preceded by whitespace (start of callee token)
                if idx == 0 || bytes[idx - 1].is_ascii_whitespace() {
                    callee_start = Some(idx);
                }
            }
            _ => {}
        }
    }

    if let (Some(cs), Some(op)) = (callee_start, open_paren)
        && let Some(cp) = find_matching_paren(rhs, op)
    {
        let prefix = rhs[..cs].trim();
        let callee = rhs[cs..op].trim().to_string();
        let args = &rhs[op + 1..cp];
        let suffix = rhs[cp + 1..].trim();
        return (callee, args, prefix, suffix);
    }

    (String::new(), "", rhs, "")
}

fn parse_ret(rhs: &str) -> InstKind {
    let rest = rhs.strip_prefix("ret").unwrap_or("").trim();
    if rest.is_empty() || rest == "void" {
        return InstKind::Ret {
            val: None,
            is_ptr: false,
        };
    }
    let toks = tokenize_preserving_quotes(rest);
    let is_ptr = toks.iter().any(|t| t == "ptr" || t.ends_with('*'));
    let val = extract_operand_value(rest);
    InstKind::Ret { val, is_ptr }
}

/// `icmp eq|ne ptr %p, null` or `icmp eq|ne ptr null, %p`.
fn parse_ptr_null_cmp(rhs: &str) -> Option<InstKind> {
    let rest = rhs.strip_prefix("icmp ")?.trim_start();
    let (eq, rest) = if let Some(r) = rest.strip_prefix("eq ") {
        (true, r)
    } else {
        (false, rest.strip_prefix("ne ")?)
    };
    let rest = rest.trim_start();
    // `ptr` or `ptr addrspace(N)` — kernel percpu pointers carry the
    // address space on the compared type.
    let rest = rest.strip_prefix("ptr")?;
    let rest = if let Some(after) = rest.strip_prefix(" addrspace(") {
        after
            .find(')')
            .map(|i| after[i + 1..].trim_start())
            .unwrap_or(after)
    } else {
        rest.trim_start()
    };
    let ops: Vec<&str> = rest.split(',').map(str::trim).collect();
    let ptr = match ops.as_slice() {
        [a, "null"] if a.starts_with('%') => a,
        ["null", b] if b.starts_with('%') => b,
        _ => return None,
    };
    Some(InstKind::PtrNullCmp {
        ptr: ptr.to_string(),
        eq,
    })
}

/// Parse flag operations from the complete statement, after removing comments
/// and metadata. The diagnostic span may contain only the first source line.
fn parse_integer_test(rhs: &str) -> Option<InstKind> {
    let (op, rest) = rhs.split_once(char::is_whitespace)?;
    let zero_test = |src: &str, inverted| {
        src.starts_with('%').then(|| InstKind::ZeroTest {
            src: src.to_string(),
            inverted,
        })
    };
    match op {
        "zext" | "sext" | "trunc" => {
            let (input, _) = rest.split_once(" to ")?;
            let mut words = input.split_whitespace();
            let mut ty = words.next()?;
            let mut nuw = false;
            while matches!(ty, "nuw" | "nsw" | "nneg") {
                nuw |= ty == "nuw";
                ty = words.next()?;
            }
            if (op == "trunc" && !nuw) || !ty.starts_with('i') {
                return None;
            }
            zero_test(words.next()?, false)
        }
        "xor" | "icmp" => {
            let (left, right) = rest.split_once(',')?;
            let mut words = left.split_whitespace();
            let predicate = if op == "icmp" { words.next()? } else { "xor" };
            let bits = words.next()?.strip_prefix('i')?.parse::<u32>().ok()?;
            let lhs = words.next()?;
            if words.next().is_some() {
                return None;
            }
            let (src, literal, constant_first) = match (lhs, right.trim()) {
                (a, b) if a.starts_with('%') => (a, b, false),
                (a, b) if b.starts_with('%') => (b, a, true),
                _ => return None,
            };
            let constant = match literal {
                "true" if bits == 1 => "1",
                "false" if bits == 1 => "0",
                n => {
                    let digits = n.strip_prefix('-').unwrap_or(n);
                    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                        return None;
                    }
                    n
                }
            };
            if op == "xor" {
                if bits != 1 || constant != "1" {
                    return None;
                }
                return zero_test(src, true);
            }
            if constant == "0" && matches!(predicate, "eq" | "ne") {
                return zero_test(src, predicate == "eq");
            }
            Some(InstKind::IntCmp {
                src: src.to_string(),
                comparison: IntComparison {
                    predicate: predicate.to_string(),
                    bits,
                    constant: constant.to_string(),
                    constant_first,
                },
            })
        }
        _ => None,
    }
}

fn parse_br(rhs: &str) -> InstKind {
    let parts = split_top_level(rhs, ',');
    let mut targets = Vec::new();
    let mut cond = None;
    for part in parts {
        let p = part.trim();
        if let Some(lbl_idx) = p.find("label ") {
            let lbl = p[lbl_idx + 6..].trim().trim_start_matches('%').to_string();
            targets.push(lbl);
        } else if p.contains("i1 ") {
            cond = extract_operand_value(p);
        }
    }
    InstKind::Br { targets, cond }
}

fn parse_switch(rhs: &str) -> InstKind {
    // switch <ty> <val>, label %default [ <ty> <c1>, label %t1  <ty> <c2>, label %t2 ]
    let parts = split_top_level(rhs, ',');
    let val = parts
        .first()
        .and_then(|p| extract_operand_value(p))
        .unwrap_or_default();
    let mut targets = Vec::new();
    let mut cases = Vec::new();

    // Extract default target before `[`
    let before_bracket = rhs.split('[').next().unwrap_or(rhs);
    if let Some(idx) = before_bracket.find("label ") {
        let tok: String = before_bracket[idx + 6..]
            .trim_start()
            .chars()
            .take_while(|c| !c.is_whitespace() && *c != ',' && *c != '[')
            .collect();
        let lbl = tok.trim_start_matches('%').to_string();
        if !lbl.is_empty() {
            targets.push(lbl.clone());
            cases.push(("default".to_string(), lbl));
        }
    }

    // Extract `[ <ty> <val>, label %target ... ]` cases
    if let Some(open) = rhs.find('[')
        && let Some(close) = rhs[open + 1..].find(']')
    {
        let inner = &rhs[open + 1..open + 1 + close];
        let mut rest = inner;
        while let Some(lbl_pos) = rest.find("label ") {
            let prefix = rest[..lbl_pos].trim().trim_end_matches(',').trim();
            let case_val = prefix
                .split_whitespace()
                .last()
                .unwrap_or("?")
                .trim_end_matches(',');
            rest = &rest[lbl_pos + 6..];
            let tok: String = rest
                .trim_start()
                .chars()
                .take_while(|c| !c.is_whitespace() && *c != ',' && *c != ']')
                .collect();
            let tgt = tok.trim_start_matches('%').to_string();
            if !tgt.is_empty() {
                targets.push(tgt.clone());
                cases.push((format!("case {case_val}"), tgt));
            }
            if let Some(after) = rest.find(&tok) {
                rest = &rest[after + tok.len()..];
            }
        }
    }

    InstKind::Switch {
        val,
        targets,
        cases,
    }
}

fn extract_operand_value(s: &str) -> Option<String> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return None;
    }
    // Handle `getelementptr (...)` inline constant expressions gently
    if let Some(pos) = trimmed.rfind('%') {
        let tail = &trimmed[pos..];
        let tok: String = tail
            .chars()
            .take_while(|c| !c.is_whitespace() && *c != ',' && *c != ')' && *c != ']')
            .collect();
        if tok.len() > 1 {
            return Some(tok);
        }
    }
    if let Some(pos) = trimmed.rfind('@') {
        let tail = &trimmed[pos..];
        let tok: String = tail
            .chars()
            .take_while(|c| !c.is_whitespace() && *c != ',' && *c != ')' && *c != ']')
            .collect();
        if tok.len() > 1 {
            return Some(tok);
        }
    }
    trimmed.split_whitespace().last().map(|t| t.to_string())
}

/// Operands of an unmodelled arithmetic or cast op: the registers `%…` plus
/// the integer and `true`/`false` literals (`and i32 %a, %b`, `or i1 true, %c`,
/// `trunc i8 1 to i1`). Literals ride along so a constant chain over such an
/// op can be folded; they never name a register, so every existing consumer
/// of `InstKind::Other` (liveness, dereference seeding, atomic-store probes)
/// skips them exactly as it skips a type token.
fn extract_arith_operands(rhs: &str) -> Vec<String> {
    // A cast's `to <ty>` tail is a type, not an operand.
    let head = rhs.split_once(" to ").map(|(h, _)| h).unwrap_or(rhs);
    let mut out = Vec::new();
    for part in head.split(',') {
        // Every part carries `<opcode> <ty…>` before or around its operand;
        // words that name neither a register nor a literal (the opcode, the
        // type, `x` in a vector type) are dropped by this same test.
        for word in part.split_whitespace() {
            if word.starts_with('%') || word == "true" || word == "false" {
                out.push(word.to_string());
            } else if let Ok(n) = word.parse::<i64>() {
                out.push(n.to_string());
            }
        }
    }
    out
}

/// Byte index of the `{` that opens a function body in a `define` header.
///
/// The body brace is the first `{` after the parameter list, so literal
/// struct return types (`define { i64, i64 } @f(...) {`) are not mistaken
/// for it.
fn body_brace(header: &str) -> Option<usize> {
    let at = header.find('@')?;
    let open = header[at..].find('(')? + at;
    let close = find_matching_paren(header, open)?;
    header[close..].find('{').map(|b| close + b)
}

fn find_matching_paren(s: &str, open_idx: usize) -> Option<usize> {
    let mut depth = 0i32;
    let mut in_str = false;
    let mut esc = false;
    for (idx, ch) in s[open_idx..].char_indices() {
        if in_str {
            if esc {
                esc = false;
            } else if ch == '\\' {
                esc = true;
            } else if ch == '"' {
                in_str = false;
            }
            continue;
        }
        match ch {
            '"' => in_str = true,
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(open_idx + idx);
                }
            }
            _ => {}
        }
    }
    None
}

fn split_top_level(s: &str, sep: char) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut paren = 0i32;
    let mut bracket = 0i32;
    let mut brace = 0i32;
    let mut in_str = false;
    let mut esc = false;

    for ch in s.chars() {
        if in_str {
            cur.push(ch);
            if esc {
                esc = false;
            } else if ch == '\\' {
                esc = true;
            } else if ch == '"' {
                in_str = false;
            }
            continue;
        }
        match ch {
            '"' => {
                in_str = true;
                cur.push(ch);
            }
            '(' => {
                paren += 1;
                cur.push(ch);
            }
            ')' => {
                paren -= 1;
                cur.push(ch);
            }
            '[' => {
                bracket += 1;
                cur.push(ch);
            }
            ']' => {
                bracket -= 1;
                cur.push(ch);
            }
            '{' => {
                brace += 1;
                cur.push(ch);
            }
            '}' => {
                brace -= 1;
                cur.push(ch);
            }
            c if c == sep && paren == 0 && bracket == 0 && brace == 0 => {
                parts.push(cur);
                cur = String::new();
            }
            _ => cur.push(ch),
        }
    }
    if !cur.is_empty() {
        parts.push(cur);
    }
    parts
}

fn tokenize_preserving_quotes(s: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut in_str = false;
    let mut esc = false;
    let mut paren = 0i32;

    for ch in s.chars() {
        if in_str {
            cur.push(ch);
            if esc {
                esc = false;
            } else if ch == '\\' {
                esc = true;
            } else if ch == '"' {
                in_str = false;
            }
            continue;
        }
        match ch {
            '"' => {
                in_str = true;
                cur.push(ch);
            }
            '(' => {
                paren += 1;
                cur.push(ch);
            }
            ')' => {
                paren -= 1;
                cur.push(ch);
            }
            c if c.is_whitespace() && paren == 0 => {
                if !cur.is_empty() {
                    tokens.push(std::mem::take(&mut cur));
                }
            }
            _ => cur.push(ch),
        }
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }
    tokens
}
