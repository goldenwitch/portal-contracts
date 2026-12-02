// SPDX-License-Identifier: BUSL-1.1
//! The contract notation, which the crate documentation describes: parsing, and writing an
//! expression back in canonical form.

use alloc::{boxed::Box, format, string::String, vec::Vec};

use crate::{Error, Problem};

/// A word the notation reserves: `kind` marks a kind of conversation, `end` names the state a
/// conversation finishes in, and `pace` declares how a side's messages are paced.
pub(crate) const RESERVED: [&str; 3] = ["kind", "end", "pace"];

/// A contract as written.
#[derive(Debug)]
pub(crate) struct Grammar {
    pub rules: Vec<Rule>,
    pub paces: Vec<Pace>,
}

/// A declaration that, in a kind of conversation, a side's messages are paced by credit.
#[derive(Debug)]
pub(crate) struct Pace {
    pub kind: String,
    pub side: String,
    pub window: u32,
    pub line: usize,
}

enum Statement {
    Rule(Rule),
    Pace(Pace),
}

#[derive(Debug)]
pub(crate) struct Rule {
    pub name: String,
    pub kind: bool,
    pub body: Expr,
    pub line: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Expr {
    Message(Message),
    Ref(String),
    Seq(Vec<Expr>),
    Alt(Vec<Expr>),
    Star(Box<Expr>),
    Plus(Box<Expr>),
    Opt(Box<Expr>),
}

/// A message as a contract writes it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Message {
    /// The side that sends it.
    pub side: String,
    /// Its label.
    pub label: String,
    /// The names of its fields, in order.
    pub fields: Vec<String>,
}

pub(crate) fn parse(text: &str) -> Result<Grammar, Vec<Error>> {
    let mut rules = Vec::new();
    let mut paces = Vec::new();
    let mut errors = Vec::new();
    for (line, source) in logical_rules(text, &mut errors) {
        match parse_statement(&source, line) {
            Ok(Statement::Rule(rule)) => rules.push(rule),
            Ok(Statement::Pace(pace)) => paces.push(pace),
            Err(error) => errors.push(error),
        }
    }
    if errors.is_empty() {
        Ok(Grammar { rules, paces })
    } else {
        Err(errors)
    }
}

/// Joins each rule's lines, with the line it starts on, and drops comments.
fn logical_rules(text: &str, errors: &mut Vec<Error>) -> Vec<(usize, String)> {
    let mut rules: Vec<(usize, String)> = Vec::new();
    for (index, raw) in text.lines().enumerate() {
        let line = index + 1;
        let content = raw.split('#').next().unwrap_or("");
        if content.trim().is_empty() {
            continue;
        }
        if content.starts_with(char::is_whitespace) {
            match rules.last_mut() {
                Some((_, rule)) => {
                    rule.push(' ');
                    rule.push_str(content.trim());
                }
                None => errors.push(Error::at(
                    line,
                    Problem::Syntax(String::from("a continuation line with no rule above it")),
                )),
            }
        } else {
            rules.push((line, String::from(content.trim())));
        }
    }
    rules
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Lower(String),
    Upper(String),
    Number(String),
    Equals,
    Colon,
    Slash,
    Star,
    Plus,
    Question,
    Open,
    Close,
    Comma,
}

fn tokens(source: &str, line: usize) -> Result<Vec<Token>, Error> {
    let mut out = Vec::new();
    let mut chars = source.char_indices().peekable();
    while let Some((start, c)) = chars.next() {
        let token = match c {
            c if c.is_whitespace() => continue,
            '=' => Token::Equals,
            ':' => Token::Colon,
            '/' => Token::Slash,
            '*' => Token::Star,
            '+' => Token::Plus,
            '?' => Token::Question,
            '(' => Token::Open,
            ')' => Token::Close,
            ',' => Token::Comma,
            c if c.is_ascii_digit() => {
                let mut end = start + 1;
                while let Some(&(i, d)) = chars.peek() {
                    if d.is_ascii_alphanumeric() || d == '_' {
                        end = i + 1;
                        chars.next();
                    } else {
                        break;
                    }
                }
                Token::Number(String::from(&source[start..end]))
            }
            c if c.is_ascii_alphabetic() => {
                let mut end = start + c.len_utf8();
                while let Some(&(i, d)) = chars.peek() {
                    if d.is_ascii_alphanumeric() || d == '_' {
                        end = i + d.len_utf8();
                        chars.next();
                    } else {
                        break;
                    }
                }
                let word = String::from(&source[start..end]);
                if c.is_ascii_uppercase() {
                    Token::Upper(word)
                } else if word.bytes().all(|b| !b.is_ascii_uppercase()) {
                    Token::Lower(word)
                } else {
                    return Err(Error::at(
                        line,
                        Problem::Syntax(format!(
                            "`{word}` mixes cases: names are lower case, labels start upper case"
                        )),
                    ));
                }
            }
            other => {
                return Err(Error::at(
                    line,
                    Problem::Syntax(format!("unexpected `{other}`")),
                ));
            }
        };
        out.push(token);
    }
    Ok(out)
}

