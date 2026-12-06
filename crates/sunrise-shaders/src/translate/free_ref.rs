//! Scope-aware detection of undeclared free identifier references in a GLSL stage.

use super::scan::{Stage, is_ident, significant};

const MAX_DEPTH: usize = 256;

const DECLARATION_QUALIFIERS: [&str; 25] = [
    "const",
    "in",
    "out",
    "inout",
    "attribute",
    "varying",
    "uniform",
    "buffer",
    "shared",
    "centroid",
    "flat",
    "smooth",
    "noperspective",
    "patch",
    "sample",
    "invariant",
    "precise",
    "highp",
    "mediump",
    "lowp",
    "coherent",
    "volatile",
    "restrict",
    "readonly",
    "writeonly",
];

const CONTROL_KEYWORDS: [&str; 14] = [
    "if",
    "else",
    "for",
    "while",
    "do",
    "switch",
    "case",
    "default",
    "break",
    "continue",
    "return",
    "discard",
    "precision",
    "invariant",
];

impl Stage<'_> {
    /// Returns whether this stage has an undeclared free reference to `name`.
    pub(super) fn has_free_reference(&self, name: &str) -> bool {
        if self.globals.contains(name) || self.declared.contains(name) {
            return false;
        }
        tokens_have_free_reference(&self.tokens, name)
    }
}

/// Checks lexed stage tokens for a free reference to `name` outside members, declarations, and shadowed scopes.
pub(super) fn tokens_have_free_reference(tokens: &[&str], name: &str) -> bool {
    if !tokens.contains(&name) {
        return false;
    }
    let sig = significant_tokens(tokens);
    if !sig.contains(&name) {
        return false;
    }
    let mut walker = Walker {
        tokens: &sig,
        pos: 0,
        target: name,
        scopes: Vec::new(),
        found: false,
        depth: 0,
    };
    walker.parse_top_level();
    walker.found
}

/// Strips whitespace, comments, and `#` preprocessor directive lines from lexed tokens.
fn significant_tokens<'a>(tokens: &[&'a str]) -> Vec<&'a str> {
    let mut out = Vec::with_capacity(tokens.len());
    let mut i = 0;
    let mut line_start = true;
    while i < tokens.len() {
        let t = tokens[i];
        if !significant(t) {
            if t.contains('\n') {
                line_start = true;
            }
            i += 1;
            continue;
        }
        if line_start && t == "#" {
            i += 1;
            while i < tokens.len() {
                if tokens[i].contains('\n') && tokens.get(i.saturating_sub(1)) != Some(&"\\") {
                    line_start = true;
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }
        if t == "/" && tokens.get(i + 1) == Some(&"/") {
            i += 2;
            while i < tokens.len() && !tokens[i].contains('\n') {
                i += 1;
            }
            if i < tokens.len() {
                line_start = true;
                i += 1;
            }
            continue;
        }
        if t == "/" && tokens.get(i + 1) == Some(&"*") {
            i += 2;
            while i < tokens.len() {
                if tokens[i] == "*" && tokens.get(i + 1) == Some(&"/") {
                    i += 2;
                    break;
                }
                if tokens[i].contains('\n') {
                    line_start = true;
                }
                i += 1;
            }
            continue;
        }
        out.push(t);
        line_start = false;
        i += 1;
    }
    out
}

struct Walker<'a> {
    tokens: &'a [&'a str],
    pos: usize,
    target: &'a str,
    scopes: Vec<Vec<&'a str>>,
    found: bool,
    depth: usize,
}

