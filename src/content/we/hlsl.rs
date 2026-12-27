//! Tradutor de shaders com regras de HLSL para GLSL estrito.
//!
//! O Wallpaper Engine compila os shaders como HLSL, que converte tipos sozinho: corta vetores maiores,
//! repete escalares, mistura inteiros e decimais. Aqui o código é pré-processado, analisado com inferência
//! de tipos e reescrito com todas as conversões explícitas, o que também uniformiza os drivers.

use anyhow::{bail, Context, Result};
use std::collections::{HashMap, HashSet};

// ---------------------------------------------------------------- tokens

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Id(String),
    Num(String),
    Op(&'static str),
}

const OPS: &[&str] = &[
    "<<=", ">>=", "++", "--", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "==", "!=", "<=", ">=", "&&", "||", "^^",
    "<<", ">>", "##", "+", "-", "*", "/", "%", "<", ">", "=", "!", "~", "&", "|", "^", "?", ":", ";", ",", ".", "(",
    ")", "[", "]", "{", "}", "#",
];

fn lex(line: &str) -> Vec<Tok> {
    let b = line.as_bytes();
    let mut out = vec![];
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c.is_ascii_alphabetic() || c == b'_' {
            let s = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            out.push(Tok::Id(line[s..i].into()));
        } else if c.is_ascii_digit() || (c == b'.' && b.get(i + 1).is_some_and(u8::is_ascii_digit)) {
            let s = i;
            let hex = line[i..].starts_with("0x") || line[i..].starts_with("0X");
            while i < b.len() {
                let exp = !hex && matches!(b[i], b'+' | b'-') && matches!(b[i - 1], b'e' | b'E');
                if b[i].is_ascii_alphanumeric() || b[i] == b'.' || exp {
                    i += 1;
                } else {
                    break;
                }
            }
            let n = &line[s..i];
            out.push(Tok::Num(if hex { n.into() } else { n.trim_end_matches(['f', 'F', 'h', 'H', 'l', 'L']).into() }));
        } else if let Some(op) = line.get(i..).and_then(|r| OPS.iter().find(|o| r.starts_with(**o))) {
            out.push(Tok::Op(op));
            i += op.len();
        } else {
            i += 1; // espaços e caracteres soltos, comuns em shaders de terceiros
        }
    }
    out
}

fn strip_comments(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    let mut it = src.chars().peekable();
    while let Some(c) = it.next() {
        match (c, it.peek()) {
            ('/', Some('/')) => {
                while it.peek().is_some_and(|c| *c != '\n') {
                    it.next();
                }
            }
            ('/', Some('*')) => {
                it.next();
                let mut last = ' ';
                for c in it.by_ref() {
                    if c == '\n' {
                        out.push('\n');
                    }
                    if last == '*' && c == '/' {
                        break;
                    }
                    last = c;
                }
                out.push(' ');
            }
            _ => out.push(c),
        }
    }
    out
}

// ---------------------------------------------------------------- pré-processador

#[derive(Clone)]
struct Macro {
    params: Option<Vec<String>>,
    body: Vec<Tok>,
}

struct Pre {
    macros: HashMap<String, Macro>,
}

impl Pre {
    fn expand(&self, toks: &[Tok], hidden: &HashSet<String>, depth: u32) -> Vec<Tok> {
        let mut out = vec![];
        let mut i = 0;
        while i < toks.len() {
            let Tok::Id(name) = &toks[i] else {
                out.push(toks[i].clone());
                i += 1;
                continue;
            };
            let m = match self.macros.get(name).filter(|_| depth < 64 && !hidden.contains(name)) {
                Some(m) => m,
                None => {
                    out.push(toks[i].clone());
                    i += 1;
                    continue;
                }
            };
            let mut inner = hidden.clone();
            inner.insert(name.clone());
            let body = match &m.params {
                None => {
                    i += 1;
                    m.body.clone()
                }
                Some(params) => {
                    if toks.get(i + 1) != Some(&Tok::Op("(")) {
                        out.push(toks[i].clone());
                        i += 1;
                        continue;
                    }
                    let (mut args, mut level, mut j) = (vec![vec![]], 0, i + 1);
                    while let Some(t) = toks.get(j) {
                        j += 1;
                        match t {
                            Tok::Op("(" | "[" | "{") => level += 1,
                            Tok::Op(")" | "]" | "}") => level -= 1,
                            Tok::Op(",") if level == 1 => {
                                args.push(vec![]);
                                continue;
                            }
                            _ => {}
                        }
                        if level == 0 {
                            break;
                        }
                        if !(level == 1 && j == i + 2) {
                            args.last_mut().unwrap().push(t.clone());
                        }
                    }
                    i = j;
                    let args: Vec<_> = args.iter().map(|a| self.expand(a, hidden, depth + 1)).collect();
                    m.body
                        .iter()
                        .flat_map(|t| match t {
                            Tok::Id(p) => match params.iter().position(|q| q == p) {
                                Some(k) => args.get(k).cloned().unwrap_or_default(),
                                None => vec![t.clone()],
                            },
                            t => vec![t.clone()],
                        })
                        .collect()
                }
            };
            out.extend(self.expand(&body, &inner, depth + 1));
        }
        out
    }

    /// Avalia `#if`. O que não for inteiro constante conta como falso, como no original.
    fn truth(&self, toks: &[Tok]) -> bool {
        let mut t = vec![];
        let mut i = 0;
        while i < toks.len() {
            if toks[i] == Tok::Id("defined".into()) {
                let par = toks.get(i + 1) == Some(&Tok::Op("("));
                let name = toks.get(i + 1 + par as usize);
                let on = matches!(name, Some(Tok::Id(n)) if self.macros.contains_key(n));
                t.push(Tok::Num((on as u8).to_string()));
                i += if par { 4 } else { 2 };
            } else {
                t.push(toks[i].clone());
                i += 1;
            }
        }
        let t = self.expand(&t, &HashSet::new(), 0);
        let mut p = 0;
        logic(&t, &mut p, 0).is_some_and(|v| v != 0.0 && p == t.len())
    }

