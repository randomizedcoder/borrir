//! Affine ownership, borrow checking, and Non-Lexical Lifetimes (NLL) over LLVM IR CFGs.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

use crate::ast::{
    BasicBlock, CallArg, DiLoc, Function, FunctionDecl, InstKind, Instruction, IntComparison,
    Module, PointerLayout, PtrAttrs, Span,
};
use crate::diag::{
    BlockNode, CfgEdge, CheckResult, Diagnostic, FunctionGraph, OwnershipEvent, RootSummary,
    SecondaryLabel, Severity,
};

#[derive(Debug, Clone, Default)]
pub struct CheckOptions {
    /// Treat warnings (e.g. `inttoptr`) as errors.
    pub deny_warnings: bool,
    /// Treat passing an owned pointer to a call parameter that may capture
    /// it (no `nocapture`/`captures(none)`/`readonly`) as handing ownership
    /// over, so it is not reported as leaked (E0007).
    pub escape_on_call: bool,
    /// Treat every pointer argument of a call whose callee has no body in
    /// this module (a declaration, or a callee the module does not define,
    /// such as an indirect call) as read, unless the call frees or moves
    /// the argument, or the parameter or the argument is `writeonly` or
    /// `borrir.mut`. A missing `readonly` on an external C declaration is
    /// not evidence of a write.
    ///
    /// An argument that is read is exempt from the write rules, so for
    /// those arguments a constant or `readonly` pointer is accepted (no
    /// E0004), two of them may alias each other (no E0003), and one may
    /// alias a live borrow (no E0006). A derived pointer that is only
    /// passed to such calls is a shared borrow.
    pub assume_external_reads: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RootKind {
    StackAlloca,
    HeapAlloc,
    ParamOwned,
    ParamMut,
    ParamShared,
    GlobalConst,
    GlobalMut,
}

impl RootKind {
    fn label(&self) -> &'static str {
        match self {
            RootKind::StackAlloca => "stack alloca",
            RootKind::HeapAlloc => "owned heap allocation",
            RootKind::ParamOwned => "owned parameter",
            RootKind::ParamMut => "mutable borrow (&mut)",
            RootKind::ParamShared => "shared borrow (&)",
            RootKind::GlobalConst => "immutable global",
            RootKind::GlobalMut => "mutable global",
        }
    }

    fn is_readonly(&self) -> bool {
        matches!(self, RootKind::ParamShared | RootKind::GlobalConst)
    }

    fn requires_drop(&self) -> bool {
        matches!(self, RootKind::HeapAlloc | RootKind::ParamOwned)
    }
}

#[derive(Debug, Clone)]
struct RootInfo {
    name: String,
    kind: RootKind,
    span: Span,
}

/// Abstract ownership state of a pointer root at a given program point.
#[derive(Debug, Clone, PartialEq, Eq)]
enum OwnState {
    Live,
    /// Nothing is owned on this path: the allocating call has not run yet,
    /// or a NULL test showed the pointer is NULL. There is nothing to drop.
    Null,
    /// The pointer was stored into memory that outlives the function (or,
    /// with `escape_on_call`, handed to a capturing call): someone else
    /// owns it now. It may still be used or freed here; it is not a leak.
    Escaped,
    /// The pointer was stored into heap objects this function owns
    /// (`obj->buf = p`), named in `parents`, on every path that reaches
    /// this point with the pointer still owned. The pointer shares the fate
    /// of those objects: handed off with any of those objects, and leaked
    /// once every one of those objects is released. The pointer may still be
    /// used or freed here.
    Contained {
        parents: BTreeSet<String>,
    },
    Moved {
        at: Span,
        by: String,
    },
    Freed {
        at: Span,
        by: String,
    },
    MaybeMoved {
        at: Span,
        by: String,
    },
    MaybeFreed {
        at: Span,
        by: String,
    },
}

impl OwnState {
    fn label(&self) -> &'static str {
        match self {
            OwnState::Live => "live",
            OwnState::Null => "null",
            OwnState::Escaped => "escaped",
            OwnState::Contained { .. } => "contained",
            OwnState::Moved { .. } => "moved",
            OwnState::Freed { .. } => "freed",
            OwnState::MaybeMoved { .. } => "maybe-moved",
            OwnState::MaybeFreed { .. } => "maybe-freed",
        }
    }

    fn join(a: &OwnState, b: &OwnState) -> OwnState {
        use OwnState::*;
        match (a, b) {
            // NULL on one path owns nothing there: the other path decides.
            (Null, other) | (other, Null) => other.clone(),
            // Handed off on both paths.
            (Escaped, Escaped) => Escaped,
            // Stored in an owned object on both paths: an object from either
            // path may be the one that holds the pointer.
            (Contained { parents: left }, Contained { parents: right }) => Contained {
                parents: left.union(right).cloned().collect(),
            },
            // Handed off, or stored in an owned object, on one path only: a
            // leak on the other path is still a leak, and a free or move
            // there is only a maybe.
            (Escaped | Contained { .. }, Live) | (Live, Escaped | Contained { .. }) => Live,
            (Escaped | Contained { .. }, Freed { at, by })
            | (Freed { at, by }, Escaped | Contained { .. }) => MaybeFreed {
                at: at.clone(),
                by: by.clone(),
            },
            (Escaped | Contained { .. }, Moved { at, by })
            | (Moved { at, by }, Escaped | Contained { .. }) => MaybeMoved {
                at: at.clone(),
                by: by.clone(),
            },
            // Handed off on one path, and stored in an owned object or
            // possibly consumed on the other: the other path decides, since
            // the owned object can still be released.
            (Escaped, other) | (other, Escaped) => other.clone(),
            // Stored in an owned object on one path, possibly consumed on the
            // other: the possible consume decides.
            (Contained { .. }, other) | (other, Contained { .. }) => other.clone(),
            (Live, Live) => Live,
            (Moved { at, by }, Moved { .. }) => Moved {
                at: at.clone(),
                by: by.clone(),
            },
            (Freed { at, by }, Freed { .. }) => Freed {
                at: at.clone(),
                by: by.clone(),
            },
            (Live, Moved { at, by })
            | (Moved { at, by }, Live)
            | (Live, MaybeMoved { at, by })
            | (MaybeMoved { at, by }, Live)
            | (MaybeMoved { at, by }, Moved { .. })
            | (Moved { at, by }, MaybeMoved { .. })
            | (MaybeMoved { at, by }, MaybeMoved { .. }) => MaybeMoved {
                at: at.clone(),
                by: by.clone(),
            },
            (Live, Freed { at, by })
            | (Freed { at, by }, Live)
            | (Live, MaybeFreed { at, by })
            | (MaybeFreed { at, by }, Live)
            | (MaybeFreed { at, by }, Freed { .. })
            | (Freed { at, by }, MaybeFreed { .. })
            | (MaybeFreed { at, by }, MaybeFreed { .. }) => MaybeFreed {
                at: at.clone(),
                by: by.clone(),
            },
            (Freed { at, by }, Moved { .. })
            | (Moved { .. }, Freed { at, by })
            | (Freed { at, by }, MaybeMoved { .. })
            | (MaybeMoved { .. }, Freed { at, by })
            | (MaybeFreed { at, by }, _)
            | (_, MaybeFreed { at, by }) => MaybeFreed {
                at: at.clone(),
                by: by.clone(),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Provenance {
    roots: BTreeSet<String>,
    readonly: bool,
    /// Constant GEP offset signature if known (e.g. `0,1`), used to allow disjoint struct fields.
    field_path: Option<String>,
}

impl Provenance {
    fn single(root: String, readonly: bool) -> Self {
        let mut roots = BTreeSet::new();
        roots.insert(root);
        Self {
            roots,
            readonly,
            field_path: None,
        }
    }

    fn merged(a: &Provenance, b: &Provenance) -> Self {
        let mut roots = a.roots.clone();
        roots.extend(b.roots.iter().cloned());
        Self {
            roots,
            readonly: a.readonly || b.readonly,
            field_path: if a.field_path == b.field_path {
                a.field_path.clone()
            } else {
                None
            },
        }
    }
}

#[derive(Debug, Clone)]
struct Loan {
    borrower: String,
    root: String,
    is_mut: bool,
    field_path: Option<String>,
    created_at: Span,
}

#[derive(Debug, Clone, Default)]
struct CalleeSummary {
    ret_is_alloc: bool,
    /// The declaration carries `"borrir.true"`: the callee's `i1` return is
    /// a known constant true, so a branch on its result folds to one edge.
    /// A rules fact for guards whose false arm is a report path.
    returns_true: bool,
    frees_param: Option<usize>,
    param_attrs: Vec<PtrAttrs>,
    /// Defined in this module (function-attrs has seen its body).
    has_body: bool,
}

/// Callee name prefix of every LLVM intrinsic.
const LLVM_INTRINSIC_PREFIX: &str = "@llvm.";

/// What a call does to one pointer argument.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ArgEffect {
    /// Borrowed for reading only (`readonly`, `&`, inline-asm input).
    Read,
    /// Borrowed mutably: the callee may write through it, but ownership stays here.
    Write,
    /// Ownership moves into the callee; the caller must not touch it again.
    Move,
    /// Consumed: the callee frees, so ownership moves and the value dies.
    Free,
}

impl ArgEffect {
    /// The callee may reach this memory to alter it (write through, move, or free), so a
    /// derived borrow of it counts as mutable.
    fn mutates(self) -> bool {
        !matches!(self, ArgEffect::Read)
    }
}

/// One pointer argument as the in-call aliasing check sees it.
struct ArgUse {
    value: String,
    mutable: bool,
    roots: BTreeSet<String>,
    field_path: Option<String>,
}

/// The ownership contract of a single call, seen from its call site.
///
/// Three consumers (state transfer, alias/loan tracking, diagnostics + CFG events) each need to
/// know what the callee does with every pointer argument, so the per-instruction half of that
/// question — callee, its summary, whether this is inline asm, the call's own metadata — is
/// resolved once here instead of being threaded through each consumer.
struct CallSite<'a> {
    callee: &'a str,
    summary: Option<&'a CalleeSummary>,
    is_asm: bool,
    attrs: &'a PtrAttrs,
    opts: &'a CheckOptions,
}

impl<'a> CallSite<'a> {
    fn new(
        callee: &'a str,
        callees: &'a HashMap<String, CalleeSummary>,
        is_asm: bool,
        attrs: &'a PtrAttrs,
        opts: &'a CheckOptions,
    ) -> Self {
        Self {
            callee,
            summary: callees.get(callee),
            is_asm,
            attrs,
            opts,
        }
    }

    /// Every pointer argument, paired with what the callee does to it.
    fn effects<'b>(
        &'b self,
        args: &'b [CallArg],
    ) -> impl Iterator<Item = (&'b CallArg, ArgEffect)> + 'b {
        args.iter()
            .enumerate()
            .filter(|(_, arg)| arg.is_ptr)
            .map(move |(idx, arg)| (arg, self.effect(idx, arg)))
    }

    /// The one place the ownership annotations are interpreted: the call's own metadata, the
    /// argument's annotations, the callee's parameter annotations, the builtin allocator/free
    /// table, and the `readonly` conventions for `llvm.memcpy`/`llvm.memmove` all meet here.
    ///
    /// Precedence is free > move > explicit `\"borrir.mut\"` > `readonly` > mutable borrow,
    /// which keeps a consume from also being reported as an alias, and lets an explicit
    /// `borrir.mut` override a stray `readonly` on the same argument.
    ///
    /// `assume_external_reads` adds one more source of `readonly`: an argument of a callee
    /// with no body in the module, unless the argument or the parameter is `writeonly`.
    fn effect(&self, idx: usize, arg: &CallArg) -> ArgEffect {
        let param_attr = self.summary.and_then(|s| s.param_attrs.get(idx));
        let is_free = self.summary.and_then(|s| s.frees_param) == Some(idx)
            || arg.attrs.frees
            || self.attrs.frees
            || param_attr.map(|p| p.frees).unwrap_or(false);
        if is_free {
            return ArgEffect::Free;
        }
        let is_move = arg.attrs.moves
            || arg.attrs.owned
            || (self.attrs.moves && idx == 0)
            || param_attr.map(|p| p.moves || p.owned).unwrap_or(false);
        if is_move {
            return ArgEffect::Move;
        }
        let explicit_mut = arg.attrs.mutable || param_attr.map(|p| p.mutable).unwrap_or(false);
        let is_readonly = !explicit_mut
            && (arg.attrs.readonly
                || arg.attrs.shared
                || param_attr.map(|p| p.readonly || p.shared).unwrap_or(false)
                || (self.callee.starts_with("@llvm.memcpy") && idx == 1)
                || (self.callee.starts_with("@llvm.memmove") && idx == 1)
                || self.is_asm
                || (self.opts.assume_external_reads
                    && !self.summary.map(|s| s.has_body).unwrap_or(false)
                    && !arg.attrs.writeonly
                    && !param_attr.map(|p| p.writeonly).unwrap_or(false)));
        if is_readonly {
            ArgEffect::Read
        } else {
            ArgEffect::Write
        }
    }

    /// Whether the callee may keep the pointer argument after the call returns, which
    /// `escape_on_call` treats as a hand-off. `nocapture`/`captures(none)` and `readonly` on the
    /// argument or the parameter say the callee does not keep the pointer, and an LLVM intrinsic
    /// never does.
    fn may_capture(&self, idx: usize, arg: &CallArg) -> bool {
        let param_attr = self.summary.and_then(|s| s.param_attrs.get(idx));
        let no_capture = arg.attrs.nocapture
            || arg.attrs.readonly
            || param_attr
                .map(|p| p.nocapture || p.readonly || p.shared)
                .unwrap_or(false)
            || self.callee.starts_with(LLVM_INTRINSIC_PREFIX);
        !no_capture
    }
}

/// Marks each `inttoptr (ptrtoint %p)` as a copy of `%p`.
///
/// C code that casts a pointer to `uintptr_t` and back (the kernel's `rcu_assign_pointer()`)
/// still holds the same pointer, so the result keeps the provenance of `%p`. Like a `phi`, it
/// is a second name for the pointer and not a borrow of it. An `inttoptr` of any other
/// integer is left alone and still reports W0001, as is a round trip through an integer
/// narrower than the pointer, a change of address space, or a non-integral pointer.
fn mark_int_round_trips<'a>(func: &'a Function, layout: &PointerLayout) -> Cow<'a, Function> {
    let sources: HashMap<_, _> = func
        .blocks
        .iter()
        .flat_map(|b| &b.instructions)
        .filter_map(|i| match (&i.result, &i.kind) {
            (
                Some(r),
                InstKind::PtrToInt {
                    src,
                    bits: Some(bits),
                    address_space: Some(space),
                },
            ) if *bits >= layout.integer_width(*space)? => {
                Some(((r.as_str(), *space), src.as_str()))
            }
            _ => None,
        })
        .collect();
    let copied = |i: &Instruction| match &i.kind {
        InstKind::IntToPtr {
            src,
            address_space: Some(space),
            ..
        } => sources.get(&(src.as_str(), *space)).copied(),
        _ => None,
    };
    if !func
        .blocks
        .iter()
        .flat_map(|b| &b.instructions)
        .any(|i| copied(i).is_some())
    {
        return Cow::Borrowed(func);
    }
    let mut marked = func.clone();
    for inst in marked.blocks.iter_mut().flat_map(|b| &mut b.instructions) {
        if let Some(p) = copied(inst)
            && let InstKind::IntToPtr { copy_of, .. } = &mut inst.kind
        {
            *copy_of = Some(p.to_string());
        }
    }
    Cow::Owned(marked)
}

/// The SSA values a function uses for a memory access: every pointer a `load`/`store` goes
/// through, every argument handed to a callee as owned/moved/freed, and the aggregate-copy
/// intrinsics (`llvm.memcpy`/`llvm.memmove` — C's `*a = *b`; `llvm.memset` — `memset(a, ...)`),
/// which are a function's loads and stores in call form.
///
/// W0001's gate (K4): an `inttoptr` result that reaches none of these cannot take part in an
/// ownership finding — the synthesized pointer is only compared, stored or returned — so its
/// warning is demoted to a note. The set is closed backwards through the value-preserving
/// producers (`phi`, `select`, `getelementptr`, bit casts, the `ptrtoint`/`inttoptr` round
/// trip, and — conservatively — every operand of an unmodelled instruction), so a synthesized
/// pointer that flows into a dereference through any of them still counts as dereferenced.
/// Over-approximation is the safe direction: it keeps a warning rather than silently demoting
/// one.
fn memory_access_values(
    func: &Function,
    callees: &HashMap<String, CalleeSummary>,
    opts: &CheckOptions,
) -> HashSet<String> {
    /// Track the worklist through `seen`, so a register is queued exactly once.
    fn seed(v: &str, seen: &mut HashSet<String>, work: &mut Vec<String>) {
        if seen.insert(v.to_string()) {
            work.push(v.to_string());
        }
    }

    // The single definition of each SSA register, to walk a dereference back to its producers.
    let producers: HashMap<&str, &Instruction> = func
        .blocks
        .iter()
        .flat_map(|b| &b.instructions)
        .filter_map(|i| i.result.as_deref().map(|r| (r, i)))
        .collect();

    let mut seen: HashSet<String> = HashSet::new();
    let mut work: Vec<String> = Vec::new();
    for inst in func.blocks.iter().flat_map(|b| &b.instructions) {
        match &inst.kind {
            InstKind::Load { ptr, .. } => seed(ptr, &mut seen, &mut work),
            InstKind::Store { ptr, .. } => seed(ptr, &mut seen, &mut work),
            InstKind::Call {
                callee,
                args,
                attrs,
                ..
            } => {
                let site = CallSite::new(callee, callees, false, attrs, opts);
                for (idx, arg) in args.iter().enumerate() {
                    if matches!(site.effect(idx, arg), ArgEffect::Free | ArgEffect::Move)
                        // `memcpy`/`memmove` store through the destination and load through the
                        // source; `memset` stores through its destination.
                        || ((callee.starts_with("@llvm.memcpy")
                            || callee.starts_with("@llvm.memmove"))
                            && idx <= 1)
                        || (callee.starts_with("@llvm.memset") && idx == 0)
                    {
                        seed(&arg.value, &mut seen, &mut work);
                    }
                }
            }
            _ => {}
        }
    }

    // Close the set over the producers of every member: a value counts as dereferenced when
    // something derived from it is.
    while let Some(v) = work.pop() {
        let Some(&inst) = producers.get(v.as_str()) else {
            continue; // A parameter or a global: no producer to walk.
        };
        let mut add = |x: &str| seed(x, &mut seen, &mut work);
        match &inst.kind {
            InstKind::Phi { incoming, .. } => {
                for (value, _) in incoming {
                    add(value);
                }
            }
            // A select picks one of its arms, so both feed the result; the condition is an `i1`.
            InstKind::Select {
                true_val,
                false_val,
                ..
            } => {
                add(true_val);
                add(false_val);
            }
            InstKind::GetElementPtr { base, .. } => add(base),
            InstKind::BitCast { src, .. } => add(src),
            // The `ptrtoint;...;inttoptr` chain: an integer that feeds a dereference points
            // back at the pointer it came from.
            InstKind::PtrToInt { src, .. } => add(src),
            InstKind::IntToPtr { src, copy_of, .. } => {
                add(src);
                if let Some(p) = copy_of {
                    add(p);
                }
            }
            // Unmodelled arithmetic: which operand is the pointer is unknown, so all of them
            // count (the conservative direction keeps warnings).
            InstKind::Other { operands, .. } => {
                for op in operands {
                    add(op);
                }
            }
            _ => {}
        }
    }
    seen
}

/// Which module-defined callees store a pointer parameter (or a field of
/// it) into memory the callee does not own, per parameter index. Derived
/// before any function is checked, so a caller may precede its callee in
/// the module. The witnessed shapes: `__vlan_add(v, ...)` publishes `v`
/// through the inlined rhashtable insert's `store volatile` of the
/// `ptrtoint`/`inttoptr` image of `&v->vnode`, and `add_dev_to_thread(t,
/// pkt_dev)` publishes `pkt_dev` through `list_add_rcu`'s store of
/// `&pkt_dev->list` into `&t->if_list` — the caller hands the container to
/// a callee that puts it somewhere the caller will never see again, so
/// the call is the container's contents' hand-off, not a borrow.
///
/// A callee that frees the parameter (a frees rule on a parameter-derived
/// argument in its body) does not publish it: the caller's frees rule and
/// the either-or keep their meaning. The store must name the parameter
/// through the `gep`/`bitcast`/round-trip-copy/`phi`/`select` chain, and
/// the destination must bottom out somewhere other than the callee's own
/// stack or its own allocations — a load, a global, another parameter's
/// object, or an opaque call's result. A parameter published on only some
/// of the callee's paths still publishes: the caller's over-approximation
/// is the same one a manual `frees` rule makes (the escape arm of the
/// either-or covers the paths the callee did not publish on only when the
/// caller frees or the publish dominates; see the K5 notes).
/// The pointer parameters a register ultimately names through the
/// `gep`/`bitcast`/round-trip-copy chain, walking `phi` and `select` too,
/// so a merge of two fields of the same parameter still names it.
fn params_of<'x>(
    reg: &'x str,
    derived_from: &HashMap<&'x str, &'x str>,
    copies: &HashMap<&'x str, &'x str>,
    params: &HashMap<&'x str, usize>,
    phi_arms: &HashMap<&'x str, Vec<&'x str>>,
    seen: &mut HashSet<&'x str>,
) -> HashSet<usize> {
    if !seen.insert(reg) {
        return HashSet::new();
    }
    if let Some(&idx) = params.get(reg) {
        let mut one = HashSet::new();
        one.insert(idx);
        return one;
    }
    if let Some(&base) = derived_from.get(reg).or_else(|| copies.get(reg)) {
        return params_of(base, derived_from, copies, params, phi_arms, seen);
    }
    if let Some(arms) = phi_arms.get(reg) {
        return arms
            .iter()
            .flat_map(|a| params_of(a, derived_from, copies, params, phi_arms, seen))
            .collect();
    }
    HashSet::new()
}

fn callee_publishes(
    module: &Module,
    callees: &HashMap<String, CalleeSummary>,
) -> HashMap<String, BTreeSet<usize>> {
    let mut out: HashMap<String, BTreeSet<usize>> = HashMap::new();
    // Per function: name, the params it frees, its direct publish hits, and
    // its module-defined calls with the params each argument names. The
    // propagation pass below extends the hits through the calls.
    let mut calls_by_fn: Vec<(
        String,
        HashSet<usize>,
        BTreeSet<usize>,
        Vec<(String, Vec<HashSet<usize>>)>,
    )> = Vec::new();
    for func in &module.functions {
        if func.fn_attrs.unsafe_ok {
            continue;
        }
        // The pointer parameters this summary can name, by register.
        let mut params: HashMap<&str, usize> = HashMap::new();
        for (idx, p) in func.params.iter().enumerate() {
            if p.is_ptr && !p.attrs.readonly && !p.attrs.shared {
                params.insert(p.name.as_str(), idx);
            }
        }
        if params.is_empty() {
            continue;
        }
        // The registers the callee owns: its allocas and its own
        // allocation-call results. A store into one of those is a
        // containment, not a publish.
        let mut owned: HashSet<&str> = HashSet::new();
        for inst in func.blocks.iter().flat_map(|b| &b.instructions) {
            match (&inst.result, &inst.kind) {
                (Some(res), InstKind::Alloca { .. }) => {
                    owned.insert(res.as_str());
                }
                (
                    Some(res),
                    InstKind::Call {
                        callee,
                        ret_is_ptr,
                        ret_attrs,
                        attrs,
                        ..
                    },
                ) => {
                    let summary = callees.get(callee);
                    let is_alloc = (*ret_is_ptr
                        && (ret_attrs.allocs || ret_attrs.owned || ret_attrs.noalias))
                        || attrs.allocs
                        || attrs.owned
                        || summary.map(|s| s.ret_is_alloc).unwrap_or(false);
                    if is_alloc {
                        owned.insert(res.as_str());
                    }
                }
                _ => {}
            }
        }
        // The address/alias chain: gep and bitcast bases, and the
        // `inttoptr (ptrtoint %p)` round trips the checker follows.
        let func = &mark_int_round_trips(func, &module.pointers);
        let mut derived_from: HashMap<&str, &str> = HashMap::new();
        let mut copies: HashMap<&str, &str> = HashMap::new();
        for inst in func.blocks.iter().flat_map(|b| &b.instructions) {
            let Some(res) = inst.result.as_deref() else {
                continue;
            };
            match &inst.kind {
                InstKind::GetElementPtr { base, .. } => {
                    derived_from.insert(res, base.as_str());
                }
                InstKind::BitCast {
                    src,
                    dst_is_ptr: true,
                    ..
                } => {
                    derived_from.insert(res, src.as_str());
                }
                InstKind::IntToPtr {
                    copy_of: Some(src), ..
                } => {
                    copies.insert(res, src.as_str());
                }
                _ => {}
            }
        }
        let mut phi_arms: HashMap<&str, Vec<&str>> = HashMap::new();
        for inst in func.blocks.iter().flat_map(|b| &b.instructions) {
            match (&inst.result, &inst.kind) {
                (Some(res), InstKind::Phi { incoming, .. }) => {
                    phi_arms.insert(
                        res.as_str(),
                        incoming.iter().map(|(v, _)| v.as_str()).collect(),
                    );
                }
                (
                    Some(res),
                    InstKind::Select {
                        cond: _,
                        true_val,
                        false_val,
                        ..
                    },
                ) => {
                    phi_arms.insert(res.as_str(), vec![true_val.as_str(), false_val.as_str()]);
                }
                _ => {}
            }
        }
        // A parameter this callee frees (a frees rule on a
        // parameter-derived argument) is not one it publishes.
        let mut freed: HashSet<usize> = HashSet::new();
        for inst in func.blocks.iter().flat_map(|b| &b.instructions) {
            let InstKind::Call {
                callee,
                is_asm,
                args,
                attrs,
                ..
            } = &inst.kind
            else {
                continue;
            };
            let default_opts = CheckOptions::default();
            let site = CallSite::new(callee, callees, *is_asm, attrs, &default_opts);
            for (idx, arg) in args.iter().enumerate() {
                if site.effect(idx, arg) != ArgEffect::Free || !arg.is_ptr {
                    continue;
                }
                let mut seen = HashSet::new();
                for p in params_of(
                    &arg.value,
                    &derived_from,
                    &copies,
                    &params,
                    &phi_arms,
                    &mut seen,
                ) {
                    freed.insert(p);
                }
            }
        }
        if freed.len() == params.len() {
            continue;
        }
        // The publish: a store of a parameter-derived pointer into memory
        // the callee does not own.
        let mut hits: BTreeSet<usize> = BTreeSet::new();
        for inst in func.blocks.iter().flat_map(|b| &b.instructions) {
            let InstKind::Store {
                val,
                val_is_ptr: true,
                ptr,
                ..
            } = &inst.kind
            else {
                continue;
            };
            let mut seen = HashSet::new();
            let named = params_of(val, &derived_from, &copies, &params, &phi_arms, &mut seen);
            if named.is_empty() {
                continue;
            }
            // Where the destination bottoms out. A chain through the
            // callee's own stack or its own allocations is containment;
            // anything else — a load, a global, another parameter's object,
            // an opaque call's result — is memory the callee does not own.
            let mut dest = ptr.as_str();
            let foreign = loop {
                if owned.contains(dest) {
                    break false;
                }
                if let Some(&base) = derived_from.get(dest).or_else(|| copies.get(dest)) {
                    dest = base;
                    continue;
                }
                break true;
            };
            if foreign {
                hits.extend(named);
            }
        }
        // The publish through an external callee: the callee passes a
        // parameter-derived pointer to a function whose body is not in the
        // module — `add_dev_to_thread` hands `&pkt_dev->list` to
        // `list_add_rcu`, whose definition is another translation unit's,
        // and the store into `t->if_list` happens there. The caller already
        // reads such a call as a possible capture (`may_capture`, the same
        // opt-outs); the publish is that reading attributed to the callee,
        // so the caller's hand-off of the container carries the
        // container's contents.
        for inst in func.blocks.iter().flat_map(|b| &b.instructions) {
            let InstKind::Call {
                callee,
                is_asm,
                args,
                attrs,
                ..
            } = &inst.kind
            else {
                continue;
            };
            if callees.get(callee).map(|s| s.has_body).unwrap_or(true) {
                continue;
            }
            let default_opts = CheckOptions::default();
            let site = CallSite::new(callee, callees, *is_asm, attrs, &default_opts);
            for (idx, arg) in args.iter().enumerate() {
                if !arg.is_ptr || !site.may_capture(idx, arg) {
                    continue;
                }
                let mut seen = HashSet::new();
                let named = params_of(
                    &arg.value,
                    &derived_from,
                    &copies,
                    &params,
                    &phi_arms,
                    &mut seen,
                );
                hits.extend(named);
            }
        }
        // The module-defined calls that can carry a publish onward, with
        // the params each argument names: `add_dev_to_thread` passes
        // `pkt_dev` to `list_add_rcu`, which passes it to `__list_add_rcu`,
        // whose store publishes it. The propagation pass below closes that
        // chain.
        let mut calls: Vec<(String, Vec<HashSet<usize>>)> = Vec::new();
        for inst in func.blocks.iter().flat_map(|b| &b.instructions) {
            let InstKind::Call { callee, args, .. } = &inst.kind else {
                continue;
            };
            if !callees.get(callee).map(|s| s.has_body).unwrap_or(false) {
                continue;
            }
            let named: Vec<HashSet<usize>> = args
                .iter()
                .map(|arg| {
                    let mut seen = HashSet::new();
                    params_of(
                        &arg.value,
                        &derived_from,
                        &copies,
                        &params,
                        &phi_arms,
                        &mut seen,
                    )
                })
                .collect();
            calls.push((callee.clone(), named));
        }
        calls_by_fn.push((func.name.clone(), freed, hits, calls));
    }
    // The transitive publish: a function that passes a parameter-derived
    // argument to a callee that publishes that parameter publishes it too.
    // Iterated to a fixed point, so the chain `add_dev_to_thread` →
    // `list_add_rcu` → `__list_add_rcu` marks the first as publishing even
    // though only the last stores. The gain never includes a parameter
    // this function frees, for the same reason the direct hits do not.
    let index: HashMap<String, usize> = calls_by_fn
        .iter()
        .enumerate()
        .map(|(i, (name, _, _, _))| (name.clone(), i))
        .collect();
    let mut changed = true;
    while changed {
        changed = false;
        for i in 0..calls_by_fn.len() {
            let mut gain: BTreeSet<usize> = BTreeSet::new();
            for (callee, named) in &calls_by_fn[i].3 {
                let Some(&j) = index.get(callee) else {
                    continue;
                };
                let pubs = &calls_by_fn[j].2;
                for (idx, nameds) in named.iter().enumerate() {
                    if !nameds.is_empty() && pubs.contains(&idx) {
                        gain.extend(nameds);
                    }
                }
            }
            gain.retain(|p| !calls_by_fn[i].1.contains(p));
            let hits = &mut calls_by_fn[i].2;
            if !gain.is_subset(hits) {
                hits.extend(gain);
                changed = true;
            }
        }
    }
    for (name, _, hits, _) in calls_by_fn {
        if !hits.is_empty() {
            out.insert(name, hits);
        }
    }
    out
}