struct Parser {
    tokens: Vec<Token>,
    at: usize,
    line: usize,
}

fn parse_statement(source: &str, line: usize) -> Result<Statement, Error> {
    let mut p = Parser {
        tokens: tokens(source, line)?,
        at: 0,
        line,
    };
    if p.peek() == Some(&Token::Lower(String::from("pace")))
        && matches!(p.tokens.get(1), Some(Token::Lower(_)))
    {
        p.next();
        return parse_pace(&mut p).map(Statement::Pace);
    }
    parse_rule(&mut p).map(Statement::Rule)
}

/// `pace kind side window`: in conversations of `kind`, `side` sends only within the credit its
/// peer grants, and the peer may grant at most `window` messages beyond those it has consumed.
fn parse_pace(p: &mut Parser) -> Result<Pace, Error> {
    let kind = p.lower("a kind of conversation")?;
    let side = p.lower("a side")?;
    let window = match p.next() {
        Some(Token::Number(digits)) => match digits.parse::<u32>() {
            Ok(0) | Err(_) => {
                return Err(p.error(format!(
                    "a window is a whole number of messages, at least 1 and at most {}, not \
                     `{digits}`",
                    u32::MAX
                )));
            }
            Ok(window) => window,
        },
        Some(found) => {
            return Err(p.error(format!("expected a window, found {}", describe(&found))));
        }
        None => return Err(p.error(String::from("expected a window at the end of the line"))),
    };
    if let Some(token) = p.peek() {
        return Err(p.error(format!("unexpected {}", describe(token))));
    }
    Ok(Pace {
        kind,
        side,
        window,
        line: p.line,
    })
}