    fn run(&mut self, src: &str) -> Vec<Tok> {
        let src = strip_comments(src).replace("\\\r\n", " ").replace("\\\n", " ");
        // (ativo, algum ramo já foi escolhido, o bloco de fora está ativo)
        let mut stack: Vec<(bool, bool, bool)> = vec![];
        let mut out = vec![];
        let mut pending: Vec<Tok> = vec![];
        for line in src.lines() {
            let on = stack.last().is_none_or(|s| s.0);
            let Some(dir) = line.trim_start().strip_prefix('#') else {
                if on {
                    pending.extend(lex(line));
                }
                continue;
            };
            out.extend(self.expand(&std::mem::take(&mut pending), &HashSet::new(), 0));
            let dir = dir.trim_start();
            let word = dir.split(|c: char| !c.is_ascii_alphabetic()).next().unwrap_or("");
            let rest = &dir[word.len()..];
            let name = || lex(rest).into_iter().find_map(|t| if let Tok::Id(n) = t { Some(n) } else { None });
            match word {
                "if" => {
                    let v = on && self.truth(&lex(rest));
                    stack.push((v, v, on));
                }
                "ifdef" | "ifndef" => {
                    let v = on && name().is_some_and(|n| self.macros.contains_key(&n)) == (word == "ifdef");
                    stack.push((v, v, on));
                }
                "elif" => {
                    if let Some((_, taken, outer)) = stack.pop() {
                        let v = outer && !taken && self.truth(&lex(rest));
                        stack.push((v, taken || v, outer));
                    }
                }
                "else" => {
                    if let Some((_, taken, outer)) = stack.pop() {
                        stack.push((outer && !taken, true, outer));
                    }
                }
                "endif" => drop(stack.pop()),
                "define" if on => {
                    let Some(n) = name() else { continue };
                    let after = rest.trim_start().get(n.len()..).unwrap_or("");
                    let m = match after.strip_prefix('(').and_then(|a| a.split_once(')')) {
                        Some((p, body)) => {
                            let p = p.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
                            Macro { params: Some(p), body: lex(body) }
                        }
                        None => Macro { params: None, body: lex(after) },
                    };
                    self.macros.insert(n, m);
                }
                "undef" if on => drop(name().and_then(|n| self.macros.remove(&n))),
                _ => {}
            }
        }
        out.extend(self.expand(&pending, &HashSet::new(), 0));
        out
    }
}

/// Expressões de `#if`, por precedência.
fn logic(t: &[Tok], p: &mut usize, min: u8) -> Option<f64> {
    let mut a = match t.get(*p)? {
        Tok::Op("!") => {
            *p += 1;
            (logic(t, p, 9)? == 0.0) as u8 as f64
        }
        Tok::Op("-") => {
            *p += 1;
            -logic(t, p, 9)?
        }
        Tok::Op("(") => {
            *p += 1;
            let v = logic(t, p, 0)?;
            *p += 1;
            v
        }
        Tok::Num(n) => {
            *p += 1;
            n.parse().ok()?
        }
        Tok::Id(_) => {
            *p += 1;
            0.0
        }
        _ => return None,
    };
    while let Some(Tok::Op(o)) = t.get(*p) {
        let prec = match *o {
            "||" => 1,
            "&&" => 2,
            "==" | "!=" => 3,
            "<" | ">" | "<=" | ">=" => 4,
            "+" | "-" => 5,
            "*" | "/" | "%" => 6,
            _ => break,
        };
        if prec < min {
            break;
        }
        *p += 1;
        let b = logic(t, p, prec + 1)?;
        let f = |v: bool| v as u8 as f64;
        a = match *o {
            "||" => f(a != 0.0 || b != 0.0),
            "&&" => f(a != 0.0 && b != 0.0),
            "==" => f(a == b),
            "!=" => f(a != b),
            "<" => f(a < b),
            ">" => f(a > b),
            "<=" => f(a <= b),
            ">=" => f(a >= b),
            "+" => a + b,
            "-" => a - b,
            "*" => a * b,
            "/" => (a / b).trunc(),
            _ => a % b,
        };
    }
    Some(a)
}

// ---------------------------------------------------------------- tipos

#[derive(Clone, Copy, Debug, PartialEq)]
enum Base {
    Float,
    Int,
    Bool,
    Sampler,
    Void,
    Unknown,
}
use Base::*;

/// `cols` > 1 indica matriz. `array` indica vetor de elementos deste tipo.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Ty {
    base: Base,
    size: u8,
    cols: u8,
    array: bool,
}

const fn ty(base: Base, size: u8) -> Ty {
    Ty { base, size, cols: 1, array: false }
}
const UNKNOWN: Ty = ty(Unknown, 1);

impl Ty {
    fn known(self) -> bool {
        !matches!(self.base, Unknown | Sampler | Void) && !self.array
    }
    fn matrix(self) -> bool {
        self.cols > 1
    }
    fn name(self) -> String {
        let n = self.size;
        match (self.base, n) {
            _ if self.matrix() => format!("mat{n}"),
            (Float, 1) => "float".into(),
            (Int, 1) => "int".into(),
            (Bool, 1) => "bool".into(),
            (Float, _) => format!("vec{n}"),
            (Int, _) => format!("ivec{n}"),
            (Bool, _) => format!("bvec{n}"),
            (Sampler, _) => "sampler2D".into(),
            _ => "void".into(),
        }
    }
}