pub fn check_parsed_module(file: &str, module: &Module, opts: &CheckOptions) -> CheckResult {
    let callees = build_callee_table(module);
    let globals: HashMap<String, bool> = module
        .globals
        .iter()
        .map(|g| (g.name.clone(), g.is_constant))
        .collect();

    let mut diagnostics = Vec::new();
    let mut graphs = Vec::new();
    let mut instructions_checked = 0usize;

    let publishes = callee_publishes(module, &callees);
    for func in &module.functions {
        instructions_checked += func
            .blocks
            .iter()
            .map(|b| b.instructions.len())
            .sum::<usize>();
        let func = &mark_int_round_trips(func, &module.pointers);
        let (f_diags, f_graph) =
            Analysis::run(func, &callees, &publishes, &globals, opts, &module.di_locs);
        diagnostics.extend(f_diags);
        graphs.push(f_graph);
    }

    CheckResult {
        file: file.to_string(),
        functions_checked: module.functions.len(),
        instructions_checked,
        diagnostics,
        graphs,
    }
}

/// Functions whose returned pointer is a fresh owned allocation.
///
/// The C++ names here and in `KNOWN_DEALLOCATORS` are the Itanium-mangled
/// spellings for LP64 targets, where `size_t` is `unsigned long` (`m`). A
/// target whose `size_t` is `unsigned int` (`j`) or `unsigned long long`
/// (`y`) mangles these operators differently and is not matched.
const KNOWN_ALLOCATORS: &[&str] = &[
    "@libir_alloc",
    "@sys_mmap",
    // C
    "@malloc",
    "@calloc",
    "@aligned_alloc",
    "@strdup",
    "@strndup",
    // C++ (Itanium ABI, LP64): operator new / new[], nothrow and aligned forms
    "@_Znwm",
    "@_Znam",
    "@_ZnwmRKSt9nothrow_t",
    "@_ZnamRKSt9nothrow_t",
    "@_ZnwmSt11align_val_t",
    "@_ZnamSt11align_val_t",
    "@_ZnwmSt11align_val_tRKSt9nothrow_t",
    "@_ZnamSt11align_val_tRKSt9nothrow_t",
];

/// Functions that release the allocation passed as parameter 0.
const KNOWN_DEALLOCATORS: &[&str] = &[
    "@libir_free",
    "@sys_munmap",
    // C
    "@free",
    "@fclose",
    "@closedir",
    // C++ (Itanium ABI, LP64): operator delete / delete[], sized, aligned
    // and nothrow forms
    "@_ZdlPv",
    "@_ZdaPv",
    "@_ZdlPvm",
    "@_ZdaPvm",
    "@_ZdlPvSt11align_val_t",
    "@_ZdaPvSt11align_val_t",
    "@_ZdlPvmSt11align_val_t",
    "@_ZdaPvmSt11align_val_t",
    "@_ZdlPvRKSt9nothrow_t",
    "@_ZdaPvRKSt9nothrow_t",
];

/// Functions that release parameter 0 and return a new allocation.
const KNOWN_REALLOCATORS: &[&str] = &["@realloc", "@reallocarray"];

fn build_callee_table(module: &Module) -> HashMap<String, CalleeSummary> {
    let mut table = HashMap::new();

    // Known built-in allocators / deallocators (C, C++ and pure-IR `libir`).
    for alloc_name in KNOWN_ALLOCATORS {
        table.insert(
            alloc_name.to_string(),
            CalleeSummary {
                ret_is_alloc: true,
                returns_true: false,
                frees_param: None,
                param_attrs: Vec::new(),
                has_body: false,
            },
        );
    }
    for free_name in KNOWN_DEALLOCATORS {
        table.insert(
            free_name.to_string(),
            CalleeSummary {
                ret_is_alloc: false,
                returns_true: false,
                frees_param: Some(0),
                param_attrs: vec![PtrAttrs {
                    frees: true,
                    moves: true,
                    ..Default::default()
                }],
                has_body: false,
            },
        );
    }

    // `realloc(p, n)` hands `p` over to the result: model it as freeing
    // parameter 0 and returning a new allocation.
    for realloc_name in KNOWN_REALLOCATORS {
        table.insert(
            realloc_name.to_string(),
            CalleeSummary {
                ret_is_alloc: true,
                returns_true: false,
                frees_param: Some(0),
                param_attrs: vec![PtrAttrs {
                    frees: true,
                    moves: true,
                    ..Default::default()
                }],
                has_body: false,
            },
        );
    }

    let register = |table: &mut HashMap<String, CalleeSummary>, decl: &FunctionDecl, has_body| {
        let existing = table.get(&decl.name).cloned().unwrap_or_default();
        let ret_is_alloc = existing.ret_is_alloc
            || (decl.ret_is_ptr
                && (decl.ret_attrs.allocs || decl.ret_attrs.owned || decl.ret_attrs.noalias));
        let returns_true = existing.returns_true || decl.ret_attrs.returns_true;
        let frees_param = existing
            .frees_param
            .or_else(|| decl.params.iter().position(|p| p.attrs.frees));
        let param_attrs = decl.params.iter().map(|p| p.attrs.clone()).collect();
        table.insert(
            decl.name.clone(),
            CalleeSummary {
                ret_is_alloc,
                returns_true,
                frees_param,
                param_attrs,
                has_body,
            },
        );
    };

    for d in &module.decls {
        register(&mut table, d, false);
    }
    for f in &module.functions {
        let decl = FunctionDecl {
            name: f.name.clone(),
            ret_is_ptr: f.ret_is_ptr,
            ret_attrs: f.ret_attrs.clone(),
            params: f.params.clone(),
            span: f.span.clone(),
        };
        register(&mut table, &decl, true);
    }

    table
}

/// The graph of a function that is not borrow checked. The graph builder lives with `Analysis`,
/// which owns the ownership facts, so this is the one place that renders a block list without
/// them.
fn unchecked_graph(func: &Function) -> FunctionGraph {
    FunctionGraph {
        name: func.name.clone(),
        blocks: func
            .blocks
            .iter()
            .map(|b| block_node(b, Vec::new(), false))
            .collect(),
        edges: collect_cfg_edges(func),
        roots: Vec::new(),
        events: Vec::new(),
    }
}

/// One block as the CFG graph sees it.
fn block_node(blk: &BasicBlock, entry_state: Vec<String>, has_error: bool) -> BlockNode {
    BlockNode {
        label: blk.label.clone(),
        start_line: blk.span.line,
        inst_count: blk.instructions.len(),
        has_error,
        is_exit: blk
            .instructions
            .last()
            .map(|i| matches!(i.kind, InstKind::Ret { .. }))
            .unwrap_or(false),
        entry_state,
        terminator: blk.instructions.last().and_then(|i| i.terminator_summary()),
    }
}

/// Everything known about one function apart from the diagnostics: the CFG, SSA liveness,
/// pointer roots and their provenance, the loans derived from them, and the converged ownership
/// state at each block entry. Built in the order those facts depend on each other, then read by
/// the rule pass and by the graph.
struct Analysis<'a, 'p> {
    func: &'a Function,
    callees: &'a HashMap<String, CalleeSummary>,
    /// Module-defined callees that publish a pointer parameter; see `callee_publishes`.
    publishes: &'p HashMap<String, BTreeSet<usize>>,
    roots: BTreeMap<String, RootInfo>,
    prov: HashMap<String, Provenance>,
    loans: BTreeMap<String, Loan>,
    /// Exact copies, including lossless integer round trips and followed loads.
    copies: HashMap<&'a str, &'a str>,
    /// Exact copies and pointers derived by GEP / bitcast.
    derived_from: HashMap<&'a str, &'a str>,
    use_spans: HashMap<String, Span>,
    /// NULL and error-band tests of heap roots, keyed by the condition register; see `build`.
    null_tests: HashMap<String, (Vec<String>, bool)>,
    /// Realloc results, each with the root the realloc replaces; see `build`.
    realloc_links: HashMap<String, String>,
    /// Heap roots allocated only under a test of an integer parameter; see `FlagGuards`.
    flag_guards: FlagGuards,
    /// Registers loaded from a heap field that a callee may have changed, each with the
    /// register this function stored there; see `build`.
    maybe_replaced: HashMap<String, String>,
    /// The one pointer a stack slot ever holds, even when the slot's address travels to a
    /// callee; see `build`.
    slot_contents: HashMap<&'a str, &'a str>,
    /// What a frees-rule argument that names memory holds at its call, keyed by the call's
    /// position: the argument register, the register that memory holds, and whether a callee
    /// may have replaced it; see `build`.
    frees_through: HashMap<(usize, usize), Vec<(&'a str, &'a str, bool)>>,
    /// The one pointer each stack-struct field within a handed-off region
    /// holds, per call position; see the Transfer.
    region_handoff: HashMap<(usize, usize), Vec<&'a str>>,
    /// The values this function uses for a memory access, closed over producers; W0001's gate
    /// (K4). See `memory_access_values`.
    derefed: HashSet<String>,
    /// Predecessor block indices of each block.
    preds: Vec<Vec<usize>>,
    live_after: Vec<Vec<HashSet<String>>>,
    /// Registers other than `phi`s that carry each heap root; see `Transfer::escape`.
    root_carriers: HashMap<String, HashSet<String>>,
    init_state: BTreeMap<String, OwnState>,
    in_states: Vec<Option<BTreeMap<String, OwnState>>>,
    out_states: Vec<Option<BTreeMap<String, OwnState>>>,
    edges: Vec<CfgEdge>,
    /// The blocks where `escape` actually handed a root off, keyed by the root
    /// register: the E0007's crossed-publish refinement reads it (see
    /// `escaped_on_every_path`). Filled during `check`, so a `RefCell`.
    escape_sites: std::cell::RefCell<HashMap<String, BTreeSet<usize>>>,
    /// The blocks where a frees rule actually freed a root, keyed by the root
    /// register: the E0007's either-or refinement reads it together with the
    /// escape sites (see `discharged_on_every_path`). Filled during `check`,
    /// so a `RefCell`.
    free_sites: std::cell::RefCell<HashMap<String, BTreeSet<usize>>>,
    /// Each heap root's defining block (see `check_return`'s stale-parent guard).
    root_def_block: HashMap<String, usize>,
    /// Blocks on a CFG cycle: an instruction in one re-executes, so its
    /// register's state is per iteration (see `check_return`'s stale-parent
    /// guard).
    reexec_blocks: HashSet<usize>,
}

impl<'a, 'p> Analysis<'a, 'p> {
    /// Check one function: build the facts, apply the rules at each instruction, and dismantle
    /// both into the diagnostics and the graph.
    ///
    /// This is the only entry point, so the three phases cannot be run out of order (building a
    /// graph without the rule pass would silently report no diagnostics). Functions marked
    /// `!borrir.unsafe` (raw syscall wrappers) are rendered without being checked.
    fn run(
        func: &'a Function,
        callees: &'a HashMap<String, CalleeSummary>,
        publishes: &'p HashMap<String, BTreeSet<usize>>,
        globals: &HashMap<String, bool>,
        opts: &CheckOptions,
        di_locs: &HashMap<u32, DiLoc>,
    ) -> (Vec<Diagnostic>, FunctionGraph) {
        if func.fn_attrs.unsafe_ok {
            return (Vec::new(), unchecked_graph(func));
        }
        let mut report = Report::default();
        let analysis = Self::build(
            func,
            callees,
            publishes,
            globals,
            opts,
            &mut report,
            di_locs,
        );
        analysis.check(opts, &mut report);
        analysis.into_graph(report)
    }

