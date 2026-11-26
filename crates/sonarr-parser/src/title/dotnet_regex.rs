//! A small backtracking regex engine with .NET `System.Text.RegularExpressions`
//! semantics, for the subset of syntax used by upstream's parser patterns.
//!
//! The Rust `regex` crate (and `fancy-regex`) cannot run upstream's patterns
//! unchanged: they rely on variable-length lookbehind (`(?<!\d+)`), named
//! backreferences (`\k<sep>`) and, most importantly, .NET's *capture
//! history* (`Group.Captures`), which upstream uses to collect every episode
//! number matched by a repeated group. This engine supports exactly that:
//!
//! - literals, `.`, `^`, `$`, `\b`, `\B`, classes (`[...]`, `\d`, `\w`, `\s`
//!   and negations, `\uXXXX`),
//! - groups: capturing, named (`(?<n>..)`, `(?'n'..)`), non-capturing,
//!   atomic (`(?>..)`), lookahead and (variable-length) lookbehind,
//! - greedy and lazy quantifiers (`*`, `+`, `?`, `{n}`, `{n,}`, `{n,m}`),
//! - backreferences by name or number,
//! - the `IgnoreCase` option,
//! - every capture of every group, in match order, as .NET records them.
//!
//! Positions are `char` indices into the input (upstream works in UTF-16 code
//! units; the two agree for everything outside the astral planes).

use std::collections::HashMap;
use std::sync::LazyLock;

/// Upper bound on matcher steps per match attempt, to stop pathological
/// backtracking from hanging the caller. Upstream has no such limit, but no
/// real title gets close to it.
const STEP_LIMIT: usize = 2_000_000;

/// Error returned when a pattern cannot be compiled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatternError(pub String);

impl std::fmt::Display for PatternError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "invalid pattern: {}", self.0)
    }
}

impl std::error::Error for PatternError {}

#[derive(Debug, Clone)]
enum ClassItem {
    Char(char),
    Range(char, char),
    Digit(bool),
    Word(bool),
    Space(bool),
}

#[derive(Debug, Clone)]
struct Class {
    negated: bool,
    items: Vec<ClassItem>,
}

#[derive(Debug, Clone)]
enum Node {
    Empty,
    Char(char),
    Any,
    Class(Class),
    Start,
    End,
    WordBoundary(bool),
    Group(Option<usize>, Box<Node>),
    Concat(Vec<Node>),
    Alt(Vec<Node>),
    Repeat {
        node: Box<Node>,
        min: usize,
        max: Option<usize>,
        greedy: bool,
    },
    Look {
        ahead: bool,
        negate: bool,
        node: Box<Node>,
    },
    Atomic(Box<Node>),
    Backref(usize),
    /// Unresolved named backreference, resolved after parsing.
    NamedBackref(String),
}

/// A compiled pattern.
#[derive(Debug, Clone)]
pub struct Regex {
    root: Node,
    ignore_case: bool,
    names: HashMap<String, usize>,
    slots: usize,
    anchored: bool,
}

/// One match of a [`Regex`], with every capture of every group.
#[derive(Debug, Clone)]
pub struct Match<'r, 't> {
    re: &'r Regex,
    text: &'t [char],
    caps: Vec<Vec<(usize, usize)>>,
}

/// One group of a [`Match`].
#[derive(Debug, Clone, Copy)]
pub struct Group<'t, 'c> {
    text: &'t [char],
    caps: &'c [(usize, usize)],
}

impl<'t> Group<'t, '_> {
    /// `true` when the group captured at least once (`Group.Success`).
    pub fn success(&self) -> bool {
        !self.caps.is_empty()
    }

    /// The last capture's text, or `""` (`Group.Value`).
    pub fn value(&self) -> String {
        self.caps
            .last()
            .map(|&(s, e)| self.text[s..e].iter().collect())
            .unwrap_or_default()
    }

    /// Start index of the last capture, or 0 (`Group.Index`).
    pub fn index(&self) -> usize {
        self.caps.last().map(|&(s, _)| s).unwrap_or(0)
    }

    /// End index of the last capture, or 0 (`Group.Index + Group.Length`).
    pub fn end_index(&self) -> usize {
        self.caps.last().map(|&(_, e)| e).unwrap_or(0)
    }

    /// All captures in order (`Group.Captures`).
    pub fn captures(&self) -> Vec<Capture> {
        self.caps
            .iter()
            .map(|&(s, e)| Capture {
                value: self.text[s..e].iter().collect(),
                start: s,
                end: e,
            })
            .collect()
    }
}

