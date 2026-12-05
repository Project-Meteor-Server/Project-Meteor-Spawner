// Just enough of MySQL to replay Meteor's SQL files into memory: the tables asked for are
// created, filled and changed statement by statement, in file order, as `mysql < file` would.
//
// Understood: CREATE [TEMPORARY] TABLE (columns, defaults, primary key), DROP, TRUNCATE, INSERT
// [IGNORE] and REPLACE with VALUES or a SELECT, ON DUPLICATE KEY UPDATE, and UPDATE and DELETE,
// joins included. A SELECT can join tables and derived tables, filter, sort, limit and UNION
// ALL; expressions take comparisons, IN, BETWEEN, LIKE, IS NULL, AND, OR, NOT, CASE, EXISTS,
// subqueries and a few functions. Statements on other tables are passed over. One on a kept
// table that goes beyond this (GROUP BY, an unknown function) is skipped and counted, so the
// caller can say the data may be incomplete.
//
// Text compares without regard to case, as MySQL's default collation does.

use std::borrow::Cow;
use std::cell::Cell;
use std::collections::HashMap;

const MAX_ROWS: usize = 1 << 20;
const MAX_DEPTH: usize = 64;
// Temporary tables a file may make besides the kept ones.
const MAX_TABLES: usize = 64;
// Rows one statement may look at, across its joins and subqueries.
const MAX_STEPS: usize = 1 << 22;

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Null,
    Int(i64),
    Real(f64),
    Text(String),
}

impl Value {
    pub fn int(&self) -> Option<i64> {
        match self {
            Value::Int(v) => Some(*v),
            Value::Real(v) if v.is_finite() => Some(*v as i64),
            Value::Text(t) => t.trim().parse().ok(),
            _ => None,
        }
    }

    pub fn real(&self) -> Option<f64> {
        match self {
            Value::Int(v) => Some(*v as f64),
            Value::Real(v) => Some(*v),
            Value::Text(t) => t.trim().parse().ok(),
            Value::Null => None,
        }
    }

    pub fn text(&self) -> String {
        match self {
            Value::Null => String::new(),
            Value::Int(v) => v.to_string(),
            Value::Real(v) => v.to_string(),
            Value::Text(t) => t.clone(),
        }
    }

    fn truthy(&self) -> Option<bool> {
        match self {
            Value::Null => None,
            v => Some(v.real().is_some_and(|r| r != 0.0)),
        }
    }

    // How two values order, or None when either is NULL.
    fn compare(&self, other: &Value) -> Option<std::cmp::Ordering> {
        match (self, other) {
            (Value::Null, _) | (_, Value::Null) => None,
            (Value::Text(a), Value::Text(b)) => Some(a.to_lowercase().cmp(&b.to_lowercase())),
            (a, b) => match (a.real(), b.real()) {
                (Some(x), Some(y)) => x.partial_cmp(&y),
                _ => Some(a.text().to_lowercase().cmp(&b.text().to_lowercase())),
            },
        }
    }

    // A key for the primary key index: numbers and text that hold the same number match.
    fn key(&self) -> String {
        match self.real() {
            Some(r) => format!("n{r}"),
            None => format!("t{}", self.text().to_lowercase()),
        }
    }
}