    /// CFG edges, SSA liveness, pointer roots/provenance/loans, and the fixed-point ownership
    /// state. Discovery events (`alloc`) are recorded on the report as they are found.
    fn build(
        func: &'a Function,
        callees: &'a HashMap<String, CalleeSummary>,
        publishes: &'p HashMap<String, BTreeSet<usize>>,
        globals: &HashMap<String, bool>,
        opts: &CheckOptions,
        report: &mut Report,
        di_locs: &HashMap<u32, DiLoc>,
    ) -> Self {
        // 1. Build CFG index & edges. A branch whose condition folds to a
        // known constant (a `"borrir.true"` guard whose false arm is a report
        // path) contributes only its taken edge, so the skipped edge never
        // joins the ownership state.
        let defs: HashMap<&str, &Instruction> = func
            .blocks
            .iter()
            .flat_map(|b| &b.instructions)
            .filter_map(|i| i.result.as_deref().map(|r| (r, i)))
            .collect();
        let truthy = TruthyCtx { defs, callees };
        let block_index: HashMap<String, usize> = func
            .blocks
            .iter()
            .enumerate()
            .map(|(i, b)| (b.label.clone(), i))
            .collect();
        let edges = collect_cfg_edges_with(func, Some(&truthy));
        let mut succs: Vec<Vec<usize>> = vec![Vec::new(); func.blocks.len()];
        let mut preds: Vec<Vec<usize>> = vec![Vec::new(); func.blocks.len()];
        for edge in &edges {
            if let (Some(&fi), Some(&ti)) = (block_index.get(&edge.from), block_index.get(&edge.to))
            {
                succs[fi].push(ti);
                preds[ti].push(fi);
            }
        }

        // 2. Compute SSA backward liveness per instruction (for Non-Lexical Lifetimes!).
        let live_after = compute_liveness(func, &succs);

        // 3. Register pointer roots and static provenance (SSA form makes provenance flow-insensitive!).
        let mut roots: BTreeMap<String, RootInfo> = BTreeMap::new();
        let mut prov: HashMap<String, Provenance> = HashMap::new();
        // BTreeMap keeps loan iteration order stable across runs (diagnostics must be deterministic).
        let mut loans_by_reg: BTreeMap<String, Loan> = BTreeMap::new();
        // GEP / bitcast result -> the pointer it was derived from.
        let mut derived_from: HashMap<&str, &str> = func
            .blocks
            .iter()
            .flat_map(|b| &b.instructions)
            .filter_map(|i| match (&i.result, &i.kind) {
                (Some(r), InstKind::GetElementPtr { base, .. }) => {
                    Some((r.as_str(), base.as_str()))
                }
                (
                    Some(r),
                    InstKind::BitCast {
                        src,
                        dst_is_ptr: true,
                        ..
                    },
                ) => Some((r.as_str(), src.as_str())),
                _ => None,
            })
            .collect();
        let mut use_spans: HashMap<String, Span> = HashMap::new();

        for (gname, &is_const) in globals {
            let kind = if is_const {
                RootKind::GlobalConst
            } else {
                RootKind::GlobalMut
            };
            roots.insert(
                gname.clone(),
                RootInfo {
                    name: gname.clone(),
                    kind,
                    span: func.span.clone(),
                },
            );
            prov.insert(gname.clone(), Provenance::single(gname.clone(), is_const));
        }

        for param in &func.params {
            if param.is_ptr {
                let kind = if param.attrs.owned {
                    RootKind::ParamOwned
                } else if param.attrs.readonly || param.attrs.shared {
                    RootKind::ParamShared
                } else {
                    RootKind::ParamMut
                };
                roots.insert(
                    param.name.clone(),
                    RootInfo {
                        name: param.name.clone(),
                        kind,
                        span: param.span.clone(),
                    },
                );
                prov.insert(
                    param.name.clone(),
                    Provenance::single(param.name.clone(), kind.is_readonly()),
                );
            }
        }

        // Pre-scan definitions and uses so provenance handles forward/back-edge phis cleanly.
        for blk in &func.blocks {
            for inst in &blk.instructions {
                for u in inst.used_values() {
                    use_spans.insert(u.to_string(), inst.span.clone());
                }
                match &inst.kind {
                    InstKind::Alloca { .. } => {
                        if let Some(res) = &inst.result {
                            roots.insert(
                                res.clone(),
                                RootInfo {
                                    name: res.clone(),
                                    kind: RootKind::StackAlloca,
                                    span: inst.span.clone(),
                                },
                            );
                            prov.insert(res.clone(), Provenance::single(res.clone(), false));
                            report.events.push(OwnershipEvent {
                                block: blk.label.clone(),
                                line: inst.span.line,
                                kind: "alloc".to_string(),
                                root: res.clone(),
                                reg: res.clone(),
                                detail: format!("{res} = alloca (stack)"),
                            });
                        }
                    }
                    InstKind::Call {
                        callee,
                        ret_is_ptr,
                        ret_attrs,
                        attrs,
                        ..
                    } => {
                        if let Some(res) = &inst.result {
                            let summary = callees.get(callee);
                            let is_alloc = (*ret_is_ptr
                                && (ret_attrs.allocs || ret_attrs.owned || ret_attrs.noalias))
                                || attrs.allocs
                                || attrs.owned
                                || summary.map(|s| s.ret_is_alloc).unwrap_or(false);
                            if is_alloc {
                                roots.insert(
                                    res.clone(),
                                    RootInfo {
                                        name: res.clone(),
                                        kind: RootKind::HeapAlloc,
                                        span: inst.span.clone(),
                                    },
                                );
                                prov.insert(res.clone(), Provenance::single(res.clone(), false));
                                report.events.push(OwnershipEvent {
                                    block: blk.label.clone(),
                                    line: inst.span.line,
                                    kind: "alloc".to_string(),
                                    root: res.clone(),
                                    reg: res.clone(),
                                    detail: format!("{res} = {callee} (heap)"),
                                });
                            }
                        }
                    }
                    _ => {}
                }
            }
        }

        // A stack slot that ever receives exactly one pointer value carries that value's
        // provenance back out of `load` (single-assignment slot). Slots reused for several
        // different pointers are ambiguous and stay untracked rather than guessed. There is no
        // points-to analysis here; multi-value slots are simply not followed.
        //
        // The stores in this function are only all of a slot's stores while the slot's address
        // stays in this function. A slot passed to a callee (`refill(&p)`) or copied into
        // another register can be written behind the checker's back, so that slot is not
        // followed either.
        let passed_on = registers_passed_on(func);
        let mut unique_slot_value: HashMap<&str, Option<&str>> = HashMap::new();
        for (val, dest) in pointer_stores(func) {
            let entry = unique_slot_value.entry(dest).or_insert(Some(val));
            if *entry != Some(val) {
                *entry = None;
            }
        }

        // The plain-pointer stack slots (`alloca ptr`). Every write to one — a store of
        // any type through the slot or through a `getelementptr` of it — names the same
        // field, so a load of one names the pointer this function last stored. A store
        // through a `getelementptr` of a slot, or a non-pointer store into one, is a write
        // the slot's direct pointer stores do not model, so a slot with either is left
        // alone.
        let mut ptr_slots: HashSet<&str> = HashSet::new();
        for inst in func.blocks.iter().flat_map(|b| &b.instructions) {
            if let (Some(res), InstKind::Alloca { ty }) = (&inst.result, &inst.kind)
                && ty == "ptr"
            {
                ptr_slots.insert(res.as_str());
            }
        }

        // Stack-struct fields are slots too, but their identity is the alloca
        // and the constant index path, not the `getelementptr` register — the
        // kernel's `struct ctl_table tbl` handlers store `tbl.data`, test and
        // free it through a fresh `getelementptr` per statement. A field with
        // two stored pointers, or with any non-pointer store overlapping its
        // bytes, is ambiguous and not followed, the same rule as for plain
        // slots.
        let struct_allocas: HashSet<&str> = func
            .blocks
            .iter()
            .flat_map(|b| &b.instructions)
            .filter_map(|i| match (&i.result, &i.kind) {
                (Some(res), InstKind::Alloca { ty }) if ty != "ptr" => Some(res.as_str()),
                _ => None,
            })
            .collect();
        let gep_indices: HashMap<&str, Vec<String>> = func
            .blocks
            .iter()
            .flat_map(|b| &b.instructions)
            .filter_map(|i| match (&i.result, &i.kind) {
                (
                    Some(res),
                    InstKind::GetElementPtr {
                        indices,
                        base,
                        source_ty,
                    },
                ) if !base.starts_with('@') && source_ty != "ptr" => {
                    Some((res.as_str(), indices.clone()))
                }
                _ => None,
            })
            .collect();
        let field_key =
            |ptr: &str| field_slot_key(ptr, &derived_from, &gep_indices, &struct_allocas);
        let mut field_unique: HashMap<String, Option<&str>> = HashMap::new();
        let mut field_stores: HashMap<String, Vec<(&str, usize, usize)>> = HashMap::new();
        let mut field_calls: HashMap<String, Vec<(usize, usize)>> = HashMap::new();
        let mut field_paths: Vec<(String, bool)> = Vec::new(); // key, opaque
        let mut field_keys: HashSet<String> = HashSet::new();
        // Stores first: a field becomes a key only once something is stored
        // into it, and the calls below are keyed on those — including a call
        // that runs before the first store (the entry `memset` over the
        // whole struct, in the kernel's handlers), which can still be a
        // field's last writer on a path the stores do not cover.
        for (bi, blk) in func.blocks.iter().enumerate() {
            for (ii, inst) in blk.instructions.iter().enumerate() {
                match &inst.kind {
                    InstKind::Store {
                        val,
                        val_is_ptr: true,
                        ptr,
                        ..
                    } => {
                        if let Some(key) = field_key(ptr.as_str()) {
                            let entry = field_unique
                                .entry(key.clone())
                                .or_insert(Some(val.as_str()));
                            if *entry != Some(val.as_str()) {
                                *entry = None;
                            }
                            field_stores.entry(key.clone()).or_default().push((
                                val.as_str(),
                                bi,
                                ii,
                            ));
                            field_keys.insert(key);
                        }
                    }
                    InstKind::Store {
                        ptr,
                        val_is_ptr: false,
                        ..
                    } => {
                        if let Some(key) = field_key(ptr.as_str()) {
                            field_paths.push((key, true));
                        }
                    }
                    _ => {}
                }
            }
        }
        for (bi, blk) in func.blocks.iter().enumerate() {
            for (ii, inst) in blk.instructions.iter().enumerate() {
                let InstKind::Call { callee, args, .. } = &inst.kind else {
                    continue;
                };
                if SLOT_NEUTRAL_INTRINSIC_PREFIXES
                    .iter()
                    .any(|p| callee.starts_with(p))
                {
                    continue;
                }
                for (ai, arg) in args.iter().enumerate() {
                    if !arg.is_ptr {
                        continue;
                    }
                    // A call over the field's own address, over any
                    // overlapping sub-object of the same struct, or over the
                    // whole struct: the callee may write the field. A dynamic
                    // `getelementptr` into the struct is every field, the
                    // same as the whole struct itself — unless the callee
                    // receives that argument read-only: a rules fact (the
                    // declare's `readonly` parameter attribute) about a
                    // callee whose body this module does not carry — the
                    // sysctl `proc_do*` handlers take `const struct
                    // ctl_table *`: they read and write through `tbl.data`'s
                    // pointee but never store to the field itself. An
                    // in-module callee is left out on purpose: its writes
                    // are the checker's own to judge, and LLVM's inferred
                    // `readnone` on internal helpers (list.h's
                    // `list_is_head`) is not the tree's ownership contract.
                    if callees.get(callee.as_str()).is_some_and(|s| {
                        !s.has_body && s.param_attrs.get(ai).is_some_and(|a| a.readonly)
                    }) {
                        continue;
                    }
                    let arg_key = field_key(arg.value.as_str());
                    let arg_alloca = arg_key.as_deref().and_then(field_alloca_of).or_else(|| {
                        resolve_alloca(arg.value.as_str(), &derived_from, &struct_allocas)
                    });
                    if arg_alloca.is_none() {
                        continue;
                    }
                    for k in field_keys.iter() {
                        let hit = match &arg_key {
                            Some(ak) => field_paths_overlap(k, ak),
                            None => field_alloca_of(k) == arg_alloca,
                        };
                        if hit {
                            field_calls.entry(k.clone()).or_default().push((bi, ii));
                        }
                    }
                }
            }
        }
        let field_opaque = |key: &str| {
            field_paths
                .iter()
                .any(|(k, opaque)| *opaque && field_paths_overlap(k, key))
        };
        let mut opaque_slot_writes: HashSet<&str> = HashSet::new();
        for inst in func.blocks.iter().flat_map(|b| &b.instructions) {
            let InstKind::Store {
                ptr, val_is_ptr, ..
            } = &inst.kind
            else {
                continue;
            };
            if ptr_slots.contains(ptr.as_str()) {
                if !val_is_ptr {
                    opaque_slot_writes.insert(ptr.as_str());
                }
            } else if let Some(p) = prov.get(ptr.as_str()) {
                for r in &p.roots {
                    if ptr_slots.contains(r.as_str()) {
                        opaque_slot_writes.insert(r.as_str());
                    }
                }
            }
        }

        // The one pointer such a slot holds, even when the slot's address leaves the
        // function: `fill(&p)` may keep, free, or replace what `p` holds. `followed_slots`
        // below leaves those slots out (a callee can write one behind the checker's
        // back), so a reload after the call names no root; the stored value names what
        // this function last put there.
        let mut slot_contents: HashMap<&str, &str> = HashMap::new();
        let mut followed_slots: HashMap<&str, &str> = HashMap::new();
        for (slot, val) in unique_slot_value.into_iter() {
            let Some(v) = val else { continue };
            if ptr_slots.contains(slot) && !opaque_slot_writes.contains(slot) {
                slot_contents.insert(slot, v);
            }
            if roots.get(slot).map(|ri| ri.kind) == Some(RootKind::StackAlloca)
                && !passed_on.contains(slot)
            {
                followed_slots.insert(slot, v);
            }
        }

        // Where each such slot is stored (which pointer, where), and where a call
        // takes its address (directly or through a `getelementptr`): a call that may
        // write the slot invalidates the loads after it. Lifetime markers and debug
        // intrinsics take a slot's address without reading or writing the pointer
        // stored in it.
        let clean_slots: HashSet<&str> =
            ptr_slots.difference(&opaque_slot_writes).copied().collect();
        let mut slot_store_pos: HashMap<&str, Vec<(&str, usize, usize)>> = HashMap::new();
        let mut slot_call_pos: HashMap<&str, Vec<(usize, usize)>> = HashMap::new();
        for (bi, blk) in func.blocks.iter().enumerate() {
            for (ii, inst) in blk.instructions.iter().enumerate() {
                match &inst.kind {
                    InstKind::Store {
                        ptr,
                        val,
                        val_is_ptr: true,
                        ..
                    } => {
                        if clean_slots.contains(ptr.as_str()) {
                            slot_store_pos.entry(ptr.as_str()).or_default().push((
                                val.as_str(),
                                bi,
                                ii,
                            ));
                        }
                    }
                    InstKind::Call { callee, args, .. }
                        if !SLOT_NEUTRAL_INTRINSIC_PREFIXES
                            .iter()
                            .any(|p| callee.starts_with(p)) =>
                    {
                        for (ai, arg) in args.iter().enumerate() {
                            if !arg.is_ptr {
                                continue;
                            }
                            // The callee receives this argument read-only —
                            // a rules fact on its declaration (the declare's
                            // `readonly` parameter attribute): it cannot have
                            // written the slot through it, so the call does not
                            // block a load after it. In-module callees are
                            // left out: their writes are the checker's own
                            // to judge.
                            if callees.get(callee.as_str()).is_some_and(|s| {
                                !s.has_body && s.param_attrs.get(ai).is_some_and(|a| a.readonly)
                            }) {
                                continue;
                            }
                            if clean_slots.contains(arg.value.as_str()) {
                                slot_call_pos
                                    .entry(arg.value.as_str())
                                    .or_default()
                                    .push((bi, ii));
                            } else {
                                // A `getelementptr` of the slot: walk the
                                // gep/bitcast chain to the slot it addresses.
                                let mut base = arg.value.as_str();
                                for _ in 0..=derived_from.len() {
                                    if clean_slots.contains(base) {
                                        slot_call_pos.entry(base).or_default().push((bi, ii));
                                        break;
                                    }
                                    match derived_from.get(base) {
                                        Some(b) => base = b,
                                        None => break,
                                    }
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
        }

        // Both lossless round trips and loads from followed slots preserve
        // the identity of the source register, including its incoming phi edge. A load of
        // a slot whose address reaches a callee also names the stored pointer while no
        // callee can have written the slot yet: the C null guard right after the
        // assignment (`if (!p) return -1;`) reads the slot before the callee ever sees
        // it, so its test can clear the allocation the same way a direct test does.
        // The fields that carry exactly one pointer and no opaque write are
        // followed the same way `slot_contents` follows plain slots; the call
        // guards inside `slot_load_names_last_store` do the passed-on work
        // (`proc_dostring(&tbl)` cannot have written `tbl.data` before the
        // load that precedes it).
        let mut field_contents: HashMap<String, &str> = HashMap::new();
        for (k, v) in field_unique.iter() {
            if let Some(v) = v
                && !field_opaque(k)
            {
                field_contents.insert(k.clone(), *v);
            }
        }

        // A pointer stored into a stack-struct field goes with the region a call
        // may keep even when the call's argument addresses an *ancestor* of the
        // field (`switchdev_port_obj_add(dev, &mdb.obj, NULL)` covers
        // `mdb.obj.complete_priv`): a callee that may keep the region may keep,
        // free, or replace what any slot within it holds, so those pointers go
        // with it the way the slot's own address does. Position-indexed like
        // `frees_through`, and the ancestor test is the field-slot key's
        // comma-boundary prefix (`region_covers`).
        let mut region_handoff: HashMap<(usize, usize), Vec<&str>> = HashMap::new();
        for (bi, blk) in func.blocks.iter().enumerate() {
            for (ii, inst) in blk.instructions.iter().enumerate() {
                let InstKind::Call {
                    callee,
                    is_asm,
                    args,
                    attrs,
                    ..
                } = &inst.kind
                else {
                    continue;
                };
                let site = CallSite::new(callee, callees, *is_asm, attrs, opts);
                for (idx, arg) in args.iter().enumerate() {
                    if !arg.is_ptr || !site.may_capture(idx, arg) {
                        continue;
                    }
                    let Some(key) = field_key(arg.value.as_str()) else {
                        continue;
                    };
                    for (slot, val) in &field_contents {
                        if region_covers(&key, slot) {
                            region_handoff.entry((bi, ii)).or_default().push(*val);
                        }
                    }
                }
            }
        }

        let mut copies: HashMap<&str, &str> = HashMap::new();
        for (bi, blk) in func.blocks.iter().enumerate() {
            for (ii, inst) in blk.instructions.iter().enumerate() {
                let Some(res) = inst.result.as_deref() else {
                    continue;
                };
                let source = match &inst.kind {
                    InstKind::Load {
                        ptr,
                        loads_ptr: true,
                    } => field_key(ptr.as_str())
                        .filter(|k| field_contents.contains_key(k))
                        .and_then(|k| {
                            slot_load_names_last_store(
                                &k,
                                bi,
                                ii,
                                &field_stores,
                                &field_calls,
                                &field_contents,
                                &succs,
                            )
                        })
                        .or_else(|| {
                            followed_slots.get(ptr.as_str()).copied().or_else(|| {
                                slot_load_names_last_store(
                                    ptr,
                                    bi,
                                    ii,
                                    &slot_store_pos,
                                    &slot_call_pos,
                                    &slot_contents,
                                    &succs,
                                )
                            })
                        }),
                    InstKind::IntToPtr {
                        copy_of: Some(p), ..
                    } => Some(p.as_str()),
                    _ => None,
                };
                if let Some(src) = source {
                    copies.insert(res, src);
                }
            }
        }

        // A pointer loaded from a field of an owned heap object is an exact copy of the register
        // last stored there, while nothing can have written the field since. Such a load can
        // name the object of another field, so this grows until a pass finds no more loads.
        //
        // `assume_external_reads` is a guess that quiets aliasing reports, and an external callee
        // given the address of a field often stores there (`posix_memalign(&obj->buf, ...)`). A
        // field holds what was stored only while no callee can have written the field, so the
        // calls are read here without that guess.
        let declared_opts = CheckOptions {
            assume_external_reads: false,
            ..opts.clone()
        };
        let clobbered_loads = loop {
            let known = copies.len();
            let found = HeapFields::new(
                func,
                &roots,
                callees,
                &declared_opts,
                &copies,
                &followed_slots,
            )
            .loads(&succs);
            copies.extend(found.exact);
            if copies.len() == known {
                break found.clobbered;
            }
        };

        derived_from.extend(&copies);

        // A frees-rule argument can name the memory that holds the allocation rather than the
        // allocation itself: `destroy(&w)` frees what the slot holds at the call, and the same
        // reading extends to a heap object's field. The contents are named by the same rule a
        // load of that memory gets -- the last store this function can still see -- so memory
        // a callee may have replaced is not named as freed but released: the callee had to
        // free the old value to store a new one.
        let mut frees_through: HashMap<(usize, usize), Vec<(&str, &str, bool)>> = HashMap::new();
        for (bi, blk) in func.blocks.iter().enumerate() {
            for (ii, inst) in blk.instructions.iter().enumerate() {
                let InstKind::Call {
                    callee,
                    is_asm,
                    args,
                    attrs,
                    ..
                } = &inst.kind
                else {
                    continue;
                };
                let site = CallSite::new(callee, callees, *is_asm, attrs, opts);
                for (idx, arg) in args.iter().enumerate() {
                    if !arg.is_ptr || site.effect(idx, arg) != ArgEffect::Free {
                        continue;
                    }
                    // The stack slot the argument names, through the gep/bitcast chain.
                    let mut base = arg.value.as_str();
                    for _ in 0..=derived_from.len() {
                        if clean_slots.contains(base) {
                            if let Some(v) = slot_load_names_last_store(
                                base,
                                bi,
                                ii,
                                &slot_store_pos,
                                &slot_call_pos,
                                &slot_contents,
                                &succs,
                            ) {
                                frees_through.entry((bi, ii)).or_default().push((
                                    arg.value.as_str(),
                                    v,
                                    false,
                                ));
                            }
                            break;
                        }
                        match derived_from.get(base) {
                            Some(&b) => base = b,
                            None => break,
                        }
                    }
                }
            }
        }
        for ((bi, ii), found) in HeapFields::new(
            func,
            &roots,
            callees,
            &declared_opts,
            &copies,
            &followed_slots,
        )
        .frees_field_contents(&succs)
        {
            frees_through.entry((bi, ii)).or_default().extend(found);
        }

        // Every register that holds a clobbered load: the load itself, or an exact copy of it.
        let mut maybe_replaced: HashMap<String, String> = HashMap::new();
        for reg in clobbered_loads.keys().chain(copies.keys()) {
            if let Some(stored) = clobbered_loads.get(copied_register(&copies, reg)) {
                maybe_replaced.insert(reg.to_string(), stored.to_string());
            }
        }

        // Propagate derived provenance to a fixed point (handles GEP, bitcast, select, phi).
        // A chain of dependencies can be as deep as the instruction count (e.g. a long chain of
        // loop-carried `phi`s), so bound the iteration by program size instead of a fixed 8.
        let n_insts: usize = func
            .blocks
            .iter()
            .map(|b| b.instructions.len())
            .sum::<usize>();
        for _ in 0..(2 * n_insts + 2) {
            let mut changed = false;
            for blk in &func.blocks {
                for inst in &blk.instructions {
                    let Some(res) = &inst.result else { continue };
                    let derived = match &inst.kind {
                        InstKind::Load {
                            loads_ptr: true, ..
                        }
                        | InstKind::IntToPtr {
                            copy_of: Some(_), ..
                        } => copies.get(res.as_str()).and_then(|v| prov.get(*v).cloned()),
                        // The integer image of a pointer still names its allocation —
                        // the kernel's tagged-pointer publish (`m->data = (unsigned
                        // long) tm`) stores the `ptrtoint` result into an integer
                        // field of a container that outlives the frame, and that store
                        // is a hand-off. Arithmetic on the image is not derived
                        // except the tag `or` (`tag_ptr |= (ilog2(mask) + 1)`, the
                        // RPS flow-table tag): one side carries provenance and the
                        // other is an integer with none, so the result is the same
                        // pointer with tag bits set. The tag fits bits the
                        // allocation's own alignment keeps zero (the RPS publish
                        // tests that first and bails on a non-page-aligned
                        // allocation), so a reader masks the tag back off; an `or`
                        // into bits above that would hand off a value no reader can
                        // un-tag, and or-ing two images together mixes pointers.
                        InstKind::PtrToInt { src, .. } => prov.get(src).cloned(),
                        InstKind::Other { opcode, operands }
                            if opcode == "or"
                                && operands.len() == 2
                                && prov.contains_key(operands[0].as_str())
                                    != prov.contains_key(operands[1].as_str()) =>
                        {
                            prov.get(operands[0].as_str())
                                .or_else(|| prov.get(operands[1].as_str()))
                                .cloned()
                        }
                        InstKind::GetElementPtr { base, indices, .. } => prov.get(base).map(|p| {
                            let mut np = p.clone();
                            if inst.meta.shared || inst.meta.readonly {
                                np.readonly = true;
                            }
                            let const_path = constant_index_path(indices);
                            np.field_path = match (&p.field_path, const_path) {
                                (Some(a), Some(b)) => Some(format!("{a}.{b}")),
                                (None, Some(b)) => Some(b),
                                _ => None,
                            };
                            np
                        }),
                        InstKind::BitCast {
                            src, dst_is_ptr, ..
                        } if *dst_is_ptr => prov.get(src).cloned(),
                        InstKind::Select {
                            true_val,
                            false_val,
                            is_ptr,
                            ..
                        } if *is_ptr => match (prov.get(true_val), prov.get(false_val)) {
                            (Some(a), Some(b)) => Some(Provenance::merged(a, b)),
                            (Some(a), None) => Some(a.clone()),
                            (None, Some(b)) => Some(b.clone()),
                            (None, None) => None,
                        },
                        // An integer `phi` carries the image the same way a
                        // pointer `phi` carries the pointer (`tag_ptr = sock_table
                        // | log`, then the merge with the old tag and with 0 on
                        // the empty-table arm): an incoming value without
                        // provenance — the old tag read back, or 0 — contributes
                        // nothing, exactly like a pointer `phi`'s `null` arm.
                        InstKind::Phi { incoming, .. } => {
                            let mut acc: Option<Provenance> = None;
                            for (val, _) in incoming {
                                if let Some(p) = prov.get(val) {
                                    acc = Some(match acc {
                                        None => p.clone(),
                                        Some(prev) => Provenance::merged(&prev, p),
                                    });
                                }
                            }
                            acc
                        }
                        _ => None,
                    };
                    if let Some(new_p) = derived
                        && prov.get(res) != Some(&new_p)
                    {
                        prov.insert(res.clone(), new_p);
                        changed = true;
                    }
                }
            }
            if !changed {
                break;
            }
        }

        // Identify which derived registers are written to (so we know whether a GEP is a mutable borrow vs shared borrow).
        let mut mutated_regs: HashSet<String> = HashSet::new();
        for blk in &func.blocks {
            for inst in &blk.instructions {
                match &inst.kind {
                    InstKind::Store { ptr, .. } => {
                        mutated_regs.insert(ptr.clone());
                    }
                    InstKind::Call {
                        callee,
                        is_asm,
                        args,
                        attrs,
                        ..
                    } => {
                        let site = CallSite::new(callee, callees, *is_asm, attrs, opts);
                        for (arg, effect) in site.effects(args) {
                            if effect.mutates() {
                                mutated_regs.insert(arg.value.clone());
                            }
                        }
                    }
                    _ => {}
                }
            }
        }

        // Build loan entries for derived borrows (GEP / bitcast). A `phi`/`select` copy of a
        // pointer is a second owner, not a borrow, so it is deliberately not a loan (that model
        // would report clang's pointer-copy-through-phi code as aliasing violations).
        for blk in &func.blocks {
            for inst in &blk.instructions {
                if let Some(res) = &inst.result
                    && matches!(
                        inst.kind,
                        InstKind::GetElementPtr { .. }
                            | InstKind::BitCast {
                                dst_is_ptr: true,
                                ..
                            }
                    )
                    && let Some(p) = prov.get(res)
                    && p.roots.len() == 1
                {
                    let root = p.roots.iter().next().unwrap().clone();
                    if root != *res {
                        let is_mut =
                            (mutated_regs.contains(res) || inst.meta.mutable) && !p.readonly;
                        loans_by_reg.insert(
                            res.clone(),
                            Loan {
                                borrower: res.clone(),
                                root: root.clone(),
                                is_mut,
                                field_path: p.field_path.clone(),
                                created_at: inst.span.clone(),
                            },
                        );
                    }
                }
            }
        }

        // NULL tests of heap roots (`%c = icmp eq ptr %p, null`), keyed by the
        // condition register, and realloc results linked to the pointer they
        // replace, so the NULL edge of a failed realloc gives the old one back.
        // A NULL test of a pointer loaded from a followed slot tests the register
        // that slot holds, which is how clang -O0 spells `if (!p)`. The kernel's
        // error bands join the same map: an alloc-rule callee that returns an
        // error pointer or the zero-size sentinel has not allocated on the edge
        // that takes them.
        let flag_guards = FlagGuards::build(func, &roots, callees, opts, &copies, &succs, &preds);
        // The blocks that free each heap root with a call (`kfree(p); p = NULL;`): a
        // NULL leaf a tested `phi` receives from such a block is the freed path, so the
        // test is a not-freed guard on the other edge.
        let mut frees_root_in: HashMap<String, HashSet<usize>> = HashMap::new();
        for (bi, blk) in func.blocks.iter().enumerate() {
            for inst in &blk.instructions {
                let InstKind::Call {
                    callee,
                    is_asm,
                    args,
                    attrs,
                    ..
                } = &inst.kind
                else {
                    continue;
                };
                let site = CallSite::new(callee, callees, *is_asm, attrs, opts);
                for (idx, arg) in args.iter().enumerate() {
                    if !arg.is_ptr || site.effect(idx, arg) != ArgEffect::Free {
                        continue;
                    }
                    let val = copied_register(&copies, &arg.value);
                    if is_heap_root(&roots, val) {
                        frees_root_in.entry(val.to_string()).or_default().insert(bi);
                    }
                    if let Some(p) = prov.get(val) {
                        for r in &p.roots {
                            frees_root_in.entry(r.clone()).or_default().insert(bi);
                        }
                    }
                }
            }
        }
        let defs: HashMap<&str, &InstKind> = func
            .blocks
            .iter()
            .flat_map(|b| &b.instructions)
            .filter_map(|i| i.result.as_deref().map(|r| (r, &i.kind)))
            .collect();
        let mut null_tests: HashMap<String, (Vec<String>, bool)> = HashMap::new();
        let mut realloc_links: HashMap<String, String> = HashMap::new();
        let doms = dominators(&succs);
        for blk in &func.blocks {
            for inst in &blk.instructions {
                let Some(res) = &inst.result else { continue };
                match &inst.kind {
                    InstKind::PtrNullCmp { ptr, eq } => {
                        let tested = copied_register(&copies, ptr);
                        if let Some(tested_roots) = null_tested_roots(
                            func,
                            &roots,
                            &block_index,
                            &succs,
                            tested,
                            &blk.label,
                            &copies,
                            &frees_root_in,
                            &doms,
                            di_locs,
                        ) {
                            null_tests.insert(res.clone(), (tested_roots, *eq));
                        }
                    }
                    InstKind::IntCmp { src, comparison } => {
                        if let Some((ptr, err_when_true)) = err_band_test(src, comparison, &defs) {
                            let tested = copied_register(&copies, ptr);
                            if let Some(tested_roots) = null_tested_roots(
                                func,
                                &roots,
                                &block_index,
                                &succs,
                                tested,
                                &blk.label,
                                &copies,
                                &frees_root_in,
                                &doms,
                                di_locs,
                            ) {
                                null_tests.insert(res.clone(), (tested_roots, err_when_true));
                            }
                        }
                    }
                    InstKind::Call { callee, args, .. } => {
                        let is_realloc = callees
                            .get(callee)
                            .map(|s| s.ret_is_alloc && s.frees_param == Some(0))
                            .unwrap_or(false);
                        if is_realloc
                            && roots.get(res).map(|r| r.kind) == Some(RootKind::HeapAlloc)
                            && let Some(old) = args.first().and_then(|a| prov.get(&a.value))
                            && old.roots.len() == 1
                        {
                            let old_root = old.roots.iter().next().cloned().unwrap_or_default();
                            realloc_links.insert(res.clone(), old_root);
                        }
                    }
                    _ => {}
                }
            }
        }

        // The C condition operators lift a test before the branch (`%95 = xor i1
        // %94, true`, a widening, `icmp ne i64 %99, 0`); the parser folds each link
        // into a zero test, so carry the facts along the chain, an inverted link
        // flipping the side the fact holds on.
        loop {
            let mut changed = false;
            for inst in func.blocks.iter().flat_map(|b| &b.instructions) {
                let Some(res) = &inst.result else { continue };
                let InstKind::ZeroTest { src, inverted } = &inst.kind else {
                    continue;
                };
                if null_tests.contains_key(res) {
                    continue;
                }
                if let Some((tested, fact_when_true)) = null_tests.get(src.as_str()).cloned() {
                    null_tests.insert(res.clone(), (tested, fact_when_true != *inverted));
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }

        // 4. Forward CFG dataflow analysis for ownership state of every root.
        // A heap root owns nothing until its allocating call runs (the call sets
        // it `Live`), so a return before the call does not leak it.
        let mut init_state: BTreeMap<String, OwnState> = BTreeMap::new();
        for (name, ri) in &roots {
            let st = if ri.kind == RootKind::HeapAlloc {
                OwnState::Null
            } else {
                OwnState::Live
            };
            init_state.insert(name.clone(), st);
        }

        let nblocks = func.blocks.len();
        // Registers other than `phi`s that carry each heap root. A hand-off judged
        // through a `phi` (see `Transfer::escape`) speaks for the root only while
        // nothing else names the allocation; a use of one of these past the hand-off
        // is a use of freed memory on the path that freed it.
        let phi_results: HashSet<&str> = func
            .blocks
            .iter()
            .flat_map(|b| b.instructions.iter())
            .filter(|i| matches!(i.kind, InstKind::Phi { .. }))
            .filter_map(|i| i.result.as_deref())
            .collect();
        let mut root_carriers: HashMap<String, HashSet<String>> = HashMap::new();
        for (reg, p) in prov.iter() {
            if phi_results.contains(reg.as_str()) {
                continue;
            }
            for r in &p.roots {
                root_carriers
                    .entry(r.clone())
                    .or_default()
                    .insert(reg.clone());
            }
        }
        for r in roots.keys() {
            root_carriers
                .entry(r.clone())
                .or_default()
                .insert(r.clone());
        }
        let mut in_states: Vec<Option<BTreeMap<String, OwnState>>> = vec![None; nblocks];
        let mut out_states: Vec<Option<BTreeMap<String, OwnState>>> = vec![None; nblocks];

        // Each heap root's defining block, and the blocks on a CFG cycle: the
        // stale-parent guard in `check_return` reads them.
        let root_def_block: HashMap<String, usize> = func
            .blocks
            .iter()
            .enumerate()
            .flat_map(|(bi, b)| b.instructions.iter().map(move |i| (bi, i)))
            .filter_map(|(bi, i)| {
                let r = i.result.as_deref()?;
                is_heap_root(&roots, r).then_some((r.to_string(), bi))
            })
            .collect();
        let reexec_blocks: HashSet<usize> = (0..nblocks)
            .filter(|&bi| {
                succs[bi]
                    .iter()
                    .any(|&si| blocks_reachable_from(si, &succs).contains(&bi))
            })
            .collect();

        if nblocks > 0 {
            in_states[0] = Some(init_state.clone());
            let mut worklist: VecDeque<usize> = VecDeque::new();
            worklist.push_back(0);
            let fixpoint_sites = std::cell::RefCell::new(HashMap::new());
            let fixpoint_free_sites = std::cell::RefCell::new(HashMap::new());
            let transfer = Transfer {
                prov: &prov,
                roots: &roots,
                derived_from: &derived_from,
                live_after: &live_after,
                root_carriers: &root_carriers,
                maybe_replaced: &maybe_replaced,
                slot_contents: &slot_contents,
                frees_through: &frees_through,
                region_handoff: &region_handoff,
                realloc_links: &realloc_links,
                callees,
                publishes,
                opts,
                escape_sites: &fixpoint_sites,
                free_sites: &fixpoint_free_sites,
            };

            let mut iter_guard = 0usize;
            while let Some(bi) = worklist.pop_front() {
                iter_guard += 1;
                if iter_guard > nblocks * 32 + 64 {
                    break;
                }
                let Some(mut state) = in_states[bi].clone() else {
                    continue;
                };
                for (ii, inst) in func.blocks[bi].instructions.iter().enumerate() {
                    transfer.apply(inst, (bi, ii), &mut state);
                }
                out_states[bi] = Some(state.clone());

                for &si in &succs[bi] {
                    let mut edge_state = refine_null_edge(
                        &func.blocks[bi],
                        &func.blocks[si].label,
                        &EdgeFacts {
                            null_tests: &null_tests,
                            realloc_links: &realloc_links,
                            flag_guards: &flag_guards,
                        },
                        &state,
                    );
                    enter_phis(
                        &func.blocks[bi].label,
                        &func.blocks[si],
                        &prov,
                        &derived_from,
                        in_states[si].as_ref(),
                        &mut edge_state,
                    );
                    let merged = match &in_states[si] {
                        None => edge_state.clone(),
                        Some(existing) => join_state_maps(existing, &edge_state),
                    };
                    if in_states[si].as_ref() != Some(&merged) {
                        in_states[si] = Some(merged);
                        worklist.push_back(si);
                    }
                }
            }
        }

        Self {
            func,
            callees,
            publishes,
            roots,
            prov,
            loans: loans_by_reg,
            copies,
            derived_from,
            use_spans,
            null_tests,
            realloc_links,
            flag_guards,
            maybe_replaced,
            slot_contents,
            frees_through,
            region_handoff,
            derefed: memory_access_values(func, callees, opts),
            preds,
            live_after,
            root_carriers,
            init_state,
            in_states,
            out_states,
            root_def_block,
            reexec_blocks,
            edges,
            escape_sites: std::cell::RefCell::new(HashMap::new()),
            free_sites: std::cell::RefCell::new(HashMap::new()),
        }
    }

    /// Walk every instruction and apply the ownership rules at its program point.
    fn check(&self, opts: &CheckOptions, report: &mut Report) {
        // Each rule sees the converged block-entry state and advances it with the same transfer
        // function the fixpoint used, so rule and analysis can never disagree.
        let transfer = Transfer {
            prov: &self.prov,
            roots: &self.roots,
            derived_from: &self.derived_from,
            live_after: &self.live_after,
            root_carriers: &self.root_carriers,
            maybe_replaced: &self.maybe_replaced,
            slot_contents: &self.slot_contents,
            frees_through: &self.frees_through,
            region_handoff: &self.region_handoff,
            realloc_links: &self.realloc_links,
            callees: self.callees,
            publishes: self.publishes,
            opts,
            escape_sites: &self.escape_sites,
            free_sites: &self.free_sites,
        };
        // The crossed-publish E0007 refinement judges a return only against a
        // complete set of hand-off sites, so sweep the converged states once,
        // recording where `escape` fires, before the rule walk below emits
        // anything. The sweep advances throwaway state copies and reports
        // nothing; the rule walk re-advances the same states from the same
        // entry points and so fires the same hand-offs.
        for (bi, blk) in self.func.blocks.iter().enumerate() {
            let mut sweep = self.in_states[bi]
                .clone()
                .unwrap_or_else(|| self.init_state.clone());
            for (ii, inst) in blk.instructions.iter().enumerate() {
                transfer.apply(inst, (bi, ii), &mut sweep);
            }
        }
        for (bi, blk) in self.func.blocks.iter().enumerate() {
            let mut state = self.in_states[bi]
                .clone()
                .unwrap_or_else(|| self.init_state.clone());

            for (ii, inst) in blk.instructions.iter().enumerate() {
                if inst.meta.unsafe_ok {
                    transfer.apply(inst, (bi, ii), &mut state);
                    continue;
                }

                let live_set = &self.live_after[bi][ii];
                // A loan is active exactly while its borrower is live (Non-Lexical Lifetimes!).
                // Derived from liveness rather than a per-block list, so a borrow stays active
                // across block boundaries instead of being forgotten at each label.
                let active_loans: Vec<Loan> = self
                    .loans
                    .values()
                    .filter(|loan| {
                        live_set.contains(&loan.borrower) || inst_uses(inst, &loan.borrower)
                    })
                    .cloned()
                    .collect();
                let chk = Checker {
                    func: self.func,
                    prov: &self.prov,
                    roots: &self.roots,
                    use_spans: &self.use_spans,
                    state: &state,
                    derived_from: &self.derived_from,
                    active_loans: &active_loans,
                    blk_label: &blk.label,
                    blk: bi,
                    via: bi,
                };

                match &inst.kind {
                    InstKind::IntToPtr { copy_of: None, .. } => {
                        // K4's gate: a synthesized pointer this function never uses for a memory
                        // access cannot take part in an ownership finding — it is only compared,
                        // stored or returned — so the warning demotes to a note (same code and
                        // span, so `by-check` keys stay stable). `deny_warnings` escalates a real
                        // warning; a note is informational and never escalates.
                        let deref = inst
                            .result
                            .as_deref()
                            .is_some_and(|r| self.derefed.contains(r));
                        let (sev, help) = if deref {
                            (
                                if opts.deny_warnings {
                                    Severity::Error
                                } else {
                                    Severity::Warning
                                },
                                "prefer `getelementptr` on an existing pointer root, or annotate the instruction with `!borrir.unsafe`",
                            )
                        } else {
                            (
                                Severity::Note,
                                "the synthesized pointer is never used for a memory access in this function",
                            )
                        };
                        report.push(
                            Diagnostic {
                                code: "W0001",
                                severity: sev,
                                function: self.func.name.clone(),
                                message: "pointer provenance lost via `inttoptr".to_string(),
                                primary_label: "untracked pointer synthesized from integer"
                                    .to_string(),
                                span: inst.span.clone(),
                                secondary: Vec::new(),
                                help: Some(help.to_string()),
                            },
                            &blk.label,
                        );
                    }
                    InstKind::Load { ptr, .. } => {
                        chk.readable(ptr, &inst.span, report);
                    }
                    InstKind::Store {
                        val,
                        val_is_ptr,
                        ptr,
                        ..
                    } => {
                        // Storing a pointer reads it: catch use-after-move/-free of the value itself.
                        if *val_is_ptr {
                            chk.readable(val, &inst.span, report);
                        }

                        // Check destination pointer is live and writable.
                        chk.writable(ptr, &inst.span, report);

                        // Check if storing a local stack `alloca` pointer into an escaping location
                        // (caller-visible pointer, heap, global, or memory we cannot attribute).
                        if *val_is_ptr {
                            let stores_stack = self.prov.get(val).and_then(|vp| {
                                vp.roots.iter().find(|r| {
                                    self.roots
                                        .get(*r)
                                        .map(|ri| ri.kind == RootKind::StackAlloca)
                                        .unwrap_or(false)
                                })
                            });
                            let dest_escapes = store_dest_escapes(&self.prov, &self.roots, ptr);
                            if let Some(stack_root) = stores_stack
                                && dest_escapes
                            {
                                let alloc_span = self.roots[stack_root].span.clone();
                                report.push(
                                    Diagnostic {
                                        code: "E0005",
                                        severity: Severity::Error,
                                        function: self.func.name.clone(),
                                        message: format!(
                                            "stack pointer `{val}` escapes current function via store into `{ptr}`"
                                        ),
                                        primary_label: "local stack address stored into escaping memory"
                                            .to_string(),
                                        span: inst.span.clone(),
                                        secondary: vec![SecondaryLabel {
                                            span: alloc_span,
                                            message: format!(
                                                "`{stack_root}` allocated on stack here (invalid after `ret`)"
                                            ),
                                        }],
                                        help: Some(
                                            "allocate with `@libir_alloc` if the value must outlive this stack frame"
                                                .to_string(),
                                        ),
                                    },
                                    &blk.label,
                                );
                            }
                        }
                    }
                    InstKind::GetElementPtr { base, .. } => {
                        chk.readable(base, &inst.span, report);
                        if let Some(res) = &inst.result
                            && let Some(loan) = self.loans.get(res)
                        {
                            // Check against active loans on the same root!
                            if let Some(conflict) =
                                find_conflicting_loan(&active_loans, loan, &self.derived_from)
                            {
                                let use_sp = self
                                    .use_spans
                                    .get(&conflict.borrower)
                                    .cloned()
                                    .unwrap_or_else(|| conflict.created_at.clone());
                                report.push(
                                    Diagnostic {
                                        code: "E0003",
                                        severity: Severity::Error,
                                        function: self.func.name.clone(),
                                        message: format!(
                                            "cannot borrow `{}` as {} because it is already borrowed as {}",
                                            loan.root,
                                            if loan.is_mut { "mutable" } else { "immutable" },
                                            if conflict.is_mut { "mutable" } else { "immutable" }
                                        ),
                                        primary_label: format!(
                                            "conflicting {} borrow `{res}` created here",
                                            if loan.is_mut { "mutable" } else { "shared" }
                                        ),
                                        span: inst.span.clone(),
                                        secondary: vec![
                                            SecondaryLabel {
                                                span: conflict.created_at.clone(),
                                                message: format!(
                                                    "prior borrow `{}` created here",
                                                    conflict.borrower
                                                ),
                                            },
                                            SecondaryLabel {
                                                span: use_sp,
                                                message: format!(
                                                    "prior borrow `{}` still live here",
                                                    conflict.borrower
                                                ),
                                            },
                                        ],
                                        help: Some(
                                            "finish using the first borrow before creating an overlapping mutable borrow"
                                                .to_string(),
                                        ),
                                    },
                                    &blk.label,
                                );
                            }
                            if live_set.contains(res) {
                                report.events.push(OwnershipEvent {
                                    block: blk.label.clone(),
                                    line: inst.span.line,
                                    kind: if loan.is_mut {
                                        "borrow_mut"
                                    } else {
                                        "borrow_shared"
                                    }
                                    .to_string(),
                                    root: loan.root.clone(),
                                    reg: res.clone(),
                                    detail: format!(
                                        "{res} borrows {} ({})",
                                        loan.root,
                                        if loan.is_mut { "&mut" } else { "&" }
                                    ),
                                });
                            }
                        }
                    }
                    InstKind::Call {
                        callee,
                        is_asm,
                        args,
                        attrs,
                        ..
                    } => {
                        let site = CallSite::new(callee, self.callees, *is_asm, attrs, opts);
                        // 5a. Check each pointer argument for validity + mutability + active loans.
                        let mut arg_uses: Vec<ArgUse> = Vec::new();

                        for (arg, effect) in site.effects(args) {
                            match effect {
                                ArgEffect::Free => {
                                    chk.freeable(&arg.value, callee, &inst.span, report);
                                    report.events.push(OwnershipEvent {
                                        block: blk.label.clone(),
                                        line: inst.span.line,
                                        kind: "free".to_string(),
                                        root: arg.value.clone(),
                                        reg: arg.value.clone(),
                                        detail: format!("{callee}({})", arg.value),
                                    });
                                }
                                ArgEffect::Move => {
                                    chk.movable(&arg.value, callee, &inst.span, report);
                                    report.events.push(OwnershipEvent {
                                        block: blk.label.clone(),
                                        line: inst.span.line,
                                        kind: "move".to_string(),
                                        root: arg.value.clone(),
                                        reg: arg.value.clone(),
                                        detail: format!("move {} -> {callee}", arg.value),
                                    });
                                }
                                ArgEffect::Read => chk.readable(&arg.value, &inst.span, report),
                                ArgEffect::Write => chk.writable(&arg.value, &inst.span, report),
                            }

                            if let Some(p) = self.prov.get(&arg.value) {
                                arg_uses.push(ArgUse {
                                    value: arg.value.clone(),
                                    mutable: effect.mutates(),
                                    roots: p.roots.clone(),
                                    field_path: p.field_path.clone(),
                                });
                            }
                        }

                        // 5b. Pairwise mutable aliasing check across call arguments (`noalias` / Rust XOR rule!).
                        for a in 0..arg_uses.len() {
                            for b in (a + 1)..arg_uses.len() {
                                let ArgUse {
                                    value: val_a,
                                    mutable: mut_a,
                                    roots: roots_a,
                                    field_path: fp_a,
                                } = &arg_uses[a];
                                let ArgUse {
                                    value: val_b,
                                    mutable: mut_b,
                                    roots: roots_b,
                                    field_path: fp_b,
                                } = &arg_uses[b];
                                if !mut_a && !mut_b {
                                    continue;
                                }
                                if let (Some(fa), Some(fb)) = (fp_a, fp_b)
                                    && fa != fb
                                {
                                    continue;
                                }
                                if let Some(shared_root) = roots_a.intersection(roots_b).next() {
                                    report.push(
                                        Diagnostic {
                                            code: "E0003",
                                            severity: Severity::Error,
                                            function: self.func.name.clone(),
                                            message: format!(
                                                "mutable aliasing violation in call to `{callee}`: `{val_a}` and `{val_b}` both alias `{shared_root}`"
                                            ),
                                            primary_label: format!(
                                                "overlapping {} borrow of `{shared_root}` in same call",
                                                if *mut_a && *mut_b {
                                                    "mutable"
                                                } else {
                                                    "shared/mutable"
                                                }
                                            ),
                                            span: inst.span.clone(),
                                            secondary: self.roots.get(shared_root).map(|r| {
                                                vec![SecondaryLabel {
                                                    span: r.span.clone(),
                                                    message: format!("root `{shared_root}` originates here"),
                                                }]
                                            }).unwrap_or_default(),
                                            help: Some(
                                                "Rust's aliasing rule forbids passing two pointers to the same object when either is mutable (or mark both `readonly`)"
                                                    .to_string(),
                                            ),
                                        },
                                        &blk.label,
                                    );
                                }
                            }
                        }

                        // Record move/free events for visualization.
                    }
                    InstKind::Ret { val, is_ptr } => {
                        // Check a block that only merges or copies values once per
                        // incoming edge. A root freed on one path may be returned
                        // on another.
                        for (vpred, view_val, view_state) in
                            self.return_views(bi, ii, val.as_ref(), &state)
                        {
                            let view = Checker {
                                state: &view_state,
                                via: vpred,
                                ..chk
                            };
                            self.check_return(
                                &view,
                                view_val.as_deref(),
                                *is_ptr,
                                &inst.span,
                                report,
                            );
                        }
                    }
                    _ => {}
                }

                // Advance ownership state for this instruction.
                transfer.apply(inst, (bi, ii), &mut state);
            }
        }
    }

    /// The rules at a `ret` that returns `val`: the returned pointer must be usable and must not
    /// point into this frame, and no root the function still has to drop may be left behind.
    /// `chk` carries the state the `ret` is judged against, which `return_views` picks.
    fn check_return(
        &self,
        chk: &Checker,
        val: Option<&str>,
        is_ptr: bool,
        span: &Span,
        report: &mut Report,
    ) {
        let mut returned_roots: HashSet<String> = HashSet::new();
        if is_ptr && let Some(v) = val {
            chk.readable(v, span, report);
            if let Some(p) = self.prov.get(v) {
                for r in &p.roots {
                    returned_roots.insert(r.clone());
                    if let Some(ri) = self.roots.get(r)
                        && ri.kind == RootKind::StackAlloca
                    {
                        report.push(
                            Diagnostic {
                                code: "E0005",
                                severity: Severity::Error,
                                function: self.func.name.clone(),
                                message: format!(
                                    "cannot return pointer `{v}` referencing local stack allocation `{r}`"
                                ),
                                primary_label: "returns dangling pointer to stack frame"
                                    .to_string(),
                                span: span.clone(),
                                secondary: vec![SecondaryLabel {
                                    span: ri.span.clone(),
                                    message: format!(
                                        "`{r}` allocated on stack here; popped on return"
                                    ),
                                }],
                                help: Some(
                                    "allocate on the heap with `@libir_alloc` and return the owned pointer instead"
                                        .to_string(),
                                ),
                            },
                            chk.blk_label,
                        );
                    }
                }
            }
        }

        // Check for owned heap allocations leaked on return!
        let held = held_roots(chk.state, &returned_roots);
        for (rname, ri) in &self.roots {
            if !ri.kind.requires_drop() {
                continue;
            }
            if returned_roots.contains(rname) {
                continue;
            }
            let Some(st) = chk.state.get(rname) else {
                continue;
            };
            let mut secondary = vec![SecondaryLabel {
                span: ri.span.clone(),
                message: format!("`{rname}` ({}) acquired here", ri.kind.label()),
            }];

            // A root stored in heap objects this function owns follows those objects: the
            // root leaks only once none of them holds it any more.
            if let OwnState::Contained { parents } = st {
                if held.contains(rname.as_str()) {
                    continue;
                }
                // `held_roots` counts a NULL parent as never having been there,
                // which reaches across loop iterations when the parent's
                // defining block re-executes: the parent's register is NULL
                // this iteration, but the child was stored into the parent's
                // object from an earlier one, which this path handed off or
                // freed (`unix_domain_find`'s kstrdup in the auth-domain
                // loop, where the kmalloc arms' failed-allocation arm is the
                // only view that still carries the child). The join of both
                // iterations cannot say the child lost its holder, so the
                // claim waits for a parent this path really has no holder
                // for.
                if parents
                    .iter()
                    .all(|p| matches!(chk.state.get(p), Some(OwnState::Null)))
                    && parents.iter().any(|p| {
                        self.root_def_block
                            .get(p)
                            .is_some_and(|bi| self.reexec_blocks.contains(bi))
                    })
                {
                    continue;
                }
                secondary.extend(lost_parent_labels(rname, parents, &self.roots, chk.state));
            }

            // A contained root that leaks is live memory that no object holds any more.
            let still = match st {
                OwnState::Live | OwnState::Contained { .. } => OwnState::Live.label(),
                OwnState::MaybeMoved { .. } | OwnState::MaybeFreed { .. } => st.label(),
                _ => continue,
            };
            // The crossed publish: one branch hands the root off, the branches
            // rejoin, and the other hands it off only after the join — the join
            // reads (Escaped, Live) and settles on Live, so the first hand-off is
            // washed out of the merged state and every path's publish arrives
            // here as one Live. When every path from the allocation to this
            // return passes a block where `escape` actually handed the root off,
            // the merge washed the hand-off, not the ownership, and no leak is
            // claimed. The sites are the hand-offs that fired, so a publish the
            // checker refused — the quiet gate, a hand-off through a NULL phi —
            // keeps its row.
            if matches!(st, OwnState::Live) && self.escaped_on_every_path(rname, chk.blk, chk.via) {
                continue;
            }
            // The either-or: one branch hands the root off, the other frees
            // it, and the join reads (Escaped, Freed) and settles on
            // MaybeFreed, so the free won. When every path from the allocation
            // to this return hands it off, frees it, or proves it never
            // allocated (the NULL arm of a null test of one of its own
            // carriers), each path discharged the root its own way and no leak
            // is claimed. A path that does none of those is the leak the row
            // is for.
            if matches!(st, OwnState::MaybeFreed { .. })
                && self.discharged_on_every_path(rname, chk.blk, chk.via)
            {
                continue;
            }
            report.push(
                Diagnostic {
                    code: "E0007",
                    severity: Severity::Error,
                    function: self.func.name.clone(),
                    message: format!("owned allocation `{rname}` leaks at function return"),
                    primary_label: format!("`{rname}` is still {still} when returning here"),
                    span: span.clone(),
                    secondary,
                    help: Some(format!(
                        "free `{rname}` with `@libir_free(ptr {rname})` on every path before returning, or return it to transfer ownership"
                    )),
                },
                chk.blk_label,
            );
        }
    }

    /// The (returned value, state) pairs to check the `ret` at instruction `ii` of block `bi`
    /// against: one per incoming edge when only phis and copies precede the `ret`, else the
    /// merged state as is.
    /// Whether every path from `rname`'s allocation to return block `ret` passes
    /// a block where `escape` handed it off — the crossed-publish wash (see
    /// the E0007 site). The allocation block is the root's defining block, and
    /// the walk counts it as on every path, so an escape in the allocation
    /// block itself covers every path too.
    fn escaped_on_every_path(&self, rname: &str, ret: usize, via: usize) -> bool {
        let sites = self.escape_sites.borrow();
        let Some(blocks) = sites.get(rname) else {
            return false;
        };
        if blocks.is_empty() {
            return false;
        }
        self.covers_every_path(rname, ret, via, blocks, false)
    }

    /// Whether every path from `rname`'s allocation to return block `ret`
    /// discharges the root either-or: a hand-off, a free, or the NULL arm of
    /// one of the sound NULL tests that decide it (see the E0007 site). The
    /// witnessed form NULL-tests the merge phi of the allocation's
    /// same-statement arms (`%.0 = phi [%9, %22], [%30, %29]`), so the
    /// discharge leans on the same `null_tests` guard the leak rules use.
    fn discharged_on_every_path(&self, rname: &str, ret: usize, via: usize) -> bool {
        let mut blocks = self
            .escape_sites
            .borrow()
            .get(rname)
            .cloned()
            .unwrap_or_default();
        if let Some(free) = self.free_sites.borrow().get(rname) {
            blocks.extend(free.iter().copied());
        }
        if blocks.is_empty() {
            return false;
        }
        self.covers_every_path(rname, ret, via, &blocks, true)
    }

    /// The shared walk: whether no path from `rname`'s allocation to return
    /// block `ret` avoids `blocks`. `kill_arms` names, per block, the roots a
    /// branch's condition soundly NULL-tested and the side that means NULL —
    /// that edge is the either-or's third arm, where the allocation never
    /// happened, so the path dies there.
    fn covers_every_path(
        &self,
        rname: &str,
        ret: usize,
        via: usize,
        blocks: &BTreeSet<usize>,
        kill: bool,
    ) -> bool {
        let def = self.func.blocks.iter().position(|b| {
            b.instructions
                .iter()
                .any(|i| i.result.as_deref() == Some(rname))
        });
        let Some(def) = def else {
            return false;
        };
        // A branch on a `phi` whose incoming values are constants (`null`, integer
        // literals) decides which arms reach each edge: the kernel's `goto
        // errout` merges the error codes into one `phi`, and the err==0 edge is
        // the success arm's alone (`em_meta_change`). The walk records the
        // `phi`'s zero-ness as it crosses each edge — every incoming belongs to
        // one predecessor — so a hop onto an edge its arm cannot take describes
        // no concrete execution, the int image of the `null` decisions beside
        // it.
        //
        // `PTR_ERR_OR_ZERO` chains the same fact one link deeper
        // (`ila_add_mapping`): the error code is the `phi` of
        // `trunc(ptrtoint(p))` (the IS_ERR edge's `PTR_ERR`) and
        // `select(p == null, 0, -17)` (the ok edge), so it is zero exactly
        // when `p` is, and `p`'s own `phi` arms can be `null` (zero) or an
        // `inttoptr` of a constant (`ERR_PTR(-ENOMEM)`, never zero). The arm
        // resolution below follows all of it: literals, constant `inttoptr`
        // images, a fact the walk already recorded for the arm's register (a
        // `phi` forwarding another), a select that preserves a tested
        // pointer's zero-ness, and `PTR_ERR` on the IS_ERR edge itself (a
        // pointer at or above `-MAX_ERRNO` unsigned is a small negative, so
        // neither it nor its integer image is ever zero).
        let facts = self.zero_facts();

        // The branch conditions that test one of those `phi`s for zero.
        let zero_tests: HashMap<&str, (&str, bool)> = self
            .func
            .blocks
            .iter()
            .flat_map(|b| &b.instructions)
            .filter_map(|i| match (&i.result, &i.kind) {
                (Some(r), InstKind::ZeroTest { src, inverted }) => {
                    Some((r.as_str(), (src.as_str(), *inverted)))
                }
                _ => None,
            })
            .collect();
        let labels: Vec<&str> = self.func.blocks.iter().map(|b| b.label.as_str()).collect();
        // A `br` whose condition is a NULL test of a pointer decides that
        // pointer's NULL-ness, so hops that disagree about one pointer
        // describe no concrete execution (see `reaches_avoiding_consistent`).
        let null_test: HashMap<&str, (&str, bool)> = self
            .func
            .blocks
            .iter()
            .flat_map(|b| &b.instructions)
            .filter_map(|i| match (&i.result, &i.kind) {
                (Some(r), InstKind::PtrNullCmp { ptr, eq }) => {
                    Some((r.as_str(), (ptr.as_str(), *eq)))
                }
                _ => None,
            })
            .collect();
        let idx: HashMap<&str, usize> = self
            .func
            .blocks
            .iter()
            .enumerate()
            .map(|(i, b)| (b.label.as_str(), i))
            .collect();
        // The hops a walk may take: the folded CFG's edges out of each block,
        // each carrying the NULL test its branch condition is, if any, and
        // the sound NULL tests of the either-or's third arm (`kill_arms`).
        let mut kill_arms: HashMap<usize, (&Vec<String>, bool)> = HashMap::new();
        let mut zero_branch: HashMap<usize, (&str, bool)> = HashMap::new();
        let mut is_err_branch: HashMap<usize, &str> = HashMap::new();
        let mut arms: HashMap<usize, (Option<(&str, bool)>, Vec<(usize, bool)>)> = HashMap::new();
        for e in &self.edges {
            let (Some(&from), Some(&to)) = (idx.get(e.from.as_str()), idx.get(e.to.as_str()))
            else {
                continue;
            };
            let cond = self
                .func
                .blocks
                .get(from)
                .and_then(|b| b.instructions.last())
                .and_then(|i| match &i.kind {
                    InstKind::Br { cond: Some(c), .. } => Some(c.as_str()),
                    _ => None,
                });
            if let Some(c) = cond
                && kill
                && let Some((roots, flag)) = self.null_tests.get(c)
            {
                kill_arms.insert(from, (roots, *flag));
            }
            if let Some(c) = cond
                && let Some((src, inverted)) = zero_tests.get(c)
                && facts.phi_arms.contains_key(src)
            {
                zero_branch.insert(from, (src, *inverted));
            }
            if let Some(c) = cond
                && let Some(&p) = facts.is_err_cond.get(c)
            {
                is_err_branch.insert(from, p);
            }
            let cond = cond.and_then(|c| null_test.get(c).copied());
            let side = matches!(e.label.as_deref(), Some("true"));
            let entry = arms.entry(from).or_insert((cond, Vec::new()));
            entry.1.push((to, side));
        }
        !reaches_avoiding_consistent(
            def,
            via,
            ret,
            blocks,
            &arms,
            &kill_arms,
            &facts,
            &zero_branch,
            &is_err_branch,
            &labels,
            rname,
        )
    }

    /// The `phi`-zero-ness facts the leak walks use: every `phi`'s arms per
    /// predecessor label (so crossing an edge can resolve the arm it takes),
    /// which constant literals those arms are, the `inttoptr` images of
    /// constant integers, the `trunc`/`ptrtoint` chains a `PTR_ERR` lowers
    /// to, the selects that preserve a NULL-tested pointer's zero-ness, and
    /// the branch conditions that are an IS_ERR test of a `ptrtoint`'d
    /// pointer. Built once per `covers_every_path` call.
    fn zero_facts(&self) -> ZeroFacts<'_> {
        let mut facts = ZeroFacts {
            phi_arms: HashMap::new(),
            literal_arms: HashMap::new(),
            phis_in: HashMap::new(),
            const_inttoptr: HashMap::new(),
            trunc_of: HashMap::new(),
            ptrtoint_of: HashMap::new(),
            sel_preserve: HashMap::new(),
            is_err_cond: HashMap::new(),
        };
        // The register each instruction defines, for the condition lookups.
        let mut intcmp: HashMap<&str, (&str, &IntComparison)> = HashMap::new();
        let mut ptrnull: HashMap<&str, (&str, bool)> = HashMap::new();
        for (bi, b) in self.func.blocks.iter().enumerate() {
            for inst in &b.instructions {
                let Some(r) = inst.result.as_deref() else {
                    continue;
                };
                match &inst.kind {
                    InstKind::Phi { incoming: arms, .. } => {
                        let per_label: HashMap<&str, bool> = arms
                            .iter()
                            .filter_map(|(v, label)| {
                                let zero = if v == NULL_OPERAND {
                                    Some(true)
                                } else {
                                    v.parse::<i64>().ok().map(|n| n == 0)
                                };
                                zero.map(|z| (label.as_str(), z))
                            })
                            .collect();
                        if !per_label.is_empty() {
                            facts.literal_arms.insert(r, per_label);
                        }
                        let by_pred: HashMap<&str, &str> =
                            arms.iter().map(|(v, l)| (l.as_str(), v.as_str())).collect();
                        facts.phi_arms.insert(r, by_pred);
                        facts.phis_in.entry(bi).or_default().push(r);
                    }
                    InstKind::IntToPtr { src, .. } => {
                        if let Ok(n) = src.parse::<i64>() {
                            facts.const_inttoptr.insert(r, n == 0);
                        }
                    }
                    InstKind::PtrToInt { src, bits, .. } => {
                        if *bits == Some(64) {
                            facts.ptrtoint_of.insert(r, src.as_str());
                        }
                    }
                    InstKind::Other { opcode, operands } if opcode == "trunc" => {
                        if let [one] = operands.as_slice()
                            && one.starts_with('%')
                        {
                            facts.trunc_of.insert(r, one.as_str());
                        }
                    }
                    InstKind::Select {
                        cond,
                        true_val,
                        false_val,
                        ..
                    } => {
                        // A select with literal arms picks between them by a
                        // pointer's NULL-ness: its value is zero exactly when
                        // the tested pointer is (or exactly when it is not).
                        let lit = |v: &str| v.parse::<i64>().ok().map(|n| n != 0);
                        if let (Some(t), Some(f)) = (lit(true_val), lit(false_val)) {
                            let preserved = |eq_side_zero: bool| {
                                // eq-true side is the pointer being NULL.
                                (t == eq_side_zero && f != eq_side_zero).then(|| eq_side_zero)
                            };
                            if let Some(&(p, eq)) = ptrnull.get(cond.as_str()) {
                                // select(p == null ? t : f) is zero iff p is
                                // null exactly when the true arm is the
                                // zero literal.
                                if let Some(zero_when_null) = preserved(true) {
                                    facts.sel_preserve.insert(r, (p, zero_when_null == eq));
                                } else if let Some(zero_when_nonnull) = preserved(false) {
                                    facts.sel_preserve.insert(r, (p, zero_when_nonnull == !eq));
                                }
                            }
                        }
                    }
                    InstKind::IntCmp { src, comparison } => {
                        intcmp.insert(r, (src.as_str(), comparison));
                    }
                    InstKind::PtrNullCmp { ptr, eq } => {
                        ptrnull.insert(r, (ptr.as_str(), *eq));
                    }
                    _ => {}
                }
            }
        }
        // An IS_ERR test: `ptrtoint(p) >=u -MAX_ERRNO` (either operand order)
        // is true exactly for the small negatives, so on its true edge `p` is
        // never NULL and `PTR_ERR(p)` (the `trunc` of the same `ptrtoint`) is
        // never zero. A threshold at or below -2^32 would let a 4GiB-multiple
        // through the trunc, so only the small-negative window is recorded.
        for (c, (src, cmp)) in intcmp {
            if !matches!(cmp.predicate.as_str(), "uge" | "ugt") {
                continue;
            }
            let Ok(k) = cmp.constant.parse::<i64>() else {
                continue;
            };
            if k <= 0 && k > -(1i64 << 32) {
                if let Some(&p) = facts.ptrtoint_of.get(src) {
                    facts.is_err_cond.insert(c, p);
                }
            }
        }
        facts
    }

    fn return_views(
        &self,
        bi: usize,
        ii: usize,
        val: Option<&String>,
        state: &BTreeMap<String, OwnState>,
    ) -> Vec<(usize, Option<String>, BTreeMap<String, OwnState>)> {
        let merged = || vec![(bi, val.cloned(), state.clone())];
        let blk = &self.func.blocks[bi];
        let transparent = blk.instructions[..ii].iter().all(|i| {
            matches!(i.kind, InstKind::Phi { .. } | InstKind::PtrToInt { .. })
                || i.result
                    .as_deref()
                    .is_some_and(|r| self.copies.contains_key(r))
        });
        if !transparent || self.preds[bi].is_empty() {
            return merged();
        }
        let mut views = Vec::new();
        for &pi in &self.preds[bi] {
            let Some(out) = &self.out_states[pi] else {
                continue;
            };
            let pred = &self.func.blocks[pi];
            let edge = refine_null_edge(
                pred,
                &blk.label,
                &EdgeFacts {
                    null_tests: &self.null_tests,
                    realloc_links: &self.realloc_links,
                    flag_guards: &self.flag_guards,
                },
                out,
            );
            let v = val.map(|v| {
                let source = copied_register(&self.copies, v);
                blk.instructions[..ii]
                    .iter()
                    .find_map(|i| match (&i.result, &i.kind) {
                        (Some(r), InstKind::Phi { incoming, .. }) if r == source => incoming
                            .iter()
                            .find(|(_, l)| *l == pred.label)
                            .map(|(x, _)| x.clone()),
                        _ => None,
                    })
                    .unwrap_or_else(|| v.clone())
            });
            views.push((pi, v, edge));
        }
        if views.is_empty() { merged() } else { views }
    }

    /// Dismantle the analysis and its report into the renderable result.
    fn into_graph(self, mut report: Report) -> (Vec<Diagnostic>, FunctionGraph) {
        report.finish();
        // Build final summary graph.
        let final_map = self
            .out_states
            .iter()
            .flatten()
            .fold(BTreeMap::new(), |acc, m| {
                if acc.is_empty() {
                    m.clone()
                } else {
                    join_state_maps(&acc, m)
                }
            });

        let root_summaries = self
            .roots
            .values()
            .filter(|r| !matches!(r.kind, RootKind::GlobalConst | RootKind::GlobalMut))
            .map(|r| RootSummary {
                name: r.name.clone(),
                kind: r.kind.label().to_string(),
                line: r.span.line,
                final_state: final_map
                    .get(&r.name)
                    .map(|s| s.label().to_string())
                    .unwrap_or_else(|| "live".to_string()),
            })
            .collect();

        let blocks = self
            .func
            .blocks
            .iter()
            .enumerate()
            .map(|(bi, b)| {
                let entry_state = if bi > 0 {
                    self.in_states[bi]
                        .as_ref()
                        .map(|m| {
                            m.iter()
                                .filter(|(k, _)| {
                                    self.roots
                                        .get(*k)
                                        .map(|ri| {
                                            matches!(
                                                ri.kind,
                                                RootKind::HeapAlloc | RootKind::ParamOwned
                                            )
                                        })
                                        .unwrap_or(false)
                                })
                                .map(|(k, v)| format!("{k}={}", v.label()))
                                .collect()
                        })
                        .unwrap_or_default()
                } else {
                    Vec::new()
                };
                block_node(b, entry_state, report.error_blocks.contains(&b.label))
            })
            .collect();

        (
            report.diagnostics,
            FunctionGraph {
                name: self.func.name.clone(),
                blocks,
                edges: self.edges,
                roots: root_summaries,
                events: report.events,
            },
        )
    }
}

/// The effect of one instruction on the ownership state, with the facts that effect is read
/// from. The fixpoint in `Analysis::build` and the rule walk in `Analysis::check` both advance
/// the state through `apply`, so the rules judge the state the analysis converged on.
struct Transfer<'a> {
    prov: &'a HashMap<String, Provenance>,
    roots: &'a BTreeMap<String, RootInfo>,
    derived_from: &'a HashMap<&'a str, &'a str>,
    live_after: &'a [Vec<HashSet<String>>],
    /// Registers other than `phi`s that carry each heap root; see `quiet_after`.
    root_carriers: &'a HashMap<String, HashSet<String>>,
    maybe_replaced: &'a HashMap<String, String>,
    slot_contents: &'a HashMap<&'a str, &'a str>,
    frees_through: &'a HashMap<(usize, usize), Vec<(&'a str, &'a str, bool)>>,
    /// The one pointer each stack-struct field within a handed-off region
    /// holds, per call position; see `build`.
    region_handoff: &'a HashMap<(usize, usize), Vec<&'a str>>,
    realloc_links: &'a HashMap<String, String>,
    callees: &'a HashMap<String, CalleeSummary>,
    /// Module-defined callees that store a pointer parameter (or a field of
    /// it) into memory the callee does not own, keyed by callee name and
    /// parameter index; see `callee_publishes`.
    publishes: &'a HashMap<String, BTreeSet<usize>>,
    opts: &'a CheckOptions,
    /// Where `escape` handed roots off, keyed by root. The fixpoint gets a
    /// throwaway cell (its states are intermediate); `check` sweeps the
    /// converged states into the analysis's own cell before any return is
    /// judged, so the crossed-publish E0007 refinement sees every site.
    escape_sites: &'a std::cell::RefCell<HashMap<String, BTreeSet<usize>>>,
    /// Where a frees rule freed roots, keyed by root. The fixpoint gets a
    /// throwaway cell (its states are intermediate); `check` sweeps the
    /// converged states into the analysis's own cell before any return is
    /// judged, so the either-or E0007 refinement sees every site.
    free_sites: &'a std::cell::RefCell<HashMap<String, BTreeSet<usize>>>,
}

// A failed realloc leaves its argument in the state it had before the call.
// Snapshot that state on each calling path. Alternatives resizing the same
// allocation share a key, so their pre-call states join at the merge.
const BEFORE_REALLOC: &str = "before realloc ";

impl Transfer<'_> {
    /// Advance `state` across the instruction at `pos` (its block, and its index in that
    /// block).
    fn apply(
        &self,
        inst: &Instruction,
        pos: (usize, usize),
        state: &mut BTreeMap<String, OwnState>,
    ) {
        match &inst.kind {
            InstKind::Store {
                val,
                val_is_ptr: true,
                ptr,
                ..
            }
            // The value can also be the integer image of a pointer (`m->data =
            // (unsigned long) tm`): `ptrtoint` keeps the provenance, so the
            // store is judged exactly like a pointer store.
            | InstKind::Store {
                val,
                ptr,
                val_is_ptr: false,
                ..
            } if self.prov.contains_key(val.as_str()) =>
            {
                // Stored into memory that outlives this frame: a parameter's or a
                // global's memory, or a pointer loaded from memory (no known
                // root). A store into a local alloca is not; a store into a heap
                // object this function owns is containment.
                let Some(dp) = self.prov.get(ptr) else {
                    self.escape(val, true, pos, state);
                    return;
                };
                let dest_escapes = dp.roots.iter().any(|r| {
                    !matches!(
                        self.roots.get(r).map(|ri| ri.kind),
                        Some(RootKind::StackAlloca | RootKind::HeapAlloc)
                    )
                });
                if dest_escapes {
                    self.escape(val, true, pos, state);
                    return;
                }

                // Every root of the destination is a heap object this function
                // allocated: the stored pointer now lives in those objects.
                let dest_is_owned_heap =
                    !dp.roots.is_empty() && dp.roots.iter().all(|r| is_heap_root(self.roots, r));
                if dest_is_owned_heap {
                    self.contain(val, &dp.roots, state);
                }
            }
            InstKind::Alloca { .. } => {
                if let Some(res) = &inst.result {
                    state.insert(res.clone(), OwnState::Live);
                }
            }
            InstKind::Call {
                callee,
                is_asm,
                args,
                attrs,
                ..
            } => {
                if let Some(old) = inst.result.as_ref().and_then(|r| self.realloc_links.get(r))
                    && let Some(before) = state.get(old).cloned()
                {
                    state.insert(format!("{BEFORE_REALLOC}{old}"), before);
                }
                let site = CallSite::new(callee, self.callees, *is_asm, attrs, self.opts);
                for (idx, arg) in args.iter().enumerate() {
                    if !arg.is_ptr {
                        // The argument can be the (tagged) integer image of a
                        // pointer — `xchg(&queue->rps_flow_table, tag_ptr)`,
                        // where the kernel lowers `xchg()` to inline assembly
                        // and the tag is `ptrtoint` plus the tag `or`. A callee
                        // that may keep the image keeps the allocation, so the
                        // image hands off like a pointer argument does. Only the
                        // capture branch reads it: a frees or moves rule still
                        // names a pointer, and the image is not one.
                        if self.opts.escape_on_call && site.may_capture(idx, arg) {
                            self.escape(&arg.value, false, pos, state);
                        }
                        // An integer image of a pointer the callee publishes hands
                        // the underlying allocation off the same way the pointer
                        // argument above does (the summary resolves the image back
                        // to the parameter it names).
                        if self
                            .publishes
                            .get(callee.as_str())
                            .is_some_and(|idxs| idxs.contains(&idx))
                        {
                            self.escape(&arg.value, true, pos, state);
                        }
                        continue;
                    }
                    let update = match site.effect(idx, arg) {
                        ArgEffect::Free => OwnState::Freed {
                            at: inst.span.clone(),
                            by: callee.clone(),
                        },
                        ArgEffect::Move => OwnState::Moved {
                            at: inst.span.clone(),
                            by: callee.clone(),
                        },
                        ArgEffect::Read | ArgEffect::Write => {
                            // A module-defined callee that stores a pointer parameter somewhere the
                            // caller can see publishes the argument: `__vlan_add(v, ...)` links `v`
                            // into the tree, and `add_dev_to_thread(t, pkt_dev)` links `pkt_dev`
                            // into the thread's list. The store is witnessed in the callee's IR
                            // (see `callee_publishes`), so this is not the `escape_on_call`
                            // approximation of an unknown callee: the publish hands the argument
                            // and everything it holds off here, and a parameter published on only
                            // some of the callee's paths still publishes — the caller's
                            // over-approximation reads like a manual `frees` rule, and the
                            // either-or refinement covers the paths that do not.
                            if self
                                .publishes
                                .get(callee.as_str())
                                .is_some_and(|idxs| idxs.contains(&idx))
                            {
                                self.escape(&arg.value, true, pos, state);
                                continue;
                            }
                            // A borrow that the callee may keep is a hand-off when the
                            // caller asked for that reading of a capturing call.
                            if self.opts.escape_on_call && site.may_capture(idx, arg) {
                                self.escape(&arg.value, false, pos, state);
                                // The address can be a stack slot this function stored a
                                // pointer in: a callee that may keep the slot's address may
                                // keep, free, or replace what the slot holds, so that
                                // pointer goes with the slot. Only the one pointer a slot
                                // ever holds is named this way; a slot that held several is
                                // not one value, and a slot freed before the hand-off has
                                // nothing left to hand over.
                                if let Some(stored) = self.slot_contents.get(arg.value.as_str()) {
                                    self.escape(stored, true, pos, state);
                                }
                                // The argument can address an ancestor of a
                                // stack-struct field (`&mdb.obj` covers
                                // `mdb.obj.complete_priv`): a callee that
                                // may keep the region may keep, free, or
                                // replace what any slot within it holds, so
                                // those pointers go with it too.
                                if let Some(stored) = self.region_handoff.get(&pos) {
                                    for &s in stored {
                                        self.escape(s, true, pos, state);
                                    }
                                }
                            }
                            continue;
                        }
                    };
                    // `init(obj); free(obj->buf);`: the field still holds what this function
                    // stored, or the callee replaced that and had to release it. The stored
                    // pointer does not leak either way, and may or may not be freed here.
                    if let Some(stored) = self.maybe_replaced.get(&arg.value) {
                        self.escape(stored, false, pos, state);
                    }
                    // A frees-rule argument can name the memory that holds the allocation
                    // instead of the allocation itself: `destroy(&w)` frees what the slot
                    // holds at the call. The contents are named by the same reading a load of
                    // that memory gets, and contents a callee may have replaced are released
                    // rather than freed: the callee had to free the old value to store a new
                    // one.
                    if let Some(through) = self.frees_through.get(&pos) {
                        for &(arg_reg, contents, replaced) in through {
                            if arg_reg != arg.value.as_str() {
                                continue;
                            }
                            if replaced {
                                self.escape(contents, false, pos, state);
                            } else if let Some(p) = self.prov.get(contents) {
                                for root in &p.roots {
                                    consume(root, &update, state);
                                }
                            }
                        }
                    }
                    let Some(p) = self.prov.get(&arg.value) else {
                        continue;
                    };
                    for root in &p.roots {
                        // The either-or refinement reads where a free actually
                        // fired (block granularity), so record it beside the
                        // states it set.
                        if matches!(update, OwnState::Freed { .. }) {
                            self.free_sites
                                .borrow_mut()
                                .entry(root.clone())
                                .or_default()
                                .insert(pos.0);
                        }
                        consume(root, &update, state);
                    }
                }
                if let Some(res) = &inst.result
                    && state.contains_key(res)
                {
                    state.insert(res.clone(), OwnState::Live);
                }
            }
            _ => {}
        }
    }

    /// Mark every root of `val` that this function still has to drop as handed off; with
    /// `contents`, also what is stored in those roots. A store hands the whole object over; a
    /// capturing call usually only borrows it (an init helper), so if the caller later frees the
    /// object, its contents still leak.
    /// Whether nothing but `phi`s still names the root `r` after `pos`: a use of the
    /// root's own register, or of a copy of it, past a hand-off through a `phi` is a
    /// use of freed memory on the path that freed it, so the hand-off must not speak
    /// for the root while one is still to come.
    fn quiet_after(&self, r: &str, pos: (usize, usize)) -> bool {
        self.root_carriers
            .get(r)
            .map(|carriers| {
                carriers
                    .iter()
                    .all(|v| !self.live_after[pos.0][pos.1].contains(v.as_str()))
            })
            .unwrap_or(true)
    }

    fn escape(
        &self,
        val: &str,
        contents: bool,
        pos: (usize, usize),
        state: &mut BTreeMap<String, OwnState>,
    ) {
        let Some(p) = self.prov.get(val) else { return };

        // The roots of `val` itself, held directly or inside an owned object.
        let mut work: Vec<String> = Vec::new();
        for r in &p.roots {
            // A hand-off is judged through the handed pointer's own reading: when a
            // freed path left a `phi` NULL, the paths that put `r` in that `phi` still
            // own it (`kfree(map); map = NULL;` then `queue->rps_map = map`), so the
            // `phi`'s entry decides, not the root's own state, which joins the freed
            // path in. The root's register must go quiet after the hand-off for that.
            let owned = match state_through(val, r, &self.derived_from, state) {
                Some(OwnState::Live | OwnState::Contained { .. }) if self.quiet_after(r, pos) => {
                    true
                }
                _ => matches!(
                    state.get(r),
                    Some(OwnState::Live | OwnState::Contained { .. })
                ),
            };
            if requires_drop(self.roots, r) && owned {
                state.insert(r.clone(), OwnState::Escaped);
                work.push(r.clone());
                // The crossed-publish refinement reads where a hand-off actually
                // fired (block granularity): an E0007 whose every path from the
                // allocation passes one of these blocks is a merge artifact.
                self.escape_sites
                    .borrow_mut()
                    .entry(r.clone())
                    .or_default()
                    .insert(pos.0);
            } else if contents
                && requires_drop(self.roots, r)
                && matches!(state.get(r), Some(OwnState::Escaped))
            {
                // A hand-off with contents speaks for what the object holds
                // now even when the root itself was handed off before: a
                // borrow (`tcf_exts_init(&n->exts, ...)`) escapes the object
                // without its contents, and the later publish (`*ins = n`)
                // hands both over — the container's field keeps its pointer,
                // and the store takes the whole object. A root freed or
                // moved before the store took nothing with it, so only the
                // still-handed-off root cascades.
                work.push(r.clone());
            }
        }
        if !contents {
            return;
        }

        // Whatever this path stored in a handed-off object goes with that object, and so does
        // what those contents hold in turn.
        while let Some(parent) = work.pop() {
            let held: Vec<String> = state
                .iter()
                .filter(|(_, st)| {
                    matches!(st, OwnState::Contained { parents } if parents.contains(&parent))
                })
                .map(|(child, _)| child.clone())
                .collect();
            for child in held {
                state.insert(child.clone(), OwnState::Escaped);
                work.push(child.clone());
                // The publish block is these contents' hand-off block too
                // (`covers_every_path` reads it): the child went where the
                // parent went, on this path and every path through the
                // store.
                self.escape_sites
                    .borrow_mut()
                    .entry(child)
                    .or_default()
                    .insert(pos.0);
            }
        }
    }

    /// Record that the roots of `val` that this function has to drop are now held by the owned
    /// heap objects `parents` (`obj->buf = p`). Only a root the function still owns changes
    /// state, and a root is never its own parent.
    fn contain(
        &self,
        val: &str,
        parents: &BTreeSet<String>,
        state: &mut BTreeMap<String, OwnState>,
    ) {
        let Some(p) = self.prov.get(val) else { return };
        for r in p.roots.iter().filter(|r| requires_drop(self.roots, r)) {
            let mut holders: BTreeSet<String> =
                parents.iter().filter(|par| *par != r).cloned().collect();
            if holders.is_empty() {
                continue;
            }
            match state.get(r) {
                Some(OwnState::Live) => {}
                Some(OwnState::Contained { parents: earlier }) => {
                    holders.extend(earlier.iter().cloned());
                }
                _ => continue,
            }
            state.insert(r.clone(), OwnState::Contained { parents: holders });
        }
    }
}

/// What checking one function produces: the diagnostics, plus the ownership events the CFG
/// graph annotates blocks with. One sink, so the rule methods record their findings without
/// threading several collections through every call.
#[derive(Default)]
struct Report {
    diagnostics: Vec<Diagnostic>,
    events: Vec<OwnershipEvent>,
    error_blocks: HashSet<String>,
    /// `(line, code, label)`: one diagnostic per code and label at a source line. Several roots
    /// behind one pointer (e.g. a `phi` merging two allocations) are one error, while two
    /// allocations leaking at the same `ret` carry distinct labels and are both reported. The
    /// message is deliberately not part of the key — it names the register/root and would split
    /// one error per root.
    seen: HashSet<(usize, &'static str, String)>,
    /// Errors are recorded in the same walk as the ownership events but appended after them, so
    /// a block's label lists a cause before its consequence.
    pending_error_events: Vec<OwnershipEvent>,
}

impl Report {
    fn push(&mut self, diag: Diagnostic, blk_label: &str) {
        if !self
            .seen
            .insert((diag.span.line, diag.code, diag.primary_label.clone()))
        {
            return;
        }
        if diag.severity == Severity::Error {
            self.error_blocks.insert(blk_label.to_string());
            self.pending_error_events.push(OwnershipEvent {
                block: blk_label.to_string(),
                line: diag.span.line,
                kind: "error".to_string(),
                root: String::new(),
                reg: diag.code.to_string(),
                detail: format!("{}: {}", diag.code, diag.primary_label),
            });
        }
        self.diagnostics.push(diag);
    }

    fn finish(&mut self) {
        self.events.append(&mut self.pending_error_events);
        self.events.sort_by_key(|e| e.line);
    }
}

/// The ownership rules at one instruction: the function being checked, the provenance of its
/// pointers, the loans live at this point, and the ownership state just before it. Each rule is
/// a method so a check takes the pointer and span it judges plus where to report, instead of
/// threading six long-lived references through every call.
struct Checker<'a> {
    func: &'a Function,
    prov: &'a HashMap<String, Provenance>,
    roots: &'a BTreeMap<String, RootInfo>,
    use_spans: &'a HashMap<String, Span>,
    state: &'a BTreeMap<String, OwnState>,
    derived_from: &'a HashMap<&'a str, &'a str>,
    active_loans: &'a [Loan],
    blk_label: &'a str,
    /// Index of the block `blk_label` names.
    blk: usize,
    /// The block whose edge into `blk` this view came through (`blk` itself
    /// when the view is the merged state): the crossed-publish refinement
    /// walks paths to this edge, not just to the return block.
    via: usize,
}

impl Checker<'_> {
    fn readable(&self, ptr: &str, span: &Span, report: &mut Report) {
        let Some(p) = self.prov.get(ptr) else { return };
        for root in &p.roots {
            let Some(st) = state_through(ptr, root, self.derived_from, self.state) else {
                continue;
            };
            match st {
                OwnState::Live
                | OwnState::Null
                | OwnState::Escaped
                | OwnState::Contained { .. } => {}
                OwnState::Moved { at, by } => {
                    report.push(
                        Diagnostic {
                            code: "E0001",
                            severity: Severity::Error,
                            function: self.func.name.clone(),
                            message: format!("use of moved pointer `{ptr}` (root `{root}`)"),
                            primary_label: "value used here after move".to_string(),
                            span: span.clone(),
                            secondary: vec![SecondaryLabel {
                                span: at.clone(),
                                message: format!("ownership of `{root}` moved into `{by}` here"),
                            }],
                            help: Some(format!(
                                "borrow `{root}` with `readonly` instead of moving it, or finish reads before calling `{by}`"
                            )),
                        },
                        self.blk_label,
                    );
                }
                OwnState::Freed { at, by } => {
                    report.push(
                        Diagnostic {
                            code: "E0002",
                            severity: Severity::Error,
                            function: self.func.name.clone(),
                            message: format!("use after free of `{ptr}` (root `{root}`)"),
                            primary_label: "memory accessed here after free".to_string(),
                            span: span.clone(),
                            secondary: vec![SecondaryLabel {
                                span: at.clone(),
                                message: format!("`{root}` freed by `{by}` here"),
                            }],
                            help: Some(format!("move `{by}` after the last use of `{ptr}`")),
                        },
                        self.blk_label,
                    );
                }
                OwnState::MaybeMoved { at, by } => {
                    report.push(
                        Diagnostic {
                            code: "E0008",
                            severity: Severity::Error,
                            function: self.func.name.clone(),
                            message: format!(
                                "use of possibly-moved pointer `{ptr}` across control-flow merge"
                            ),
                            primary_label: "pointer may have been moved on an incoming branch"
                                .to_string(),
                            span: span.clone(),
                            secondary: vec![SecondaryLabel {
                                span: at.clone(),
                                message: format!("`{root}` moved into `{by}` on one branch here"),
                            }],
                            help: Some(
                                "ensure ownership is consistent across all predecessors, or borrow instead of moving"
                                    .to_string(),
                            ),
                        },
                        self.blk_label,
                    );
                }
                OwnState::MaybeFreed { at, by } => {
                    report.push(
                        Diagnostic {
                            code: "E0008",
                            severity: Severity::Error,
                            function: self.func.name.clone(),
                            message: format!(
                                "use of possibly-freed pointer `{ptr}` across control-flow merge"
                            ),
                            primary_label: "pointer may have been freed on an incoming branch"
                                .to_string(),
                            span: span.clone(),
                            secondary: vec![SecondaryLabel {
                                span: at.clone(),
                                message: format!("`{root}` freed by `{by}` on one branch here"),
                            }],
                            help: Some(
                                "defer freeing until after the merge block, or avoid using the pointer after the branch"
                                    .to_string(),
                            ),
                        },
                        self.blk_label,
                    );
                }
            }
        }
    }

    fn writable(&self, ptr: &str, span: &Span, report: &mut Report) {
        self.readable(ptr, span, report);
        let Some(p) = self.prov.get(ptr) else { return };

        // Check immutability (`readonly` / constant global).
        if p.readonly {
            let origin = p
                .roots
                .iter()
                .find_map(|r| self.roots.get(r))
                .map(|ri| SecondaryLabel {
                    span: ri.span.clone(),
                    message: format!("`{}` is a {}", ri.name, ri.kind.label()),
                })
                .into_iter()
                .collect();
            report.push(
                Diagnostic {
                    code: "E0004",
                    severity: Severity::Error,
                    function: self.func.name.clone(),
                    message: format!("cannot mutate through immutable borrow `{ptr}`"),
                    primary_label: "mutation through `readonly` pointer".to_string(),
                    span: span.clone(),
                    secondary: origin,
                    help: Some(
                        "remove `readonly` (or pass a `noalias` mutable pointer) if mutation is intended"
                            .to_string(),
                    ),
                },
                self.blk_label,
            );
            return;
        }

        // Check active loans on any root of `ptr` (except `ptr` itself).
        for root in &p.roots {
            for loan in self.active_loans {
                if loan.root == *root && loan.borrower != ptr {
                    if let (Some(a), Some(b)) = (&p.field_path, &loan.field_path)
                        && a != b
                    {
                        continue;
                    }
                    let later = self
                        .use_spans
                        .get(&loan.borrower)
                        .cloned()
                        .unwrap_or_else(|| loan.created_at.clone());
                    report.push(
                        Diagnostic {
                            code: "E0006",
                            severity: Severity::Error,
                            function: self.func.name.clone(),
                            message: format!(
                                "cannot mutate `{ptr}` while `{}` is borrowed by `{}`",
                                loan.root, loan.borrower
                            ),
                            primary_label: "mutation occurs while borrow is still active"
                                .to_string(),
                            span: span.clone(),
                            secondary: vec![
                                SecondaryLabel {
                                    span: loan.created_at.clone(),
                                    message: format!("borrow `{}` created here", loan.borrower),
                                },
                                SecondaryLabel {
                                    span: later,
                                    message: format!("borrow `{}` later used here", loan.borrower),
                                },
                            ],
                            help: Some(
                                "finish reading/using the active borrow before mutating the owner"
                                    .to_string(),
                            ),
                        },
                        self.blk_label,
                    );
                }
            }
        }
    }

    fn freeable(&self, ptr: &str, callee: &str, span: &Span, report: &mut Report) {
        let Some(p) = self.prov.get(ptr) else { return };
        for root in &p.roots {
            if let Some(st) = state_through(ptr, root, self.derived_from, self.state) {
                match st {
                    OwnState::Freed { at, by } => {
                        report.push(
                            Diagnostic {
                                code: "E0002",
                                severity: Severity::Error,
                                function: self.func.name.clone(),
                                message: format!("double free of `{ptr}` (root `{root}`)"),
                                primary_label: format!("second free via `{callee}` here"),
                                span: span.clone(),
                                secondary: vec![SecondaryLabel {
                                    span: at.clone(),
                                    message: format!("`{root}` already freed by `{by}` here"),
                                }],
                                help: Some("remove the duplicate deallocation".to_string()),
                            },
                            self.blk_label,
                        );
                        return;
                    }
                    OwnState::MaybeFreed { at, by } => {
                        report.push(
                            Diagnostic {
                                code: "E0002",
                                severity: Severity::Error,
                                function: self.func.name.clone(),
                                message: format!(
                                    "possible double free of `{ptr}` (root `{root}`) across CFG merge"
                                ),
                                primary_label: format!("`{callee}` called on possibly-freed pointer"),
                                span: span.clone(),
                                secondary: vec![SecondaryLabel {
                                    span: at.clone(),
                                    message: format!("`{root}` freed by `{by}` on an incoming branch"),
                                }],
                                help: Some(
                                    "ensure each allocation is freed on exactly one path".to_string(),
                                ),
                            },
                            self.blk_label,
                        );
                        return;
                    }
                    OwnState::Moved { at, by } => {
                        report.push(
                            Diagnostic {
                                code: "E0001",
                                severity: Severity::Error,
                                function: self.func.name.clone(),
                                message: format!("cannot free `{ptr}` after ownership was moved"),
                                primary_label: "freed here after move".to_string(),
                                span: span.clone(),
                                secondary: vec![SecondaryLabel {
                                    span: at.clone(),
                                    message: format!(
                                        "ownership of `{root}` moved into `{by}` here"
                                    ),
                                }],
                                help: Some(format!(
                                    "`{by}` now owns `{root}` and is responsible for freeing it"
                                )),
                            },
                            self.blk_label,
                        );
                        return;
                    }
                    OwnState::MaybeMoved { at, by } => {
                        report.push(
                            Diagnostic {
                                code: "E0008",
                                severity: Severity::Error,
                                function: self.func.name.clone(),
                                message: format!(
                                    "cannot free possibly-moved pointer `{ptr}` (root `{root}`)"
                                ),
                                primary_label: "pointer may already have been moved".to_string(),
                                span: span.clone(),
                                secondary: vec![SecondaryLabel {
                                    span: at.clone(),
                                    message: format!(
                                        "`{root}` moved into `{by}` on an incoming branch"
                                    ),
                                }],
                                help: None,
                            },
                            self.blk_label,
                        );
                        return;
                    }
                    OwnState::Live
                    | OwnState::Null
                    | OwnState::Escaped
                    | OwnState::Contained { .. } => {}
                }
            }
            self.loans_before_consume(root, ptr, callee, span, report);
        }
    }

    fn movable(&self, ptr: &str, callee: &str, span: &Span, report: &mut Report) {
        self.readable(ptr, span, report);
        let Some(p) = self.prov.get(ptr) else { return };
        for root in &p.roots {
            self.loans_before_consume(root, ptr, callee, span, report);
        }
    }

    fn loans_before_consume(
        &self,
        root: &str,
        ptr: &str,
        callee: &str,
        span: &Span,
        report: &mut Report,
    ) {
        for loan in self.active_loans {
            if loan.root == root && loan.borrower != ptr {
                let later = self
                    .use_spans
                    .get(&loan.borrower)
                    .cloned()
                    .unwrap_or_else(|| loan.created_at.clone());
                report.push(
                    Diagnostic {
                        code: "E0006",
                        severity: Severity::Error,
                        function: self.func.name.clone(),
                        message: format!(
                            "cannot consume `{ptr}` via `{callee}` while `{root}` is borrowed by `{}`",
                            loan.borrower
                        ),
                        primary_label: "value moved or freed while borrow is still active".to_string(),
                        span: span.clone(),
                        secondary: vec![
                            SecondaryLabel {
                                span: loan.created_at.clone(),
                                message: format!("borrow `{}` created here", loan.borrower),
                            },
                            SecondaryLabel {
                                span: later,
                                message: format!("borrow `{}` later used here", loan.borrower),
                            },
                        ],
                        help: Some(
                            "end all derived borrows before moving or freeing the owning pointer"
                                .to_string(),
                        ),
                    },
                    self.blk_label,
                );
            }
        }
    }
}

fn find_conflicting_loan<'a>(
    active: &'a [Loan],
    new_loan: &Loan,
    derived_from: &HashMap<&str, &str>,
) -> Option<&'a Loan> {
    active.iter().find(|existing| {
        if existing.root != new_loan.root || existing.borrower == new_loan.borrower {
            return false;
        }
        // `%f = gep %e, 0, 2` reborrows through `%e`; it does not conflict
        // with the borrow it is derived from.
        if is_derived_from(derived_from, &new_loan.borrower, &existing.borrower) {
            return false;
        }
        // Disjoint constant struct/array field borrows do not alias.
        if let (Some(a), Some(b)) = (&existing.field_path, &new_loan.field_path)
            && a != b
        {
            return false;
        }
        existing.is_mut || new_loan.is_mut
    })
}

/// Every store of a pointer value in the function, as `(stored register, destination)`.
/// The "a pointer store is a `store` whose value is a pointer" knowledge lives here.
fn pointer_stores(func: &Function) -> impl Iterator<Item = (&str, &str)> {
    func.blocks
        .iter()
        .flat_map(|b| b.instructions.iter())
        .filter_map(|inst| match &inst.kind {
            InstKind::Store {
                val,
                val_is_ptr: true,
                ptr,
                ..
            } => Some((val.as_str(), ptr.as_str())),
            _ => None,
        })
}

/// Callee name prefixes of the LLVM intrinsics that take a stack slot's address without reading
/// or writing the pointer stored in the slot: lifetime markers and debug-info declarations.
const SLOT_NEUTRAL_INTRINSIC_PREFIXES: [&str; 2] = ["@llvm.lifetime.", "@llvm.dbg."];

/// Every register whose value travels somewhere other than straight into a memory access: a
/// call argument, the value operand of a `store`, the base of a `getelementptr`, a `phi`, a
/// `ret`, and so on. A stack slot in this set can be written through a pointer the checker does
/// not see, so the stores to the slot inside this function are not all of the slot's stores.
fn registers_passed_on(func: &Function) -> HashSet<&str> {
    let mut passed_on = HashSet::new();
    for inst in func.blocks.iter().flat_map(|b| b.instructions.iter()) {
        match &inst.kind {
            // A load reads through the address and hands the address to nobody.
            InstKind::Load { .. } => {}
            // A store writes through the destination; only the stored value travels.
            InstKind::Store { val, .. } => {
                passed_on.insert(val.as_str());
            }
            InstKind::Call { callee, .. }
                if SLOT_NEUTRAL_INTRINSIC_PREFIXES
                    .iter()
                    .any(|prefix| callee.starts_with(prefix)) => {}
            _ => passed_on.extend(inst.used_values()),
        }
    }
    passed_on
}

fn inst_uses(inst: &Instruction, reg: &str) -> bool {
    inst.used_values().contains(&reg)
}

/// Whether `r` names a heap allocation made by this function.
fn is_heap_root(roots: &BTreeMap<String, RootInfo>, r: &str) -> bool {
    roots.get(r).map(|ri| ri.kind) == Some(RootKind::HeapAlloc)
}

/// The `!dbg` location of the instruction that defines `reg`, when it has one. Two calls
/// that share it are the compiler's expansion of one source statement (the kernel's
/// alloc-profiling `if`); `null_tested_roots` groups same-location arms with it.
fn defining_dbg_loc(func: &Function, reg: &str) -> Option<u32> {
    func.blocks
        .iter()
        .flat_map(|b| &b.instructions)
        .find(|i| i.result.as_deref() == Some(reg))
        .and_then(|i| i.dbg_loc)
}

/// The statement a `!dbg` location belongs to: the outermost inline frame's
/// own `(line, column, scope)`. `None` when the chain does not resolve (no
/// metadata table, or a missing entry), in which case the raw id decides.
fn resolve_stmt(di_locs: &HashMap<u32, DiLoc>, id: u32) -> Option<(u32, Option<u32>, u32)> {
    let mut cur = id;
    for _ in 0..8 {
        match di_locs.get(&cur) {
            Some(DiLoc {
                inlined_at: Some(next),
                ..
            }) => cur = *next,
            Some(DiLoc {
                line,
                column,
                scope,
                inlined_at: None,
            }) => return Some((*line, *column, *scope)),
            _ => return None,
        }
    }
    None
}

/// Whether two heap roots were allocated by one source statement: their
/// `!dbg` locations resolve to the same statement, or — without a metadata
/// table — are the same location id (one id per distinct location, so this is
/// the pre-resolution rule). See the `same_stmt` guard in `null_tested_roots`.
fn same_statement(func: &Function, di_locs: &HashMap<u32, DiLoc>, a: &str, b: &str) -> bool {
    let (Some(da), Some(db)) = (defining_dbg_loc(func, a), defining_dbg_loc(func, b)) else {
        return false;
    };
    match (resolve_stmt(di_locs, da), resolve_stmt(di_locs, db)) {
        (Some(ka), Some(kb)) => ka == kb,
        _ => da == db,
    }
}

/// The roots that an owned heap object still holds at a `ret` that returns `returned_roots`.
/// A root is held while one of the objects the root is stored in is returned, or is not
/// released and, when stored in objects itself, is held in turn. Objects that only hold each
/// other are not held.
fn held_roots<'s>(
    state: &'s BTreeMap<String, OwnState>,
    returned_roots: &HashSet<String>,
) -> HashSet<&'s str> {
    let mut held: HashSet<&str> = HashSet::new();