/// One capture of a group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Capture {
    pub value: String,
    pub start: usize,
    pub end: usize,
}

const EMPTY: &[(usize, usize)] = &[];

impl<'r, 't> Match<'r, 't> {
    /// The named group (an empty, unsuccessful group when the name is unknown).
    pub fn name(&self, name: &str) -> Group<'t, '_> {
        let caps = self
            .re
            .names
            .get(name)
            .and_then(|&slot| self.caps.get(slot))
            .map(Vec::as_slice)
            .unwrap_or(EMPTY);
        Group {
            text: self.text,
            caps,
        }
    }

    /// The numbered group (0 is the whole match).
    pub fn get(&self, index: usize) -> Group<'t, '_> {
        let caps = self.caps.get(index).map(Vec::as_slice).unwrap_or(EMPTY);
        Group {
            text: self.text,
            caps,
        }
    }

    pub fn start(&self) -> usize {
        self.get(0).index()
    }

    pub fn end(&self) -> usize {
        self.get(0).end_index()
    }

    /// The whole match's text.
    pub fn as_string(&self) -> String {
        self.get(0).value()
    }
}

struct State {
    caps: Vec<Vec<(usize, usize)>>,
    steps: usize,
    aborted: bool,
}

impl State {
    fn snapshot(&self) -> Vec<usize> {
        self.caps.iter().map(Vec::len).collect()
    }

    fn restore(&mut self, snap: &[usize]) {
        for (cap, &len) in self.caps.iter_mut().zip(snap) {
            cap.truncate(len);
        }
    }
}

type Cont<'a> = &'a mut dyn FnMut(usize, &mut State) -> bool;

impl Regex {
    /// Compiles a pattern with case-sensitive matching.
    pub fn new(pattern: &str) -> Result<Regex, PatternError> {
        Self::with_options(pattern, false)
    }

    /// Compiles a pattern with .NET `RegexOptions.IgnoreCase`.
    pub fn new_ignore_case(pattern: &str) -> Result<Regex, PatternError> {
        Self::with_options(pattern, true)
    }

    pub fn with_options(pattern: &str, ignore_case: bool) -> Result<Regex, PatternError> {
        let mut parser = PatternParser::new(pattern);
        let mut root = parser.parse_alt()?;
        if parser.pos < parser.chars.len() {
            return Err(PatternError(format!(
                "unexpected ')' at {} in {pattern}",
                parser.pos
            )));
        }
        // .NET numbering: unnamed groups first, then named groups in order
        // of first appearance.
        let unnamed = parser.unnamed;
        let mut names = HashMap::new();
        let mut next = unnamed + 1;
        for name in &parser.named_order {
            if let Ok(num) = name.parse::<usize>() {
                names.insert(name.clone(), num);
            } else {
                names.insert(name.clone(), next);
                next += 1;
            }
        }
        let slots = next.max(parser.max_explicit_number + 1);
        assign_named(&mut root, &parser.named_order, &names);
        resolve(&mut root, &names)?;
        let anchored = match &root {
            Node::Concat(nodes) => matches!(nodes.first(), Some(Node::Start)),
            Node::Start => true,
            _ => false,
        };
        Ok(Regex {
            root,
            ignore_case,
            names,
            slots,
            anchored,
        })
    }

    /// `Regex.IsMatch`.
    pub fn is_match(&self, text: &str) -> bool {
        let chars: Vec<char> = text.chars().collect();
        self.find_at(&chars, 0).is_some()
    }

    /// `Regex.Match`: the first match.
    pub fn captures<'r, 't>(&'r self, chars: &'t [char]) -> Option<Match<'r, 't>> {
        self.find_at(chars, 0)
    }

    /// `Regex.Matches`: all non-overlapping matches.
    pub fn captures_all<'r, 't>(&'r self, chars: &'t [char]) -> Vec<Match<'r, 't>> {
        let mut out = Vec::new();
        let mut pos = 0;
        while pos <= chars.len() {
            match self.find_at(chars, pos) {
                Some(m) => {
                    let (s, e) = (m.start(), m.end());
                    out.push(m);
                    pos = if e == s { e + 1 } else { e };
                }
                None => break,
            }
        }
        out
    }