fn boolean(b: Option<bool>) -> Value {
    b.map_or(Value::Null, |b| Value::Int(i64::from(b)))
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Word(String),
    // A `quoted` name, never a keyword.
    Name(String),
    Text(String),
    Number(String),
    Symbol(&'static str),
}

const SYMBOLS: [&str; 16] = [
    "<=", ">=", "<>", "!=", "(", ")", ",", ";", "=", "<", ">", "+", "-", "*", "/", ".",
];

// Splits SQL into tokens, dropping comments.
fn tokens(sql: &str) -> Vec<Token> {
    let s = sql.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < s.len() {
        let c = s[i];
        if c.is_ascii_whitespace() {
            i += 1;
        } else if c == b'#' || (c == b'-' && s.get(i + 1) == Some(&b'-')) {
            while i < s.len() && s[i] != b'\n' {
                i += 1;
            }
        } else if c == b'/' && s.get(i + 1) == Some(&b'*') {
            i += 2;
            while i + 1 < s.len() && !(s[i] == b'*' && s[i + 1] == b'/') {
                i += 1;
            }
            i += 2;
        } else if c == b'\'' || c == b'"' {
            let mut text = Vec::new();
            i += 1;
            while i < s.len() {
                match s[i] {
                    b'\\' if i + 1 < s.len() => {
                        text.push(match s[i + 1] {
                            b'n' => b'\n',
                            b't' => b'\t',
                            b'0' => 0,
                            other => other,
                        });
                        i += 2;
                    }
                    q if q == c && s.get(i + 1) == Some(&c) => {
                        text.push(c);
                        i += 2;
                    }
                    q if q == c => {
                        i += 1;
                        break;
                    }
                    other => {
                        text.push(other);
                        i += 1;
                    }
                }
            }
            out.push(Token::Text(String::from_utf8_lossy(&text).into_owned()));
        } else if c == b'`' {
            let start = i + 1;
            i = start;
            while i < s.len() && s[i] != b'`' {
                i += 1;
            }
            out.push(Token::Name(sql[start..i.min(s.len())].to_lowercase()));
            i += 1;
        } else if c.is_ascii_digit() {
            let start = i;
            while i < s.len()
                && (s[i].is_ascii_alphanumeric()
                    || s[i] == b'.'
                    || ((s[i] == b'-' || s[i] == b'+') && matches!(s[i - 1], b'e' | b'E')))
            {
                i += 1;
            }
            out.push(Token::Number(sql[start..i].to_owned()));
        } else if c.is_ascii_alphabetic() || c == b'_' || c == b'@' {
            let start = i;
            while i < s.len() && (s[i].is_ascii_alphanumeric() || s[i] == b'_' || s[i] == b'@') {
                i += 1;
            }
            out.push(Token::Word(sql[start..i].to_lowercase()));
        } else if let Some(sym) = SYMBOLS
            .iter()
            .find(|sym| s[i..].starts_with(sym.as_bytes()))
        {
            out.push(Token::Symbol(sym));
            i += sym.len();
        } else {
            // Anything else (a stray character) can't start a token; it ends a statement badly.
            out.push(Token::Symbol("?"));
            i += 1;
        }
    }
    out
}

#[derive(Clone, Debug)]
enum Expr {
    Value(Value),
    // An optional table or alias, and the column.
    Column(Option<String>, String),
    // VALUES(col) inside ON DUPLICATE KEY UPDATE.
    Incoming(String),
    Not(Box<Expr>),
    Neg(Box<Expr>),
    And(Box<Expr>, Box<Expr>),
    Or(Box<Expr>, Box<Expr>),
    Compare(&'static str, Box<Expr>, Box<Expr>),
    Math(&'static str, Box<Expr>, Box<Expr>),
    IsNull(Box<Expr>, bool),
    In(Box<Expr>, Vec<Expr>, bool),
    InSelect(Box<Expr>, Box<Select>, bool),
    Exists(Box<Select>),
    // A subquery that gives one value.
    Scalar(Box<Select>),
    Between(Box<Expr>, Box<Expr>, Box<Expr>, bool),
    Like(Box<Expr>, Box<Expr>, bool),
    // CASE [subject] WHEN .. THEN .. [ELSE ..] END
    Case(Option<Box<Expr>>, Vec<(Expr, Expr)>, Option<Box<Expr>>),
    Call(String, Vec<Expr>),
}

#[derive(Clone, Debug)]
struct Select {
    items: Vec<Item>,
    // The first source, then each joined one. Empty for no FROM, or FROM DUAL.
    from: Vec<Source>,
    filter: Option<Expr>,
    // Each key, and whether it sorts descending.
    order: Vec<(Expr, bool)>,
    limit: Option<usize>,
    // The SELECTs after it in a UNION ALL.
    union: Vec<Select>,
}

#[derive(Clone, Debug)]
enum Item {
    // `*`, or `alias.*`
    All(Option<String>),
    Expr(Expr, Option<String>),
}

#[derive(Clone, Debug)]
struct Source {
    what: SourceKind,
    alias: String,
    on: Option<Expr>,
    left: bool,
}

#[derive(Clone, Debug)]
enum SourceKind {
    Table(String),
    Derived(Box<Select>),
}

// Words that end an expression where a bare alias could otherwise follow.
const KEYWORDS: [&str; 26] = [
    "from",
    "where",
    "union",
    "order",
    "limit",
    "group",
    "having",
    "on",
    "join",
    "inner",
    "left",
    "right",
    "cross",
    "set",
    "as",
    "and",
    "or",
    "not",
    "using",
    "natural",
    "outer",
    "values",
    "select",
    "for",
    "into",
    "straight_join",
];

struct Parser<'t> {
    t: &'t [Token],
    at: usize,
    depth: usize,
}

type Parsed<T> = Option<T>;

impl Parser<'_> {
    fn peek(&self) -> Option<&Token> {
        self.t.get(self.at)
    }

    fn peek_word(&self, w: &str) -> bool {
        matches!(self.peek(), Some(Token::Word(x)) if x == w)
    }

    fn next(&mut self) -> Option<Token> {
        let t = self.t.get(self.at).cloned();
        self.at += 1;
        t
    }

    fn word(&mut self, w: &str) -> bool {
        if self.peek_word(w) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    fn symbol(&mut self, s: &str) -> bool {
        if matches!(self.peek(), Some(Token::Symbol(x)) if *x == s) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, s: &str) -> Parsed<()> {
        self.symbol(s).then_some(())
    }

    fn done(&self) -> bool {
        self.at >= self.t.len()
    }

    fn deeper(&mut self) -> Parsed<()> {
        self.depth += 1;
        (self.depth <= MAX_DEPTH).then_some(())
    }

    // A name, with any `alias.` or `database.` in front of it dropped.
    fn name(&mut self) -> Parsed<String> {
        Some(self.qualified()?.1)
    }

    fn qualified(&mut self) -> Parsed<(Option<String>, String)> {
        let (Token::Word(first) | Token::Name(first)) = self.next()? else {
            return None;
        };
        if self.symbol(".") {
            let second = self.name()?;
            return Some((Some(first), second));
        }
        Some((None, first))
    }

    // An alias written without AS: a name that isn't a keyword.
    fn bare_alias(&mut self) -> Option<String> {
        let alias = match self.peek()? {
            Token::Name(n) => n.clone(),
            Token::Word(w) if !KEYWORDS.contains(&w.as_str()) => w.clone(),
            _ => return None,
        };
        self.at += 1;
        Some(alias)
    }

    fn select(&mut self) -> Parsed<Select> {
        let mut first = self.select_part()?;
        // A loop, not recursion: one file joins over a hundred SELECTs this way.
        while self.word("union") {
            if !self.word("all") {
                return None;
            }
            let next = self.select_part()?;
            first.union.push(next);
        }
        Some(first)
    }

    fn select_part(&mut self) -> Parsed<Select> {
        self.deeper()?;
        if !self.word("select") || self.peek_word("distinct") {
            return None;
        }
        let mut items = vec![self.item()?];
        while self.symbol(",") {
            items.push(self.item()?);
        }
        let from = if self.word("from") && !self.word("dual") {
            self.sources()?
        } else {
            Vec::new()
        };
        let filter = self.filter()?;
        if self.peek_word("group") || self.peek_word("having") {
            return None;
        }
        let mut order = Vec::new();
        if self.word("order") {
            if !self.word("by") {
                return None;
            }
            loop {
                let key = self.expr()?;
                let desc = self.word("desc");
                if !desc {
                    self.word("asc");
                }
                order.push((key, desc));
                if !self.symbol(",") {
                    break;
                }
            }
        }
        let limit = self.limit()?;
        self.depth -= 1;
        Some(Select {
            items,
            from,
            filter,
            order,
            limit,
            union: Vec::new(),
        })
    }

    fn filter(&mut self) -> Parsed<Option<Expr>> {
        Some(if self.word("where") {
            Some(self.expr()?)
        } else {
            None
        })
    }

    fn limit(&mut self) -> Parsed<Option<usize>> {
        if !self.word("limit") {
            return Some(None);
        }
        let Token::Number(n) = self.next()? else {
            return None;
        };
        // `LIMIT offset, count` isn't used by the files this reads.
        if self.symbol(",") {
            return None;
        }
        Some(Some(n.parse().ok()?))
    }

    fn item(&mut self) -> Parsed<Item> {
        if self.symbol("*") {
            return Some(Item::All(None));
        }
        if let (
            Some(Token::Name(a) | Token::Word(a)),
            Some(Token::Symbol(".")),
            Some(Token::Symbol("*")),
        ) = (
            self.t.get(self.at),
            self.t.get(self.at + 1),
            self.t.get(self.at + 2),
        ) {
            let a = a.clone();
            self.at += 3;
            return Some(Item::All(Some(a)));
        }
        let e = self.expr()?;
        let alias = if self.word("as") {
            Some(self.name()?)
        } else {
            self.bare_alias()
        };
        Some(Item::Expr(e, alias))
    }

    // A table or derived table, then its joins.
    fn sources(&mut self) -> Parsed<Vec<Source>> {
        let mut out = vec![self.source()?];
        loop {
            let left = self.word("left");
            if left {
                self.word("outer");
            }
            let inner = !left && self.word("inner");
            if !self.word("join") {
                if left || inner {
                    return None;
                }
                return Some(out);
            }
            let mut s = self.source()?;
            if !self.word("on") {
                return None;
            }
            s.on = Some(self.expr()?);
            s.left = left;
            out.push(s);
        }
    }

    fn source(&mut self) -> Parsed<Source> {
        let what = if self.symbol("(") {
            let s = self.select()?;
            self.expect(")")?;
            SourceKind::Derived(Box::new(s))
        } else {
            SourceKind::Table(self.name()?)
        };
        let alias = if self.word("as") {
            Some(self.name()?)
        } else {
            self.bare_alias()
        };
        let alias = match (&what, alias) {
            (_, Some(a)) => a,
            (SourceKind::Table(t), None) => t.clone(),
            (SourceKind::Derived(_), None) => return None,
        };
        Some(Source {
            what,
            alias,
            on: None,
            left: false,
        })
    }

    fn expr(&mut self) -> Parsed<Expr> {
        self.deeper()?;
        let mut left = self.and()?;
        while self.word("or") {
            left = Expr::Or(Box::new(left), Box::new(self.and()?));
        }
        self.depth -= 1;
        Some(left)
    }

    fn and(&mut self) -> Parsed<Expr> {
        let mut left = self.not()?;
        while self.word("and") {
            left = Expr::And(Box::new(left), Box::new(self.not()?));
        }
        Some(left)
    }

    fn not(&mut self) -> Parsed<Expr> {
        if self.word("not") {
            return Some(Expr::Not(Box::new(self.not()?)));
        }
        self.comparison()
    }

    fn comparison(&mut self) -> Parsed<Expr> {
        let left = self.sum()?;
        for op in ["<=", ">=", "<>", "!=", "=", "<", ">"] {
            if self.symbol(op) {
                return Some(Expr::Compare(op, Box::new(left), Box::new(self.sum()?)));
            }
        }
        if self.word("is") {
            let not = self.word("not");
            return self.word("null").then(|| Expr::IsNull(Box::new(left), not));
        }
        let not = self.word("not");
        if self.word("in") {
            self.expect("(")?;
            if self.peek_word("select") {
                let s = self.select()?;
                self.expect(")")?;
                return Some(Expr::InSelect(Box::new(left), Box::new(s), not));
            }
            let mut list = vec![self.expr()?];
            while self.symbol(",") {
                list.push(self.expr()?);
            }
            self.expect(")")?;
            return Some(Expr::In(Box::new(left), list, not));
        }
        if self.word("between") {
            let low = self.sum()?;
            if !self.word("and") {
                return None;
            }
            let high = self.sum()?;
            return Some(Expr::Between(
                Box::new(left),
                Box::new(low),
                Box::new(high),
                not,
            ));
        }
        if self.word("like") {
            return Some(Expr::Like(Box::new(left), Box::new(self.sum()?), not));
        }
        (!not).then_some(left)
    }

    fn sum(&mut self) -> Parsed<Expr> {
        let mut left = self.product()?;
        loop {
            let op = if self.symbol("+") {
                "+"
            } else if self.symbol("-") {
                "-"
            } else {
                return Some(left);
            };
            left = Expr::Math(op, Box::new(left), Box::new(self.product()?));
        }
    }

    fn product(&mut self) -> Parsed<Expr> {
        let mut left = self.unary()?;
        loop {
            let op = if self.symbol("*") {
                "*"
            } else if self.symbol("/") {
                "/"
            } else {
                return Some(left);
            };
            left = Expr::Math(op, Box::new(left), Box::new(self.unary()?));
        }
    }

    fn unary(&mut self) -> Parsed<Expr> {
        self.deeper()?;
        let e = if self.symbol("-") {
            Expr::Neg(Box::new(self.unary()?))
        } else if self.word("binary") {
            // Byte-wise comparison; telling case apart doesn't matter for these files.
            self.unary()?
        } else {
            self.primary()?
        };
        self.depth -= 1;
        Some(e)
    }

    fn case(&mut self) -> Parsed<Expr> {
        let subject = if self.peek_word("when") {
            None
        } else {
            Some(Box::new(self.expr()?))
        };
        let mut arms = Vec::new();
        while self.word("when") {
            let when = self.expr()?;
            if !self.word("then") {
                return None;
            }
            arms.push((when, self.expr()?));
        }
        let otherwise = if self.word("else") {
            Some(Box::new(self.expr()?))
        } else {
            None
        };
        (!arms.is_empty() && self.word("end")).then_some(Expr::Case(subject, arms, otherwise))
    }

    fn primary(&mut self) -> Parsed<Expr> {
        match self.next()? {
            Token::Text(t) => Some(Expr::Value(Value::Text(t))),
            Token::Number(n) => Some(Expr::Value(number(&n)?)),
            Token::Symbol("(") => {
                let e = if self.peek_word("select") {
                    Expr::Scalar(Box::new(self.select()?))
                } else {
                    self.expr()?
                };
                self.expect(")")?;
                Some(e)
            }
            Token::Name(n) => {
                if self.symbol(".") {
                    return Some(Expr::Column(Some(n), self.name()?));
                }
                Some(Expr::Column(None, n))
            }
            Token::Word(w) => match w.as_str() {
                "null" => Some(Expr::Value(Value::Null)),
                "true" => Some(Expr::Value(Value::Int(1))),
                "false" => Some(Expr::Value(Value::Int(0))),
                "select" => None,
                "case" => self.case(),
                "exists" => {
                    self.expect("(")?;
                    let s = self.select()?;
                    self.expect(")")?;
                    Some(Expr::Exists(Box::new(s)))
                }
                _ if self.symbol("(") => {
                    let mut args = Vec::new();
                    if !self.symbol(")") {
                        args.push(self.expr()?);
                        while self.symbol(",") {
                            args.push(self.expr()?);
                        }
                        self.expect(")")?;
                    }
                    if w == "values" {
                        return match args.as_slice() {
                            [Expr::Column(_, c)] => Some(Expr::Incoming(c.clone())),
                            _ => None,
                        };
                    }
                    Some(Expr::Call(w, args))
                }
                _ if self.symbol(".") => Some(Expr::Column(Some(w), self.name()?)),
                _ => Some(Expr::Column(None, w)),
            },
            Token::Symbol(_) => None,
        }
    }
}

fn number(n: &str) -> Option<Value> {
    if let Ok(i) = n.parse::<i64>() {
        return Some(Value::Int(i));
    }
    n.parse::<f64>().ok().map(Value::Real)
}

fn like(text: &str, pattern: &str) -> bool {
    fn go(t: &[char], p: &[char]) -> bool {
        match p.split_first() {
            None => t.is_empty(),
            Some(('%', rest)) => (0..=t.len()).any(|k| go(&t[k..], rest)),
            Some(('_', rest)) => !t.is_empty() && go(&t[1..], rest),
            Some(('\\', rest)) if !rest.is_empty() => {
                t.first() == rest.first() && go(&t[1..], &rest[1..])
            }
            Some((c, rest)) => t.first() == Some(c) && go(&t[1..], rest),
        }
    }
    let t: Vec<char> = text.to_lowercase().chars().collect();
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    go(&t, &p)
}

// SUBSTRING_INDEX(text, delim, count): the text before the count-th delim, or after it counting
// from the end when count is negative.
fn substring_index(text: &str, delim: &str, count: i64) -> String {
    if delim.is_empty() || count == 0 {
        return String::new();
    }
    let parts: Vec<&str> = text.split(delim).collect();
    let n = (count.unsigned_abs() as usize).min(parts.len());
    if count > 0 {
        parts[..n].join(delim)
    } else {
        parts[parts.len() - n..].join(delim)
    }
}

// One source's current row while a statement runs.
#[derive(Clone, Copy)]
struct Frame<'a> {
    alias: &'a str,
    name: &'a str,
    columns: &'a [String],
    values: &'a [Value],
    row: usize,
}

// The rows a statement's expressions can see: its own sources' current rows, the row an INSERT
// brings, and the statement around a subquery.
#[derive(Clone, Copy)]
struct Scope<'a> {
    frames: &'a [Frame<'a>],
    incoming: Option<(&'a [String], &'a [Value])>,
    outer: Option<&'a Scope<'a>>,
}