fn type_of(name: &str) -> Option<Ty> {
    let size = |s: &str| s.parse::<u8>().ok().filter(|n| (2..=4).contains(n));
    let square = |s: &str| s.split_once('x').map_or_else(|| size(s), |(a, b)| size(a).filter(|_| a == b));
    Some(match name {
        "void" => ty(Void, 1),
        "float" | "half" | "double" => ty(Float, 1),
        "int" | "uint" => ty(Int, 1),
        "bool" => ty(Bool, 1),
        "sampler2D" => ty(Sampler, 1),
        n => {
            let (p, base) = [
                ("vec", Float), ("ivec", Int), ("uvec", Int), ("bvec", Bool), ("half", Float), ("int", Int),
                ("bool", Bool), ("uint", Int),
            ]
            .into_iter()
            .find(|(p, _)| n.strip_prefix(p).and_then(size).is_some())
            .or_else(|| ["mat", "float"].into_iter().find(|p| n.starts_with(p)).map(|p| (p, Float)))?;
            let rest = n.strip_prefix(p)?;
            if p == "mat" || rest.contains('x') {
                let s = square(rest)?;
                Ty { base: Float, size: s, cols: s, array: false }
            } else {
                ty(base, size(rest)?)
            }
        }
    })
}

/// Converte como o HLSL faria.
fn conv(e: String, from: Ty, to: Ty) -> String {
    if !from.known() || !to.known() || from == to || from.matrix() || to.matrix() {
        return e;
    }
    let (mut e, mut n) = (e, from.size);
    if to.size < n {
        e = format!("({e}).{}", &"xyzw"[..to.size as usize]);
        n = to.size;
    }
    if from.base != to.base || (n == 1 && to.size > 1) {
        return format!("{}({e})", to.name());
    }
    e
}

/// Tipo comum de uma operação entre vários valores.
fn common(list: &[Ty], floats: bool) -> Ty {
    let known = || list.iter().filter(|t| t.known());
    let size = known().map(|t| t.size).filter(|n| *n > 1).min().unwrap_or(1);
    let base = if floats || known().any(|t| t.base == Float) { Float } else { Int };
    ty(base, size)
}

// ---------------------------------------------------------------- tradução

struct Func {
    ret: Ty,
    /// Tipo e se o parâmetro é de saída
    params: Vec<(Ty, bool)>,
}

struct Parser {
    t: Vec<Tok>,
    p: usize,
    scopes: Vec<HashMap<String, (Ty, String)>>,
    funcs: HashMap<String, Vec<Func>>,
    out: String,
    vertex: bool,
    /// Tipo final de cada varying, o maior entre os dois estágios
    links: HashMap<String, Ty>,
    ret: Ty,
}

type Expr = (String, Ty);