    fn find_at<'r, 't>(&'r self, chars: &'t [char], from: usize) -> Option<Match<'r, 't>> {
        let last_start = if self.anchored { 0 } else { chars.len() };
        let mut start = from;
        while start <= last_start {
            let mut st = State {
                caps: vec![Vec::new(); self.slots],
                steps: 0,
                aborted: false,
            };
            let mut end = None;
            let ok = self.m(&self.root, chars, start, &mut st, &mut |p, _| {
                end = Some(p);
                true
            });
            if st.aborted {
                return None;
            }
            if ok {
                if let Some(e) = end {
                    st.caps[0] = vec![(start, e)];
                    return Some(Match {
                        re: self,
                        text: chars,
                        caps: st.caps,
                    });
                }
            }
            start += 1;
        }
        None
    }

    /// `Regex.Replace` with a replacement pattern (`$1`, `${name}`, `$$`).
    pub fn replace_all(&self, text: &str, replacement: &str) -> String {
        self.replace_all_with(text, |m| expand(m, replacement))
    }

    /// `Regex.Replace` with a `MatchEvaluator`.
    pub fn replace_all_with<F>(&self, text: &str, mut f: F) -> String
    where
        F: FnMut(&Match<'_, '_>) -> String,
    {
        let chars: Vec<char> = text.chars().collect();
        let matches = self.captures_all(&chars);
        if matches.is_empty() {
            return text.to_string();
        }
        let mut out = String::with_capacity(text.len());
        let mut last = 0;
        for m in &matches {
            out.extend(&chars[last..m.start()]);
            out.push_str(&f(m));
            last = m.end();
        }
        out.extend(&chars[last..]);
        out
    }

    fn eq_char(&self, a: char, b: char) -> bool {
        a == b || (self.ignore_case && fold(a) == fold(b))
    }

    fn class_matches(&self, class: &Class, c: char) -> bool {
        let hit = class_contains(class, c)
            || (self.ignore_case && {
                let l = fold(c);
                let u = upper(c);
                (l != c && class_contains(class, l)) || (u != c && class_contains(class, u))
            });
        hit != class.negated
    }

    /// Single-character match for simple nodes; `None` for complex nodes.
    fn single(&self, node: &Node, c: char) -> Option<bool> {
        match node {
            Node::Char(l) => Some(self.eq_char(*l, c)),
            Node::Any => Some(c != '\n'),
            Node::Class(class) => Some(self.class_matches(class, c)),
            _ => None,
        }
    }

    fn m(&self, node: &Node, t: &[char], pos: usize, st: &mut State, k: Cont<'_>) -> bool {
        st.steps += 1;
        if st.steps > STEP_LIMIT {
            st.aborted = true;
        }
        if st.aborted {
            return false;
        }
        match node {
            Node::Empty => k(pos, st),
            Node::Char(_) | Node::Any | Node::Class(_) => {
                if pos < t.len() && self.single(node, t[pos]) == Some(true) {
                    k(pos + 1, st)
                } else {
                    false
                }
            }
            Node::Start => pos == 0 && k(pos, st),
            Node::End => (pos == t.len() || (pos + 1 == t.len() && t[pos] == '\n')) && k(pos, st),
            Node::WordBoundary(want) => {
                let before = pos > 0 && is_word(t[pos - 1]);
                let after = pos < t.len() && is_word(t[pos]);
                ((before != after) == *want) && k(pos, st)
            }
            Node::Group(slot, inner) => match slot {
                None => self.m(inner, t, pos, st, k),
                Some(slot) => {
                    let slot = *slot;
                    self.m(inner, t, pos, st, &mut |p, st| {
                        st.caps[slot].push((pos, p));
                        if k(p, st) {
                            true
                        } else {
                            st.caps[slot].pop();
                            false
                        }
                    })
                }
            },
            Node::Concat(nodes) => self.seq(nodes, t, pos, st, k),
            Node::Alt(alts) => {
                for alt in alts {
                    if self.m(alt, t, pos, st, &mut *k) {
                        return true;
                    }
                    if st.aborted {
                        return false;
                    }
                }
                false
            }
            Node::Repeat {
                node,
                min,
                max,
                greedy,
            } => {
                if matches!(**node, Node::Char(_) | Node::Any | Node::Class(_)) {
                    self.rep_simple(node, *min, *max, *greedy, t, pos, st, k)
                } else {
                    self.rep(node, *min, *max, *greedy, 0, t, pos, st, k)
                }
            }
            Node::Look {
                ahead,
                negate,
                node,
            } => {
                let snap = st.snapshot();
                let found = if *ahead {
                    self.m(node, t, pos, st, &mut |_, _| true)
                } else {
                    self.look_behind(node, t, pos, st)
                };
                if st.aborted {
                    return false;
                }
                if found == *negate {
                    st.restore(&snap);
                    return false;
                }
                if *negate {
                    st.restore(&snap);
                }
                if k(pos, st) {
                    true
                } else {
                    st.restore(&snap);
                    false
                }
            }
            Node::Atomic(inner) => {
                let snap = st.snapshot();
                let mut end = None;
                let found = self.m(inner, t, pos, st, &mut |p, _| {
                    end = Some(p);
                    true
                });
                if let (true, Some(p)) = (found, end) {
                    if k(p, st) {
                        return true;
                    }
                }
                st.restore(&snap);
                false
            }
            Node::Backref(slot) => {
                let Some(&(s, e)) = st.caps.get(*slot).and_then(|c| c.last()) else {
                    return false;
                };
                let len = e - s;
                if pos + len > t.len() {
                    return false;
                }
                for i in 0..len {
                    if !self.eq_char(t[s + i], t[pos + i]) {
                        return false;
                    }
                }
                k(pos + len, st)
            }
            Node::NamedBackref(_) => false,
        }
    }