impl Scope<'_> {
    const EMPTY: Scope<'static> = Scope {
        frames: &[],
        incoming: None,
        outer: None,
    };

    fn get(&self, table: Option<&str>, column: &str) -> Option<Value> {
        for f in self.frames {
            if table.is_none_or(|t| t == f.alias || t == f.name) {
                if let Some(at) = f.columns.iter().position(|c| c == column) {
                    return f.values.get(at).cloned();
                }
            }
        }
        self.outer?.get(table, column)
    }
}

// A source's rows, borrowed from a table or made by a derived table.
struct Rel<'a> {
    alias: &'a str,
    name: &'a str,
    columns: Cow<'a, [String]>,
    rows: Cow<'a, [Vec<Value>]>,
    table: Option<&'a Table>,
    // Its row of NULLs, for a LEFT JOIN that finds nothing.
    nulls: Vec<Value>,
}

impl Rel<'_> {
    fn mine(&self, table: Option<&str>) -> bool {
        table.is_none_or(|t| t == self.alias || t == self.name)
    }

    // Whether `e` can be worked out without this source's row: it names only other sources'
    // columns, by their alias.
    fn outside(&self, e: &Expr) -> bool {
        match e {
            Expr::Value(_) => true,
            Expr::Column(Some(t), _) => !self.mine(Some(t)),
            Expr::Neg(a) => self.outside(a),
            Expr::Math(_, a, b) => self.outside(a) && self.outside(b),
            _ => false,
        }
    }

    // The rows a filter allows, quickly, when it pins this source's one-column primary key to
    // `= value` or `IN (values)` in its top AND. None when it doesn't, or the value can't be
    // worked out yet.
    fn pinned(&self, e: Option<&Expr>, scope: &Scope, db: &Database) -> Option<Vec<usize>> {
        let t = self.table?;
        let [key] = t.key[..] else { return None };
        let key = &t.columns[key];
        let is_key =
            |e: &Expr| matches!(e, Expr::Column(q, c) if c == key && self.mine(q.as_deref()));
        let find = |v: &Expr| Some(t.index.get(&db.eval(v, scope)?.key()).copied());
        match e? {
            Expr::And(a, b) => self
                .pinned(Some(a), scope, db)
                .or_else(|| self.pinned(Some(b), scope, db)),
            Expr::Compare("=", a, b) => {
                let v = if is_key(a) && self.outside(b) {
                    b
                } else if is_key(b) && self.outside(a) {
                    a
                } else {
                    return None;
                };
                Some(find(v)?.into_iter().collect())
            }
            Expr::In(a, list, false) if is_key(a) && list.iter().all(|v| self.outside(v)) => list
                .iter()
                .map(find)
                .collect::<Option<Vec<_>>>()
                .map(|v| v.into_iter().flatten().collect()),
            _ => None,
        }
    }
}