const RESERVED: &[&str] = &[
    "sample", "input", "output", "buffer", "common", "half", "filter", "active", "texture", "mix", "lerp", "smooth",
    "flat", "layout", "patch", "partition", "resource", "shared", "coherent", "volatile", "restrict", "readonly",
    "writeonly", "precise", "subroutine", "invariant", "noise", "switch", "case", "default", "using", "template",
    "this", "goto", "inline", "public", "static", "extern", "external", "interface", "long", "short", "fixed",
    "unsigned", "superp", "namespace", "cast", "union", "enum", "typedef", "class", "asm",
];

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.t.get(self.p)
    }
    fn is(&self, op: &str) -> bool {
        matches!(self.peek(), Some(Tok::Op(o)) if *o == op)
    }
    fn eat(&mut self, op: &str) -> bool {
        let y = self.is(op);
        self.p += y as usize;
        y
    }
    fn need(&mut self, op: &str) -> Result<()> {
        if !self.eat(op) {
            let near: Vec<_> = self.t[self.p.saturating_sub(4)..self.t.len().min(self.p + 4)].iter().map(text).collect();
            bail!("esperado '{op}' perto de: {}", near.join(" "));
        }
        Ok(())
    }
    fn word(&self) -> Option<&str> {
        if let Some(Tok::Id(s)) = self.peek() { Some(s) } else { None }
    }
    fn eat_word(&mut self, w: &str) -> bool {
        let y = self.word() == Some(w);
        self.p += y as usize;
        y
    }
    fn ident(&mut self) -> Result<String> {
        let w = self.word().context("nome esperado")?.to_string();
        self.p += 1;
        Ok(w)
    }

    fn declare(&mut self, name: &str, t: Ty) -> String {
        let clash = RESERVED.contains(&name) || name.contains("__") || name.starts_with("gl_") || builtin(name);
        let out = if clash { format!("vv_{}", name.replace("__", "_")) } else { name.to_string() };
        self.scopes.last_mut().unwrap().insert(name.into(), (t, out.clone()));
        out
    }

    // ---- topo do arquivo

    fn file(&mut self) -> Result<()> {
        while self.p < self.t.len() {
            if self.eat(";") {
                continue;
            }
            if self.eat_word("precision") {
                while !self.eat(";") {
                    self.p += 1;
                    if self.p >= self.t.len() {
                        break;
                    }
                }
                continue;
            }
            if self.word() == Some("struct") {
                bail!("structs não são suportadas pelo tradutor");
            }
            self.top_level()?;
        }
        Ok(())
    }

    fn qualifiers(&mut self) -> Vec<String> {
        let mut q = vec![];
        while let Some(w) = self.word() {
            const ALL: &[&str] = &[
                "uniform", "varying", "attribute", "const", "in", "out", "inout", "static", "highp", "mediump", "lowp",
                "inline", "flat", "extern",
            ];
            if !ALL.contains(&w) {
                break;
            }
            q.push(w.to_string());
            self.p += 1;
        }
        q
    }

    fn top_level(&mut self) -> Result<()> {
        let q = self.qualifiers();
        let has = |s: &str| q.iter().any(|x| x == s);
        let word = self.ident()?;
        let t = type_of(&word).with_context(|| format!("tipo desconhecido: {word}"))?;
        let name = self.ident()?;
        if self.is("(") {
            return self.function(t, name);
        }
        let prefix = if has("uniform") {
            "uniform "
        } else if has("varying") {
            if self.vertex { "out " } else { "in " }
        } else if has("attribute") {
            "in "
        } else if has("const") {
            "const "
        } else {
            ""
        };
        if has("varying") {
            let mut name = name;
            loop {
                let size = self.array()?;
                let full = self.links.get(&name).copied().filter(|f| size.is_none() && f.base == t.base && f.size > t.size);
                self.out += &format!("{prefix}{} {name}{};\n", full.unwrap_or(t).name(), size.as_deref().unwrap_or(""));
                // Cada estágio só enxerga as componentes que declarou
                let seen = if full.is_some() { format!("{name}.{}", &"xyzw"[..t.size as usize]) } else { name.clone() };
                let t = Ty { array: size.is_some(), ..t };
                self.scopes[0].insert(name, (t, seen));
                if !self.eat(",") {
                    break;
                }
                name = self.ident()?;
            }
            return self.need(";");
        }
        self.p -= 1;
        let s = self.declarators(t, prefix)?;
        self.out += &s;
        self.out.push('\n');
        self.need(";")
    }

    fn array(&mut self) -> Result<Option<String>> {
        if !self.eat("[") {
            return Ok(None);
        }
        let s = if self.is("]") { String::new() } else { self.expr()?.0 };
        self.need("]")?;
        Ok(Some(format!("[{s}]")))
    }

    fn declarators(&mut self, t: Ty, prefix: &str) -> Result<String> {
        let mut parts = vec![];
        loop {
            let name = self.ident()?;
            let size = self.array()?;
            let full = Ty { array: size.is_some(), ..t };
            let mut init = String::new();
            if self.eat("=") {
                init = if self.is("{") {
                    self.p += 1;
                    let mut items = vec![];
                    while !self.eat("}") {
                        let (e, f) = self.assign()?;
                        items.push(conv(e, f, t));
                        self.eat(",");
                    }
                    format!(" = {}[]({})", t.name(), items.join(", "))
                } else {
                    let (e, f) = self.assign()?;
                    format!(" = {}", if full.array { e } else { conv(e, f, t) })
                };
            }
            let out = self.declare(&name, full);
            parts.push(format!("{prefix}{} {out}{}{init};", t.name(), size.unwrap_or_default()));
            if !self.eat(",") {
                break;
            }
        }
        Ok(parts.join(" "))
    }

    fn function(&mut self, ret: Ty, name: String) -> Result<()> {
        self.need("(")?;
        self.scopes.push(HashMap::new());
        let (mut params, mut list) = (vec![], vec![]);
        while !self.eat(")") {
            let q = self.qualifiers();
            let w = self.ident()?;
            let t = type_of(&w).with_context(|| format!("tipo desconhecido: {w}"))?;
            if t.base == Void {
                continue;
            }
            let n = if self.word().is_some() { self.ident()? } else { String::new() };
            let size = self.array()?;
            let t = Ty { array: size.is_some(), ..t };
            let out = q.iter().find(|q| *q == "out" || *q == "inout");
            let n = if n.is_empty() { n } else { self.declare(&n, t) };
            let mode = out.map(|q| format!("{q} ")).unwrap_or_default();
            params.push((t, out.is_some()));
            list.push(format!("{mode}{} {n}{}", Ty { array: false, ..t }.name(), size.unwrap_or_default()));
            self.eat(",");
        }
        let out_name = if name != "main" && (builtin(&name) || RESERVED.contains(&name.as_str()) || name.contains("__")) {
            format!("vv_{}", name.replace("__", "_"))
        } else {
            name.clone()
        };
        let known = self.funcs.entry(name).or_default();
        if !known.iter().any(|f| f.params == params) {
            known.push(Func { ret, params });
        }
        self.out += &format!("{} {out_name}({})", ret.name(), list.join(", "));
        if self.eat(";") {
            self.out += ";\n";
        } else {
            self.ret = ret;
            self.need("{")?;
            let body = self.block()?;
            self.out += &format!(" {body}\n");
        }
        self.scopes.pop();
        Ok(())
    }

    // ---- comandos

    fn block(&mut self) -> Result<String> {
        self.scopes.push(HashMap::new());
        let mut s = String::from("{\n");
        while !self.eat("}") {
            if self.p >= self.t.len() {
                bail!("bloco sem fechamento");
            }
            s += &self.statement()?;
            s.push('\n');
        }
        self.scopes.pop();
        Ok(s + "}")
    }

    fn condition(&mut self) -> Result<String> {
        self.need("(")?;
        let (e, t) = self.expr()?;
        self.need(")")?;
        Ok(conv(e, t, ty(Bool, 1)))
    }

    fn starts_type(&self) -> bool {
        matches!((self.peek(), self.t.get(self.p + 1)), (Some(Tok::Id(a)), Some(Tok::Id(_))) if type_of(a).is_some())
    }

    fn simple(&mut self) -> Result<String> {
        let start = self.p;
        let q = self.qualifiers();
        if self.starts_type() {
            let w = self.ident()?;
            let t = type_of(&w).unwrap();
            // Constantes locais podem depender de uniforms no original; só as inteiras precisam ser constantes
            let keep = q.iter().any(|q| q == "const") && t.base == Int && matches!(self.t.get(self.p + 2), Some(Tok::Num(_)));
            return self.declarators(t, if keep { "const " } else { "" });
        }
        self.p = start;
        Ok(format!("{};", self.expr()?.0))
    }

    fn statement(&mut self) -> Result<String> {
        if self.eat(";") {
            return Ok(";".into());
        }
        if self.eat("{") {
            return self.block();
        }
        while self.is("[") {
            // atributos de HLSL, como [unroll]
            while !self.eat("]") {
                self.p += 1;
                if self.p >= self.t.len() {
                    bail!("atributo sem fechamento");
                }
            }
        }
        match self.word() {
            Some("if") => {
                self.p += 1;
                let c = self.condition()?;
                let mut s = format!("if ({c}) {}", self.scoped()?);
                if self.eat_word("else") {
                    s += &format!(" else {}", self.scoped()?);
                }
                Ok(s)
            }
            Some("for") => {
                self.p += 1;
                self.need("(")?;
                self.scopes.push(HashMap::new());
                let init = if self.is(";") { ";".into() } else { self.simple()? };
                self.need(";")?;
                let cond = if self.is(";") {
                    String::new()
                } else {
                    let (e, t) = self.expr()?;
                    conv(e, t, ty(Bool, 1))
                };
                self.need(";")?;
                let step = if self.is(")") { String::new() } else { self.expr()?.0 };
                self.need(")")?;
                let body = self.scoped()?;
                self.scopes.pop();
                // Declarações múltiplas saem do cabeçalho do laço
                if init.matches(';').count() > 1 {
                    return Ok(format!("{{ {init} for (; {cond}; {step}) {body} }}"));
                }
                Ok(format!("for ({init} {cond}; {step}) {body}"))
            }
            Some("while") => {
                self.p += 1;
                let c = self.condition()?;
                Ok(format!("while ({c}) {}", self.scoped()?))
            }
            Some("do") => {
                self.p += 1;
                let body = self.scoped()?;
                if !self.eat_word("while") {
                    bail!("do sem while");
                }
                let c = self.condition()?;
                self.need(";")?;
                Ok(format!("do {body} while ({c});"))
            }
            Some("return") => {
                self.p += 1;
                if self.eat(";") {
                    return Ok("return;".into());
                }
                let (e, t) = self.expr()?;
                self.need(";")?;
                Ok(format!("return {};", conv(e, t, self.ret)))
            }
            Some(w @ ("break" | "continue" | "discard")) => {
                let s = format!("{w};");
                self.p += 1;
                self.need(";")?;
                Ok(s)
            }
            _ => {
                let s = self.simple()?;
                self.need(";")?;
                Ok(s)
            }
        }
    }

    fn scoped(&mut self) -> Result<String> {
        self.scopes.push(HashMap::new());
        let s = self.statement()?;
        self.scopes.pop();
        Ok(if s.starts_with('{') { s } else { format!("{{ {s} }}") })
    }

    // ---- expressões

    fn expr(&mut self) -> Result<Expr> {
        let mut a = self.assign()?;
        while self.eat(",") {
            let b = self.assign()?;
            a = (format!("{}, {}", a.0, b.0), b.1);
        }
        Ok(a)
    }

    fn assign(&mut self) -> Result<Expr> {
        let (l, lt) = self.ternary()?;
        let Some(Tok::Op(op @ ("=" | "+=" | "-=" | "*=" | "/=" | "%=" | "&=" | "|=" | "^=" | "<<=" | ">>="))) =
            self.peek().cloned()
        else {
            return Ok((l, lt));
        };
        self.p += 1;
        let (r, rt) = self.assign()?;
        if op == "=" || !lt.known() || !rt.known() || lt.matrix() || rt.matrix() {
            return Ok((format!("{l} {op} {}", if op == "=" { conv(r, rt, lt) } else { r }), lt));
        }
        // Inteiro com decimal, ou resto de decimais, precisa da forma por extenso
        if (lt.base == Int && rt.base == Float) || (op == "%=" && lt.base == Float) {
            let (e, t) = binary(&op[..op.len() - 1], (l.clone(), lt), (r, rt));
            return Ok((format!("{l} = {}", conv(e, t, lt)), lt));
        }
        let to = ty(lt.base, if rt.size == 1 { 1 } else { lt.size });
        Ok((format!("{l} {op} {}", conv(r, rt, to)), lt))
    }

    fn ternary(&mut self) -> Result<Expr> {
        let (c, ct) = self.binary(0)?;
        if !self.eat("?") {
            return Ok((c, ct));
        }
        let a = self.assign()?;
        self.need(":")?;
        let b = self.assign()?;
        let same = a.1 == b.1 || !a.1.known() || !b.1.known();
        let t = if same {
            if a.1.known() { a.1 } else { b.1 }
        } else if a.1.base == Bool && b.1.base == Bool {
            ty(Bool, a.1.size.min(b.1.size))
        } else {
            common(&[a.1, b.1], false)
        };
        let (a, b) = if same { (a.0, b.0) } else { (conv(a.0, a.1, t), conv(b.0, b.1, t)) };
        if ct.known() && ct.size > 1 {
            let (n, t) = (ct.size, ty(Float, ct.size));
            return Ok((format!("mix(vec{n}({b}), vec{n}({a}), {})", conv(c, ct, t)), t));
        }
        Ok((format!("({} ? {a} : {b})", conv(c, ct, ty(Bool, 1))), t))
    }

    fn binary(&mut self, min: u8) -> Result<Expr> {
        let mut a = self.unary()?;
        while let Some(Tok::Op(op)) = self.peek().cloned() {
            let prec = match op {
                "||" => 1,
                "^^" => 2,
                "&&" => 3,
                "|" => 4,
                "^" => 5,
                "&" => 6,
                "==" | "!=" => 7,
                "<" | ">" | "<=" | ">=" => 8,
                "<<" | ">>" => 9,
                "+" | "-" => 10,
                "*" | "/" | "%" => 11,
                _ => break,
            };
            if prec <= min {
                break;
            }
            self.p += 1;
            let b = self.binary(prec)?;
            a = binary(op, a, b);
        }
        Ok(a)
    }

    fn unary(&mut self) -> Result<Expr> {
        if let Some(Tok::Op(op @ ("-" | "+" | "!" | "~" | "++" | "--"))) = self.peek().cloned() {
            self.p += 1;
            let (e, t) = self.unary()?;
            return Ok(match op {
                "!" => (format!("(!{})", conv(e, t, ty(Bool, 1))), ty(Bool, 1)),
                "+" => (e, t),
                "-" if t.base == Bool => (format!("(-{})", conv(e, t, ty(Int, t.size))), ty(Int, t.size)),
                _ => (format!("({op}{e})"), t),
            });
        }
        self.postfix()
    }

    fn postfix(&mut self) -> Result<Expr> {
        let (mut e, mut t) = self.primary()?;
        loop {
            if self.eat(".") {
                let f = self.ident()?;
                let swizzle = f.len() <= 4 && f.chars().all(|c| "xyzwrgbastpq".contains(c));
                let n = f.len() as u8;
                (e, t) = if !t.known() || !swizzle || t.matrix() {
                    (format!("{e}.{f}"), if swizzle { ty(Float, n) } else { UNKNOWN })
                } else if t.size == 1 {
                    let to = ty(t.base, n);
                    (conv(e, t, to), to)
                } else {
                    (format!("{e}.{f}"), ty(t.base, n))
                };
            } else if self.eat("[") {
                let (i, it) = self.expr()?;
                self.need("]")?;
                e = format!("{e}[{}]", conv(i, it, ty(Int, 1)));
                t = if t.array {
                    Ty { array: false, ..t }
                } else if t.matrix() {
                    ty(t.base, t.size)
                } else if t.known() {
                    ty(t.base, 1)
                } else {
                    UNKNOWN
                };
            } else if self.is("++") || self.is("--") {
                e += if self.is("++") { "++" } else { "--" };
                self.p += 1;
            } else {
                return Ok((e, t));
            }
        }
    }

    fn primary(&mut self) -> Result<Expr> {
        match self.peek().cloned().context("expressão incompleta")? {
            Tok::Num(n) => {
                self.p += 1;
                let float = !n.starts_with("0x") && n.contains(['.', 'e', 'E']);
                Ok((n, ty(if float { Float } else { Int }, 1)))
            }
            Tok::Op("(") => {
                self.p += 1;
                // Conversão no estilo C: (float)x
                if let (Some(w), Some(Tok::Op(")"))) = (self.word().and_then(type_of), self.t.get(self.p + 1)) {
                    self.p += 2;
                    let (e, t) = self.unary()?;
                    return Ok((conv(e, t, w), w));
                }
                let (e, t) = self.expr()?;
                self.need(")")?;
                Ok((format!("({e})"), t))
            }
            Tok::Id(name) => {
                self.p += 1;
                if self.is("(") {
                    return self.call(name);
                }
                if matches!(name.as_str(), "true" | "false") {
                    return Ok((name, ty(Bool, 1)));
                }
                if let Some((t, out)) = self.scopes.iter().rev().find_map(|s| s.get(&name)) {
                    return Ok((out.clone(), *t));
                }
                Ok(match name.as_str() {
                    "gl_FragColor" => ("vvFragColor".into(), ty(Float, 4)),
                    "gl_Position" | "gl_FragCoord" => (name, ty(Float, 4)),
                    _ => (name, UNKNOWN),
                })
            }
            Tok::Op(o) => bail!("'{o}' inesperado"),
        }
    }

    fn call(&mut self, name: String) -> Result<Expr> {
        self.need("(")?;
        let mut args: Vec<Expr> = vec![];
        while !self.eat(")") {
            args.push(self.assign()?);
            if !self.eat(",") && !self.is(")") {
                self.need(")")?;
            }
        }
        if let Some(list) = self.funcs.get(&name) {
            let score = |f: &Func| -> i32 {
                f.params.iter().zip(&args).map(|((t, _), a)| if *t == a.1 { 0 } else { 1 + (t.size != a.1.size) as i32 * 2 }).sum()
            };
            if let Some(f) = list.iter().filter(|f| f.params.len() == args.len()).min_by_key(|f| score(f)) {
                let ret = f.ret;
                let a: Vec<String> = f
                    .params
                    .iter()
                    .zip(args)
                    .map(|((t, out), (e, from))| if *out { e } else { conv(e, from, *t) })
                    .collect();
                let clash = builtin(&name) || RESERVED.contains(&name.as_str()) || name.contains("__");
                let name = if clash { format!("vv_{}", name.replace("__", "_")) } else { name };
                return Ok((format!("{name}({})", a.join(", ")), ret));
            }
        }
        let cast = match name.as_str() {
            "CAST2" => Some("vec2"),
            "CAST3" => Some("vec3"),
            "CAST4" => Some("vec4"),
            "CAST3X3" => Some("mat3"),
            n => type_of(n).map(|_| n),
        };
        if let Some(t) = cast.and_then(type_of) {
            // O construtor do GLSL aceita misturar tamanhos, mas não sobra
            let mut left = t.size as i32 * t.cols as i32;
            let single = args.len() == 1;
            let a: Vec<String> = args
                .into_iter()
                .filter_map(|(e, f)| {
                    if single || !f.known() || f.matrix() {
                        return Some(e);
                    }
                    let n = (f.size as i32).min(left);
                    left -= n;
                    (n > 0).then(|| conv(e, f, ty(f.base, n as u8)))
                })
                .collect();
            return Ok((format!("{}({})", t.name(), a.join(", ")), t));
        }
        Ok(intrinsic(&name, args))
    }
}

