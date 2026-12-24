//! Rustc-style diagnostics, JSON serialization, and Graphviz DOT output.

use std::collections::HashMap;

use crate::ast::Span;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
    /// Informational: the finding's code and span stay in the report (the `by-check` keys), but
    /// it does not count as a warning. W0001 demotes to this when the synthesized pointer is
    /// never used for a memory access in the function.
    Note,
}

impl Severity {
    pub fn as_str(&self) -> &'static str {
        match self {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Note => "note",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecondaryLabel {
    pub span: Span,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub code: &'static str,
    pub severity: Severity,
    pub function: String,
    pub message: String,
    pub primary_label: String,
    pub span: Span,
    pub secondary: Vec<SecondaryLabel>,
    pub help: Option<String>,
}

/// Summary of a pointer root discovered in a function (used for graph/UI display).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootSummary {
    pub name: String,
    pub kind: String,
    pub line: usize,
    pub final_state: String,
}

/// An ownership/borrow event inside a basic block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnershipEvent {
    pub block: String,
    pub line: usize,
    pub kind: String, // alloc | borrow_shared | borrow_mut | move | free | write | error
    pub root: String,
    pub reg: String,
    pub detail: String,
}

/// A directed CFG edge between basic blocks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CfgEdge {
    pub from: String,
    pub to: String,
    pub label: Option<String>,
    pub is_back_edge: bool,
}