struct Rows {
    columns: Vec<String>,
    rows: Vec<Vec<Value>>,
}

fn sort_key(a: &Value, b: &Value) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    match (a, b) {
        (Value::Null, Value::Null) => Ordering::Equal,
        (Value::Null, _) => Ordering::Less,
        (_, Value::Null) => Ordering::Greater,
        _ => a.compare(b).unwrap_or(Ordering::Equal),
    }
}

#[derive(Default)]
pub struct Table {
    pub columns: Vec<String>,
    defaults: Vec<Value>,
    key: Vec<usize>,
    pub rows: Vec<Vec<Value>>,
    index: HashMap<String, usize>,
}

impl Table {
    pub fn column(&self, name: &str) -> Option<usize> {
        self.columns.iter().position(|c| c == name)
    }

    fn key_of(&self, row: &[Value]) -> Option<String> {
        (!self.key.is_empty()).then(|| {
            self.key
                .iter()
                .map(|&k| row.get(k).map_or(String::new(), Value::key))
                .collect::<Vec<_>>()
                .join("\u{1}")
        })
    }

    fn reindex(&mut self) {
        self.index.clear();
        for (i, r) in self.rows.iter().enumerate() {
            if let Some(k) = self.key_of(r) {
                self.index.insert(k, i);
            }
        }
    }

    fn remove(&mut self, gone: &[usize]) {
        let mut drop = vec![false; self.rows.len()];
        for &i in gone {
            drop[i] = true;
        }
        let mut k = 0;
        self.rows.retain(|_| {
            k += 1;
            !drop[k - 1]
        });
        self.reindex();
    }
}

// What an INSERT does with one row it brings.
enum Put {
    Add(Vec<Value>),
    Replace(usize, Vec<Value>),
    Change(usize, Vec<(usize, Value)>),
    Keep,
}

#[derive(Default)]
pub struct Database {
    pub tables: HashMap<String, Table>,
    // Statements on kept tables that couldn't be followed.
    pub skipped: usize,
    // Rows looked at by the statement running, to stop one that would take too long.
    steps: Cell<usize>,
}

impl Database {
    pub fn keeping(names: &[&str]) -> Database {
        Database {
            tables: names
                .iter()
                .map(|n| ((*n).to_owned(), Table::default()))
                .collect(),
            ..Database::default()
        }
    }

    pub fn table(&self, name: &str) -> Option<&Table> {
        self.tables.get(name)
    }

    // Replays one file's statements.
    pub fn run(&mut self, sql: &str) {
        let all = tokens(sql);
        for statement in all.split(|t| *t == Token::Symbol(";")) {
            let Some((table, temporary)) = target(statement) else {
                continue;
            };
            let room = self.tables.len() < MAX_TABLES;
            if !(self.tables.contains_key(&table) || (temporary && room)) {
                continue;
            }
            self.steps.set(0);
            if self.statement(statement, &table).is_none() {
                self.skipped += 1;
            }
        }
    }

    fn step(&self) -> Option<()> {
        let n = self.steps.get() + 1;
        self.steps.set(n);
        (n <= MAX_STEPS).then_some(())
    }