fn text(t: &Tok) -> String {
    match t {
        Tok::Id(s) | Tok::Num(s) => s.clone(),
        Tok::Op(o) => o.to_string(),
    }
}

fn binary(op: &str, (a, at): Expr, (b, bt): Expr) -> Expr {
    let logical = ty(Bool, 1);
    if matches!(op, "&&" | "||" | "^^") {
        return (format!("({} {op} {})", conv(a, at, logical), conv(b, bt, logical)), logical);
    }
    let compare = matches!(op, "==" | "!=" | "<" | ">" | "<=" | ">=");
    if at.matrix() || bt.matrix() {
        let t = match (at.matrix(), bt.matrix()) {
            (true, false) if bt.size > 1 && op == "*" => ty(Float, at.size),
            (false, true) if at.size > 1 && op == "*" => ty(Float, bt.size),
            (true, _) => at,
            _ => bt,
        };
        let float = ty(Float, 1);
        let fix = |e: String, t: Ty| if t.known() && !t.matrix() && t.size == 1 { conv(e, t, float) } else { e };
        return (format!("({} {op} {})", fix(a, at), fix(b, bt)), t);
    }
    if !at.known() || !bt.known() {
        return (format!("({a} {op} {b})"), if compare { logical } else if at.known() { at } else { bt });
    }
    let t = if compare && at.base == Bool && bt.base == Bool { ty(Bool, at.size.min(bt.size)) } else { common(&[at, bt], false) };
    if compare {
        let (a, b) = (conv(a, at, t), conv(b, bt, t));
        if t.size == 1 {
            return (format!("({a} {op} {b})"), logical);
        }
        let f = match op {
            "==" => "equal",
            "!=" => "notEqual",
            "<" => "lessThan",
            ">" => "greaterThan",
            "<=" => "lessThanEqual",
            _ => "greaterThanEqual",
        };
        return (format!("{f}({a}, {b})"), ty(Bool, t.size));
    }
    // Escalar com vetor já é válido em GLSL; só o tipo-base precisa bater
    let keep = |e: String, f: Ty| if f.size == 1 { conv(e, f, ty(t.base, 1)) } else { conv(e, f, t) };
    let (a, b) = (keep(a, at), keep(b, bt));
    if op == "%" && t.base == Float {
        return (format!("({a} - {b} * trunc({a} / {b}))"), t);
    }
    (format!("({a} {op} {b})"), t)
}