    // Being held passes from an object to what is stored in that object, so the set grows
    // until a pass over the roots adds none. Starting from the empty set leaves out a cycle
    // of objects that no outside object holds.
    loop {
        let mut grew = false;
        for (rname, st) in state {
            let OwnState::Contained { parents } = st else {
                continue;
            };
            if held.contains(rname.as_str()) {
                continue;
            }
            let has_holder = parents.iter().any(|par| {
                if returned_roots.contains(par) {
                    return true;
                }
                match state.get(par) {
                    // A released parent holds nothing, and a parent that is NULL on this
                    // path was never there to hold anything.
                    Some(OwnState::Freed { .. } | OwnState::MaybeFreed { .. } | OwnState::Null) => {
                        false
                    }
                    // A parent that is stored in objects itself holds its contents while
                    // one of those objects holds the parent.
                    Some(OwnState::Contained { .. }) => held.contains(par.as_str()),
                    _ => true,
                }
            });
            if has_holder {
                held.insert(rname.as_str());
                grew = true;
            }
        }
        if !grew {
            break;
        }
    }
    held
}

/// Why `rname`, stored in the owned heap objects `parents` and held by none of them, leaks at
/// a `ret`: one label per parent, pointing at the call that released the parent, or at the
/// allocation of a parent that leaks as well.
fn lost_parent_labels(
    rname: &str,
    parents: &BTreeSet<String>,
    roots: &BTreeMap<String, RootInfo>,
    state: &BTreeMap<String, OwnState>,
) -> Vec<SecondaryLabel> {
    let mut labels = Vec::new();
    for par in parents {
        match state.get(par) {
            Some(OwnState::Freed { at, by }) => labels.push(SecondaryLabel {
                span: at.clone(),
                message: format!("`{par}`, which holds `{rname}`, freed by `{by}` here"),
            }),
            Some(OwnState::MaybeFreed { at, by }) => labels.push(SecondaryLabel {
                span: at.clone(),
                message: format!(
                    "`{par}`, which holds `{rname}`, freed by `{by}` on one branch here"
                ),
            }),
            Some(OwnState::Contained { .. }) => {
                let Some(parent_info) = roots.get(par) else {
                    continue;
                };
                labels.push(SecondaryLabel {
                    span: parent_info.span.clone(),
                    message: format!("`{par}`, which holds `{rname}`, leaks as well"),
                });
            }
            // The one state left for a parent that does not hold `rname` is NULL: such a
            // parent was never there on this path, and gets no label.
            _ => {}
        }
    }
    labels
}