impl<'a> Walker<'a> {
    fn peek(&self) -> Option<&'a str> {
        self.tokens.get(self.pos).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<&'a str> {
        self.tokens.get(self.pos + offset).copied()
    }

    fn bump(&mut self) -> Option<&'a str> {
        let tok = self.tokens.get(self.pos).copied()?;
        self.pos += 1;
        Some(tok)
    }

    fn is_shadowed(&self, name: &str) -> bool {
        self.scopes.iter().any(|scope| scope.contains(&name))
    }

    fn bind(&mut self, name: &'a str) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.push(name);
        }
    }

    fn check_ident_at(&mut self, at: usize) {
        let ident = self.tokens[at];
        if ident != self.target {
            return;
        }
        let prev = at.checked_sub(1).map(|p| self.tokens[p]);
        let next = self.tokens.get(at + 1).copied();
        if prev != Some(".") && next != Some("(") && !self.is_shadowed(ident) {
            self.found = true;
        }
    }

    fn skip_qualifiers(&mut self) {
        while let Some(t) = self.peek() {
            if self.found {
                return;
            }
            if t == "layout" {
                self.bump();
                self.skip_layout();
            } else if t == "subroutine" {
                self.bump();
                if self.peek() == Some("(") {
                    self.skip_balanced("(", ")");
                }
            } else if DECLARATION_QUALIFIERS.contains(&t) {
                self.bump();
            } else {
                break;
            }
        }
    }

    fn skip_layout(&mut self) {
        if self.peek() != Some("(") {
            return;
        }
        self.bump();
        let mut paren = 1usize;
        let mut in_value = false;
        while let Some(t) = self.peek() {
            if self.found {
                return;
            }
            match t {
                "(" => {
                    paren += 1;
                    self.bump();
                }
                ")" => {
                    paren -= 1;
                    self.bump();
                    if paren == 0 {
                        return;
                    }
                }
                "=" if paren == 1 => {
                    in_value = true;
                    self.bump();
                }
                "," if paren == 1 => {
                    in_value = false;
                    self.bump();
                }
                _ => {
                    if in_value && is_ident(t) {
                        self.check_ident_at(self.pos);
                    }
                    self.bump();
                }
            }
        }
    }

    fn skip_balanced(&mut self, open: &str, close: &str) {
        if self.peek() != Some(open) {
            return;
        }
        let mut level = 0usize;
        while let Some(t) = self.bump() {
            if t == open {
                level += 1;
            } else if t == close {
                level -= 1;
                if level == 0 {
                    return;
                }
            }
        }
    }

    fn skip_balanced_at(&self, mut k: usize, open: &str, close: &str) -> usize {
        if self.tokens.get(k) != Some(&open) {
            return k;
        }
        let mut level = 0usize;
        while let Some(&t) = self.tokens.get(k) {
            k += 1;
            if t == open {
                level += 1;
            } else if t == close {
                level -= 1;
                if level == 0 {
                    return k;
                }
            }
        }
        k
    }

    fn scan_brackets(&mut self) {
        while self.peek() == Some("[") && !self.found {
            self.bump();
            self.scan_expr_until(&["]"]);
            if self.peek() == Some("]") {
                self.bump();
            }
        }
    }

    fn scan_member_block(&mut self) {
        if self.peek() != Some("{") || self.depth >= MAX_DEPTH {
            return;
        }
        self.depth += 1;
        self.bump();
        while self.pos < self.tokens.len() && self.peek() != Some("}") && !self.found {
            let start = self.pos;
            if self.peek() == Some(";") {
                self.bump();
                continue;
            }
            self.skip_qualifiers();
            if self.peek() == Some("struct") {
                self.bump();
                if self.peek().is_some_and(is_ident) {
                    self.bump();
                }
                if self.peek() == Some("{") {
                    self.scan_member_block();
                }
            } else if self.peek().is_some_and(is_ident) {
                self.bump();
                self.scan_brackets();
            }
            while self.pos < self.tokens.len() && !self.found {
                if self.peek().is_some_and(is_ident) {
                    self.bump();
                    self.scan_brackets();
                }
                if self.peek() == Some(",") {
                    self.bump();
                } else {
                    break;
                }
            }
            while let Some(t) = self.peek() {
                if matches!(t, ";" | "}") {
                    break;
                }
                self.bump();
            }
            if self.peek() == Some(";") || self.pos == start {
                self.bump();
            }
        }
        if self.peek() == Some("}") {
            self.bump();
        }
        self.depth -= 1;
    }

    fn scan_expr_until(&mut self, stops: &[&str]) {
        let (mut paren, mut bracket, mut brace, mut ternary) = (0usize, 0usize, 0usize, 0usize);
        while let Some(t) = self.peek() {
            if self.found {
                return;
            }
            if paren == 0 && bracket == 0 && brace == 0 {
                if t == ":" && ternary > 0 {
                    ternary -= 1;
                    self.bump();
                    continue;
                }
                if stops.contains(&t) || matches!(t, "}" | ")" | "]") {
                    return;
                }
                if t == "?" {
                    ternary += 1;
                    self.bump();
                    continue;
                }
            }
            match t {
                "(" => paren += 1,
                ")" => paren = paren.saturating_sub(1),
                "[" => bracket += 1,
                "]" => bracket = bracket.saturating_sub(1),
                "{" => brace += 1,
                "}" => brace = brace.saturating_sub(1),
                _ if is_ident(t) => self.check_ident_at(self.pos),
                _ => {}
            }
            self.bump();
        }
    }

    fn parse_top_level(&mut self) {
        while self.pos < self.tokens.len() && !self.found {
            let start = self.pos;
            if self.peek() == Some(";") {
                self.bump();
                continue;
            }
            if matches!(self.peek(), Some("precision" | "invariant")) {
                while let Some(t) = self.bump() {
                    if t == ";" {
                        break;
                    }
                }
                continue;
            }
            self.skip_qualifiers();
            if self.peek() == Some(";") {
                self.bump();
                continue;
            }
            if self.peek() == Some("struct") {
                self.bump();
                if self.peek().is_some_and(is_ident) {
                    self.bump();
                }
                if self.peek() == Some("{") {
                    self.scan_member_block();
                }
                if self.peek() != Some(";") {
                    self.parse_declarators(false);
                }
                if self.peek() == Some(";") {
                    self.bump();
                }
                continue;
            }
            if self.peek().is_some_and(is_ident) && self.peek_at(1) == Some("{") {
                self.bump();
                self.scan_member_block();
                if self.peek().is_some_and(is_ident) {
                    self.bump();
                }
                self.scan_brackets();
                if self.peek() == Some(";") {
                    self.bump();
                }
                continue;
            }
            if self.peek().is_some_and(is_ident) {
                self.bump();
                self.scan_brackets();
                if self.peek().is_some_and(is_ident) && self.peek_at(1) == Some("(") {
                    self.bump();
                    self.bump();
                    let params = self.parse_params();
                    if self.peek() == Some(")") {
                        self.bump();
                    }
                    if self.peek() == Some("{") {
                        self.scopes.push(params);
                        self.parse_block();
                        self.scopes.pop();
                    } else if self.peek() == Some(";") {
                        self.bump();
                    }
                    continue;
                }
                self.parse_declarators(false);
                if self.peek() == Some(";") {
                    self.bump();
                }
                continue;
            }
            if self.pos == start {
                self.bump();
            }
        }
    }

    fn parse_params(&mut self) -> Vec<&'a str> {
        let mut params = Vec::new();
        while self.pos < self.tokens.len() && self.peek() != Some(")") && !self.found {
            let start = self.pos;
            self.skip_qualifiers();
            if self.peek() == Some(")") {
                break;
            }
            if self.peek().is_some_and(is_ident) {
                self.bump();
                self.scan_brackets();
                if self.peek().is_some_and(is_ident) {
                    let param = self.bump().unwrap();
                    params.push(param);
                    self.scan_brackets();
                }
            }
            let mut paren = 0usize;
            while let Some(t) = self.peek() {
                if paren == 0 && matches!(t, "," | ")") {
                    break;
                }
                match t {
                    "(" => paren += 1,
                    ")" => paren = paren.saturating_sub(1),
                    _ => {}
                }
                self.bump();
            }
            if self.peek() == Some(",") || self.pos == start {
                self.bump();
            }
        }
        params
    }

    fn parse_declarators(&mut self, bind_local: bool) {
        while self.pos < self.tokens.len() && !self.found {
            let start = self.pos;
            if self.peek().is_some_and(is_ident) {
                let name = self.bump().unwrap();
                self.scan_brackets();
                if self.peek() == Some("=") {
                    self.bump();
                    // GLSL 4.60 §4.2.2: a declarator's initializer is evaluated before its name enters scope.
                    self.scan_expr_until(&[",", ";", ")"]);
                }
                if bind_local {
                    self.bind(name);
                }
            }
            if self.peek() == Some(",") {
                self.bump();
            } else if matches!(self.peek(), Some(";" | ")" | "}")) || self.pos == start {
                break;
            }
        }
    }

    fn starts_local_decl(&self) -> bool {
        let mut k = self.pos;
        while let Some(&t) = self.tokens.get(k) {
            if t == "layout" {
                k = self.skip_balanced_at(k + 1, "(", ")");
            } else if t == "subroutine" {
                k += 1;
                if self.tokens.get(k) == Some(&"(") {
                    k = self.skip_balanced_at(k, "(", ")");
                }
            } else if DECLARATION_QUALIFIERS.contains(&t) {
                k += 1;
            } else {
                break;
            }
        }
        if self.tokens.get(k) == Some(&"struct") {
            return true;
        }
        let Some(&ty) = self.tokens.get(k) else {
            return false;
        };
        if !is_ident(ty) || CONTROL_KEYWORDS.contains(&ty) {
            return false;
        }
        k += 1;
        while self.tokens.get(k) == Some(&"[") {
            k = self.skip_balanced_at(k, "[", "]");
        }
        let Some(&name) = self.tokens.get(k) else {
            return false;
        };
        if !is_ident(name) || CONTROL_KEYWORDS.contains(&name) {
            return false;
        }
        matches!(
            self.tokens.get(k + 1).copied(),
            Some(";" | "=" | "," | "[" | ")")
        )
    }

    fn parse_local_decl(&mut self) {
        self.skip_qualifiers();
        if self.peek() == Some("struct") {
            self.bump();
            if self.peek().is_some_and(is_ident) {
                self.bump();
            }
            if self.peek() == Some("{") {
                self.scan_member_block();
            }
            if !matches!(self.peek(), Some(";" | ")")) {
                self.parse_declarators(true);
            }
        } else if self.peek().is_some_and(is_ident) {
            self.bump();
            self.scan_brackets();
            self.parse_declarators(true);
        }
        if self.peek() == Some(";") {
            self.bump();
        }
    }

    fn parse_block(&mut self) {
        if self.peek() != Some("{") || self.depth >= MAX_DEPTH {
            return;
        }
        self.depth += 1;
        self.bump();
        self.scopes.push(Vec::new());
        while self.pos < self.tokens.len() && self.peek() != Some("}") && !self.found {
            let start = self.pos;
            self.parse_statement();
            if self.pos == start {
                self.bump();
            }
        }
        if self.peek() == Some("}") {
            self.bump();
        }
        self.scopes.pop();
        self.depth -= 1;
    }

    fn parse_statement(&mut self) {
        if self.found || self.depth >= MAX_DEPTH {
            return;
        }
        self.depth += 1;
        match self.peek() {
            None | Some("}") => {}
            Some(";") => {
                self.bump();
            }
            Some("{") => self.parse_block(),
            Some("if") => {
                self.bump();
                if self.peek() == Some("(") {
                    self.bump();
                    self.scan_expr_until(&[")"]);
                    if self.peek() == Some(")") {
                        self.bump();
                    }
                }
                self.scopes.push(Vec::new());
                self.parse_statement();
                self.scopes.pop();
                if self.peek() == Some("else") {
                    self.bump();
                    self.scopes.push(Vec::new());
                    self.parse_statement();
                    self.scopes.pop();
                }
            }
            Some("for") => {
                self.bump();
                self.scopes.push(Vec::new());
                if self.peek() == Some("(") {
                    self.bump();
                    if self.peek() == Some(";") {
                        self.bump();
                    } else if self.starts_local_decl() {
                        self.parse_local_decl();
                    } else {
                        self.scan_expr_until(&[";"]);
                        if self.peek() == Some(";") {
                            self.bump();
                        }
                    }
                    if self.peek() == Some(";") {
                        self.bump();
                    } else if self.starts_local_decl() {
                        self.parse_local_decl();
                    } else {
                        self.scan_expr_until(&[";"]);
                        if self.peek() == Some(";") {
                            self.bump();
                        }
                    }
                    self.scan_expr_until(&[")"]);
                    if self.peek() == Some(")") {
                        self.bump();
                    }
                }
                self.parse_statement();
                self.scopes.pop();
            }
            Some("while") => {
                self.bump();
                self.scopes.push(Vec::new());
                if self.peek() == Some("(") {
                    self.bump();
                    if self.starts_local_decl() {
                        self.parse_local_decl();
                    } else {
                        self.scan_expr_until(&[")"]);
                    }
                    if self.peek() == Some(")") {
                        self.bump();
                    }
                }
                self.parse_statement();
                self.scopes.pop();
            }
            Some("do") => {
                self.bump();
                self.scopes.push(Vec::new());
                self.parse_statement();
                self.scopes.pop();
                if self.peek() == Some("while") {
                    self.bump();
                    if self.peek() == Some("(") {
                        self.bump();
                        self.scan_expr_until(&[")"]);
                        if self.peek() == Some(")") {
                            self.bump();
                        }
                    }
                }
                if self.peek() == Some(";") {
                    self.bump();
                }
            }
            Some("switch") => {
                self.bump();
                if self.peek() == Some("(") {
                    self.bump();
                    self.scan_expr_until(&[")"]);
                    if self.peek() == Some(")") {
                        self.bump();
                    }
                }
                self.parse_statement();
            }
            Some("case") => {
                self.bump();
                self.scan_expr_until(&[":"]);
                if self.peek() == Some(":") {
                    self.bump();
                }
            }
            Some("default") => {
                self.bump();
                if self.peek() == Some(":") {
                    self.bump();
                }
            }
            Some("return") => {
                self.bump();
                self.scan_expr_until(&[";"]);
                if self.peek() == Some(";") {
                    self.bump();
                }
            }
            Some("break" | "continue" | "discard" | "precision") => {
                self.scan_expr_until(&[";"]);
                if self.peek() == Some(";") {
                    self.bump();
                }
            }
            _ if self.starts_local_decl() => self.parse_local_decl(),
            _ => {
                let start = self.pos;
                self.scan_expr_until(&[";"]);
                if self.peek() == Some(";") || self.pos == start {
                    self.bump();
                }
            }
        }
        self.depth -= 1;
    }
}