/// Funções que recebem e devolvem o mesmo tipo decimal.
const SAME: &[&str] = &[
    "abs", "sign", "floor", "ceil", "fract", "frac", "sqrt", "exp", "exp2", "log", "log2", "log10", "sin", "cos", "tan",
    "asin", "acos", "sinh", "cosh", "tanh", "radians", "degrees", "normalize", "trunc", "round", "saturate", "ddx",
    "ddy", "dFdx", "dFdy", "fwidth", "inversesqrt", "rsqrt", "atan", "atan2", "min", "max", "mod", "fmod", "pow", "mix",
    "lerp", "clamp", "step", "smoothstep", "reflect", "refract", "faceforward",
];

fn builtin(name: &str) -> bool {
    const MORE: &[&str] = &[
        "mul", "dot", "cross", "length", "distance", "texture", "texSample2D", "texture2D", "textureLod", "texelFetch",
        "inverse", "transpose", "any", "all", "not", "equal", "lessThan", "greaterThan", "determinant", "main",
    ];
    SAME.contains(&name) || MORE.contains(&name)
}

fn intrinsic(name: &str, args: Vec<Expr>) -> Expr {
    let types: Vec<Ty> = args.iter().map(|a| a.1).collect();
    let join = |a: Vec<String>| a.join(", ");
    let raw = |args: Vec<Expr>| args.into_iter().map(|a| a.0).collect::<Vec<_>>();
    if SAME.contains(&name) && types.iter().all(|t| t.known() && !t.matrix()) {
        let t = common(&types, true);
        let mut a: Vec<String> = args.into_iter().map(|(e, f)| conv(e, f, t)).collect();
        let glsl = match name {
            "frac" => "fract",
            "lerp" => "mix",
            "rsqrt" => "inversesqrt",
            "atan2" => "atan",
            "ddx" => "dFdx",
            "ddy" => return (format!("(-dFdy({}))", a[0]), t),
            "saturate" => return (format!("clamp({}, 0.0, 1.0)", a[0]), t),
            "log10" => return (format!("(log2({}) * 0.301029995663981)", a[0]), t),
            // No HLSL o resto acompanha o sinal do dividendo
            "fmod" if a.len() == 2 => return (format!("({0} - {1} * trunc({0} / {1}))", a[0], a[1]), t),
            // Base negativa é indefinida em GLSL e aparece como manchas em alguns drivers
            "pow" if a.len() == 2 => {
                a[0] = format!("max({}, {}(0.0))", a[0], t.name());
                "pow"
            }
            n => n,
        };
        return (format!("{glsl}({})", join(a)), t);
    }
    match name {
        "dot" | "distance" | "length" => {
            let t = common(&types, true);
            let a = args.into_iter().map(|(e, f)| conv(e, f, t)).collect();
            (format!("{name}({})", join(a)), ty(Float, 1))
        }
        "cross" => {
            let t = ty(Float, 3);
            (format!("cross({})", join(args.into_iter().map(|(e, f)| conv(e, f, t)).collect())), t)
        }
        "mul" if args.len() == 2 => {
            let (b, a) = (args[1].clone(), args[0].clone());
            if !a.1.matrix() && !b.1.matrix() && a.1.size > 1 && b.1.size > 1 {
                return intrinsic("dot", vec![a, b]);
            }
            // Vetor maior ou menor que a matriz é ajustado, como no original
            let fit = |v: Expr, m: Ty| -> Expr {
                let n = m.size;
                match v.1 {
                    t if !t.known() || t.matrix() || t.size == n || t.size == 1 => v,
                    t if t.size > n => (conv(v.0, t, ty(Float, n)), ty(Float, n)),
                    t => (format!("vec{n}({}{})", v.0, ", 1.0".repeat((n - t.size) as usize)), ty(Float, n)),
                }
            };
            let (at, bt) = (a.1, b.1);
            let (a, b) = (if bt.matrix() { fit(a, bt) } else { a }, if at.matrix() { fit(b, at) } else { b });
            binary("*", b, a)
        }
        "texSample2D" | "texture" | "texture2D" | "texSample2DLod" | "textureLod" | "texture2DLod" | "tex2D" => {
            let f = if name.ends_with("Lod") { "textureLod" } else { "texture" };
            let want = [UNKNOWN, ty(Float, 2), ty(Float, 1)];
            let a = args.into_iter().zip(want).map(|((e, f), t)| conv(e, f, t)).collect();
            (format!("{f}({})", join(a)), ty(Float, 4))
        }
        "any" | "all" => {
            let a = args.into_iter().map(|(e, f)| conv(e, f, ty(Bool, f.size))).collect();
            (format!("{name}({})", join(a)), ty(Bool, 1))
        }
        "inverse" | "transpose" => {
            let t = types.first().copied().unwrap_or(UNKNOWN);
            (format!("{name}({})", join(raw(args))), t)
        }
        "texelFetch" => (format!("texelFetch({})", join(raw(args))), ty(Float, 4)),
        _ => (format!("{name}({})", join(raw(args))), UNKNOWN),
    }
}