/// CFG and ownership graph for a single function.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FunctionGraph {
    pub name: String,
    pub blocks: Vec<BlockNode>,
    pub edges: Vec<CfgEdge>,
    pub roots: Vec<RootSummary>,
    pub events: Vec<OwnershipEvent>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockNode {
    pub label: String,
    pub start_line: usize,
    pub inst_count: usize,
    pub has_error: bool,
    pub is_exit: bool,
    pub entry_state: Vec<String>,
    pub terminator: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckResult {
    pub file: String,
    pub functions_checked: usize,
    pub instructions_checked: usize,
    pub diagnostics: Vec<Diagnostic>,
    pub graphs: Vec<FunctionGraph>,
}

impl CheckResult {
    pub fn error_count(&self) -> usize {
        self.diagnostics
            .iter()
            .filter(|d| d.severity == Severity::Error)
            .count()
    }

    pub fn warning_count(&self) -> usize {
        self.diagnostics
            .iter()
            .filter(|d| d.severity == Severity::Warning)
            .count()
    }

    pub fn note_count(&self) -> usize {
        self.diagnostics
            .iter()
            .filter(|d| d.severity == Severity::Note)
            .count()
    }

    pub fn is_ok(&self) -> bool {
        self.error_count() == 0
    }
}

/// Render diagnostics in a rustc-inspired human- and LLM-readable format.
pub fn render_text(result: &CheckResult, color: bool) -> String {
    let mut out = String::new();
    let (red, yellow, blue, bold, reset) = if color {
        (
            "\x1b[1;31m",
            "\x1b[1;33m",
            "\x1b[1;34m",
            "\x1b[1m",
            "\x1b[0m",
        )
    } else {
        ("", "", "", "", "")
    };

    for diag in &result.diagnostics {
        let sev_color = match diag.severity {
            Severity::Error => red,
            Severity::Warning => yellow,
            // A note carries no alarm color: it is in the report for the record.
            Severity::Note => "",
        };
        out.push_str(&format!(
            "{sev_color}{}[{}]{reset}{bold}: {}{reset}\n",
            diag.severity.as_str(),
            diag.code,
            diag.message
        ));
        let line_width = diag
            .secondary
            .iter()
            .map(|s| s.span.line)
            .chain(std::iter::once(diag.span.line))
            .max()
            .unwrap_or(1)
            .to_string()
            .len()
            .max(2);

        let pad = " ".repeat(line_width);
        out.push_str(&format!(
            "{pad}{blue}-->{reset} {}:{}:{} (in {})\n",
            result.file, diag.span.line, diag.span.col, diag.function
        ));
        out.push_str(&format!("{pad} {blue}|{reset}\n"));

        // Print secondary spans that precede the primary span first.
        for sec in &diag.secondary {
            if sec.span.line < diag.span.line {
                render_span_line(
                    &mut out,
                    &sec.span,
                    &sec.message,
                    '-',
                    line_width,
                    blue,
                    blue,
                    reset,
                );
                out.push_str(&format!("{pad} {blue}|{reset}\n"));
            }
        }

        render_span_line(
            &mut out,
            &diag.span,
            &diag.primary_label,
            '^',
            line_width,
            blue,
            sev_color,
            reset,
        );

        for sec in &diag.secondary {
            if sec.span.line >= diag.span.line {
                out.push_str(&format!("{pad} {blue}|{reset}\n"));
                render_span_line(
                    &mut out,
                    &sec.span,
                    &sec.message,
                    '-',
                    line_width,
                    blue,
                    blue,
                    reset,
                );
            }
        }

        out.push_str(&format!("{pad} {blue}|{reset}\n"));
        if let Some(help) = &diag.help {
            out.push_str(&format!("{pad} {blue}={reset} {bold}help{reset}: {help}\n"));
        }
        out.push('\n');
    }

    if result.diagnostics.is_empty() {
        out.push_str(&format!(
            "borrIR: ok ({}: {} functions, {} instructions verified)\n",
            result.file, result.functions_checked, result.instructions_checked
        ));
    } else {
        out.push_str(&format!(
            "borrIR: {} error(s), {} warning(s){} in {}\n",
            result.error_count(),
            result.warning_count(),
            // Notes ride along only when there are any, so a clean run's summary is unchanged.
            if result.note_count() > 0 {
                format!(", {} note(s)", result.note_count())
            } else {
                String::new()
            },
            result.file
        ));
    }

    out
}

#[allow(clippy::too_many_arguments)]
fn render_span_line(
    out: &mut String,
    span: &Span,
    label: &str,
    marker: char,
    line_width: usize,
    gutter_color: &str,
    mark_color: &str,
    reset: &str,
) {
    let pad = " ".repeat(line_width);
    out.push_str(&format!(
        "{gutter_color}{:>width$} |{reset} {}\n",
        span.line,
        span.text,
        width = line_width
    ));
    let lead = " ".repeat(span.col.saturating_sub(1));
    let carets: String = std::iter::repeat_n(marker, span.len.max(1)).collect();
    out.push_str(&format!(
        "{pad} {gutter_color}|{reset} {lead}{mark_color}{carets} {label}{reset}\n"
    ));
}

/// Emit Graphviz DOT depicting each function's CFG, branch labels, and ownership transitions.
pub fn render_dot(result: &CheckResult) -> String {
    let mut out = String::new();
    out.push_str("digraph borrir {\n");
    out.push_str("  graph [rankdir=TB, bgcolor=\"transparent\", pad=\"0.25\", ranksep=\"0.42\", nodesep=\"0.38\", fontname=\"Helvetica\"];\n");
    out.push_str("  node [shape=box, style=\"rounded,filled\", fontname=\"Courier\", fontsize=10, margin=\"0.20,0.10\"];\n");
    out.push_str("  edge [arrowsize=0.7, fontname=\"Helvetica\", fontsize=9, color=\"#6a6a6a\", fontcolor=\"#6a6a6a\"];\n");

    for (fi, g) in result.graphs.iter().enumerate() {
        out.push_str(&format!("  subgraph cluster_{fi} {{\n"));
        out.push_str(&format!(
            "    label=\"{}\"; style=\"rounded,dashed\"; color=\"#9a9a9a\"; fontname=\"Courier\"; fontsize=11; margin=\"14\";\n",
            escape_dot(&g.name)
        ));

        for (bi, blk) in g.blocks.iter().enumerate() {
            let id = format!("f{fi}_b{bi}");
            let mut lines = vec![format!("{}: ({} inst)", blk.label, blk.inst_count)];
            if !blk.entry_state.is_empty() {
                lines.push(truncate_label(
                    &format!("in: {}", blk.entry_state.join(", ")),
                    36,
                ));
            }
            for ev in g.events.iter().filter(|e| e.block == blk.label) {
                lines.push(truncate_label(&format!("L{}: {}", ev.line, ev.detail), 36));
            }
            if let Some(term) = &blk.terminator {
                lines.push(truncate_label(&format!("-> {term}"), 36));
            }
            let (fill, border, penwidth) = if blk.has_error {
                ("#fde8e8", "#c94f4f", "1.8")
            } else if blk.is_exit {
                ("#e8f5e9", "#26733b", "1.3")
            } else {
                ("#eef2ff", "#4f6bed", "1.2")
            };
            out.push_str(&format!(
                "    {id} [label=\"{}\", fillcolor=\"{fill}\", color=\"{border}\", penwidth={penwidth}];\n",
                escape_dot(&(lines.join("\\l") + "\\l"))
            ));
        }

        let block_ids: HashMap<&str, usize> = g
            .blocks
            .iter()
            .enumerate()
            .map(|(bi, b)| (b.label.as_str(), bi))
            .collect();
        for edge in &g.edges {
            let (Some(&from), Some(&to)) = (
                block_ids.get(edge.from.as_str()),
                block_ids.get(edge.to.as_str()),
            ) else {
                continue;
            };
            let f = format!("f{fi}_b{from}");
            let t = format!("f{fi}_b{to}");
            let mut attrs = Vec::new();
            if let Some(lbl) = &edge.label {
                attrs.push(format!("label=\" {}\"", escape_dot(lbl)));
            }
            if edge.is_back_edge {
                attrs.push("style=dashed".to_string());
                attrs.push("color=\"#4f6bed\"".to_string());
                attrs.push("fontcolor=\"#4f6bed\"".to_string());
                attrs.push("constraint=false".to_string());
            } else if edge.label.as_deref() == Some("true") {
                attrs.push("color=\"#26733b\"".to_string());
                attrs.push("fontcolor=\"#26733b\"".to_string());
            } else if edge.label.as_deref() == Some("false") {
                attrs.push("color=\"#b37400\"".to_string());
                attrs.push("fontcolor=\"#b37400\"".to_string());
            }
            if attrs.is_empty() {
                out.push_str(&format!("    {f} -> {t};\n"));
            } else {
                out.push_str(&format!("    {f} -> {t} [{}];\n", attrs.join(", ")));
            }
        }

        out.push_str("  }\n");
    }

    out.push_str("}\n");
    out
}

fn truncate_label(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max.saturating_sub(3)).collect();
        out.push_str("...");
        out
    }
}