/// Whether `r` names a root this function has to free, move or hand off before it returns:
/// a heap allocation the function made, or a parameter the function received ownership of.
fn requires_drop(roots: &BTreeMap<String, RootInfo>, r: &str) -> bool {
    roots
        .get(r)
        .map(|ri| ri.kind.requires_drop())
        .unwrap_or(false)
}

/// True when a store destination can outlive this frame: a known non-stack root, or memory we
/// cannot attribute (e.g. a `load` result). Unknown memory is assumed to escape, because a
/// pointer stored there may be read after this frame is gone.
fn store_dest_escapes(
    prov: &HashMap<String, Provenance>,
    roots: &BTreeMap<String, RootInfo>,
    dest: &str,
) -> bool {
    prov.get(dest)
        .map(|dp| {
            dp.roots.iter().any(|r| {
                roots
                    .get(r)
                    .map(|ri| ri.kind != RootKind::StackAlloca)
                    .unwrap_or(true)
            })
        })
        .unwrap_or(true)
}

fn is_derived_from(derived_from: &HashMap<&str, &str>, reg: &str, ancestor: &str) -> bool {
    let mut cur = reg;
    for _ in 0..64 {
        match derived_from.get(cur) {
            Some(&base) if base == ancestor => return true,
            Some(&base) => cur = base,
            None => return false,
        }
    }
    false
}