    // The value of `e`; None when it names a column, table or function this doesn't know.
    #[allow(
        clippy::too_many_lines,
        reason = "one arm per kind of expression reads best in one place"
    )]
    fn eval(&self, e: &Expr, scope: &Scope) -> Option<Value> {
        Some(match e {
            Expr::Value(v) => v.clone(),
            Expr::Column(t, c) => scope.get(t.as_deref(), c)?,
            Expr::Incoming(c) => {
                let (columns, values) = scope.incoming?;
                values.get(columns.iter().position(|x| x == c)?)?.clone()
            }
            Expr::Not(a) => boolean(self.eval(a, scope)?.truthy().map(|b| !b)),
            Expr::Neg(a) => match self.eval(a, scope)? {
                Value::Int(i) => Value::Int(i.checked_neg()?),
                v => v.real().map_or(Value::Null, |r| Value::Real(-r)),
            },
            Expr::And(a, b) => {
                let (x, y) = (self.eval(a, scope)?.truthy(), self.eval(b, scope)?.truthy());
                boolean(match (x, y) {
                    (Some(false), _) | (_, Some(false)) => Some(false),
                    (Some(true), Some(true)) => Some(true),
                    _ => None,
                })
            }
            Expr::Or(a, b) => {
                let (x, y) = (self.eval(a, scope)?.truthy(), self.eval(b, scope)?.truthy());
                boolean(match (x, y) {
                    (Some(true), _) | (_, Some(true)) => Some(true),
                    (Some(false), Some(false)) => Some(false),
                    _ => None,
                })
            }
            Expr::Compare(op, a, b) => {
                let ord = self.eval(a, scope)?.compare(&self.eval(b, scope)?);
                boolean(ord.map(|o| match *op {
                    "=" => o.is_eq(),
                    "<>" | "!=" => o.is_ne(),
                    "<" => o.is_lt(),
                    ">" => o.is_gt(),
                    "<=" => o.is_le(),
                    _ => o.is_ge(),
                }))
            }
            Expr::Math(op, a, b) => {
                let (x, y) = (self.eval(a, scope)?, self.eval(b, scope)?);
                match (op, &x, &y) {
                    (_, Value::Null, _) | (_, _, Value::Null) => Value::Null,
                    (&"+", Value::Int(i), Value::Int(j)) => Value::Int(i.checked_add(*j)?),
                    (&"-", Value::Int(i), Value::Int(j)) => Value::Int(i.checked_sub(*j)?),
                    (&"*", Value::Int(i), Value::Int(j)) => Value::Int(i.checked_mul(*j)?),
                    _ => {
                        let (i, j) = (x.real().unwrap_or(0.0), y.real().unwrap_or(0.0));
                        match *op {
                            "+" => Value::Real(i + j),
                            "-" => Value::Real(i - j),
                            "*" => Value::Real(i * j),
                            _ if j == 0.0 => Value::Null,
                            _ => Value::Real(i / j),
                        }
                    }
                }
            }
            Expr::IsNull(a, not) => boolean(Some((self.eval(a, scope)? == Value::Null) != *not)),
            Expr::In(a, list, not) => {
                let v = self.eval(a, scope)?;
                let list = list
                    .iter()
                    .map(|x| self.eval(x, scope))
                    .collect::<Option<Vec<_>>>()?;
                boolean(one_of(&v, &list).map(|f| f != *not))
            }
            Expr::InSelect(a, s, not) => {
                let v = self.eval(a, scope)?;
                let list: Vec<Value> = self
                    .query(s, Some(scope))?
                    .rows
                    .into_iter()
                    .filter_map(|r| r.into_iter().next())
                    .collect();
                boolean(one_of(&v, &list).map(|f| f != *not))
            }
            Expr::Exists(s) => boolean(Some(!self.query(s, Some(scope))?.rows.is_empty())),
            Expr::Scalar(s) => self
                .query(s, Some(scope))?
                .rows
                .into_iter()
                .next()
                .and_then(|r| r.into_iter().next())
                .unwrap_or(Value::Null),
            Expr::Between(a, low, high, not) => {
                let v = self.eval(a, scope)?;
                let (l, h) = (
                    v.compare(&self.eval(low, scope)?),
                    v.compare(&self.eval(high, scope)?),
                );
                boolean(l.zip(h).map(|(l, h)| (l.is_ge() && h.is_le()) != *not))
            }
            Expr::Like(a, p, not) => match (self.eval(a, scope)?, self.eval(p, scope)?) {
                (Value::Null, _) | (_, Value::Null) => Value::Null,
                (t, p) => boolean(Some(like(&t.text(), &p.text()) != *not)),
            },
            Expr::Case(subject, arms, otherwise) => {
                let subject = match subject {
                    Some(s) => Some(self.eval(s, scope)?),
                    None => None,
                };
                for (when, then) in arms {
                    let w = self.eval(when, scope)?;
                    let hit = match &subject {
                        Some(s) => s.compare(&w).is_some_and(std::cmp::Ordering::is_eq),
                        None => w.truthy() == Some(true),
                    };
                    if hit {
                        return self.eval(then, scope);
                    }
                }
                match otherwise {
                    Some(o) => self.eval(o, scope)?,
                    None => Value::Null,
                }
            }
            Expr::Call(f, args) => {
                let args: Vec<Value> = args
                    .iter()
                    .map(|a| self.eval(a, scope))
                    .collect::<Option<_>>()?;
                call(f, args)?
            }
        })
    }

    // Runs a SELECT. `outer` is the statement a subquery sits in, which it can name columns of.
    fn query(&self, q: &Select, outer: Option<&Scope>) -> Option<Rows> {
        let mut rels = Vec::with_capacity(q.from.len());
        for s in &q.from {
            rels.push(match &s.what {
                SourceKind::Table(name) => {
                    let t = self.tables.get(name)?;
                    Rel {
                        alias: &s.alias,
                        name,
                        columns: Cow::Borrowed(&t.columns),
                        rows: Cow::Borrowed(&t.rows),
                        table: Some(t),
                        nulls: vec![Value::Null; t.columns.len()],
                    }
                }
                SourceKind::Derived(inner) => {
                    let r = self.query(inner, None)?;
                    Rel {
                        alias: &s.alias,
                        name: &s.alias,
                        nulls: vec![Value::Null; r.columns.len()],
                        columns: Cow::Owned(r.columns),
                        rows: Cow::Owned(r.rows),
                        table: None,
                    }
                }
            });
        }
        let mut columns = Vec::new();
        for item in &q.items {
            match item {
                Item::All(t) => {
                    for r in rels.iter().filter(|r| r.mine(t.as_deref())) {
                        columns.extend(r.columns.iter().cloned());
                    }
                }
                Item::Expr(e, alias) => columns.push(match (alias, e) {
                    (Some(a), _) => a.clone(),
                    (None, Expr::Column(_, c)) => c.clone(),
                    _ => String::new(),
                }),
            }
        }
        let mut found: Vec<(Vec<Value>, Vec<Value>)> = Vec::new();
        let mut frames = Vec::with_capacity(rels.len());
        self.walk(
            &rels,
            &q.from,
            q.filter.as_ref(),
            &mut frames,
            outer,
            &mut |scope| {
                if found.len() >= MAX_ROWS {
                    return None;
                }
                let mut row = Vec::with_capacity(columns.len());
                for item in &q.items {
                    match item {
                        Item::All(t) => {
                            for f in scope.frames {
                                if t.as_deref().is_none_or(|t| t == f.alias || t == f.name) {
                                    row.extend(f.values.iter().cloned());
                                }
                            }
                        }
                        Item::Expr(e, _) => row.push(self.eval(e, scope)?),
                    }
                }
                let keys = q
                    .order
                    .iter()
                    .map(|(e, _)| self.eval(e, scope))
                    .collect::<Option<Vec<_>>>()?;
                found.push((keys, row));
                Some(())
            },
        )?;
        found.sort_by(|a, b| {
            for (i, (_, desc)) in q.order.iter().enumerate() {
                let o = sort_key(&a.0[i], &b.0[i]);
                let o = if *desc { o.reverse() } else { o };
                if o.is_ne() {
                    return o;
                }
            }
            std::cmp::Ordering::Equal
        });
        if let Some(n) = q.limit {
            found.truncate(n);
        }
        let mut rows: Vec<Vec<Value>> = found.into_iter().map(|(_, r)| r).collect();
        for next in &q.union {
            rows.extend(self.query(next, outer)?.rows);
            if rows.len() > MAX_ROWS {
                return None;
            }
        }
        Some(Rows { columns, rows })
    }

    // Calls `f` for each combination of the sources' rows that their ONs and the filter allow,
    // as nested loops, with a key lookup in place of a loop wherever a source's key is pinned.
    fn walk<'r>(
        &self,
        rels: &'r [Rel<'r>],
        from: &[Source],
        filter: Option<&Expr>,
        frames: &mut Vec<Frame<'r>>,
        outer: Option<&Scope>,
        f: &mut dyn FnMut(&Scope) -> Option<()>,
    ) -> Option<()> {
        let k = frames.len();
        let Some(rel) = rels.get(k) else {
            let scope = Scope {
                frames,
                incoming: None,
                outer,
            };
            if let Some(w) = filter {
                if self.eval(w, &scope)?.truthy() != Some(true) {
                    return Some(());
                }
            }
            return f(&scope);
        };
        let on = from[k].on.as_ref();
        let candidates = {
            let scope = Scope {
                frames,
                incoming: None,
                outer,
            };
            rel.pinned(on, &scope, self)
                .or_else(|| rel.pinned(filter, &scope, self))
        };
        let candidates = candidates.unwrap_or_else(|| (0..rel.rows.len()).collect());
        let mut matched = false;
        for i in candidates {
            self.step()?;
            frames.push(Frame {
                alias: rel.alias,
                name: rel.name,
                columns: &rel.columns,
                values: &rel.rows[i],
                row: i,
            });
            let hit = match on {
                None => Some(true),
                Some(e) => {
                    let scope = Scope {
                        frames,
                        incoming: None,
                        outer,
                    };
                    self.eval(e, &scope).map(|v| v.truthy() == Some(true))
                }
            };
            let went = match hit {
                Some(true) => {
                    matched = true;
                    self.walk(rels, from, filter, frames, outer, f)
                }
                Some(false) => Some(()),
                None => None,
            };
            frames.pop();
            went?;
        }
        if !matched && from[k].left {
            frames.push(Frame {
                alias: rel.alias,
                name: rel.name,
                columns: &rel.columns,
                values: &rel.nulls,
                row: usize::MAX,
            });
            let went = self.walk(rels, from, filter, frames, outer, f);
            frames.pop();
            went?;
        }
        Some(())
    }

    // The rows of `from` a filter picks, as indexes into its source number `target`.
    fn picked(&self, from: &[Source], filter: Option<&Expr>, target: usize) -> Option<Vec<usize>> {
        let rels = from
            .iter()
            .map(|s| {
                let SourceKind::Table(name) = &s.what else {
                    return None;
                };
                let t = self.tables.get(name)?;
                Some(Rel {
                    alias: &s.alias,
                    name,
                    columns: Cow::Borrowed(&t.columns),
                    rows: Cow::Borrowed(&t.rows),
                    table: Some(t),
                    nulls: vec![Value::Null; t.columns.len()],
                })
            })
            .collect::<Option<Vec<_>>>()?;
        let mut out = Vec::new();
        let mut frames = Vec::with_capacity(rels.len());
        self.walk(&rels, from, filter, &mut frames, None, &mut |scope| {
            let row = scope.frames.get(target)?.row;
            if row != usize::MAX && out.last() != Some(&row) {
                out.push(row);
            }
            Some(())
        })?;
        out.sort_unstable();
        out.dedup();
        Some(out)
    }

    fn statement(&mut self, s: &[Token], name: &str) -> Option<()> {
        let mut p = Parser {
            t: s,
            at: 0,
            depth: 0,
        };
        let Token::Word(verb) = p.next()? else {
            return None;
        };
        match verb.as_str() {
            "create" => {
                p.word("temporary");
                if !p.word("table") {
                    return Some(());
                }
                let keep = p.word("if") && p.word("not") && p.word("exists");
                if p.name()? != name {
                    return None;
                }
                if keep && self.tables.get(name).is_some_and(|t| !t.columns.is_empty()) {
                    return Some(());
                }
                let table = create(&mut p)?;
                self.tables.insert(name.to_owned(), table);
            }
            "drop" => {
                *self.tables.get_mut(name)? = Table::default();
            }
            "truncate" => {
                let t = self.tables.get_mut(name)?;
                t.rows.clear();
                t.index.clear();
            }
            "insert" | "replace" => self.insert(&mut p, name, verb == "replace")?,
            "update" => self.update(&mut p, name)?,
            "delete" => self.delete(&mut p, name)?,
            _ => return None,
        }
        Some(())
    }

    fn delete(&mut self, p: &mut Parser, name: &str) -> Option<()> {
        for w in ["low_priority", "quick", "ignore"] {
            p.word(w);
        }
        let alias = if p.word("from") {
            None
        } else {
            let a = p.name()?;
            if !p.word("from") {
                return None;
            }
            Some(a)
        };
        let from = p.sources()?;
        let filter = p.filter()?;
        p.limit()?;
        if !p.done() {
            return None;
        }
        let target = match &alias {
            None if from.len() == 1 => 0,
            None => return None,
            Some(a) => from.iter().position(|s| s.alias == *a)?,
        };
        if !matches!(&from[target].what, SourceKind::Table(t) if t == name) {
            return None;
        }
        let gone = self.picked(&from, filter.as_ref(), target)?;
        self.tables.get_mut(name)?.remove(&gone);
        Some(())
    }

    fn insert(&mut self, p: &mut Parser, name: &str, replace: bool) -> Option<()> {
        for w in ["low_priority", "delayed", "high_priority"] {
            p.word(w);
        }
        // A plain INSERT of a key that's there fails, and IGNORE drops it quietly: either way
        // the row already there stays.
        p.word("ignore");
        p.word("into");
        if p.name()? != name {
            return None;
        }
        let t = self.tables.get(name)?;
        if t.columns.is_empty() {
            return None;
        }
        let columns: Vec<usize> = if p.symbol("(") {
            let mut cols = vec![t.column(&p.name()?)?];
            while p.symbol(",") {
                cols.push(t.column(&p.name()?)?);
            }
            p.expect(")")?;
            cols
        } else {
            (0..t.columns.len()).collect()
        };
        let incoming = self.incoming(p, t, &columns)?;
        let mut on_duplicate = Vec::new();
        if p.word("on") {
            if !(p.word("duplicate") && p.word("key") && p.word("update")) {
                return None;
            }
            on_duplicate = assignments(p, t, name, name)?;
        }
        if !p.done() {
            return None;
        }
        for row in incoming {
            let put = {
                let t = self.tables.get(name)?;
                match t.key_of(&row).and_then(|k| t.index.get(&k).copied()) {
                    Some(i) if replace => Put::Replace(i, row),
                    Some(i) if !on_duplicate.is_empty() => {
                        let frames = [Frame {
                            alias: name,
                            name,
                            columns: &t.columns,
                            values: &t.rows[i],
                            row: i,
                        }];
                        let scope = Scope {
                            frames: &frames,
                            incoming: Some((&t.columns, &row)),
                            outer: None,
                        };
                        let new = on_duplicate
                            .iter()
                            .map(|(c, e)| Some((*c, self.eval(e, &scope)?)))
                            .collect::<Option<Vec<_>>>()?;
                        Put::Change(i, new)
                    }
                    Some(_) => Put::Keep,
                    None if t.rows.len() < MAX_ROWS => Put::Add(row),
                    None => return None,
                }
            };
            let t = self.tables.get_mut(name)?;
            match put {
                Put::Add(row) => {
                    if let Some(k) = t.key_of(&row) {
                        t.index.insert(k, t.rows.len());
                    }
                    t.rows.push(row);
                }
                Put::Replace(i, row) => t.rows[i] = row,
                Put::Change(i, new) => {
                    for (c, v) in new {
                        t.rows[i][c] = v;
                    }
                    t.reindex();
                }
                Put::Keep => {}
            }
        }
        Some(())
    }

    // The rows an INSERT brings, from VALUES or a SELECT, filled out with the table's defaults.
    fn incoming(&self, p: &mut Parser, t: &Table, columns: &[usize]) -> Option<Vec<Vec<Value>>> {
        let mut incoming = Vec::new();
        if p.word("values") || p.word("value") {
            loop {
                p.expect("(")?;
                let mut row = t.defaults.clone();
                for (n, &c) in columns.iter().enumerate() {
                    if n > 0 {
                        p.expect(",")?;
                    }
                    row[c] = self.eval(&p.expr()?, &Scope::EMPTY)?;
                }
                p.expect(")")?;
                incoming.push(row);
                if !p.symbol(",") {
                    break;
                }
            }
        } else if p.peek_word("select") {
            let got = self.query(&p.select()?, None)?;
            if got.columns.len() != columns.len() {
                return None;
            }
            for values in got.rows {
                let mut row = t.defaults.clone();
                for (&c, v) in columns.iter().zip(values) {
                    row[c] = v;
                }
                incoming.push(row);
            }
        } else {
            return None;
        }
        Some(incoming)
    }

    fn update(&mut self, p: &mut Parser, name: &str) -> Option<()> {
        p.word("low_priority");
        p.word("ignore");
        let from = p.sources()?;
        if !matches!(&from[0].what, SourceKind::Table(t) if t == name) || !p.word("set") {
            return None;
        }
        let t = self.tables.get(name)?;
        let set = assignments(p, t, name, &from[0].alias)?;
        let filter = p.filter()?;
        p.limit()?;
        if !p.done() {
            return None;
        }
        let rels = from
            .iter()
            .map(|s| {
                let SourceKind::Table(n) = &s.what else {
                    return None;
                };
                let t = self.tables.get(n)?;
                Some(Rel {
                    alias: &s.alias,
                    name: n,
                    columns: Cow::Borrowed(&t.columns),
                    rows: Cow::Borrowed(&t.rows),
                    table: Some(t),
                    nulls: vec![Value::Null; t.columns.len()],
                })
            })
            .collect::<Option<Vec<_>>>()?;
        // Worked out against the table as it was, then written, as MySQL does for a join.
        let mut changes: Vec<(usize, Vec<(usize, Value)>)> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut frames = Vec::with_capacity(rels.len());
        self.walk(
            &rels,
            &from,
            filter.as_ref(),
            &mut frames,
            None,
            &mut |scope| {
                let row = scope.frames.first()?.row;
                if seen.insert(row) {
                    let new = set
                        .iter()
                        .map(|(c, e)| Some((*c, self.eval(e, scope)?)))
                        .collect::<Option<Vec<_>>>()?;
                    changes.push((row, new));
                }
                Some(())
            },
        )?;
        let t = self.tables.get_mut(name)?;
        let touches_key = set.iter().any(|(c, _)| t.key.contains(c));
        for (i, new) in changes {
            for (c, v) in new {
                t.rows[i][c] = v;
            }
        }
        if touches_key {
            t.reindex();
        }
        Some(())
    }
}