#[cfg(test)]
mod tests {
    use super::tokens_have_free_reference;
    use crate::macros::lex;

    fn has_free(code: &str) -> bool {
        tokens_have_free_reference(&lex(code), "dhMaterialId")
    }

    #[test]
    fn ignores_struct_members_block_members_comments_and_directives() {
        assert!(!has_free(
            "struct Material { int dhMaterialId; };\n\
             void main() { Material m; m.dhMaterialId = 1; float x = float(m.dhMaterialId); }"
        ));
        assert!(!has_free(
            "uniform Block { int dhMaterialId; } blk;\n\
             void main() { float x = float(blk.dhMaterialId); }"
        ));
        assert!(!has_free(
            "// dhMaterialId\n/* dhMaterialId */\n#pragma dhMaterialId\nvoid main() {}"
        ));
    }

    #[test]
    fn ignores_parameters_and_scoped_locals() {
        assert!(!has_free(
            "int f(int dhMaterialId) { return dhMaterialId; }\nvoid main() { int x = f(1); }"
        ));
        assert!(!has_free("int f(int[2] dhMaterialId);\nvoid main() {}"));
        assert!(!has_free(
            "void main() { int dhMaterialId = 1; int y = dhMaterialId; }"
        ));
        assert!(!has_free(
            "void main() { int a = 1, dhMaterialId = 2; int y = dhMaterialId; }"
        ));
        assert!(!has_free(
            "void main() { for (int dhMaterialId = 0; dhMaterialId < 2; dhMaterialId++) {} }"
        ));
        assert!(!has_free(
            "void main() { int s = 0; for (int dhMaterialId = 0; dhMaterialId < 2; dhMaterialId++) s += dhMaterialId; }"
        ));
    }

    #[test]
    fn detects_genuine_free_references_across_scopes() {
        assert!(has_free("void main() { int x = dhMaterialId; }"));
        assert!(has_free(
            "void main() { int dhMaterialId = dhMaterialId + 1; }"
        ));
        assert!(has_free(
            "void main() { { int dhMaterialId = 1; } int x = dhMaterialId; }"
        ));
        assert!(has_free(
            "void main() { for (int dhMaterialId = 0; dhMaterialId < 2; dhMaterialId++) {} int x = dhMaterialId; }"
        ));
        assert!(has_free(
            "int f(int dhMaterialId);\nvoid main() { int x = dhMaterialId; }"
        ));
        assert!(has_free(
            "int f(int dhMaterialId) { return dhMaterialId; }\nvoid main() { int x = f(dhMaterialId); }"
        ));
        assert!(has_free("int x = dhMaterialId;\nvoid main() {}"));
    }
}