fn constant_index_path(indices: &[String]) -> Option<String> {
    if indices.is_empty() {
        return None;
    }
    if indices
        .iter()
        .all(|i| i.chars().all(|c| c.is_ascii_digit() || c == '-'))
    {
        Some(indices.join(","))
    } else {
        None
    }
}

/// Follow chains of exact copies to their original SSA register.
fn copied_register<'a>(copies: &HashMap<&'a str, &'a str>, reg: &'a str) -> &'a str {
    let mut cur = reg;

    // Bound the walk even for cycles through stack slots.
    for _ in 0..copies.len() {
        let Some(&source) = copies.get(cur) else {
            break;
        };
        cur = source;
    }
    cur
}

/// One `getelementptr` of an address: the type its indices step through, and the indices.
type GepStep<'a> = (&'a str, &'a [String]);

/// A place in memory: a root, and the constant `getelementptr` steps from the root to the place
/// (`None` when some index is not a constant).
struct Address<'a> {
    root: &'a str,
    path: Option<Vec<GepStep<'a>>>,
}

impl Address<'_> {
    /// Whether an access to `self` can touch the field at `path` of the same root. Compare
    /// the paths from the root: the first step where both name a member of the same struct
    /// but a different one puts the two places in different members, apart. A step that
    /// cannot be read as a member index (an element of an array of unknown width, or a
    /// third index into a member) hides the offset, so nothing is known then, and a path
    /// that ends where the other continues steps inside that member's place.
    fn may_overlap(&self, path: &[GepStep]) -> bool {
        let Some(own) = &self.path else {
            return true;
        };
        for ((own_ty, own_idx), (ty, idx)) in own.iter().zip(path.iter()) {
            if own_ty != ty || own_idx.len() != idx.len() {
                return true;
            }
            let steps_by_member = match idx.len() {
                1 => *ty == "ptr",
                2 => ty.starts_with('%') || ty.starts_with('{'),
                _ => false,
            };
            if !steps_by_member {
                return true;
            }
            if own_idx != idx {
                return false;
            }
        }
        true
    }
}

/// What a field of an owned heap object holds.
#[derive(Clone, Copy, PartialEq, Eq)]
struct FieldValue<'a> {
    /// The register last stored in the field by this function.
    stored: &'a str,
    /// A callee may have stored something else since.
    clobbered: bool,
}

/// What each field of an owned heap object holds, by the object and the path to the field.
type FieldValues<'a> = BTreeMap<(&'a str, Vec<GepStep<'a>>), FieldValue<'a>>;

/// The loads of fields of owned heap objects, each with the register last stored in the field.
#[derive(Default)]
struct FieldLoads<'a> {
    /// The load yields exactly that register.
    exact: HashMap<&'a str, &'a str>,
    /// A callee may have stored something else in the field since.
    clobbered: HashMap<&'a str, &'a str>,
}

/// Widest integer type, in bits, that takes no more room than a pointer.
const POINTER_BITS: u32 = 64;

/// IR types, other than the integer types, that take no more room than a pointer.
const POINTER_SIZED_TYPES: [&str; 5] = ["ptr", "half", "bfloat", "float", "double"];

/// Last character of a pointer type in IR older than opaque pointers (`i8*`).
const TYPED_POINTER_SUFFIX: char = '*';

/// Whether a value of the IR type `ty` takes no more room than a pointer, so that a store of
/// such a value to a struct member or to an element of a pointer array stays inside that member
/// or element.
fn fits_in_pointer(ty: &str) -> bool {
    if POINTER_SIZED_TYPES.contains(&ty) || ty.ends_with(TYPED_POINTER_SUFFIX) {
        return true;
    }
    ty.strip_prefix('i')
        .and_then(|bits| bits.parse::<u32>().ok())
        .is_some_and(|bits| bits <= POINTER_BITS)
}

/// Opcodes without an `InstKind` of their own that write memory.
const ATOMIC_WRITE_OPCODES: [&str; 2] = ["atomicrmw", "cmpxchg"];

/// Follows pointers stored in fields of owned heap objects (`obj->buf = p; ... obj->buf`).
struct HeapFields<'a, 'c> {
    func: &'a Function,
    roots: &'c BTreeMap<String, RootInfo>,
    callees: &'a HashMap<String, CalleeSummary>,
    opts: &'c CheckOptions,
    /// Exact copies from loads and integer round trips.
    copies: &'c HashMap<&'a str, &'a str>,
    /// The instruction that defines each register.
    defs: HashMap<&'a str, &'a InstKind>,
    /// Pointer `phi`s that merge the inline arms of one allocation statement
    /// (the kernel's `kzalloc`: its constant and fallback arms are one C
    /// statement, one debug line, and exactly one arm runs). Such a `phi`
    /// names that statement's object the way a root register does, so field
    /// stores and loads through it share one identity.
    heap_phis: HashSet<&'a str>,
    /// The block each register is defined in.
    def_block: HashMap<&'a str, usize>,
    /// Roots that can be reached through a pointer `address` does not resolve.
    captured: HashSet<&'a str>,
}

impl<'a, 'c> HeapFields<'a, 'c> {
    fn new(
        func: &'a Function,
        roots: &'c BTreeMap<String, RootInfo>,
        callees: &'a HashMap<String, CalleeSummary>,
        opts: &'c CheckOptions,
        copies: &'c HashMap<&'a str, &'a str>,
        followed_slots: &HashMap<&'a str, &'a str>,
    ) -> Self {
        let defs = func
            .blocks
            .iter()
            .flat_map(|b| &b.instructions)
            .filter_map(|i| Some((i.result.as_deref()?, &i.kind)))
            .collect();
        let mut fields = Self {
            func,
            roots,
            callees,
            opts,
            copies,
            defs,
            heap_phis: HashSet::new(),
            def_block: func
                .blocks
                .iter()
                .enumerate()
                .flat_map(|(bi, b)| {
                    b.instructions
                        .iter()
                        .filter_map(move |i| i.result.as_deref().map(|r| (r, bi)))
                })
                .collect(),
            captured: HashSet::new(),
        };
        fields.heap_phis = fields.one_statement_phis();

        // Whether an object is captured does not depend on the program point: one that is
        // captured anywhere counts as captured everywhere.
        for inst in func.blocks.iter().flat_map(|b| &b.instructions) {
            let captured: Vec<&'a str> = match &inst.kind {
                InstKind::Load { .. }
                | InstKind::GetElementPtr { .. }
                | InstKind::BitCast {
                    dst_is_ptr: true, ..
                }
                | InstKind::PtrNullCmp { .. } => continue,
                InstKind::Other { opcode, .. } if opcode == "icmp" => continue,
                InstKind::Store { ptr, .. } if followed_slots.contains_key(ptr.as_str()) => {
                    continue;
                }
                InstKind::Store { val, .. } => vec![val.as_str()],
                InstKind::Call {
                    callee,
                    is_asm,
                    args,
                    attrs,
                    ..
                } => {
                    let site = CallSite::new(callee, callees, *is_asm, attrs, opts);
                    args.iter()
                        .enumerate()
                        .filter(|(idx, arg)| {
                            let is_freed = site.effect(*idx, arg) == ArgEffect::Free;
                            !is_freed && site.may_capture(*idx, arg)
                        })
                        .map(|(_, arg)| arg.value.as_str())
                        .collect()
                }
                _ => inst.used_values(),
            };
            let found: Vec<&'a str> = captured
                .into_iter()
                .filter_map(|reg| fields.address(reg).map(|a| a.root))
                .collect();
            fields.captured.extend(found);
        }
        fields
    }

    /// The pointer `phi`s every arm of which is an allocation call's heap root, or
    /// another such `phi`.
    /// A `phi` that merged roots of different statements (the either-or
    /// family) names a different object per execution of a different arm, and
    /// a `phi` with a `null` or non-root arm names no single statement's
    /// object; neither is a field-identity base.
    fn one_statement_phis(&self) -> HashSet<&'a str> {
        let mut out: HashSet<&'a str> = HashSet::new();
        let phis: Vec<&'a str> = self
            .defs
            .iter()
            .filter(|(_, k)| matches!(k, InstKind::Phi { is_ptr: true, .. }))
            .map(|(r, _)| *r)
            .collect();
        // Fixpoint: a `phi` whose arms are all heap-alloc roots, or accepted `phi`s
        // of them, is one allocation per execution — whichever arm's allocating call ran,
        // the `phi` holds that call's fresh object, and the arms' allocation regions
        // exclude one another, so exactly one of them owns. The kernel's `kzalloc`
        // inline expands to several mutually exclusive allocation calls (profiling on
        // or off, and the size classes), each with its own line, so a source-statement
        // identity cannot be read from the `!dbg` nodes: the shape is the rule.
        loop {
            let mut grew = false;
            for r in &phis {
                if out.contains(r) {
                    continue;
                }
                let Some(InstKind::Phi { incoming, .. }) = self.defs.get(r) else {
                    continue;
                };
                let mut one_allocation = !incoming.is_empty();
                for (v, _) in incoming {
                    let v = copied_register(self.copies, v);
                    if is_heap_root(self.roots, v) || out.contains(v) {
                        continue;
                    }
                    one_allocation = false;
                }
                if one_allocation {
                    out.insert(r);
                    grew = true;
                }
            }
            if !grew {
                break;
            }
        }
        out
    }

    /// The place `reg` points to, when `getelementptr`s, casts and exact copies lead from a root
    /// to `reg`. A pointer from a `phi`, a `select` or any other load does not resolve.
    fn address(&self, reg: &'a str) -> Option<Address<'a>> {
        let mut cur = reg;
        let mut path: Option<Vec<GepStep<'a>>> = Some(Vec::new());

        // Each step goes to an earlier definition, so a longer walk is malformed IR.
        for _ in 0..=self.defs.len() {
            cur = copied_register(self.copies, cur);
            if self.roots.contains_key(cur) {
                if let Some(p) = &mut path {
                    p.reverse();
                }
                return Some(Address { root: cur, path });
            }
            match *self.defs.get(cur)? {
                InstKind::GetElementPtr {
                    source_ty,
                    base,
                    indices,
                } => {
                    if constant_index_path(indices).is_none() {
                        path = None;
                    }
                    if let Some(p) = &mut path {
                        p.push((source_ty.as_str(), indices.as_slice()));
                    }
                    cur = base;
                }
                InstKind::BitCast {
                    src,
                    dst_is_ptr: true,
                    ..
                } => cur = src,
                // A `phi` merging one statement's allocation arms is that
                // statement's object per execution, so it is the address's
                // root the way a root register is.
                InstKind::Phi { is_ptr: true, .. } if self.heap_phis.contains(cur) => {
                    if let Some(p) = &mut path {
                        p.reverse();
                    }
                    return Some(Address { root: cur, path });
                }
                _ => return None,
            }
        }
        None
    }

    /// The field values at the entry of each block, converged: a field is kept only while
    /// every path to the block stored the same register in it. A join only ever removes
    /// fields or marks them clobbered, so this ends.
    fn entry_values(&self, succs: &[Vec<usize>]) -> Vec<Option<FieldValues<'a>>> {
        let blocks = &self.func.blocks;
        let dom = dominators(succs);
        // Fields proven to hold two different registers across this block's incoming
        // edges: never named past it, whatever later edges merge.
        let mut mixed: Vec<HashSet<(&'a str, Vec<GepStep<'a>>)>> =
            vec![HashSet::new(); blocks.len()];
        let mut in_values: Vec<Option<FieldValues<'a>>> = vec![None; blocks.len()];
        let mut worklist: VecDeque<usize> = VecDeque::new();
        if !blocks.is_empty() {
            in_values[0] = Some(FieldValues::new());
            worklist.push_back(0);
        }
        while let Some(bi) = worklist.pop_front() {
            let Some(mut values) = in_values[bi].clone() else {
                continue;
            };
            for inst in &blocks[bi].instructions {
                self.apply(inst, &mut values);
            }
            for &si in &succs[bi] {
                let mut merged = values.clone();
                if let Some(existing) = in_values[si].clone() {
                    merged.retain(|field, val| match existing.get(field) {
                        Some(other) if other.stored == val.stored => {
                            val.clobbered |= other.clobbered;
                            true
                        }
                        Some(_) => {
                            mixed[si].insert(field.clone());
                            false
                        }
                        None => {
                            // One edge stored the field and the others did not.
                            // When the stored register's definition dominates the
                            // join, a path reached it with the value alive and
                            // still skipped the store — the field holds something
                            // else there and must name nothing (a conditional
                            // store stays a visible leak). When it does not (the
                            // kernel's `if (cpustats)` guards a whole group of
                            // allocations and stores), the paths that did not store
                            // also never defined the value: the field is kept as
                            // possibly replaced, so the paths that did store it
                            // still hold it.
                            !mixed[si].contains(field) && !self.def_dominates(val.stored, si, &dom)
                        }
                    });
                    for (field, other) in &existing {
                        if merged.contains_key(field)
                            || values.contains_key(field)
                            || mixed[si].contains(field)
                            || self.def_dominates(other.stored, si, &dom)
                        {
                            continue;
                        }
                        merged.insert(
                            field.clone(),
                            FieldValue {
                                stored: other.stored,
                                clobbered: true,
                            },
                        );
                    }
                }
                if in_values[si].as_ref() != Some(&merged) {
                    in_values[si] = Some(merged);
                    worklist.push_back(si);
                }
            }
        }
        in_values
    }

    /// Whether the register `stored`'s definition dominates the join block `si`: every
    /// path there defined it, so a path that stored it into a field and one that skipped
    /// the store can meet at `si` with the value alive on both. A global or a constant
    /// has no definition site and counts as defined everywhere.
    fn def_dominates(&self, stored: &str, si: usize, dom: &[HashSet<usize>]) -> bool {
        match self.def_block.get(stored) {
            Some(&db) => db == si || dom[si].contains(&db),
            None => true,
        }
    }

    /// Every load of a field this function stored a register in.
    ///
    /// The register cannot have been assigned anew since the store: a field is known at a load
    /// only when every path to the load stored that register, so the register's one definition
    /// dominates the load.
    fn loads(&self, succs: &[Vec<usize>]) -> FieldLoads<'a> {
        let in_values = self.entry_values(succs);
        let blocks = &self.func.blocks;

        let mut loads = FieldLoads::default();
        for (blk, values) in blocks.iter().zip(in_values) {
            let Some(mut values) = values else { continue };
            for inst in &blk.instructions {
                if let (
                    Some(res),
                    InstKind::Load {
                        ptr,
                        loads_ptr: true,
                    },
                ) = (&inst.result, &inst.kind)
                    && let Some(Address {
                        root,
                        path: Some(path),
                    }) = self.address(ptr)
                {
                    let Some(val) = values.get(&(root, path)) else {
                        self.apply(inst, &mut values);
                        continue;
                    };
                    let found = if val.clobbered {
                        &mut loads.clobbered
                    } else {
                        &mut loads.exact
                    };
                    found.insert(res.as_str(), val.stored);
                }
                self.apply(inst, &mut values);
            }
        }
        loads
    }

    /// What a frees-rule argument that names a heap object's field frees: the register that
    /// field holds at the call, and whether a callee may have replaced it. The contents are
    /// read before the call, which is also the position the caller's free applies to.
    fn frees_field_contents(
        &self,
        succs: &[Vec<usize>],
    ) -> HashMap<(usize, usize), Vec<(&'a str, &'a str, bool)>> {
        let in_values = self.entry_values(succs);
        let blocks = &self.func.blocks;
        let mut found: HashMap<(usize, usize), Vec<(&'a str, &'a str, bool)>> = HashMap::new();
        for (bi, blk) in blocks.iter().enumerate() {
            let Some(mut values) = in_values[bi].clone() else {
                continue;
            };
            for (ii, inst) in blk.instructions.iter().enumerate() {
                if let InstKind::Call {
                    callee,
                    is_asm,
                    args,
                    attrs,
                    ..
                } = &inst.kind
                {
                    let site = CallSite::new(callee, self.callees, *is_asm, attrs, self.opts);
                    for (idx, arg) in args.iter().enumerate() {
                        if !arg.is_ptr || site.effect(idx, arg) != ArgEffect::Free {
                            continue;
                        }
                        let Some(Address { root, path }) = self.address(&arg.value) else {
                            continue;
                        };
                        // The argument must name a field one step into the object: an
                        // argument that names the object itself (`kfree(obj)`) frees the
                        // object, not what its first member happens to hold.
                        let Some(path) = path.filter(|p| !p.is_empty()) else {
                            continue;
                        };
                        if !is_heap_root(self.roots, root) && !self.heap_phis.contains(root) {
                            continue;
                        }
                        if let Some(field) = values.get(&(root, path)) {
                            found.entry((bi, ii)).or_default().push((
                                arg.value.as_str(),
                                field.stored,
                                field.clobbered,
                            ));
                        }
                    }
                }
                self.apply(inst, &mut values);
            }
        }
        found
    }

    /// Advance `values` across `inst`.
    fn apply(&self, inst: &'a Instruction, values: &mut FieldValues<'a>) {
        match &inst.kind {
            InstKind::Store {
                val_ty,
                val,
                val_is_ptr,
                ptr,
            } => {
                let Some(mut dest) = self.address(ptr) else {
                    // A store through a pointer that resolves to no object this
                    // function knows cannot write an object whose address never
                    // left the resolvable world — only a captured one (`obj->inner->x = v`
                    // writes the foreign `inner`, or a captured `obj`'s fields; the
                    // mem-alloc-profiling `current->alloc_tag = tag` writes a foreign
                    // object). The fields it can reach are possibly replaced, the
                    // same reading a clobbering call gets — not forgotten.
                    for ((obj, _), value) in values.iter_mut() {
                        if self.captured.contains(obj) {
                            value.clobbered = true;
                        }
                    }
                    return;
                };

                // A vector, an aggregate or a wide integer can run on into the members after
                // the one the address names, so such a store may touch every field of the root.
                if !fits_in_pointer(val_ty) {
                    dest.path = None;
                }
                if !is_heap_root(self.roots, dest.root) && !self.heap_phis.contains(dest.root) {
                    // A store through a foreign pointer writes that pointer's own
                    // memory, and an object whose address escaped may be the one it
                    // names: those fields are possibly replaced, the same reading a
                    // clobbering call gets — not forgotten. An object whose address
                    // never left this function cannot be written this way at all.
                    self.clobber(Some(dest.root), values);
                    return;
                }
                values.retain(|(root, path), _| *root != dest.root || !dest.may_overlap(path));
                if *val_is_ptr
                    && val.starts_with('%')
                    && let Some(path) = dest.path
                {
                    let value = FieldValue {
                        stored: val,
                        clobbered: false,
                    };
                    values.insert((dest.root, path), value);
                }
            }
            InstKind::Call {
                callee,
                is_asm,
                args,
                attrs,
                ..
            } => {
                let site = CallSite::new(callee, self.callees, *is_asm, attrs, self.opts);
                for (arg, effect) in site.effects(args) {
                    let root = self.address(&arg.value).map(|a| a.root);
                    match effect {
                        ArgEffect::Free | ArgEffect::Move => {
                            // A frees-rule callee frees its argument and writes nothing but
                            // the freed object's own memory. The freed object's fields go
                            // with it — the argument can also name what a field holds
                            // (`kvfree(obj->buf)`), and then the freed object is the field's
                            // contents, not the object the field lives in. A foreign or
                            // unknown argument may name any captured object, whose fields
                            // are then only maybe gone.
                            let freed = match root {
                                Some(r)
                                    if is_heap_root(self.roots, r)
                                        || self.heap_phis.contains(r) =>
                                {
                                    Some(r)
                                }
                                _ => self.field_contents(&arg.value, values),
                            };
                            match freed {
                                Some(r) => {
                                    values.retain(|(obj, _), _| *obj != r);
                                }
                                None => self.clobber(None, values),
                            }
                        }
                        ArgEffect::Read if !*is_asm => {}
                        // `llvm.memset` and `llvm.memcpy` overwrite a field and release
                        // nothing, so the field holds no pointer this function knows of.
                        // The intrinsic's address names one field when its path is
                        // constant (`unsafe_memcpy(&n->sel, s, sel_size)`, the flex-array
                        // copy): a constant path is that field alone under the alias
                        // discipline, so the copies of the object's other fields survive
                        // (`n->pf`'s stays visible for the errout path's
                        // `free_percpu(n->pf)`). A dest that names the object releases
                        // every field's copy.
                        ArgEffect::Write if callee.starts_with(LLVM_INTRINSIC_PREFIX) => {
                            // `defs` spells every instruction-result register in
                            // the maps' own lifetime, so the address is re-read
                            // through it: an argument that is not one (a global,
                            // a parameter) can only name the whole object, which
                            // the root-less retain below already covers.
                            let field = self
                                .defs
                                .get_key_value(arg.value.as_str())
                                .and_then(|(k, _)| self.address(k))
                                .and_then(|a| {
                                    a.path.filter(|p| !p.is_empty()).map(|p| (a.root, p))
                                });
                            match field {
                                Some((root, path)) => {
                                    values.remove(&(root, path));
                                }
                                None => values.retain(|(obj, _), _| !self.may_write(root, obj)),
                            }
                        }
                        ArgEffect::Read | ArgEffect::Write => self.clobber(root, values),
                    }
                }

                // Any other function can write whatever it can reach.
                let writes_only_args = callee.starts_with(LLVM_INTRINSIC_PREFIX)
                    || KNOWN_ALLOCATORS.contains(&callee.as_str())
                    || KNOWN_DEALLOCATORS.contains(&callee.as_str());
                if !writes_only_args {
                    self.clobber(None, values);
                }
            }
            InstKind::Other { opcode, .. } if ATOMIC_WRITE_OPCODES.contains(&opcode.as_str()) => {
                values.clear();
            }
            _ => {}
        }
    }

    /// Mark the fields that a callee given a pointer to `root`, or one that does not resolve
    /// (`None`), can have changed.
    fn clobber(&self, root: Option<&str>, values: &mut FieldValues<'a>) {
        for ((obj, _), value) in values.iter_mut() {
            if self.may_write(root, obj) {
                value.clobbered = true;
            }
        }
    }

    /// What the load `reg` reads out of a field: the register this function last
    /// stored in it, when the load's address and the field's contents are known.
    fn field_contents<'b>(&self, reg: &str, values: &'b FieldValues<'a>) -> Option<&'a str> {
        let Some(InstKind::Load {
            ptr,
            loads_ptr: true,
        }) = self.defs.get(reg)
        else {
            return None;
        };
        let Some(Address {
            root,
            path: Some(path),
        }) = self.address(ptr)
        else {
            return None;
        };
        let path = path.clone();
        let Some(v) = values.get(&(root, path.clone())) else {
            return None;
        };
        Some(v.stored)
    }

    /// Whether memory written through a pointer to `root` (`None`: one that does not resolve)
    /// can belong to the heap object `obj`.
    fn may_write(&self, root: Option<&str>, obj: &str) -> bool {
        if self.heap_phis.contains(obj) {
            // The statement's object a `phi` names: writable through the `phi`
            // itself, or through anything once its pointer got out.
            return root == Some(obj) || self.captured.contains(obj);
        }
        match root.and_then(|r| self.roots.get(r)).map(|ri| ri.kind) {
            Some(RootKind::HeapAlloc) => root == Some(obj),
            Some(RootKind::StackAlloca) => false,
            // A parameter, a global or an unknown pointer reaches the object only if the
            // object's address got out.
            _ => self.captured.contains(obj),
        }
    }
}

/// The end of a pointer's derivation and the constant `getelementptr` steps from there to
/// the pointer: `None` when an index is not a constant, in which case the end still names
/// the object, just no field of it.
type Derivation<'a> = (&'a str, Option<Vec<GepStep<'a>>>);

/// The interval check that makes two loads of one field one flag.
///
/// A field holds one value across an interval only when nothing between the loads can have
/// written it, which is positional: the writer has to sit on a path from one load to the
/// other. Whether a given instruction can write the field follows the checker's alias
/// discipline, the same one `HeapFields` clobbers by: a register names one object, two
/// loaded pointers name the same object only when they load the same slot, a store through
/// one object never writes another's, and a fresh allocation is no object a register held
/// before it. What that discipline does not model — a different slot made to hold the same
/// pointer, a call result that points anywhere — counts as a writer, so the check errs on
/// the side of not joining.
struct FieldFlag<'a, 'c> {
    func: &'a Function,
    roots: &'c BTreeMap<String, RootInfo>,
    callees: &'a HashMap<String, CalleeSummary>,
    opts: &'c CheckOptions,
    copies: &'c HashMap<&'a str, &'a str>,
    defs: HashMap<&'a str, &'a InstKind>,
    pos: HashMap<&'a str, (usize, usize)>,
    succs: &'c [Vec<usize>],
    preds: &'c [Vec<usize>],
}

impl<'a, 'c> FieldFlag<'a, 'c> {
    fn new(
        func: &'a Function,
        roots: &'c BTreeMap<String, RootInfo>,
        callees: &'a HashMap<String, CalleeSummary>,
        opts: &'c CheckOptions,
        copies: &'c HashMap<&'a str, &'a str>,
        succs: &'c [Vec<usize>],
        preds: &'c [Vec<usize>],
    ) -> Self {
        let mut defs = HashMap::new();
        let mut pos = HashMap::new();
        for (bi, blk) in func.blocks.iter().enumerate() {
            for (ii, inst) in blk.instructions.iter().enumerate() {
                if let Some(r) = inst.result.as_deref() {
                    defs.insert(r, &inst.kind);
                    pos.insert(r, (bi, ii));
                }
            }
        }
        Self {
            func,
            roots,
            callees,
            opts,
            copies,
            defs,
            pos,
            succs,
            preds,
        }
    }