fn one_of(v: &Value, list: &[Value]) -> Option<bool> {
    let mut found = Some(false);
    for item in list {
        match v.compare(item) {
            Some(o) if o.is_eq() => return Some(true),
            None => found = None,
            _ => {}
        }
    }
    found
}

fn call(f: &str, args: Vec<Value>) -> Option<Value> {
    let text = |i: usize| args.get(i).map(Value::text);
    Some(match (f, args.first()) {
        ("if", _) => match &args[..] {
            [cond, yes, no] => {
                if cond.truthy() == Some(true) {
                    yes.clone()
                } else {
                    no.clone()
                }
            }
            _ => return None,
        },
        ("coalesce" | "ifnull", _) => args
            .into_iter()
            .find(|a| *a != Value::Null)
            .unwrap_or(Value::Null),
        _ if args.contains(&Value::Null) => Value::Null,
        ("lower", _) => Value::Text(text(0)?.to_lowercase()),
        ("upper", _) => Value::Text(text(0)?.to_uppercase()),
        ("trim", _) => Value::Text(text(0)?.trim().to_owned()),
        ("concat", _) => Value::Text(args.iter().map(Value::text).collect()),
        ("substring_index", _) => {
            Value::Text(substring_index(&text(0)?, &text(1)?, args.get(2)?.int()?))
        }
        _ => return None,
    })
}