    fn look_behind(&self, node: &Node, t: &[char], pos: usize, st: &mut State) -> bool {
        let (min, max) = width(node);
        if min > pos {
            return false;
        }
        let lowest = match max {
            Some(max) => pos.saturating_sub(max),
            None => 0,
        };
        let mut start = pos - min;
        loop {
            if self.m(node, t, start, st, &mut |p, _| p == pos) {
                return true;
            }
            if st.aborted || start == lowest {
                return false;
            }
            start -= 1;
        }
    }

    fn seq(&self, nodes: &[Node], t: &[char], pos: usize, st: &mut State, k: Cont<'_>) -> bool {
        match nodes.split_first() {
            None => k(pos, st),
            Some((first, rest)) => {
                if rest.is_empty() {
                    self.m(first, t, pos, st, k)
                } else {
                    self.m(first, t, pos, st, &mut |p, st| {
                        self.seq(rest, t, p, st, &mut *k)
                    })
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn rep_simple(
        &self,
        node: &Node,
        min: usize,
        max: Option<usize>,
        greedy: bool,
        t: &[char],
        pos: usize,
        st: &mut State,
        k: Cont<'_>,
    ) -> bool {
        let limit = max.unwrap_or(usize::MAX);
        if greedy {
            let mut n = 0;
            while n < limit && pos + n < t.len() && self.single(node, t[pos + n]) == Some(true) {
                n += 1;
            }
            if n < min {
                return false;
            }
            let mut i = n;
            loop {
                if k(pos + i, st) {
                    return true;
                }
                if st.aborted || i == min {
                    return false;
                }
                i -= 1;
            }
        } else {
            for i in 0..min {
                if pos + i >= t.len() || self.single(node, t[pos + i]) != Some(true) {
                    return false;
                }
            }
            let mut i = min;
            loop {
                if k(pos + i, st) {
                    return true;
                }
                if st.aborted
                    || i >= limit
                    || pos + i >= t.len()
                    || self.single(node, t[pos + i]) != Some(true)
                {
                    return false;
                }
                i += 1;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn rep(
        &self,
        node: &Node,
        min: usize,
        max: Option<usize>,
        greedy: bool,
        count: usize,
        t: &[char],
        pos: usize,
        st: &mut State,
        k: Cont<'_>,
    ) -> bool {
        let can_more = max.is_none_or(|mx| count < mx);
        if greedy {
            if can_more {
                let matched = self.m(node, t, pos, st, &mut |p, st| {
                    if p == pos && count >= min {
                        return false;
                    }
                    self.rep(node, min, max, greedy, count + 1, t, p, st, &mut *k)
                });
                if matched {
                    return true;
                }
                if st.aborted {
                    return false;
                }
            }
            count >= min && k(pos, st)
        } else {
            if count >= min && k(pos, st) {
                return true;
            }
            if st.aborted || !can_more {
                return false;
            }
            self.m(node, t, pos, st, &mut |p, st| {
                if p == pos && count >= min {
                    return false;
                }
                self.rep(node, min, max, greedy, count + 1, t, p, st, &mut *k)
            })
        }
    }
}

/// Minimum and maximum width (in chars) a node can match.
fn width(node: &Node) -> (usize, Option<usize>) {
    match node {
        Node::Empty
        | Node::Start
        | Node::End
        | Node::WordBoundary(_)
        | Node::Look { .. }
        | Node::NamedBackref(_) => (0, Some(0)),
        Node::Char(_) | Node::Any | Node::Class(_) => (1, Some(1)),
        Node::Backref(_) => (0, None),
        Node::Group(_, inner) | Node::Atomic(inner) => width(inner),
        Node::Concat(nodes) => nodes.iter().fold((0, Some(0)), |(amin, amax), n| {
            let (bmin, bmax) = width(n);
            (amin + bmin, amax.and_then(|a| bmax.map(|b| a + b)))
        }),
        Node::Alt(alts) => {
            let mut min = usize::MAX;
            let mut max = Some(0);
            for a in alts {
                let (amin, amax) = width(a);
                min = min.min(amin);
                max = match (max, amax) {
                    (Some(x), Some(y)) => Some(x.max(y)),
                    _ => None,
                };
            }
            (if alts.is_empty() { 0 } else { min }, max)
        }
        Node::Repeat { node, min, max, .. } => {
            let (nmin, nmax) = width(node);
            let max = match (nmax, max) {
                (Some(0), _) => Some(0),
                (Some(a), Some(b)) => Some(a * b),
                _ => None,
            };
            (nmin * min, max)
        }
    }
}

fn resolve(node: &mut Node, names: &HashMap<String, usize>) -> Result<(), PatternError> {
    match node {
        Node::Group(_, inner) => resolve(inner, names)?,
        Node::Concat(nodes) | Node::Alt(nodes) => {
            for n in nodes {
                resolve(n, names)?;
            }
        }
        Node::Repeat { node, .. } | Node::Look { node, .. } | Node::Atomic(node) => {
            resolve(node, names)?;
        }
        Node::NamedBackref(name) => {
            let slot = names
                .get(name.as_str())
                .copied()
                .ok_or_else(|| PatternError(format!("unknown group {name}")))?;
            *node = Node::Backref(slot);
        }
        _ => {}
    }
    Ok(())
}

const NAMED_BASE: usize = 1 << 20;

/// Assigns final slots to named groups (which the parser marks with
/// `NAMED_BASE + name index`).
fn assign_named(node: &mut Node, order: &[String], names: &HashMap<String, usize>) {
    match node {
        Node::Group(slot, inner) => {
            if let Some(s) = slot {
                if *s >= NAMED_BASE {
                    if let Some(final_slot) = order
                        .get(*s - NAMED_BASE)
                        .and_then(|n| names.get(n.as_str()))
                    {
                        *s = *final_slot;
                    }
                }
            }
            assign_named(inner, order, names);
        }
        Node::Concat(nodes) | Node::Alt(nodes) => {
            for n in nodes {
                assign_named(n, order, names);
            }
        }
        Node::Repeat { node, .. } | Node::Look { node, .. } | Node::Atomic(node) => {
            assign_named(node, order, names);
        }
        _ => {}
    }
}

struct PatternParser {
    chars: Vec<char>,
    pos: usize,
    unnamed: usize,
    named_order: Vec<String>,
    max_explicit_number: usize,
}

impl PatternParser {
    fn new(pattern: &str) -> Self {
        PatternParser {
            chars: pattern.chars().collect(),
            pos: 0,
            unnamed: 0,
            named_order: Vec::new(),
            max_explicit_number: 0,
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn peek_at(&self, off: usize) -> Option<char> {
        self.chars.get(self.pos + off).copied()
    }

    fn eat(&mut self, c: char) -> bool {
        if self.peek() == Some(c) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn err(&self, msg: &str) -> PatternError {
        PatternError(format!(
            "{msg} at {} in {}",
            self.pos,
            self.chars.iter().collect::<String>()
        ))
    }

    fn parse_alt(&mut self) -> Result<Node, PatternError> {
        let mut alts = vec![self.parse_concat()?];
        while self.eat('|') {
            alts.push(self.parse_concat()?);
        }
        Ok(if alts.len() == 1 {
            alts.pop().unwrap_or(Node::Empty)
        } else {
            Node::Alt(alts)
        })
    }

    fn parse_concat(&mut self) -> Result<Node, PatternError> {
        let mut nodes = Vec::new();
        while let Some(c) = self.peek() {
            if c == '|' || c == ')' {
                break;
            }
            let atom = self.parse_atom()?;
            let atom = self.parse_quantifier(atom)?;
            nodes.push(atom);
        }
        Ok(match nodes.len() {
            0 => Node::Empty,
            1 => nodes.pop().unwrap_or(Node::Empty),
            _ => Node::Concat(nodes),
        })
    }

    fn parse_number(&mut self) -> Option<usize> {
        let start = self.pos;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.pos += 1;
        }
        if start == self.pos {
            return None;
        }
        self.chars[start..self.pos]
            .iter()
            .collect::<String>()
            .parse()
            .ok()
    }

    fn parse_quantifier(&mut self, atom: Node) -> Result<Node, PatternError> {
        let mut atom = atom;
        loop {
            let (min, max) = match self.peek() {
                Some('*') => {
                    self.pos += 1;
                    (0, None)
                }
                Some('+') => {
                    self.pos += 1;
                    (1, None)
                }
                Some('?') => {
                    self.pos += 1;
                    (0, Some(1))
                }
                Some('{') => {
                    let save = self.pos;
                    self.pos += 1;
                    let Some(min) = self.parse_number() else {
                        self.pos = save;
                        return Ok(atom);
                    };
                    let max = if self.eat(',') {
                        self.parse_number()
                    } else {
                        Some(min)
                    };
                    if !self.eat('}') {
                        self.pos = save;
                        return Ok(atom);
                    }
                    (min, max)
                }
                _ => return Ok(atom),
            };
            let greedy = !self.eat('?');
            atom = Node::Repeat {
                node: Box::new(atom),
                min,
                max,
                greedy,
            };
        }
    }

    fn parse_name(&mut self, close: char) -> Result<String, PatternError> {
        let start = self.pos;
        while let Some(c) = self.peek() {
            if c == close {
                let name: String = self.chars[start..self.pos].iter().collect();
                self.pos += 1;
                return Ok(name);
            }
            self.pos += 1;
        }
        Err(self.err("unterminated group name"))
    }

    fn parse_group_body(&mut self) -> Result<Node, PatternError> {
        let inner = self.parse_alt()?;
        if !self.eat(')') {
            return Err(self.err("missing ')'"));
        }
        Ok(inner)
    }

    fn parse_atom(&mut self) -> Result<Node, PatternError> {
        let Some(c) = self.peek() else {
            return Err(self.err("unexpected end"));
        };
        self.pos += 1;
        Ok(match c {
            '.' => Node::Any,
            '^' => Node::Start,
            '$' => Node::End,
            '[' => Node::Class(self.parse_class()?),
            '\\' => self.parse_escape()?,
            '(' => {
                if self.eat('?') {
                    match self.peek() {
                        Some(':') => {
                            self.pos += 1;
                            Node::Group(None, Box::new(self.parse_group_body()?))
                        }
                        Some('=') | Some('!') => {
                            let negate = self.peek() == Some('!');
                            self.pos += 1;
                            Node::Look {
                                ahead: true,
                                negate,
                                node: Box::new(self.parse_group_body()?),
                            }
                        }
                        Some('>') => {
                            self.pos += 1;
                            Node::Atomic(Box::new(self.parse_group_body()?))
                        }
                        Some('<') if matches!(self.peek_at(1), Some('=') | Some('!')) => {
                            let negate = self.peek_at(1) == Some('!');
                            self.pos += 2;
                            Node::Look {
                                ahead: false,
                                negate,
                                node: Box::new(self.parse_group_body()?),
                            }
                        }
                        Some('<') | Some('\'') => {
                            let close = if self.peek() == Some('<') { '>' } else { '\'' };
                            self.pos += 1;
                            let name = self.parse_name(close)?;
                            let idx = match self.named_order.iter().position(|n| *n == name) {
                                Some(i) => i,
                                None => {
                                    self.named_order.push(name.clone());
                                    self.named_order.len() - 1
                                }
                            };
                            if let Ok(num) = name.parse::<usize>() {
                                self.max_explicit_number = self.max_explicit_number.max(num);
                            }
                            Node::Group(Some(NAMED_BASE + idx), Box::new(self.parse_group_body()?))
                        }
                        _ => return Err(self.err("unsupported group construct")),
                    }
                } else {
                    self.unnamed += 1;
                    let slot = self.unnamed;
                    Node::Group(Some(slot), Box::new(self.parse_group_body()?))
                }
            }
            other => Node::Char(other),
        })
    }

    fn parse_hex(&mut self, digits: usize) -> Result<char, PatternError> {
        let mut value = 0u32;
        for _ in 0..digits {
            let d = self
                .peek()
                .and_then(|c| c.to_digit(16))
                .ok_or_else(|| self.err("bad hex escape"))?;
            value = value * 16 + d;
            self.pos += 1;
        }
        char::from_u32(value).ok_or_else(|| self.err("bad code point"))
    }

    fn parse_escape(&mut self) -> Result<Node, PatternError> {
        let Some(c) = self.peek() else {
            return Err(self.err("trailing backslash"));
        };
        self.pos += 1;
        let class = |item| {
            Node::Class(Class {
                negated: false,
                items: vec![item],
            })
        };
        Ok(match c {
            'd' => class(ClassItem::Digit(false)),
            'D' => class(ClassItem::Digit(true)),
            'w' => class(ClassItem::Word(false)),
            'W' => class(ClassItem::Word(true)),
            's' => class(ClassItem::Space(false)),
            'S' => class(ClassItem::Space(true)),
            'b' => Node::WordBoundary(true),
            'B' => Node::WordBoundary(false),
            'A' => Node::Start,
            'z' | 'Z' => Node::End,
            'k' => {
                let close = match self.peek() {
                    Some('<') => '>',
                    Some('\'') => '\'',
                    _ => return Err(self.err("bad \\k")),
                };
                self.pos += 1;
                let name = self.parse_name(close)?;
                Node::NamedBackref(name)
            }
            '1'..='9' => {
                self.pos -= 1;
                let n = self.parse_number().unwrap_or(0);
                Node::Backref(n)
            }
            other => Node::Char(self.simple_escape(other)?),
        })
    }

    fn simple_escape(&mut self, c: char) -> Result<char, PatternError> {
        Ok(match c {
            't' => '\t',
            'n' => '\n',
            'r' => '\r',
            'f' => '\u{c}',
            'v' => '\u{b}',
            'e' => '\u{1b}',
            'a' => '\u{7}',
            'u' => self.parse_hex(4)?,
            'x' => self.parse_hex(2)?,
            other => other,
        })
    }

    fn parse_class(&mut self) -> Result<Class, PatternError> {
        let negated = self.eat('^');
        let mut items = Vec::new();
        let mut first = true;
        loop {
            let Some(c) = self.peek() else {
                return Err(self.err("unterminated class"));
            };
            if c == ']' && !first {
                self.pos += 1;
                break;
            }
            first = false;
            self.pos += 1;
            let start = if c == '\\' {
                let Some(e) = self.peek() else {
                    return Err(self.err("trailing backslash"));
                };
                self.pos += 1;
                match e {
                    'd' => {
                        items.push(ClassItem::Digit(false));
                        continue;
                    }
                    'D' => {
                        items.push(ClassItem::Digit(true));
                        continue;
                    }
                    'w' => {
                        items.push(ClassItem::Word(false));
                        continue;
                    }
                    'W' => {
                        items.push(ClassItem::Word(true));
                        continue;
                    }
                    's' => {
                        items.push(ClassItem::Space(false));
                        continue;
                    }
                    'S' => {
                        items.push(ClassItem::Space(true));
                        continue;
                    }
                    'b' => '\u{8}',
                    other => self.simple_escape(other)?,
                }
            } else {
                c
            };
            // Range?
            if self.peek() == Some('-') && self.peek_at(1).is_some_and(|n| n != ']') {
                self.pos += 1;
                let Some(mut end) = self.peek() else {
                    return Err(self.err("unterminated class"));
                };
                self.pos += 1;
                if end == '\\' {
                    let Some(e) = self.peek() else {
                        return Err(self.err("trailing backslash"));
                    };
                    self.pos += 1;
                    end = self.simple_escape(e)?;
                }
                items.push(ClassItem::Range(start, end));
            } else {
                items.push(ClassItem::Char(start));
            }
        }
        Ok(Class { negated, items })
    }
}

/// Compiles a static pattern. Only for the pattern tables in this module,
/// whose patterns are fixed at compile time and all exercised by tests.
pub fn compile(pattern: &str, ignore_case: bool) -> Regex {
    #[allow(clippy::expect_used)]
    // Static patterns are fixed at compile time and exercised by tests.
    Regex::with_options(pattern, ignore_case).expect("static parser pattern must compile")
}

fn expand(m: &Match<'_, '_>, replacement: &str) -> String {
    let chars: Vec<char> = replacement.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '$' && i + 1 < chars.len() {
            let n = chars[i + 1];
            if n == '$' {
                out.push('$');
                i += 2;
                continue;
            }
            if n == '{' {
                if let Some(close) = chars[i + 2..].iter().position(|&c| c == '}') {
                    let name: String = chars[i + 2..i + 2 + close].iter().collect();
                    let group = match name.parse::<usize>() {
                        Ok(num) => m.get(num),
                        Err(_) => m.name(&name),
                    };
                    out.push_str(&group.value());
                    i += close + 3;
                    continue;
                }
            }
            if n.is_ascii_digit() {
                let mut j = i + 1;
                while j < chars.len() && chars[j].is_ascii_digit() {
                    j += 1;
                }
                let num: usize = chars[i + 1..j]
                    .iter()
                    .collect::<String>()
                    .parse()
                    .unwrap_or(0);
                out.push_str(&m.get(num).value());
                i = j;
                continue;
            }
        }
        out.push(c);
        i += 1;
    }
    out
}

fn fold(c: char) -> char {
    if c.is_ascii() {
        return c.to_ascii_lowercase();
    }
    let mut it = c.to_lowercase();
    match (it.next(), it.next()) {
        (Some(l), None) => l,
        _ => c,
    }
}

fn upper(c: char) -> char {
    if c.is_ascii() {
        return c.to_ascii_uppercase();
    }
    let mut it = c.to_uppercase();
    match (it.next(), it.next()) {
        (Some(u), None) => u,
        _ => c,
    }
}

static UNICODE_DIGIT: LazyLock<regex::Regex> = LazyLock::new(|| {
    #[allow(clippy::expect_used)]
    // Constant pattern.
    regex::Regex::new(r"\A\d\z").expect("valid pattern")
});
static UNICODE_WORD: LazyLock<regex::Regex> = LazyLock::new(|| {
    #[allow(clippy::expect_used)]
    // Constant pattern.
    regex::Regex::new(r"\A\w\z").expect("valid pattern")
});
static UNICODE_SPACE: LazyLock<regex::Regex> = LazyLock::new(|| {
    #[allow(clippy::expect_used)]
    // Constant pattern.
    regex::Regex::new(r"\A\s\z").expect("valid pattern")
});

fn char_str(c: char) -> String {
    c.to_string()
}

pub(crate) fn is_digit(c: char) -> bool {
    if c.is_ascii() {
        c.is_ascii_digit()
    } else {
        UNICODE_DIGIT.is_match(&char_str(c))
    }
}

pub(crate) fn is_word(c: char) -> bool {
    if c.is_ascii() {
        c.is_ascii_alphanumeric() || c == '_'
    } else {
        UNICODE_WORD.is_match(&char_str(c))
    }
}

fn is_space(c: char) -> bool {
    if c.is_ascii() {
        matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{b}' | '\u{c}')
    } else {
        UNICODE_SPACE.is_match(&char_str(c))
    }
}

fn class_contains(class: &Class, c: char) -> bool {
    class.items.iter().any(|item| match *item {
        ClassItem::Char(x) => x == c,
        ClassItem::Range(a, b) => a <= c && c <= b,
        ClassItem::Digit(neg) => is_digit(c) != neg,
        ClassItem::Word(neg) => is_word(c) != neg,
        ClassItem::Space(neg) => is_space(c) != neg,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caps(re: &Regex, text: &str, name: &str) -> Vec<String> {
        let chars: Vec<char> = text.chars().collect();
        let m = re.captures(&chars).expect("match");
        m.name(name)
            .captures()
            .into_iter()
            .map(|c| c.value)
            .collect()
    }

    #[test]
    fn capture_history() {
        let re = compile(r"^S(?<season>\d+)(?:E(?<episode>\d+))+", true);
        assert_eq!(caps(&re, "s01E02e03E04", "episode"), ["02", "03", "04"]);
        assert_eq!(caps(&re, "s01E02e03E04", "season"), ["01"]);
    }

    #[test]
    fn variable_lookbehind() {
        let re = compile(r"(?<!\d+)(?<n>\d{2})(?!\d+)", false);
        assert_eq!(caps(&re, "a123 45", "n"), ["45"]);
    }

    #[test]
    fn backreference_and_classes() {
        let re = compile(
            r"^(?<y>\d{4})(?<sep>[-_]?)(?<m>\d\d)\k<sep>(?<d>\d\d)$",
            false,
        );
        assert!(re.is_match("2018-10-12"));
        assert!(re.is_match("20181012"));
        assert!(!re.is_match("2018-1012"));
        let re = compile(r"^[^]]+$", false);
        assert!(re.is_match("abc"));
        assert!(!re.is_match("a]c"));
    }

    #[test]
    fn replacement() {
        let re = compile(r"\.E(\d{2,4})\.(?<x>\w+)", false);
        assert_eq!(re.replace_all("a.E01.foo", ".S01E$1.${x}"), "a.S01E01.foo");
    }

    #[test]
    fn numbering_named_after_unnamed() {
        let re = compile(r"(?<a>x)(y)", false);
        let chars: Vec<char> = "xy".chars().collect();
        let m = re.captures(&chars).expect("match");
        assert_eq!(m.get(1).value(), "y");
        assert_eq!(m.get(2).value(), "x");
    }
}