fn escape_dot(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace("\\\\l", "\\l")
}

/// Hand-rolled zero-dependency JSON serializer for CLI `--format json` and WASM bridge.
/// Minimal JSON writer for the result document.
///
/// It tracks whether the object or array being written already holds an element, so no call site
/// carries an "is this the first field?" flag — the only way a document could come out malformed.
struct JsonWriter {
    out: String,
    /// One entry per open container: does it already hold an element?
    open: Vec<bool>,
}

impl JsonWriter {
    fn new() -> Self {
        Self {
            out: String::new(),
            open: Vec::new(),
        }
    }

    fn finish(self) -> String {
        self.out
    }

    fn string(&mut self, key: &str, value: &str) {
        self.key(key);
        push_json_str(&mut self.out, value);
    }

    fn number(&mut self, key: &str, value: usize) {
        self.key(key);
        self.out.push_str(&value.to_string());
    }

    fn boolean(&mut self, key: &str, value: bool) {
        self.key(key);
        self.out.push_str(if value { "true" } else { "false" });
    }

    fn null(&mut self, key: &str) {
        self.key(key);
        self.out.push_str("null");
    }

    /// A span as `{line, col, len, text}`, the shape every diagnostic label uses.
    fn span(&mut self, key: &str, span: &Span) {
        self.begin_object(Some(key));
        self.number("line", span.line);
        self.number("col", span.col);
        self.number("len", span.len);
        self.string("text", &span.text);
        self.end_object();
    }

    /// `key` names the object/array when it is a field's value; `None` for an array element or
    /// the document root.
    fn begin_object(&mut self, key: Option<&str>) {
        self.begin('{', key);
    }

    fn begin_array(&mut self, key: Option<&str>) {
        self.begin('[', key);
    }

    fn end_object(&mut self) {
        self.end('}');
    }

    fn end_array(&mut self) {
        self.end(']');
    }

    fn key(&mut self, key: &str) {
        self.separator();
        push_json_str(&mut self.out, key);
        self.out.push(':');
    }

    fn begin(&mut self, bracket: char, key: Option<&str>) {
        match key {
            Some(key) => self.key(key),
            None => self.separator(),
        }
        self.out.push(bracket);
        self.open.push(true);
    }

    fn end(&mut self, bracket: char) {
        self.out.push(bracket);
        self.open.pop();
    }

    fn separator(&mut self) {
        if let Some(first) = self.open.last_mut() {
            if !*first {
                self.out.push(',');
            }
            *first = false;
        }
    }
}

/// The machine-readable result: the diagnostics, the CLI's text rendering, the Graphviz CFG, and
/// each pointer root's final state. The graph itself is `dot` — blocks, edges and events are not
/// duplicated here.
pub fn render_json(result: &CheckResult) -> String {
    let mut json = JsonWriter::new();
    json.begin_object(None);
    json.string("file", &result.file);
    json.boolean("ok", result.is_ok());
    json.number("functions_checked", result.functions_checked);
    json.number("instructions_checked", result.instructions_checked);
    json.number("error_count", result.error_count());
    json.number("warning_count", result.warning_count());
    json.number("note_count", result.note_count());
    json.string("text", &render_text(result, false));
    json.string("dot", &render_dot(result));

    json.begin_array(Some("diagnostics"));
    for diag in &result.diagnostics {
        json.begin_object(None);
        json.string("code", diag.code);
        json.string("severity", diag.severity.as_str());
        json.string("function", &diag.function);
        json.string("message", &diag.message);
        json.string("primary_label", &diag.primary_label);
        json.span("span", &diag.span);
        json.begin_array(Some("secondary"));
        for label in &diag.secondary {
            json.begin_object(None);
            json.string("message", &label.message);
            json.span("span", &label.span);
            json.end_object();
        }
        json.end_array();
        match &diag.help {
            Some(help) => json.string("help", help),
            None => json.null("help"),
        }
        json.end_object();
    }
    json.end_array();

    json.begin_array(Some("graphs"));
    for graph in &result.graphs {
        json.begin_object(None);
        json.string("name", &graph.name);
        json.begin_array(Some("roots"));
        for root in &graph.roots {
            json.begin_object(None);
            json.string("name", &root.name);
            json.string("kind", &root.kind);
            json.number("line", root.line);
            json.string("final_state", &root.final_state);
            json.end_object();
        }
        json.end_array();
        json.end_object();
    }
    json.end_array();

    json.end_object();
    json.finish()
}

fn push_json_str(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}