// The table a statement changes, and whether it makes a temporary one, which is kept whatever
// its name since later statements in the file read it.
fn target(s: &[Token]) -> Option<(String, bool)> {
    let mut p = Parser {
        t: s,
        at: 0,
        depth: 0,
    };
    let Token::Word(verb) = p.next()? else {
        return None;
    };
    let skip = |p: &mut Parser, words: &[&str]| {
        for w in words {
            p.word(w);
        }
    };
    match verb.as_str() {
        "create" | "drop" => {
            let temporary = p.word("temporary");
            if !p.word("table") {
                return None;
            }
            skip(&mut p, &["if", "not", "exists"]);
            Some((p.name()?, temporary && verb == "create"))
        }
        "truncate" => {
            p.word("table");
            Some((p.name()?, false))
        }
        "insert" | "replace" => {
            skip(
                &mut p,
                &["low_priority", "delayed", "high_priority", "ignore", "into"],
            );
            Some((p.name()?, false))
        }
        "update" => {
            skip(&mut p, &["low_priority", "ignore"]);
            Some((p.name()?, false))
        }
        "delete" => {
            skip(&mut p, &["low_priority", "quick", "ignore"]);
            if p.word("from") {
                return Some((p.name()?, false));
            }
            // DELETE alias FROM table alias JOIN ...: the table the alias names.
            let alias = p.name()?;
            if !p.word("from") {
                return None;
            }
            let from = p.sources()?;
            from.iter().find_map(|s| match &s.what {
                SourceKind::Table(t) if s.alias == alias || *t == alias => Some((t.clone(), false)),
                _ => None,
            })
        }
        _ => None,
    }
}

fn create(p: &mut Parser) -> Option<Table> {
    p.expect("(")?;
    let mut t = Table::default();
    let mut key_names = Vec::new();
    loop {
        let first = p.next()?;
        let starts_key = matches!(&first, Token::Word(w) if w == "primary");
        let other = matches!(
            &first,
            Token::Word(w) if matches!(
                w.as_str(),
                "key" | "unique" | "index" | "constraint" | "foreign" | "fulltext" | "spatial"
            )
        );
        if starts_key {
            p.word("key");
            p.expect("(")?;
            loop {
                key_names.push(p.name()?);
                if p.symbol("(") {
                    p.next()?;
                    p.expect(")")?;
                }
                if !p.symbol(",") {
                    break;
                }
            }
            p.expect(")")?;
        } else if !other {
            let (Token::Name(c) | Token::Word(c)) = first else {
                return None;
            };
            t.columns.push(c);
            t.defaults.push(Value::Null);
        }
        // The rest of the definition, up to the comma or bracket that ends it.
        let mut depth = 0usize;
        loop {
            match p.peek()? {
                Token::Symbol("(") => depth += 1,
                Token::Symbol(")" | ",") if depth == 0 => break,
                Token::Symbol(")") => depth -= 1,
                Token::Word(w) if w == "default" && depth == 0 && !starts_key && !other => {
                    p.next()?;
                    let v = match p.next()? {
                        Token::Text(x) => Value::Text(x),
                        Token::Number(n) => number(&n)?,
                        Token::Symbol("-") => match number(&match p.next()? {
                            Token::Number(n) => n,
                            _ => return None,
                        })? {
                            Value::Int(i) => Value::Int(-i),
                            Value::Real(r) => Value::Real(-r),
                            v => v,
                        },
                        _ => Value::Null,
                    };
                    if let Some(d) = t.defaults.last_mut() {
                        *d = v;
                    }
                    continue;
                }
                _ => {}
            }
            p.next()?;
        }
        if p.symbol(")") {
            break;
        }
        p.expect(",")?;
    }
    t.key = key_names
        .iter()
        .map(|k| t.column(k))
        .collect::<Option<_>>()?;
    Some(t)
}