fn parse_rule(p: &mut Parser) -> Result<Rule, Error> {
    let line = p.line;
    let mut kind = false;
    let mut name = p.lower("a rule name")?;
    if name == "kind" && matches!(p.peek(), Some(Token::Lower(_))) {
        kind = true;
        name = p.lower("a rule name")?;
    }
    if RESERVED.contains(&name.as_str()) {
        return Err(p.error(format!("`{name}` is reserved and cannot name a rule")));
    }
    p.expect(&Token::Equals, "`=`")?;
    let body = p.alternatives()?;
    if let Some(token) = p.peek() {
        return Err(p.error(format!("unexpected {}", describe(token))));
    }
    Ok(Rule {
        name,
        kind,
        body,
        line,
    })
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn next(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.at).cloned();
        self.at += 1;
        token
    }

    fn error(&self, message: String) -> Error {
        Error::at(self.line, Problem::Syntax(message))
    }

    fn expect(&mut self, token: &Token, what: &str) -> Result<(), Error> {
        match self.next() {
            Some(ref found) if found == token => Ok(()),
            Some(found) => Err(self.error(format!("expected {what}, found {}", describe(&found)))),
            None => Err(self.error(format!("expected {what} at the end of the rule"))),
        }
    }

    fn lower(&mut self, what: &str) -> Result<String, Error> {
        match self.next() {
            Some(Token::Lower(word)) => Ok(word),
            Some(found) => Err(self.error(format!("expected {what}, found {}", describe(&found)))),
            None => Err(self.error(format!("expected {what} at the end of the rule"))),
        }
    }

    fn alternatives(&mut self) -> Result<Expr, Error> {
        let mut options = Vec::new();
        loop {
            // Parentheses do not change what alternatives mean, so nested ones are flattened.
            match self.sequence()? {
                Expr::Alt(inner) => options.extend(inner),
                option => options.push(option),
            }
            if self.peek() != Some(&Token::Slash) {
                break;
            }
            self.next();
        }
        Ok(if options.len() == 1 {
            options.remove(0)
        } else {
            Expr::Alt(options)
        })
    }

    fn sequence(&mut self) -> Result<Expr, Error> {
        let mut items = Vec::new();
        while matches!(self.peek(), Some(Token::Lower(_) | Token::Open)) {
            // Nor do they change what a sequence means.
            match self.postfix()? {
                Expr::Seq(inner) => items.extend(inner),
                item => items.push(item),
            }
        }
        match items.len() {
            0 => Err(match self.peek() {
                Some(token) => self.error(format!(
                    "expected a message or a rule, found {}",
                    describe(token)
                )),
                None => self.error(String::from(
                    "expected a message or a rule at the end of the rule",
                )),
            }),
            1 => Ok(items.remove(0)),
            _ => Ok(Expr::Seq(items)),
        }
    }

    fn postfix(&mut self) -> Result<Expr, Error> {
        let mut expr = self.primary()?;
        loop {
            expr = match self.peek() {
                Some(Token::Star) => Expr::Star(Box::new(expr)),
                Some(Token::Plus) => Expr::Plus(Box::new(expr)),
                Some(Token::Question) => Expr::Opt(Box::new(expr)),
                _ => return Ok(expr),
            };
            self.next();
        }
    }

    fn primary(&mut self) -> Result<Expr, Error> {
        match self.next() {
            Some(Token::Open) => {
                let inner = self.alternatives()?;
                self.expect(&Token::Close, "`)`")?;
                Ok(inner)
            }
            Some(Token::Lower(word)) => {
                if self.peek() != Some(&Token::Colon) {
                    return Ok(Expr::Ref(word));
                }
                self.next();
                let label = match self.next() {
                    Some(Token::Upper(label)) => label,
                    Some(found) => {
                        return Err(
                            self.error(format!("expected a label, found {}", describe(&found)))
                        );
                    }
                    None => {
                        return Err(
                            self.error(String::from("expected a label at the end of the rule"))
                        );
                    }
                };
                let mut fields = Vec::new();
                if self.peek() == Some(&Token::Open) {
                    self.next();
                    if self.peek() != Some(&Token::Close) {
                        fields.push(self.lower("a field name")?);
                        while self.peek() == Some(&Token::Comma) {
                            self.next();
                            fields.push(self.lower("a field name")?);
                        }
                    }
                    self.expect(&Token::Close, "`)`")?;
                }
                Ok(Expr::Message(Message {
                    side: word,
                    label,
                    fields,
                }))
            }
            Some(found) => Err(self.error(format!(
                "expected a message or a rule, found {}",
                describe(&found)
            ))),
            None => Err(self.error(String::from(
                "expected a message or a rule at the end of the rule",
            ))),
        }
    }
}

fn describe(token: &Token) -> String {
    match token {
        Token::Lower(word) | Token::Upper(word) | Token::Number(word) => format!("`{word}`"),
        Token::Equals => String::from("`=`"),
        Token::Colon => String::from("`:`"),
        Token::Slash => String::from("`/`"),
        Token::Star => String::from("`*`"),
        Token::Plus => String::from("`+`"),
        Token::Question => String::from("`?`"),
        Token::Open => String::from("`(`"),
        Token::Close => String::from("`)`"),
        Token::Comma => String::from("`,`"),
    }
}

/// Writes an expression in the notation's canonical form: single spaces, alternatives in a fixed
/// order, and parentheses only where they are needed.
pub(crate) fn render(expr: &Expr) -> String {
    render_at(expr, 0)
}

/// `level` is how tightly the surrounding notation binds: 0 inside alternatives, 1 inside a
/// sequence, 2 under a postfix operator.
fn render_at(expr: &Expr, level: u8) -> String {
    let (text, own) = match expr {
        Expr::Message(m) => (render_message(m), 3),
        Expr::Ref(name) => (name.clone(), 3),
        Expr::Seq(items) => {
            let parts: Vec<String> = items.iter().map(|item| render_at(item, 1)).collect();
            (parts.join(" "), 1)
        }
        Expr::Alt(options) => {
            let mut parts: Vec<String> =
                options.iter().map(|option| render_at(option, 0)).collect();
            parts.sort();
            (parts.join(" / "), 0)
        }
        Expr::Star(inner) => (format!("{}*", render_at(inner, 2)), 2),
        Expr::Plus(inner) => (format!("{}+", render_at(inner, 2)), 2),
        Expr::Opt(inner) => (format!("{}?", render_at(inner, 2)), 2),
    };
    if own < level {
        format!("({text})")
    } else {
        text
    }
}

pub(crate) fn render_message(m: &Message) -> String {
    if m.fields.is_empty() {
        format!("{}:{}", m.side, m.label)
    } else {
        format!("{}:{}({})", m.side, m.label, m.fields.join(", "))
    }
}