// ---------------------------------------------------------------- entrada

/// Varyings declarados por um estágio, já com as condições avaliadas.
fn varyings(t: &[Tok]) -> HashMap<String, Ty> {
    t.windows(3)
        .filter_map(|w| match w {
            [Tok::Id(v), Tok::Id(t), Tok::Id(n)] if v == "varying" => Some((n.clone(), type_of(t)?)),
            _ => None,
        })
        .collect()
}

/// Traduz os dois estágios. `defines` são os recursos ligados pelo material.
pub fn translate(vert: &str, frag: &str, defines: &[(String, i64)]) -> Result<(String, String)> {
    let pre = |src: &str| {
        let mut macros: HashMap<String, Macro> = defines
            .iter()
            .map(|(k, v)| (k.clone(), Macro { params: None, body: lex(&v.to_string()) }))
            .collect();
        macros.insert("GLSL".into(), Macro { params: None, body: vec![Tok::Num("1".into())] });
        Pre { macros }.run(src)
    };
    let (vt, ft) = (pre(vert), pre(frag));
    let mut links = varyings(&vt);
    for (n, t) in varyings(&ft) {
        let e = links.entry(n).or_insert(t);
        if t.size > e.size {
            *e = t;
        }
    }
    let run = |t: Vec<Tok>, vertex: bool| -> Result<String> {
        let mut p = Parser {
            t,
            p: 0,
            scopes: vec![HashMap::new()],
            funcs: HashMap::new(),
            out: String::new(),
            vertex,
            links: links.clone(),
            ret: ty(Void, 1),
        };
        p.file()?;
        // Um varying que só o fragment shader declara leria lixo
        if vertex {
            let own = varyings(&p.t);
            let extra: Vec<_> = links.iter().filter(|(n, _)| !own.contains_key(*n)).collect();
            let decl: String = extra.iter().map(|(n, t)| format!("out {} {n};\n", t.name())).collect();
            p.out.insert_str(0, &decl);
        }
        Ok(p.out)
    };
    Ok((run(vt, true).context("vertex shader")?, run(ft, false).context("fragment shader")?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frag(src: &str) -> String {
        let s = format!("varying vec4 v_T;\nuniform sampler2D g_T;\nuniform vec4 u;\nuniform float k;\nvoid main() {{ {src} }}");
        translate("varying vec4 v_T; void main() { v_T = CAST4(0); }", &s, &[]).unwrap().1.replace(' ', "")
    }

    #[test]
    fn implicit_conversions() {
        assert!(frag("vec3 c = texSample2D(g_T, v_T);").contains("vec3c=(texture(g_T,(v_T).xy)).xyz;"));
        assert!(frag("vec3 c = k;").contains("vec3c=vec3(k);"));
        assert!(frag("vec2 a = u.xy * u;").contains("(u.xy*(u).xy)"));
        assert!(frag("float a = 1; a += 2;").contains("floata=float(1);\na+=float(2);"));
        assert!(frag("for (int i = k; i < k; i++) {}").contains("inti=int(k);(float(i)<k)"));
        assert!(frag("float m = 5.5 % 2;").contains("trunc(5.5/float(2))"));
        assert!(frag("float lerp = 1.0; float x = lerp;").contains("floatvv_lerp=1.0;\nfloatx=vv_lerp;"));
        assert!(frag("vec3 m = mix(u, vec3(1.0, 0, 0), k);").contains("mix((u).xyz,vec3(1.0,0,0),vec3(k))"));
        assert!(frag("if (k) u; gl_FragColor.rgb = k > 0.5 ? 1 : k;").contains("if(bool(k))"));
    }

    #[test]
    fn preprocessor() {
        let d = [("MASK".to_string(), 1), ("MODE".to_string(), 2)];
        let run = |s: &str| translate("", s, &d).unwrap().1;
        assert!(run("#if MASK && MODE == 2\nfloat a;\n#else\nfloat b;\n#endif").contains("float a;"));
        assert!(run("#if NADA\nfloat a;\n#elif defined(MASK)\nfloat b;\n#endif").contains("float b;"));
        assert!(run("#if u.x < u.y\nfloat a;\n#else\nfloat b;\n#endif").contains("float b;"));
        let m = run("#define SQ(x) ((x) * (x))\n#define P 2.0\nfloat f(float q) { return SQ(q + P); }");
        assert!(m.replace(' ', "").contains("(((q+2.0))*((q+2.0)))"), "{m}");
    }

    #[test]
    fn varyings_use_the_larger_type() {
        let (v, f) = translate(
            "varying vec2 v_T; void main() { v_T = CAST2(1.0); }",
            "varying vec4 v_T; void main() { gl_FragColor = v_T; }",
            &[],
        )
        .unwrap();
        assert!(v.contains("out vec4 v_T;") && v.contains("v_T.xy = "));
        assert!(f.contains("in vec4 v_T;"));
    }

    #[test]
    fn broken_code_is_an_error() {
        assert!(translate("", "void main() { vec2 a = (1.0; }", &[]).is_err());
        assert!(translate("", "void main() {", &[]).is_err());
    }
}