    /// The register ends of `reg`'s pointer derivation, following copies, casts,
    /// `getelementptr`s and the incoming values of phis.
    fn derivations(&self, reg: &'a str) -> Vec<Derivation<'a>> {
        self.derive(
            copied_register(self.copies, reg),
            Some(Vec::new()),
            &mut HashSet::new(),
        )
    }

    fn derive(
        &self,
        cur: &'a str,
        steps: Option<Vec<GepStep<'a>>>,
        seen: &mut HashSet<&'a str>,
    ) -> Vec<Derivation<'a>> {
        if !seen.insert(cur) {
            return Vec::new();
        }
        if self.roots.contains_key(cur) {
            return vec![(
                cur,
                steps.map(|mut p| {
                    p.reverse();
                    p
                }),
            )];
        }
        match self.defs.get(cur) {
            Some(InstKind::GetElementPtr {
                source_ty,
                base,
                indices,
            }) => {
                let steps = if constant_index_path(indices).is_none() {
                    None
                } else {
                    steps.map(|mut p| {
                        p.push((source_ty.as_str(), indices.as_slice()));
                        p
                    })
                };
                self.derive(base, steps, seen)
            }
            Some(InstKind::BitCast {
                src,
                dst_is_ptr: true,
                ..
            }) => self.derive(src, steps, seen),
            Some(InstKind::Phi {
                is_ptr: true,
                incoming,
            }) => incoming
                .iter()
                .flat_map(|(val, _)| {
                    let val = copied_register(self.copies, val);
                    self.derive(val, steps.clone(), seen)
                })
                .collect(),
            _ => vec![(
                cur,
                steps.map(|mut p| {
                    p.reverse();
                    p
                }),
            )],
        }
    }

    /// The place a load reads: the register its pointer's derivation ends at, and the
    /// constant steps to the field. `None` unless the pointer is a chain of casts and
    /// constant-index `getelementptr`s off one register, which is what a field access is.
    fn load_place(&self, load: &'a str) -> Option<(&'a str, Vec<GepStep<'a>>)> {
        let InstKind::Load { ptr, .. } = self.defs.get(copied_register(self.copies, load))? else {
            return None;
        };
        let ptr = copied_register(self.copies, ptr);
        let derivations = self.derivations(ptr);
        let [(base, Some(path))] = derivations.as_slice() else {
            return None;
        };
        Some((base, path.clone()))
    }

    /// Whether any instruction on a path from the load at `a` to the load at `b` can write
    /// `path` of the object `base` points to. `a`'s block reaching `b`'s is the caller's
    /// to check: no path between them, no interval to guard.
    fn interval_writes(
        &self,
        a: (usize, usize),
        b: (usize, usize),
        base: &str,
        path: &[GepStep],
    ) -> bool {
        let (ba, ia) = a;
        let (bb, ib) = b;
        // Blocks a path can be in once it has left `a`'s load behind, and blocks it can
        // still be in before it reaches `b`'s load; their overlap is the interval.
        let mut after = HashSet::from([ba]);
        for &s in &self.succs[ba] {
            for bi in blocks_reachable_from(s, self.succs) {
                after.insert(bi);
            }
        }
        let mut before = HashSet::from([bb]);
        let mut work = vec![bb];
        while let Some(bi) = work.pop() {
            for &p in &self.preds[bi] {
                if before.insert(p) {
                    work.push(p);
                }
            }
        }
        for bi in after.intersection(&before).copied().collect::<Vec<_>>() {
            let len = self.func.blocks[bi].instructions.len();
            // A pair whose loads share a block checks the whole block: the interval
            // runs from one load to the other the short way, or through the loop
            // and back the long way, and the two are not told apart here.
            let (lo, hi) = match (bi == ba, bi == bb) {
                (true, true) => (0, len),
                (true, false) => (ia + 1, len),
                (false, true) => (0, ib),
                (false, false) => (0, len),
            };
            for inst in &self.func.blocks[bi].instructions[lo.min(len)..hi.min(len)] {
                if self.may_write_field(inst, base, path) {
                    return true;
                }
            }
        }
        false
    }

    /// Whether the instruction can write `path` of the object `base` points to.
    fn may_write_field(&self, inst: &Instruction, base: &str, path: &[GepStep]) -> bool {
        match &inst.kind {
            InstKind::Store { ptr, .. } => self.names_cell(ptr, base, path),
            InstKind::Call {
                callee,
                is_asm,
                args,
                attrs,
                ..
            } => {
                let site = CallSite::new(callee, self.callees, *is_asm, attrs, self.opts);
                args.iter().enumerate().any(|(idx, arg)| {
                    arg.is_ptr
                        && site.effect(idx, arg).mutates()
                        && self.names_object(&arg.value, base)
                })
            }
            // The other opcodes that write memory write through their pointer operand.
            InstKind::Other { opcode, .. } if ATOMIC_WRITE_OPCODES.contains(&opcode.as_str()) => {
                inst.used_values()
                    .iter()
                    .any(|reg| self.names_object(reg, base))
            }
            _ => false,
        }
    }

    /// Whether the pointer can name the cell `path` of `base`'s object.
    fn names_cell(&self, ptr: &str, base: &str, path: &[GepStep]) -> bool {
        let cell = Address {
            root: base,
            path: Some(path.to_vec()),
        };
        self.derivations(ptr).into_iter().any(|(end, steps)| {
            self.endpoint_may_name(end, base)
                && steps.as_ref().map_or(true, |q| cell.may_overlap(q))
        })
    }

    /// Whether the pointer can name any part of `base`'s object: a callee that receives
    /// one walks to the field itself.
    fn names_object(&self, ptr: &str, base: &str) -> bool {
        self.derivations(ptr)
            .into_iter()
            .any(|(end, _)| self.endpoint_may_name(end, base))
    }

    /// Whether a pointer ending at `end` can name the object the register `base` names,
    /// in the checker's alias discipline: register identity for roots and slots, a fresh
    /// allocation apart from every pointer that predates it, everything else a writer.
    fn endpoint_may_name(&self, end: &str, base: &str) -> bool {
        if end == base {
            return true;
        }
        if self.roots.contains_key(base) {
            // One root is another root's object never; a load of a place inside the
            // object holds a pointer out of it, which is apart from the object itself.
            if self.roots.contains_key(end) {
                return false;
            }
            if let Some(InstKind::Load { ptr, .. }) = self.defs.get(end) {
                return !self.derivations(ptr).into_iter().any(|(e, _)| e == base);
            }
            return true;
        }
        if self.roots.contains_key(end) {
            // The object a load read cannot be an allocation made after the read: a
            // `noalias` allocation is no pointer that existed before it. A param, a stack
            // slot or a global may be it, and so may an allocation the load can precede.
            return !matches!(
                self.roots.get(end).map(|r| r.kind),
                Some(RootKind::HeapAlloc)
            ) || !self.load_precedes_alloc(base, end);
        }
        if let (Some(InstKind::Load { .. }), true) = (
            self.defs.get(end),
            matches!(self.defs.get(base), Some(InstKind::Load { .. })),
        ) {
            return self.same_slot(end, base);
        }
        true
    }

    /// Whether the instruction defining `base` runs before the allocation of the heap root
    /// `root` on every path, so the object `base` loaded cannot be the one `root` allocated.
    fn load_precedes_alloc(&self, base: &str, root: &str) -> bool {
        if !matches!(self.defs.get(base), Some(InstKind::Load { .. })) {
            return false;
        }
        let (Some(&(bl, il)), Some(&(br, ir))) = (self.pos.get(base), self.pos.get(root)) else {
            return false;
        };
        if bl == br {
            return il < ir;
        }
        // The entry block is on every path; any other block is on every path to the
        // allocation when avoiding it disconnects the allocation.
        if bl == 0 {
            return true;
        }
        !blocks_reachable_avoiding(0, bl, self.succs).contains(&br)
    }

    /// Whether two loaded pointers can be the same object: whether they load the same
    /// place. Two different slots are apart — one being made to hold the other's pointer
    /// is not modeled.
    fn same_slot(&self, a: &str, b: &str) -> bool {
        let (Some(InstKind::Load { ptr: pa, .. }), Some(InstKind::Load { ptr: pb, .. })) =
            (self.defs.get(a), self.defs.get(b))
        else {
            return true;
        };
        let slots_a = self.derivations(pa);
        let slots_b = self.derivations(pb);
        slots_a.iter().any(|(ea, ra)| {
            slots_b
                .iter()
                .any(|(eb, rb)| ea == eb && (ra.is_none() || rb.is_none() || ra == rb))
        })
    }
}

#[derive(Debug, Clone, Hash, PartialEq, Eq)]
enum Flag {
    Parameter(String),
    Comparison(String, IntComparison),
    /// A NULL test of a field of one object (`info->shared`), loaded where the allocation
    /// happens and again where it is handed off. The base register names the object (a
    /// root, or a load of one place, the same discipline the checker's alias model works
    /// in), and `path` is the constant `getelementptr` steps to the field. Only a writer-free
    /// interval between two loads of it makes the two tests one flag; see `FieldFlag`.
    FieldLoad {
        base: String,
        path: Vec<(String, Vec<String>)>,
    },
}

/// Heap roots allocated only on one side of a stable flag test.
///
/// `new = on ? malloc(n) : NULL; ... if (on) { free(new); return; } ... return;` tests the
/// flag twice. On the path where the second test finds `on` zero, nothing was allocated,
/// but a path-insensitive merge still carries the allocation of the first test. A
/// parameter is one SSA value for the whole call, so a root allocated only under one
/// outcome of the flag owns nothing on an edge that takes the other. A field of one object
/// loaded twice is the same flag when nothing between the loads can have written it
/// (`FieldFlag`), which is what the code that loads an immutable field relies on.
#[derive(Debug, Default)]
struct FlagGuards {
    /// Condition register -> the flag it tests, and whether the register is true when the
    /// flag is non-zero. A flag is an integer parameter, or a comparison of one with a
    /// constant.
    truth: HashMap<String, (Flag, bool)>,
    /// Flag -> roots allocated only when it is non-zero (`true`) or zero (`false`).
    guarded: HashMap<Flag, Vec<(String, bool)>>,
}

impl FlagGuards {
    fn build(
        func: &Function,
        roots: &BTreeMap<String, RootInfo>,
        callees: &HashMap<String, CalleeSummary>,
        opts: &CheckOptions,
        copies: &HashMap<&str, &str>,
        succs: &[Vec<usize>],
        preds: &[Vec<usize>],
    ) -> Self {
        // The interval check for field flags, which needs the call effects and the
        // derivation walk of the checker's alias discipline.
        let field = FieldFlag::new(func, roots, callees, opts, copies, succs, preds);

        // Registers that are zero exactly when an integer parameter is zero: the parameter,
        // a widening of one, or a comparison of one with zero. Any other comparison of a
        // parameter with a constant (`sel >= 0`) is a flag of its own. A NULL test of a
        // load of a constant field path (`info->shared`) is one too — the loads it joins
        // are checked against each other below.
        let mut truth: HashMap<String, (Flag, bool)> = func
            .params
            .iter()
            .filter(|p| !p.is_ptr)
            .map(|p| (p.name.clone(), (Flag::Parameter(p.name.clone()), true)))
            .collect();
        let mut tested: HashMap<Flag, Vec<(usize, usize)>> = HashMap::new();
        for inst in func.blocks.iter().flat_map(|b| &b.instructions) {
            let InstKind::PtrNullCmp { ptr, eq } = &inst.kind else {
                continue;
            };
            let Some(res) = &inst.result else { continue };
            let Some((base, path)) = field.load_place(ptr) else {
                continue;
            };
            // The register is true when the field is non-null, the polarity a branch
            // joins its sides by.
            let flag = Flag::FieldLoad {
                base: base.to_string(),
                path: path
                    .iter()
                    .map(|(ty, idx)| (ty.to_string(), idx.to_vec()))
                    .collect(),
            };
            if let Some(&pos) = field.pos.get(copied_register(copies, ptr.as_str())) {
                tested.entry(flag.clone()).or_default().push(pos);
                truth.insert(res.clone(), (flag, !eq));
            }
        }
        if truth.is_empty() {
            return Self::default();
        }

        // Two tests of one field are one flag only while nothing between their loads can
        // have written it. One failing interval retires the field: which pair of loads the
        // join needs is not known here, so none of them gets to claim it.
        let mut retired: HashSet<Flag> = HashSet::new();
        for (flag, loads) in &tested {
            for &a in loads {
                for &b in loads {
                    if a == b
                        || !blocks_reachable_from(a.0, succs).contains(&b.0)
                        || (a.0 == b.0 && a.1 >= b.1)
                    {
                        continue;
                    }
                    let Flag::FieldLoad { base, path } = flag else {
                        continue;
                    };
                    let steps: Vec<GepStep> = path
                        .iter()
                        .map(|(ty, idx)| (ty.as_str(), idx.as_slice()))
                        .collect();
                    if field.interval_writes(a, b, base, &steps) {
                        retired.insert(flag.clone());
                    }
                }
            }
        }
        if !retired.is_empty() {
            truth.retain(|_, (flag, _)| !retired.contains(flag));
        }

        loop {
            let mut changed = false;
            for inst in func.blocks.iter().flat_map(|b| &b.instructions) {
                let Some(res) = &inst.result else { continue };
                if truth.contains_key(res) {
                    continue;
                }
                let flag = match &inst.kind {
                    InstKind::ZeroTest { src, inverted } => truth
                        .get(src)
                        .map(|(flag, pol)| (flag.clone(), pol != inverted)),
                    InstKind::IntCmp { src, comparison }
                        if func.params.iter().any(|p| !p.is_ptr && p.name == *src) =>
                    {
                        Some((Flag::Comparison(src.clone(), comparison.clone()), true))
                    }
                    _ => None,
                };
                if let Some(flag) = flag {
                    truth.insert(res.clone(), flag);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }

        // A root is guarded when its block is dominated by one side of a branch on such a
        // register, and that side is entered from the branch alone.
        let alloc_block: HashMap<&str, usize> = func
            .blocks
            .iter()
            .enumerate()
            .flat_map(|(bi, b)| b.instructions.iter().map(move |i| (bi, i)))
            .filter_map(|(bi, i)| {
                let r = i.result.as_deref()?;
                is_heap_root(roots, r).then_some((r, bi))
            })
            .collect();
        let mut guarded: HashMap<Flag, Vec<(String, bool)>> = HashMap::new();
        if alloc_block.is_empty() {
            return Self { truth, guarded };
        }
        for (bi, blk) in func.blocks.iter().enumerate() {
            let Some(InstKind::Br {
                cond: Some(cond), ..
            }) = blk.instructions.last().map(|i| &i.kind)
            else {
                continue;
            };
            let Some((flag, pol)) = truth.get(cond) else {
                continue;
            };
            if succs[bi].len() != 2 || succs[bi][0] == succs[bi][1] {
                continue;
            }
            for (side, taken) in [(succs[bi][0], true), (succs[bi][1], false)] {
                if preds[side].as_slice() != [bi] || side == 0 {
                    continue;
                }
                let outside = blocks_reachable_avoiding(0, side, succs);
                for (root, ab) in &alloc_block {
                    if !outside.contains(ab) {
                        guarded
                            .entry(flag.clone())
                            .or_default()
                            .push((root.to_string(), *pol == taken));
                    }
                }
            }
        }
        for list in guarded.values_mut() {
            list.sort();
            list.dedup();
        }
        Self { truth, guarded }
    }

    /// Roots whose allocating call cannot have run when the branch on `cond` goes to its
    /// first target (`taken`) or to its second.
    fn never_allocated<'a>(&'a self, cond: &str, taken: bool) -> impl Iterator<Item = &'a str> {
        self.truth
            .get(cond)
            .and_then(|(flag, pol)| Some((self.guarded.get(flag)?, *pol == taken)))
            .into_iter()
            .flat_map(|(list, nonzero)| {
                list.iter()
                    .filter(move |(_, needs)| *needs != nonzero)
                    .map(|(root, _)| root.as_str())
            })
    }
}

/// Indices of the blocks reachable from `start` without passing through `avoid`.
fn blocks_reachable_avoiding(start: usize, avoid: usize, succs: &[Vec<usize>]) -> HashSet<usize> {
    let mut seen = HashSet::from([start]);
    let mut work = vec![start];
    while let Some(bi) = work.pop() {
        for &si in &succs[bi] {
            if si != avoid && seen.insert(si) {
                work.push(si);
            }
        }
    }
    seen
}

/// The blocks reachable from `start` without passing any of `avoid`: a path through
/// one of them runs whatever that block computes, so only the blocks on the far side of
/// all of them are what this returns. `start` itself is on every such path, so when it
/// is one of `avoid` nothing is reachable that way.
/// Whether `to` is reachable from `from` without entering any block of `avoid`,
/// taking only hops a concrete execution could: a hop out of a `br` whose
/// condition is a NULL test decides the tested pointer's NULL-ness, and a
/// walk that decides a pointer's NULL-ness once may not decide the other way
/// later. The correlated re-test — one branch hands a root off, the re-test
/// hands it off on the other arm — leaves no walkable leak path even when the
/// plain CFG has one. The walk is budgeted; past the budget it reports
/// reachable, so a row fires rather than being suppressed on a guess.
/// The `phi`-zero-ness facts a leak walk resolves arms against: every
/// `phi`'s arms per predecessor label, the constant-literal ones, the
/// `inttoptr` images of constant integers, the `trunc`/`ptrtoint` chains
/// `PTR_ERR` lowers to, the selects that preserve a NULL-tested pointer's
/// zero-ness, and the branch conditions that are an IS_ERR test of a
/// `ptrtoint`'d pointer (see `Checker::zero_facts`).
/// A zero-ness fact the leak walk carries per register: plain zero /
/// non-zero, or the IS_ERR edge's stronger claim that the value is a small
/// negative (`PTR_ERR` of it is non-zero even through a `trunc`).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum ZFact {
    Zero,
    NonZero,
    ErrNonZero,
}

impl ZFact {
    fn is_zero(self) -> bool {
        matches!(self, ZFact::Zero)
    }
    fn from_bool(zero: bool) -> ZFact {
        if zero { ZFact::Zero } else { ZFact::NonZero }
    }
}

struct ZeroFacts<'a> {
    phi_arms: HashMap<&'a str, HashMap<&'a str, &'a str>>,
    literal_arms: HashMap<&'a str, HashMap<&'a str, bool>>,
    phis_in: HashMap<usize, Vec<&'a str>>,
    const_inttoptr: HashMap<&'a str, bool>,
    trunc_of: HashMap<&'a str, &'a str>,
    ptrtoint_of: HashMap<&'a str, &'a str>,
    sel_preserve: HashMap<&'a str, (&'a str, bool)>,
    is_err_cond: HashMap<&'a str, &'a str>,
}

fn reaches_avoiding_consistent(
    from: usize,
    via: usize,
    to: usize,
    avoid: &BTreeSet<usize>,
    arms: &HashMap<usize, (Option<(&str, bool)>, Vec<(usize, bool)>)>,
    kill_arms: &HashMap<usize, (&Vec<String>, bool)>,
    facts: &ZeroFacts,
    zero_branch: &HashMap<usize, (&str, bool)>,
    is_err_branch: &HashMap<usize, &str>,
    labels: &[&str],
    rname: &str,
) -> bool {
    if avoid.contains(&from) {
        return false;
    }
    let mut visited: HashSet<(usize, BTreeMap<&str, ZFact>)> = HashSet::new();
    let mut work = vec![(from, BTreeMap::<&str, ZFact>::new(), vec![from])];
    let mut budget = 8192usize;
    while let Some((bi, decisions, path)) = work.pop() {
        // A merged view claims on every edge, so any arrival at `to` is its
        // path; an edge view claims only through `via`'s hop into `to`.
        if bi == to && via == to {
            return true;
        }
        if budget == 0 {
            return true;
        }
        budget -= 1;
        if !visited.insert((bi, decisions.clone())) {
            continue;
        }
        let Some((cond, targets)) = arms.get(&bi) else {
            continue;
        };
        for &(t, side) in targets {
            if avoid.contains(&t) {
                continue;
            }
            // The edge this hop takes can be one a branch on a constant-arms
            // `phi` refuses: the `phi`'s zero-ness recorded on the way in says
            // which side this path's arm is on (`goto errout`'s error-code
            // merge, the err==0 edge). A hop the arm cannot take describes no
            // concrete execution.
            if let Some((phi, inverted)) = zero_branch.get(&bi) {
                let wants_zero = if *inverted { side } else { !side };
                if let Some(&decided) = decisions.get(phi)
                    && decided.is_zero() != wants_zero
                {
                    continue;
                }
            }
            let mut next = decisions.clone();
            // The claim this view makes is about the `via -> to` hop, so the
            // hop itself must be walkable — its condition included.
            if bi == via && t == to {
                if let Some(&(ptr, eq)) = cond.as_ref() {
                    let is_null = if side { eq } else { !eq };
                    if let Some(&decided) = decisions.get(ptr)
                        && decided.is_zero() != is_null
                    {
                        return false;
                    }
                }
                return true;
            }
            if let Some(&(ptr, eq)) = cond.as_ref() {
                // The true arm of `eq` (or the false arm of `ne`) is the
                // pointer being NULL; the other arm is it being non-NULL.
                let is_null = if side { eq } else { !eq };
                // The either-or's third arm: this edge is the side a sound
                // NULL test of `rname` decided, so the allocation never
                // happened on this path and no leak is left to claim.
                if let Some((roots, flag)) = kill_arms.get(&bi)
                    && *flag == side
                    && roots.iter().any(|r| r == rname)
                {
                    continue;
                }
                match next.get(ptr) {
                    Some(&decided) if decided.is_zero() != is_null => continue,
                    None => {
                        next.insert(ptr, ZFact::from_bool(is_null));
                    }
                    _ => {}
                }
            }
            // The IS_ERR test's true edge: a pointer at or above
            // `-MAX_ERRNO` unsigned is a small negative, never NULL, so the
            // walk records the stronger fact — a path that already decided
            // the pointer NULL describes no concrete execution on this edge.
            if let Some(&p) = is_err_branch.get(&bi)
                && side
            {
                if let Some(z) = decisions.get(p).copied()
                    && z.is_zero()
                {
                    continue;
                }
                next.insert(p, ZFact::ErrNonZero);
            }
            // The `phi`s defined in the block this hop enters take this
            // hop's incoming value — resolve its zero-ness for the branches
            // ahead. A constant literal is known outright, and so is a
            // constant `inttoptr` image (`ERR_PTR(-ENOMEM)` is never zero);
            // a register the walk already decided carries that decision (a
            // `phi` forwarding another); a select that preserves a tested
            // pointer's zero-ness carries the pointer's; and on the IS_ERR
            // edge `PTR_ERR(p)` itself is never zero. An arm that resolves
            // to nothing names an unknown value, and a fact from an earlier
            // crossing goes stale.
            if let Some(phis) = facts.phis_in.get(&t) {
                for phi in phis {
                    let z = facts
                        .phi_arms
                        .get(*phi)
                        .and_then(|arms| arms.get(labels[bi]))
                        .and_then(|v| {
                            if *v == NULL_OPERAND {
                                return Some(ZFact::Zero);
                            }
                            if let Ok(n) = v.parse::<i64>() {
                                return Some(ZFact::from_bool(n == 0));
                            }
                            if let Some(&z) = facts.const_inttoptr.get(*v) {
                                return Some(ZFact::from_bool(z));
                            }
                            if let Some(&z) = decisions.get(*v) {
                                return Some(z);
                            }
                            // A select with literal arms is zero exactly when
                            // its NULL-tested pointer is (or exactly when it
                            // is not): the literal's own zero-ness carries.
                            if let Some(&(p, preserve)) = facts.sel_preserve.get(*v) {
                                let d = decisions.get(p).copied().or_else(|| {
                                    facts.const_inttoptr.get(p).copied().map(ZFact::from_bool)
                                });
                                if let Some(z) = d {
                                    return Some(ZFact::from_bool(if preserve {
                                        z.is_zero()
                                    } else {
                                        !z.is_zero()
                                    }));
                                }
                            }
                            // `PTR_ERR(p)` (`trunc` of `ptrtoint`): the small
                            // negatives survive the trunc, so the IS_ERR
                            // edge's fact carries to the error code.
                            if let Some(p) = facts
                                .trunc_of
                                .get(*v)
                                .and_then(|r| facts.ptrtoint_of.get(r))
                                && matches!(decisions.get(p), Some(ZFact::ErrNonZero))
                            {
                                return Some(ZFact::NonZero);
                            }
                            None
                        });
                    match z {
                        Some(z) => {
                            next.insert(phi, z);
                        }
                        None => {
                            next.remove(*phi);
                        }
                    }
                }
            }
            let mut p2 = path.clone();
            p2.push(t);
            work.push((t, next, p2));
        }
    }
    false
}

fn blocks_reachable_avoiding_set(
    start: usize,
    avoid: &HashSet<usize>,
    succs: &[Vec<usize>],
) -> HashSet<usize> {
    if avoid.contains(&start) {
        return HashSet::new();
    }
    let mut seen = HashSet::from([start]);
    let mut work = vec![start];
    while let Some(bi) = work.pop() {
        for &si in &succs[bi] {
            if !avoid.contains(&si) && seen.insert(si) {
                work.push(si);
            }
        }
    }
    seen
}

/// What a load of a stack slot whose address may reach a callee names. The slot
/// holds one pointer per path — the last one stored — so the load is an exact copy
/// of that store's value while this function can still see the store:
///
/// * a store of the slot earlier in the same block, with no call over the
///   slot's address between the two;
/// * otherwise, for a slot with one stored pointer, a load whose every path
///   passes a store of it and no call over the address can reach it;
/// * otherwise, for a slot with several stored pointers, the one store block
///   that every path to the load passes, when no other store can sit between
///   it and the load on any path, and no call over the address can reach the
///   load.
///
/// After a call over the address the slot may hold what the callee wrote, so the
/// load names nothing. A refinement or a free through such a load lowers the
/// named root's state, so "the last store" has to be exact on every path, not a
/// guess over everything ever stored there.
/// The struct `alloca` a register addresses, if any — the register itself,
/// or through bit casts and `getelementptr`s of it.
fn resolve_alloca<'a>(
    reg: &'a str,
    derived_from: &HashMap<&'a str, &'a str>,
    struct_allocas: &HashSet<&'a str>,
) -> Option<&'a str> {
    let mut base = reg;
    for _ in 0..=derived_from.len() {
        if struct_allocas.contains(base) {
            return Some(base);
        }
        base = derived_from.get(base).copied()?;
    }
    None
}

/// The stack-struct field a pointer register addresses, as
/// `<alloca>#<idx>,<idx>,…` — constant `getelementptr` indices walking from
/// an `alloca` of a non-`ptr` type, through pointer bit casts. Two
/// `getelementptr` instructions with the same path from the same alloca are
/// the same slot, however many times the compiler re-materializes the
/// address. `None` for anything else: plain `alloca ptr` slots (the
/// direct-slot machinery below), dynamic indices, and pointers that are
/// not stack struct fields.
fn field_slot_key<'a>(
    ptr: &'a str,
    derived_from: &HashMap<&'a str, &'a str>,
    gep_indices: &HashMap<&'a str, Vec<String>>,
    struct_allocas: &HashSet<&'a str>,
) -> Option<String> {
    let mut base = ptr;
    let mut path: Vec<String> = Vec::new();
    for _ in 0..=derived_from.len() {
        if struct_allocas.contains(base) {
            let mut key = String::from(base);
            key.push('#');
            for (i, seg) in path.iter().enumerate() {
                if i > 0 {
                    key.push(',');
                }
                key.push_str(seg);
            }
            return Some(key);
        }
        if let Some(idxs) = gep_indices.get(base) {
            if idxs.iter().any(|i| i.parse::<i64>().is_err()) {
                return None;
            }
            let mut seg = idxs.clone();
            seg.extend(path);
            path = seg;
            base = derived_from[base];
        } else {
            base = derived_from.get(base).copied()?;
        }
    }
    None
}

/// The struct `alloca` half of a field-slot key.
fn field_alloca_of(key: &str) -> Option<&str> {
    key.split_once('#').map(|(a, _)| a)
}

/// Whether one field-slot key's bytes overlap another's: the same struct
/// `alloca`, and either index path a prefix of the other (a store into the
/// array at `[0,1]` writes the bytes of every `[0,1,k]`; a store into
/// `[0,1,0]` writes inside `[0,1]`). The empty path is the whole struct: it
/// overlaps every field of its own struct and nothing of another's — the
/// `store i32 0` that initializes a plain scalar `alloca` is not a write to
/// some other struct's field.
/// Whether field-slot key `a` names a region covering the slot `b`: the same
/// struct `alloca` and a path that is `b`'s prefix at a comma boundary
/// (`&mdb.obj` — `…#0,0` — covers `mdb.obj.complete_priv` — `…#0,0,0,4`).
fn region_covers(a: &str, b: &str) -> bool {
    a == b || (b.starts_with(a) && b.as_bytes().get(a.len()) == Some(&b','))
}

fn field_paths_overlap(a: &str, b: &str) -> bool {
    let ((aa, ap), (ba, bp)) = match (a.split_once('#'), b.split_once('#')) {
        (Some(x), Some(y)) => (x, y),
        _ => return false,
    };
    aa == ba && path_prefix(ap, bp)
}

/// Whether one constant index path is a prefix of the other, so either's
/// bytes contain the other's; the empty path — the whole struct — is a
/// prefix of every path.
fn path_prefix(a: &str, b: &str) -> bool {
    if a.is_empty() || b.is_empty() {
        return true;
    }
    let mut ai = a.split(',');
    let mut bi = b.split(',');
    loop {
        match (ai.next(), bi.next()) {
            (None, _) | (_, None) => return true,
            (Some(x), Some(y)) if x == y => {}
            _ => return false,
        }
    }
}