// `col = expr, ...` for table `t`, which the statement calls `name` or `alias`. Setting another
// table's column isn't followed.
fn assignments(p: &mut Parser, t: &Table, name: &str, alias: &str) -> Option<Vec<(usize, Expr)>> {
    let mut out = Vec::new();
    loop {
        let (table, column) = p.qualified()?;
        if table.is_some_and(|x| x != name && x != alias) {
            return None;
        }
        let c = t.column(&column)?;
        p.expect("=")?;
        out.push((c, p.expr()?));
        if !p.symbol(",") {
            return Some(out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCHEMA: &str = "
        -- a comment; with a semicolon
        DROP TABLE IF EXISTS `pools`;
        CREATE TABLE `pools` (
          `poolId` int(10) unsigned NOT NULL,
          `name` varchar(50) NOT NULL DEFAULT 'none',
          `genusId` int(10) DEFAULT '0',
          PRIMARY KEY (`poolId`),
          KEY `genus` (`genusId`)
        ) ENGINE=InnoDB;
        /*!40000 ALTER TABLE `pools` DISABLE KEYS */;
        INSERT INTO `pools` VALUES (1,'wharf_rat',12),(2,'It''s a \\'wolf\\'',3);
        INSERT INTO `other` VALUES (1);
    ";

    fn db(extra: &str) -> Database {
        let mut d = Database::keeping(&["pools"]);
        d.run(SCHEMA);
        d.run(extra);
        d
    }

    fn names(d: &Database) -> Vec<String> {
        let t = d.table("pools").unwrap();
        let c = t.column("name").unwrap();
        t.rows.iter().map(|r| r[c].text()).collect()
    }

    #[test]
    fn dumps_fill_the_kept_tables() {
        let d = db("");
        assert_eq!(names(&d), ["wharf_rat", "It's a 'wolf'"]);
        assert_eq!(d.skipped, 0);
        assert!(d.table("other").is_none());
    }

    #[test]
    fn inserts_follow_the_primary_key() {
        let d = db(
            "INSERT IGNORE INTO pools (poolId, name) VALUES (1, 'dup'), (3, 'crab');
                    REPLACE INTO pools (poolId, name) VALUES (2, 'wolf');
                    INSERT INTO pools (poolId, name) VALUES (3, 'x')
                      ON DUPLICATE KEY UPDATE name = CONCAT(name, '!', VALUES(name));",
        );
        assert_eq!(names(&d), ["wharf_rat", "wolf", "crab!x"]);
        let t = d.table("pools").unwrap();
        assert_eq!(
            t.rows[1][2].int(),
            Some(0),
            "a column left out takes its default"
        );
    }

    #[test]
    fn updates_and_deletes_pick_rows_by_their_where() {
        let d = db("UPDATE `pools` SET `name`='rat', genusId = genusId + 1 WHERE `poolId`=1 AND (`name`='WHARF_RAT' OR name IS NULL);
                    UPDATE pools p SET p.genusId = 9 WHERE p.poolId IN (2, 5) AND name LIKE 'it%wolf_';
                    INSERT INTO pools VALUES (7,'gone',0),(8,'kept',0);
                    DELETE FROM pools WHERE poolId BETWEEN 6 AND 7 OR LOWER(TRIM(name)) = 'nothing';");
        assert_eq!(names(&d), ["rat", "It's a 'wolf'", "kept"]);
        let t = d.table("pools").unwrap();
        let genus: Vec<i64> = t.rows.iter().filter_map(|r| r[2].int()).collect();
        assert_eq!(genus, [13, 9, 0]);
    }

    #[test]
    fn what_it_cant_follow_is_counted_not_guessed() {
        let d = db("UPDATE pools t JOIN other o ON o.id = t.poolId SET t.name = 'x';
                    DELETE p FROM pools p JOIN other o ON o.id = p.poolId;
                    UPDATE pools SET name = 'x' WHERE poolId = 1 AND EXISTS (SELECT 1 FROM other);
                    UPDATE pools SET name = SOUNDEX(name) WHERE poolId = 1;
                    INSERT INTO pools (poolId, name) SELECT MIN(poolId) + 10, name FROM pools GROUP BY name;");
        assert_eq!(d.skipped, 5);
        assert_eq!(names(&d), ["wharf_rat", "It's a 'wolf'"]);
    }

    #[test]
    fn inserts_can_select_with_subqueries() {
        let d = db("INSERT INTO pools (poolId, name, genusId)
                      SELECT 3, CONCAT(name, '_big'), genusId FROM pools WHERE poolId = 1;
                    INSERT INTO pools (poolId, name) SELECT 4, 'gated' FROM DUAL
                      WHERE EXISTS (SELECT 1 FROM pools WHERE poolId = 2);
                    INSERT INTO pools (poolId, name) SELECT 5, 'never' FROM DUAL
                      WHERE EXISTS (SELECT 1 FROM pools WHERE poolId = 99);
                    INSERT INTO pools (poolId, name, genusId) SELECT 6, 'next',
                      COALESCE((SELECT genusId FROM pools WHERE genusId < 50
                        ORDER BY (poolId = 2) DESC, poolId LIMIT 1), 0);
                    INSERT INTO pools (poolId, name) SELECT v.* FROM (SELECT 7 AS poolId, 'u1' AS name
                      UNION ALL SELECT 8, 'u2') v WHERE NOT EXISTS (SELECT 1 FROM pools p WHERE p.name = v.name);");
        assert_eq!(d.skipped, 0);
        assert_eq!(
            names(&d),
            [
                "wharf_rat",
                "It's a 'wolf'",
                "wharf_rat_big",
                "gated",
                "next",
                "u1",
                "u2"
            ]
        );
        let t = d.table("pools").unwrap();
        assert_eq!(t.rows[2][2].int(), Some(12));
        assert_eq!(
            t.rows[4][2].int(),
            Some(3),
            "the subquery's sort put pool 2 first"
        );
    }

    #[test]
    fn updates_and_deletes_can_join() {
        let d = db("CREATE TEMPORARY TABLE tmp (id int, label varchar(9));
                    INSERT INTO tmp VALUES (1, 'Rat/Wharf'), (2, 'Wolf/Grey');
                    UPDATE pools t JOIN tmp s ON s.id = t.poolId
                      SET t.name = CASE t.poolId WHEN 1 THEN SUBSTRING_INDEX(s.label, '/', -1) ELSE t.name END,
                          t.genusId = IF(t.genusId > 5, 0, t.genusId)
                      WHERE t.poolId IN (1, 2);
                    INSERT INTO pools VALUES (3, 'loose', 0);
                    DELETE p FROM pools p LEFT JOIN tmp s ON s.id = p.poolId WHERE s.id IS NULL;
                    DROP TEMPORARY TABLE tmp;");
        assert_eq!(d.skipped, 0);
        assert_eq!(names(&d), ["Wharf", "It's a 'wolf'"]);
        let genus: Vec<i64> = d
            .table("pools")
            .unwrap()
            .rows
            .iter()
            .filter_map(|r| r[2].int())
            .collect();
        assert_eq!(genus, [0, 3]);
    }

    #[test]
    fn a_runaway_join_stops() {
        let mut d = Database::keeping(&["n"]);
        d.run("CREATE TABLE n (v int);");
        let values: Vec<String> = (0..300).map(|i| format!("({i})")).collect();
        d.run(&format!("INSERT INTO n VALUES {};", values.join(",")));
        d.run("DELETE a FROM n a JOIN n b ON a.v < b.v JOIN n c ON b.v < c.v;");
        assert_eq!(d.skipped, 1);
        assert_eq!(d.table("n").unwrap().rows.len(), 300);
    }

    #[test]
    fn create_if_not_exists_keeps_the_table() {
        let d = db("CREATE TABLE IF NOT EXISTS pools (poolId int, PRIMARY KEY (poolId));");
        assert_eq!(names(&d).len(), 2);
    }

    #[test]
    fn nulls_never_match() {
        let d = db("UPDATE pools SET genusId = NULL WHERE poolId = 1;
                    UPDATE pools SET name = 'hit' WHERE genusId <> 3;");
        assert_eq!(names(&d), ["wharf_rat", "It's a 'wolf'"]);
    }
}
