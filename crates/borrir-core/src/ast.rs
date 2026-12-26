//! Source spans and AST types for parsed textual LLVM IR modules.

use std::collections::{BTreeMap, BTreeSet, HashMap};

/// A 1-based line and column span within an LLVM IR source file.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Span {
    pub line: usize,
    pub col: usize,
    pub len: usize,
    pub text: String,
}

impl Span {
    pub fn new(line: usize, col: usize, len: usize, text: impl Into<String>) -> Self {
        Self {
            line,
            col,
            len: len.max(1),
            text: text.into(),
        }
    }

    pub fn from_line(line: usize, raw_line: &str) -> Self {
        let trimmed_start = raw_line.len() - raw_line.trim_start().len();
        let trimmed = raw_line.trim();
        Self {
            line,
            col: trimmed_start + 1,
            len: trimmed.len().max(1),
            text: raw_line.to_string(),
        }
    }

    pub fn subspan(line: usize, raw_line: &str, needle: &str) -> Self {
        if let Some(idx) = raw_line.find(needle) {
            Self {
                line,
                col: idx + 1,
                len: needle.len().max(1),
                text: raw_line.to_string(),
            }
        } else {
            Self::from_line(line, raw_line)
        }
    }
}

/// Ownership / aliasing attributes extracted from LLVM IR parameters, returns, or metadata.
///
/// LLVM attributes this checker has no rule for (`noundef`, `align`, ...) are recognized as
/// tokens and ignored, so they are not carried here.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PtrAttrs {
    /// Marks an allocator only on a *return* type (`noalias ptr`). On parameters and call
    /// arguments it is accepted and ignored — a mutable borrow is already the default there.
    pub noalias: bool,
    pub readonly: bool,
    /// The callee only writes through the pointer. Read only by
    /// `CheckOptions::assume_external_reads`, which this attribute overrides.
    pub writeonly: bool,
    /// The callee does not keep the pointer after the call returns (`nocapture`, or
    /// `captures(none)` as LLVM 21 spells it). Read only by `CheckOptions::escape_on_call`.
    pub nocapture: bool,
    /// The callee returns a known-constant `i1` true (`"borrir.true"` on the
    /// declaration). A rules fact for guards whose false arm is a report path
    /// (the kernel's `__list_add_valid_or_report`): the fact folds a branch on
    /// the call's result to its true edge. A function attribute, not a
    /// parameter one; `PtrAttrs` is the module-wide attribute vocabulary.
    pub returns_true: bool,
    pub owned: bool,
    pub moves: bool,
    pub frees: bool,
    pub allocs: bool,
    pub shared: bool,
    pub mutable: bool,
    pub unsafe_ok: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Global {
    pub name: String,
    pub is_constant: bool,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Param {
    pub name: String,
    pub is_ptr: bool,
    pub attrs: PtrAttrs,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FunctionDecl {
    pub name: String,
    pub ret_is_ptr: bool,
    pub ret_attrs: PtrAttrs,
    pub params: Vec<Param>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallArg {
    pub value: String,
    pub is_ptr: bool,
    pub attrs: PtrAttrs,
}

/// A scalar integer comparison with one literal operand. Retaining the
/// operand order distinguishes signed and unsigned inequalities in reverse.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct IntComparison {
    pub predicate: String,
    pub bits: u32,
    pub constant: String,
    pub constant_first: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstKind {
    Alloca {
        ty: String,
    },
    Load {
        ptr: String,
        loads_ptr: bool,
    },
    Store {
        /// Type of the stored value (`ptr`, `i32`, `<2 x ptr>`).
        val_ty: String,
        val: String,
        val_is_ptr: bool,
        ptr: String,
    },
    GetElementPtr {
        /// Type the indices step through (`%struct.s`, `i8`, `[4 x ptr]`).
        source_ty: String,
        base: String,
        indices: Vec<String>,
    },
    BitCast {
        src: String,
        src_is_ptr: bool,
        dst_is_ptr: bool,
    },
    IntToPtr {
        src: String,
        address_space: Option<u32>,
        /// The pointer this integer was cast from, when `src` is a full-width `ptrtoint` of
        /// one: the result is then a copy of that pointer. Filled in by the checker.
        copy_of: Option<String>,
    },
    PtrToInt {
        src: String,
        address_space: Option<u32>,
        /// Width of the integer result (`i64` is 64); `None` for a vector or unknown type.
        bits: Option<u32>,
    },
    Select {
        cond: String,
        true_val: String,
        false_val: String,
        is_ptr: bool,
    },
    Phi {
        is_ptr: bool,
        incoming: Vec<(String, String)>, // (value, block_label)
    },
    Call {
        callee: String,
        is_asm: bool,
        ret_is_ptr: bool,
        ret_attrs: PtrAttrs,
        args: Vec<CallArg>,
        attrs: PtrAttrs,
        /// Outgoing labels of an `invoke` (normal + unwind); empty for a plain `call`.
        edges: Vec<String>,
    },
    Ret {
        val: Option<String>,
        is_ptr: bool,
    },
    Br {
        targets: Vec<String>,
        cond: Option<String>,
    },
    Switch {
        val: String,
        targets: Vec<String>,
        cases: Vec<(String, String)>,
    },
    Unreachable,
    /// `icmp eq|ne ptr %p, null` (either operand order): a NULL test of `%p`.
    /// `eq` is true when the result is true for a NULL pointer.
    PtrNullCmp {
        ptr: String,
        eq: bool,
    },
    /// An operation whose result is nonzero iff src is nonzero (or zero if inverted).
    ZeroTest {
        src: String,
        inverted: bool,
    },
    IntCmp {
        src: String,
        comparison: IntComparison,
    },
    Other {
        opcode: String,
        operands: Vec<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instruction {
    pub id: usize,
    pub result: Option<String>,
    pub kind: InstKind,
    pub meta: PtrAttrs,
    /// The instruction's `!dbg !N` reference, when present. Two calls that
    /// share one are the compiler's expansion of one source statement — the
    /// kernel's alloc-profiling `if` splits a single `kzalloc` into two arms
    /// with the same location — and `null_tested_roots` reads that to treat
    /// them as never concurrently live. The metadata table itself is not
    /// parsed: equality of the id is equality of the (scope, line) pair.
    pub dbg_loc: Option<u32>,
    pub span: Span,
}

impl Instruction {
    /// All SSA register names (`%...`) read by this instruction.
    pub fn used_values(&self) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        fn push_reg<'a>(out: &mut Vec<&'a str>, s: &'a str) {
            if s.starts_with('%') {
                out.push(s);
            }
        }
        match &self.kind {
            InstKind::Alloca { .. } | InstKind::Unreachable => {}
            InstKind::Load { ptr, .. } => push_reg(&mut out, ptr),
            InstKind::Store { val, ptr, .. } => {
                push_reg(&mut out, val);
                push_reg(&mut out, ptr);
            }
            InstKind::GetElementPtr { base, indices, .. } => {
                push_reg(&mut out, base);
                for idx in indices {
                    push_reg(&mut out, idx);
                }
            }
            InstKind::BitCast { src, .. } | InstKind::PtrToInt { src, .. } => {
                push_reg(&mut out, src)
            }
            InstKind::IntToPtr { src, copy_of, .. } => {
                push_reg(&mut out, src);
                if let Some(p) = copy_of {
                    push_reg(&mut out, p);
                }
            }
            InstKind::Select {
                cond,
                true_val,
                false_val,
                ..
            } => {
                push_reg(&mut out, cond);
                push_reg(&mut out, true_val);
                push_reg(&mut out, false_val);
            }
            InstKind::Phi { incoming, .. } => {
                for (val, _) in incoming {
                    push_reg(&mut out, val);
                }
            }
            InstKind::Call { callee, args, .. } => {
                push_reg(&mut out, callee);
                for arg in args {
                    push_reg(&mut out, &arg.value);
                }
            }
            InstKind::Ret { val, .. } => {
                if let Some(v) = val {
                    push_reg(&mut out, v);
                }
            }
            InstKind::Br { cond, .. } => {
                if let Some(c) = cond {
                    push_reg(&mut out, c);
                }
            }
            InstKind::Switch { val, .. } => push_reg(&mut out, val),
            InstKind::PtrNullCmp { ptr, .. } => push_reg(&mut out, ptr),
            InstKind::IntCmp { src, .. } | InstKind::ZeroTest { src, .. } => {
                push_reg(&mut out, src)
            }
            InstKind::Other { operands, .. } => {
                for op in operands {
                    push_reg(&mut out, op);
                }
            }
        }
        out
    }

    pub fn labeled_successors(&self) -> Vec<(&str, Option<String>)> {
        match &self.kind {
            InstKind::Br { targets, cond } => {
                if cond.is_some() && targets.len() == 2 {
                    vec![
                        (targets[0].as_str(), Some("true".to_string())),
                        (targets[1].as_str(), Some("false".to_string())),
                    ]
                } else {
                    targets.iter().map(|t| (t.as_str(), None)).collect()
                }
            }
            InstKind::Switch { cases, targets, .. } => {
                if !cases.is_empty() {
                    cases
                        .iter()
                        .map(|(lbl, tgt)| (tgt.as_str(), Some(lbl.clone())))
                        .collect()
                } else {
                    targets.iter().map(|t| (t.as_str(), None)).collect()
                }
            }
            InstKind::Call { edges, .. } => edges.iter().map(|t| (t.as_str(), None)).collect(),
            _ => Vec::new(),
        }
    }

    pub fn terminator_summary(&self) -> Option<String> {
        match &self.kind {
            InstKind::Br { cond: Some(c), .. } => Some(format!("br {c}")),
            InstKind::Br {
                cond: None,
                targets,
            } => targets.first().map(|t| format!("br %{t}")),
            InstKind::Switch { val, .. } => Some(format!("switch {val}")),
            InstKind::Ret { val: Some(v), .. } => Some(format!("ret {v}")),
            InstKind::Ret { val: None, .. } => Some("ret void".to_string()),
            InstKind::Unreachable => Some("unreachable".to_string()),
            InstKind::Call { callee, edges, .. } if !edges.is_empty() => {
                Some(format!("invoke {callee}"))
            }
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BasicBlock {
    pub label: String,
    pub span: Span,
    pub instructions: Vec<Instruction>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Function {
    pub name: String,
    pub ret_is_ptr: bool,
    pub ret_attrs: PtrAttrs,
    pub params: Vec<Param>,
    pub fn_attrs: PtrAttrs,
    pub blocks: Vec<BasicBlock>,
    pub span: Span,
}

/// Pointer representations specified by the module's target data layout.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PointerLayout {
    pub widths: BTreeMap<u32, u32>,
    pub non_integral: BTreeSet<u32>,
}

impl PointerLayout {
    /// Unspecified address spaces inherit the default pointer representation.
    pub fn integer_width(&self, space: u32) -> Option<u32> {
        if self.non_integral.contains(&space) {
            return None;
        }
        Some(
            self.widths
                .get(&space)
                .or_else(|| self.widths.get(&0))
                .copied()
                .unwrap_or(64),
        )
    }
}

/// A `!DILocation` metadata entry: the frame a `!dbg` reference names, and
/// where it was inlined at. Only what the statement-key resolution reads is
/// kept; see `resolve_stmt`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiLoc {
    pub line: u32,
    pub column: Option<u32>,
    pub scope: u32,
    pub inlined_at: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Module {
    pub pointers: PointerLayout,
    pub globals: Vec<Global>,
    pub decls: Vec<FunctionDecl>,
    pub functions: Vec<Function>,
    /// `!N = !DILocation(...)` entries, keyed by id. Empty for IR without a
    /// metadata table, in which case `!dbg` ids decide sameness directly.
    pub di_locs: HashMap<u32, DiLoc>,
}