fn slot_load_names_last_store<'a, SK>(
    slot: &str,
    bi: usize,
    ii: usize,
    stores: &HashMap<SK, Vec<(&'a str, usize, usize)>>,
    calls: &HashMap<SK, Vec<(usize, usize)>>,
    unique: &HashMap<SK, &'a str>,
    succs: &[Vec<usize>],
) -> Option<&'a str>
where
    SK: std::hash::Hash + Eq + std::borrow::Borrow<str>,
{
    let stored = stores.get(slot)?;
    // A call at the query position is the query itself: a frees-rule call asking what the
    // slot holds at that call cannot have written the slot before its own entry, and a load
    // cannot share its position with a call at all.
    let called: Vec<(usize, usize)> = calls
        .get(slot)
        .map(|v| {
            v.iter()
                .copied()
                .filter(|&(cb, ci)| (cb, ci) != (bi, ii))
                .collect()
        })
        .unwrap_or_default();
    // The last store in this block before the load, with no call over the slot's
    // address in between. A later store in the same block does not matter.
    if let Some(&(val, _, si)) = stored
        .iter()
        .filter(|&&(_, sb, si)| sb == bi && si < ii)
        .max_by_key(|&&(_, _, si)| si)
        && !called
            .iter()
            .any(|&(cb, ci)| cb == bi && si < ci && ci < ii)
    {
        return Some(val);
    }
    // A call over the address in this block — even before the load — means the
    // callee may have written the slot; nothing after it in the block names a
    // store. A call *after* the load has not run yet when the load executes,
    // so only a call at an earlier position in this block blocks: `fill(&p);
    // use(p); other(&p);` reads the slot after the first call and before the
    // second, and the store it names is still the last one the function put
    // there.
    if called.iter().any(|&(cb, ci)| cb == bi && ci < ii) {
        return None;
    }
    let store_blocks: Vec<usize> = {
        let mut bs: Vec<usize> = stored.iter().map(|&(_, b, _)| b).collect();
        bs.sort_unstable();
        bs.dedup();
        bs
    };
    // One stored pointer: every path to the load passes a store of it, and no
    // call over the address can sit between that store and the load — a call
    // that must pass the store's block before reaching the load cannot be the
    // last writer, since the store overwrote it. A call after the load in
    // this block has not run yet either.
    if let Some(val) = unique.get(slot) {
        let store_block_set: HashSet<usize> = store_blocks.iter().copied().collect();
        let any_store_on_every_path =
            !blocks_reachable_avoiding_set(0, &store_block_set, succs).contains(&bi);
        let no_call_reaches = !called.iter().any(|&(cb, ci)| {
            (cb != bi || ci < ii)
                && blocks_reachable_avoiding_set(cb, &store_block_set, succs).contains(&bi)
        });
        if any_store_on_every_path && no_call_reaches {
            return Some(val);
        }
        return None;
    }
    // Several stored pointers. The store whose block every path to the load
    // passes is the last one on each of those paths, unless another store can
    // sit between that block and the load — or a call can, including one in
    // this block only when it runs before the load.
    if called
        .iter()
        .any(|&(cb, ci)| (cb != bi || ci < ii) && blocks_reachable_from(cb, succs).contains(&bi))
    {
        return None;
    }
    let mut dominating: Vec<usize> = Vec::new();
    for &b in &store_blocks {
        let avoid = HashSet::from([b]);
        if !blocks_reachable_avoiding_set(0, &avoid, succs).contains(&bi) {
            dominating.push(b);
        }
    }
    // The one of those blocks the paths pass last: every other one reaches it.
    let mut last = None;
    for &d in &dominating {
        if dominating
            .iter()
            .all(|&e| e == d || blocks_reachable_from(e, succs).contains(&d))
        {
            if last.is_some() {
                return None;
            }
            last = Some(d);
        }
    }
    let sb = last?;
    // No other store can be the last one before this load: any store reachable
    // from the last store's block whose block can reach the load's sits between
    // the two on some path (a second pass through the load's block included).
    if stored.iter().any(|&(_, b, _)| {
        b != sb
            && blocks_reachable_from(sb, succs).contains(&b)
            && blocks_reachable_from(b, succs).contains(&bi)
    }) {
        return None;
    }
    stored
        .iter()
        .find(|&&(_, b, _)| b == sb)
        .map(|&(val, _, _)| val)
}

/// Spelling of the null pointer constant as an instruction operand.
const NULL_OPERAND: &str = "null";

/// The pointer an error-band test compares, and whether the band is the comparison's TRUE
/// side. The kernel's `IS_ERR` is `(unsigned long)p >= -4095` (`-4096` in older trees; `ult`
/// is the same test the other way around) and `ZERO_OR_NULL_PTR` is `<= 16` (`ugt`
/// reversed): an alloc-rule callee that returns an error pointer or the zero-size sentinel
/// has not allocated on that path. The integer reaches the comparison through the parser's
/// zero-test lifts, which preserve the value.
fn err_band_test<'a>(
    src: &str,
    comparison: &IntComparison,
    defs: &HashMap<&str, &'a InstKind>,
) -> Option<(&'a str, bool)> {
    let err_when_true = match (comparison.predicate.as_str(), comparison.constant.as_str()) {
        ("uge", "-4095" | "-4096") => true,
        ("ult", "-4095" | "-4096") => false,
        ("ule", "16") => true,
        ("ugt", "16") => false,
        _ => return None,
    };
    // A constant on the left does not spell the kernel macros, whose comparisons
    // LLVM keeps the register first for.
    if comparison.constant_first {
        return None;
    }
    let mut cur = src;
    // Each step goes to an earlier definition, so a longer walk is malformed IR.
    for _ in 0..=defs.len() {
        match defs.get(cur).copied()? {
            InstKind::PtrToInt { src, .. } => return Some((src.as_str(), err_when_true)),
            InstKind::ZeroTest {
                src,
                inverted: false,
            } => cur = src.as_str(),
            _ => return None,
        }
    }
    None
}

/// The heap roots a NULL test of `ptr` decides: `ptr` itself, or every root that pointer phis
/// merge into `ptr`, with or without `null` (`p = cond ? malloc(n) : NULL`, or the two calls
/// of `p = big ? vmalloc(n) : malloc(n)`). An error-band test decides the same roots.
fn null_tested_roots(
    func: &Function,
    roots: &BTreeMap<String, RootInfo>,
    block_index: &HashMap<String, usize>,
    succs: &[Vec<usize>],
    ptr: &str,
    test_block: &str,
    copies: &HashMap<&str, &str>,
    frees_root_in: &HashMap<String, HashSet<usize>>,
    doms: &[HashSet<usize>],
    di_locs: &HashMap<u32, DiLoc>,
) -> Option<Vec<String>> {
    if is_heap_root(roots, ptr) {
        return Some(vec![ptr.to_string()]);
    }

    // Walk the phis that define `ptr` down to the values they merge: each is a heap root or
    // `null`, and comes in on one edge.
    let phis: HashMap<_, _> = func
        .blocks
        .iter()
        .enumerate()
        .flat_map(|(bi, b)| b.instructions.iter().map(move |i| (bi, i)))
        .filter_map(|(bi, i)| match (&i.result, &i.kind) {
            (
                Some(r),
                InstKind::Phi {
                    is_ptr: true,
                    incoming,
                },
            ) => Some((r.as_str(), (bi, incoming))),
            _ => None,
        })
        .collect();
    // The final phi must also have been evaluated since the allocation.
    let mut forwarded = vec![(phis.get(ptr)?.0, *block_index.get(test_block)?)];
    let mut leaves: Vec<(&str, &str)> = Vec::new();
    let mut seen: HashSet<&str> = HashSet::new();
    let mut work = vec![ptr];
    while let Some(phi) = work.pop() {
        if !seen.insert(phi) {
            continue;
        }
        for (val, label) in phis.get(phi)?.1 {
            let val = copied_register(copies, val);
            if let Some(&(def, _)) = phis.get(val) {
                forwarded.push((def, *block_index.get(label)?));
                work.push(val);
            } else if val == NULL_OPERAND || is_heap_root(roots, val) {
                leaves.push((val, label));
            } else {
                return None;
            }
        }
    }
    let mut tested: Vec<String> = Vec::new();
    for (val, _) in &leaves {
        if *val != NULL_OPERAND && !tested.iter().any(|r| r == val) {
            tested.push(val.to_string());
        }
    }
    if tested.is_empty() {
        return None;
    }

    // A NULL `ptr` says a root owns nothing only when its allocating call cannot have run
    // before an edge that feeds the phis another value. `m = malloc(n); p = c ? m : NULL;
    // if (!p) return;` still owns `m` on the `NULL` edge, so those phis decide nothing
    // about `m`. The same holds for a second root allocated while the first is live. A
    // NULL fed by the block that freed the root is different: that edge is the freed
    // path itself, so the phi holds the root only on paths that did not free it, and the
    // test is a not-freed guard on the other edge.
    for root in &tested {
        let alloc_block = func.blocks.iter().position(|b| {
            b.instructions
                .iter()
                .any(|i| i.result.as_deref() == Some(root.as_str()))
        })?;
        // The arms of one source statement share a `!dbg` location: the kernel's
        // alloc-profiling `if` splits a single `kzalloc` into a tagged and an untagged
        // call, and the two calls cannot both be live. A leaf from such an arm is
        // therefore not "another value" for the reachability guard — the loop backedge
        // makes its block CFG-reachable from this root's allocation, but on every path
        // that runs one arm the phi under test was already non-NULL, so the other arm
        // never re-runs (`__netif_set_xps_queue`'s map loop). A statement that inlines
        // (`kzalloc_node` → `_kmalloc_node_noprof` → the three size arms) expands into
        // leaves whose locations differ per inline line, so sameness is decided by the
        // statement the inline chain ends at — LLVM emits the outermost location twice
        // (a `distinct` copy per profiling arm, same content), so the content decides,
        // not the id; without a metadata table the ids, one per distinct location,
        // decide as before. Two hand-written allocations that share a location would be
        // over-refined by this; the corpora compile with one statement per line.
        let same_stmt: HashSet<&str> = match defining_dbg_loc(func, root) {
            Some(_) => leaves
                .iter()
                .filter_map(|(v, _)| {
                    (v != root && is_heap_root(roots, v) && same_statement(func, di_locs, root, v))
                        .then_some(*v)
                })
                .collect(),
            None => HashSet::new(),
        };
        let after_alloc = blocks_reachable_from(alloc_block, succs);
        let other_value_after_alloc = leaves
            .iter()
            .filter(|(v, _)| v != root && !same_stmt.contains(*v))
            .any(|(v, label)| {
                block_index
                    .get(*label)
                    .map(|bi| {
                        after_alloc.contains(bi)
                            && (*v != NULL_OPERAND
                                || !frees_root_in
                                    .get(root.as_str())
                                    .is_some_and(|blocks| blocks.contains(bi)))
                    })
                    .unwrap_or(true)
            });
        if std::env::var_os("BORRIR_DEBUG_NT").is_some() {
            eprintln!("NT-GUARD root={root} ptr={ptr} other={other_value_after_alloc}");
        }
        if other_value_after_alloc {
            return None;
        }
        // An intermediate phi may already hold NULL when the allocation runs.
        // Its leaves only describe this allocation if every subsequent path
        // to the forwarding edge re-evaluates the phi. Phis in the allocating
        // block itself are evaluated before the call. The tested `phi` is
        // fresh at a test in its own block whenever that block is not the
        // allocating one: its value at the test is this evaluation, never a
        // stale one.
        for (fi, &(def, pred)) in forwarded.iter().enumerate() {
            // A forwarding edge that leaves the `phi`'s own block carries that
            // `phi`'s evaluation on this path, fresh, whichever arm ran. A `phi`
            // defined in the allocating block itself is evaluated before the call,
            // and stays judged by the reachability below.
            if def == pred && def != alloc_block {
                continue;
            }
            // The tested `phi`'s own entry: SSA form guarantees its def dominates
            // a direct use, so a test there sees this evaluation of the phi, never
            // a stale one, and the forwarded entries below keep their judgment.
            if fi == 0 && def != alloc_block && doms[pred].contains(&def) {
                continue;
            }
            if after_alloc.contains(&pred)
                && blocks_reachable_avoiding(alloc_block, def, succs).contains(&pred)
            {
                return None;
            }
        }
    }

    Some(tested)
}

/// Indices of the blocks control can be in once it has entered block `start`:
/// `start` itself and every block reachable from `start` along CFG edges.
/// The blocks that dominate each block: every path from the entry to the
/// block passes them. The iterative fixpoint; unreachable blocks keep the
/// full set, which reads as "everything dominates them" and keeps any
/// judgment about them conservative.
fn dominators(succs: &[Vec<usize>]) -> Vec<HashSet<usize>> {
    let n = succs.len();
    let mut preds: Vec<Vec<usize>> = vec![vec![]; n];
    for (b, ss) in succs.iter().enumerate() {
        for &s in ss {
            preds[s].push(b);
        }
    }
    let all: HashSet<usize> = (0..n).collect();
    let mut dom: Vec<HashSet<usize>> = (0..n)
        .map(|b| {
            if b == 0 {
                HashSet::from([0])
            } else {
                all.clone()
            }
        })
        .collect();
    let mut changed = true;
    while changed {
        changed = false;
        for b in 1..n {
            let joined: HashSet<usize> = match preds[b].first() {
                None => HashSet::new(),
                Some(&p) => preds[b]
                    .iter()
                    .map(|&q| &dom[q])
                    .fold(dom[p].clone(), |acc, d| {
                        acc.intersection(d).cloned().collect()
                    }),
            };
            let mut next = joined;
            next.insert(b);
            if next != dom[b] {
                dom[b] = next;
                changed = true;
            }
        }
    }
    dom
}

fn blocks_reachable_from(start: usize, succs: &[Vec<usize>]) -> HashSet<usize> {
    let mut seen = HashSet::from([start]);
    let mut work = vec![start];
    while let Some(bi) = work.pop() {
        for &si in &succs[bi] {
            if seen.insert(si) {
                work.push(si);
            }
        }
    }
    seen
}

/// What the function's branches tell about its heap roots; see `refine_null_edge`.
struct EdgeFacts<'a> {
    null_tests: &'a HashMap<String, (Vec<String>, bool)>,
    realloc_links: &'a HashMap<String, String>,
    flag_guards: &'a FlagGuards,
}

/// On the edge where the tested value is NULL or in an error band, clear the tested
/// results and restore the original allocations of failed realloc calls. A flag can
/// also rule out an allocation.
fn refine_null_edge(
    blk: &BasicBlock,
    target: &str,
    facts: &EdgeFacts,
    state: &BTreeMap<String, OwnState>,
) -> BTreeMap<String, OwnState> {
    let Some(InstKind::Br {
        targets,
        cond: Some(cond),
    }) = blk.instructions.last().map(|i| &i.kind)
    else {
        return state.clone();
    };
    if targets.len() != 2 || targets[0] == targets[1] {
        return state.clone();
    }
    let mut out = state.clone();
    for root in facts
        .flag_guards
        .never_allocated(cond, target == targets[0])
    {
        if out.contains_key(root) {
            out.insert(root.to_string(), OwnState::Null);
        }
    }
    let Some((tested, null_when_true)) = facts.null_tests.get(cond.as_str()) else {
        return out;
    };
    let null_target = if *null_when_true {
        &targets[0]
    } else {
        &targets[1]
    };
    if null_target != target {
        return out;
    }
    for root in tested {
        if out.contains_key(root) {
            out.insert(root.clone(), OwnState::Null);
        }
    }
    for old in tested.iter().filter_map(|r| facts.realloc_links.get(r)) {
        // Restore once. A later test of the same result must not undo a
        // free or hand-off performed in the failure handler.
        if let Some(before) = out.remove(&format!("{BEFORE_REALLOC}{old}")) {
            out.insert(old.clone(), before);
        }
    }
    out
}

/// Key of the ownership state, next to the roots' own keys, for the state of `root` on the paths
/// that put `root` in the pointer `phi`.
///
/// After `if (c) { free(p); p = malloc(n); }` the old allocation is freed on one path, but not on
/// the path where the merged pointer still is that allocation. The root's own entry joins both
/// paths; this one only joins the second kind.
fn phi_key(phi: &str, root: &str) -> String {
    format!("{phi} holding {root}")
}

/// Whether `st` says that the root was freed or moved, on every path or on some.
fn is_consumed(st: &OwnState) -> bool {
    matches!(
        st,
        OwnState::Freed { .. }
            | OwnState::MaybeFreed { .. }
            | OwnState::Moved { .. }
            | OwnState::MaybeMoved { .. }
    )
}

/// The state of `root` as an access through `ptr` sees it: when `ptr` is a `phi`, or is derived
/// from one, only the paths that put `root` in that `phi` count.
fn state_through<'s>(
    ptr: &str,
    root: &str,
    derived_from: &HashMap<&str, &str>,
    state: &'s BTreeMap<String, OwnState>,
) -> Option<&'s OwnState> {
    let own = state.get(root)?;
    if !is_consumed(own) {
        return Some(own);
    }

    // The entry for the phi only clears the root. A root consumed on those paths is reported by
    // its own state, which also knows whether every path consumed it.
    //
    // Each step goes to an earlier definition, so a longer walk is malformed IR.
    let mut cur = ptr;
    for _ in 0..=derived_from.len() {
        if let Some(through_phi) = state.get(&phi_key(cur, root)) {
            return Some(if is_consumed(through_phi) {
                own
            } else {
                through_phi
            });
        }
        match derived_from.get(cur) {
            Some(&base) => cur = base,
            None => break,
        }
    }
    Some(own)
}

/// Record in `state`, carried along the edge from the block `pred` to `blk`, what that edge puts
/// in each pointer `phi` of `blk`. A root the edge does not put in the `phi` gets no entry, so
/// that joining the edges leaves this one out for that root.
///
/// An entry for a `phi` and a root exists only from the first edge that needs one: an edge on
/// which the root is freed or moved, and the `phi` does not hold the root or holds the root as
/// not freed and not moved. Without such an edge the entry would say the same as the root's own
/// state, and `state_through` reads the root's own state when there is no entry. A large
/// function merges many pointers and frees few of them where they merge, so most pairs of a
/// `phi` and a root never get an entry, and the state stays close to one entry per root.
///
/// `joined` is the state at the start of `blk` joined from the edges seen so far, `None` when
/// this edge is the first.
fn enter_phis(
    pred: &str,
    blk: &BasicBlock,
    prov: &HashMap<String, Provenance>,
    derived_from: &HashMap<&str, &str>,
    joined: Option<&BTreeMap<String, OwnState>>,
    state: &mut BTreeMap<String, OwnState>,
) {
    // Phis take their values at the same time, so all of them are read before any is written.
    let mut entries: Vec<(String, Option<OwnState>)> = Vec::new();
    for inst in &blk.instructions {
        let InstKind::Phi {
            is_ptr: true,
            incoming,
        } = &inst.kind
        else {
            continue;
        };
        let Some(res) = &inst.result else { continue };
        let Some(merged) = prov.get(res) else {
            continue;
        };
        let val = incoming.iter().find(|(_, l)| l == pred).map(|(v, _)| v);
        for root in &merged.roots {
            let key = phi_key(res, root);

            // What this edge puts in the `phi` for `root`: nothing when the operand cannot be
            // `root`. A `phi` without an operand for `pred` is malformed IR and may hold any of
            // its roots, so such a `phi` gets the root's own state.
            let through = match val {
                Some(v) => prov
                    .get(v)
                    .filter(|p| p.roots.contains(root))
                    .and_then(|_| state_through(v, root, derived_from, state).cloned()),
                None => state.get(root).cloned(),
            };

            // An earlier edge needed the entry, so every edge now says what it puts in.
            if joined.is_some_and(|j| j.contains_key(&key)) {
                entries.push((key, through));
                continue;
            }

            // The root's own state says the same as the entry would: no entry. An entry that
            // `state` carries from an earlier pass over `blk` is dropped.
            let root_consumed = state.get(root).is_some_and(is_consumed);
            let phi_consumed = through.as_ref().is_some_and(is_consumed);
            if !root_consumed || phi_consumed {
                entries.push((key, None));
                continue;
            }

            // This edge is the first that needs the entry. On the edges seen so far the root's
            // own state stood in for the entry, so the entry starts from that state. `Null` adds
            // nothing to a join, which is what an edge that puts nothing in the `phi` adds.
            let so_far = joined
                .and_then(|j| j.get(root))
                .cloned()
                .unwrap_or(OwnState::Null);
            let on_edge = through.unwrap_or(OwnState::Null);
            entries.push((key, Some(OwnState::join(&so_far, &on_edge))));
        }
    }
    for (key, entry) in entries {
        match entry {
            Some(st) => state.insert(key, st),
            None => state.remove(&key),
        };
    }
}

/// Set `root`, which a call just freed or took, to `update`, also as seen through every `phi`.
fn consume(root: &str, update: &OwnState, state: &mut BTreeMap<String, OwnState>) {
    state.insert(root.to_string(), update.clone());
    let through_phi = phi_key("", root);
    for (key, st) in state.iter_mut() {
        if key.ends_with(&through_phi) {
            *st = update.clone();
        }
    }
}

/// The constant context a branch condition can be folded in: every SSA
/// definition of the function, plus the callee table for `"borrir.true"`
/// declarations. Evaluation is restricted to values a rule says are 0 or 1,
/// so a fold can only reproduce a constant the IR already carried — an
/// unknown operand anywhere stops it.
struct TruthyCtx<'a> {
    defs: HashMap<&'a str, &'a Instruction>,
    callees: &'a HashMap<String, CalleeSummary>,
}

impl TruthyCtx<'_> {
    /// A branch condition's known truth value, if every step of its chain is
    /// a rule-supplied constant or a 0/1-preserving operation over one
    /// (`zext`, `trunc`, `and`, `icmp ne 0`, …).
    fn eval_cond(&self, cond: &str) -> Option<bool> {
        Some(self.eval01(cond)? != 0)
    }

    fn eval01(&self, val: &str) -> Option<i64> {
        match val {
            "true" => return Some(1),
            "false" => return Some(0),
            "1" => return Some(1),
            "0" => return Some(0),
            _ if !val.starts_with('%') => return None,
            _ => {}
        }
        let inst = *self.defs.get(val)?;
        match &inst.kind {
            InstKind::Call {
                callee,
                is_asm: false,
                ..
            } => self.callees.get(callee)?.returns_true.then_some(1),
            // `zext i1 %x to iN` parses as a ZeroTest: the truth value passes
            // through unchanged; `xor i1 %x, true` is its negation.
            InstKind::ZeroTest { src, inverted } => {
                let v = self.eval01(src)?;
                Some(if *inverted { (v == 0) as i64 } else { v })
            }
            InstKind::IntCmp { src, comparison }
                if comparison.constant == "0"
                    && matches!(comparison.predicate.as_str(), "eq" | "ne") =>
            {
                let v = self.eval01(src)?;
                let nz = v != 0;
                Some(
                    (if comparison.predicate == "ne" {
                        nz
                    } else {
                        !nz
                    }) as i64,
                )
            }
            InstKind::Other { opcode, operands } => {
                match (opcode.as_str(), operands.as_slice()) {
                    ("and", [a, b]) => Some(self.eval01(a)? & self.eval01(b)?),
                    ("or", [a, b]) => Some(self.eval01(a)? | self.eval01(b)?),
                    ("xor", [a, b]) => Some(self.eval01(a)? ^ self.eval01(b)?),
                    // `trunc` keeps the low bit: exact for the 0/1 chain, the
                    // only values this evaluator ever produces or accepts.
                    ("trunc", [a]) | ("zext", [a]) | ("sext", [a]) => self.eval01(a),
                    _ => None,
                }
            }
            _ => None,
        }
    }
}

fn collect_cfg_edges(func: &Function) -> Vec<CfgEdge> {
    collect_cfg_edges_with(func, None)
}

fn collect_cfg_edges_with(func: &Function, fold: Option<&TruthyCtx>) -> Vec<CfgEdge> {
    let idx: HashMap<&str, usize> = func
        .blocks
        .iter()
        .enumerate()
        .map(|(i, b)| (b.label.as_str(), i))
        .collect();
    let mut edges = Vec::new();
    for (bi, blk) in func.blocks.iter().enumerate() {
        if let Some(last) = blk.instructions.last() {
            // A condition the rules know is constant folds to its one edge:
            // the false edge of a report-path guard never joins the state.
            let folded: Option<usize> = fold.and_then(|ctx| {
                let InstKind::Br {
                    targets,
                    cond: Some(c),
                } = &last.kind
                else {
                    return None;
                };
                match ctx.eval_cond(c) {
                    Some(true) => targets.first().map(|_| 0),
                    Some(false) => targets.get(1).map(|_| 1),
                    None => None,
                }
            });
            for (pos, (target, label)) in last.labeled_successors().into_iter().enumerate() {
                if folded.is_some_and(|keep| keep != pos) {
                    continue;
                }
                let is_back_edge = idx.get(target).map(|&ti| ti <= bi).unwrap_or(false);
                edges.push(CfgEdge {
                    from: blk.label.clone(),
                    to: target.to_string(),
                    label,
                    is_back_edge,
                });
            }
        }
    }
    edges
}

fn join_state_maps(
    a: &BTreeMap<String, OwnState>,
    b: &BTreeMap<String, OwnState>,
) -> BTreeMap<String, OwnState> {
    let mut out = BTreeMap::new();
    // On a path that skipped realloc, its argument retains its ordinary
    // state. Include that path when merging the failure snapshots.
    for (k, va) in a {
        if let Some(vb) = b.get(k).or_else(|| b.get(k.strip_prefix(BEFORE_REALLOC)?)) {
            out.insert(k.clone(), OwnState::join(va, vb));
        } else {
            out.insert(k.clone(), va.clone());
        }
    }
    for (k, vb) in b {
        if !out.contains_key(k) {
            let joined = k
                .strip_prefix(BEFORE_REALLOC)
                .and_then(|old| a.get(old))
                .map_or_else(|| vb.clone(), |va| OwnState::join(va, vb));
            out.insert(k.clone(), joined);
        }
    }
    out
}

/// Standard backward liveness analysis over the function's CFG.
/// Returns `live_after[block_idx][inst_idx]` = set of SSA registers live *strictly after* that instruction.
///
/// A `phi` operand is used on the edge from its predecessor: it is live at the end of that
/// predecessor, not at the start of the `phi`'s block. Otherwise a loop cursor
/// `%p = phi [%buf, %entry], [%q, %loop]` would make `%q` live throughout `%entry`.
fn compute_liveness(func: &Function, succs: &[Vec<usize>]) -> Vec<Vec<HashSet<String>>> {
    let n = func.blocks.len();
    let mut live_in: Vec<HashSet<String>> = vec![HashSet::new(); n];
    let mut live_out: Vec<HashSet<String>> = vec![HashSet::new(); n];

    // Registers each block's `phi`s read on the edge from a given predecessor label.
    let phi_uses_from = |si: usize, pred: &str| -> Vec<String> {
        func.blocks[si]
            .instructions
            .iter()
            .filter_map(|inst| match &inst.kind {
                InstKind::Phi { incoming, .. } => Some(incoming),
                _ => None,
            })
            .flatten()
            .filter(|(_, label)| label.trim_start_matches('%') == pred.trim_start_matches('%'))
            .flat_map(|(val, _)| val.starts_with('%').then(|| val.clone()))
            .collect()
    };

    // Precompute block-level use/def sets. `phi` operands are edge uses, handled below.
    let mut blk_use: Vec<HashSet<String>> = vec![HashSet::new(); n];
    let mut blk_def: Vec<HashSet<String>> = vec![HashSet::new(); n];
    for (bi, blk) in func.blocks.iter().enumerate() {
        for inst in &blk.instructions {
            if matches!(inst.kind, InstKind::Phi { .. }) {
                if let Some(res) = &inst.result {
                    blk_def[bi].insert(res.clone());
                }
                continue;
            }
            for u in inst.used_values() {
                if !blk_def[bi].contains(u) {
                    blk_use[bi].insert(u.to_string());
                }
            }
            if let Some(res) = &inst.result {
                blk_def[bi].insert(res.clone());
            }
        }
    }

    for _ in 0..(n * 8 + 8) {
        let mut changed = false;
        for bi in (0..n).rev() {
            let mut out = HashSet::new();
            for &si in &succs[bi] {
                out.extend(live_in[si].iter().cloned());
                out.extend(phi_uses_from(si, &func.blocks[bi].label));
            }
            let mut inn = blk_use[bi].clone();
            for v in &out {
                if !blk_def[bi].contains(v) {
                    inn.insert(v.clone());
                }
            }
            if out != live_out[bi] || inn != live_in[bi] {
                live_out[bi] = out;
                live_in[bi] = inn;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }

    // Walk backward within each block to compute exact `live_after` per instruction.
    let mut result = Vec::with_capacity(n);
    for (bi, blk) in func.blocks.iter().enumerate() {
        let m = blk.instructions.len();
        let mut per_inst: Vec<HashSet<String>> = vec![HashSet::new(); m];
        let mut cur = live_out[bi].clone();
        for ii in (0..m).rev() {
            per_inst[ii] = cur.clone();
            let inst = &blk.instructions[ii];
            if let Some(res) = &inst.result {
                cur.remove(res);
            }
            if matches!(inst.kind, InstKind::Phi { .. }) {
                continue;
            }
            for u in inst.used_values() {
                cur.insert(u.to_string());
            }
        }
        result.push(per_inst);
    }

    result
}
