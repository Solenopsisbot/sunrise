//! The regular expressions of `pack.mcmeta` filters and atlas sources, with the syntax and the
//! answers of the game's own (`java.util.regex`, as an unanchored search). They are asked of
//! namespaces and paths, so a character is one of the 128 of ASCII and a class is a bit for each.
use std::cell::RefCell;
use sunrise_core::{fast_hash::FxHashSet, java_string::to_lower_char};

type Set = u128;
type Alternatives = Vec<Vec<Node>>;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Edge {
    Start,
    End,
    Word,
    NotWord,
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Greed {
    Greedy,
    Lazy,
    Possessive,
}
#[derive(Clone, Debug, PartialEq)]
enum Node {
    One(Set),
    At(Edge),
    /// A group, with the number its text is kept under when it captures.
    Group(Alternatives, Option<usize>),
    /// `(?=`, `(?!`, `(?<=` and `(?<!`. Looking back, the lengths to try.
    Look {
        body: Alternatives,
        back: Option<(i32, i32)>,
        negate: bool,
    },
    Atomic(Alternatives),
    /// The text of an earlier group again, in any case when the flag is set.
    Again(usize, bool),
    Repeat {
        id: usize,
        body: Alternatives,
        min: usize,
        max: usize,
        greed: Greed,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pattern {
    alternatives: Alternatives,
    groups: usize,
    /// Whether a group's text is asked for again, so that a state is more than its place.
    refers: bool,
}

const fn span(from: u8, to: u8) -> Set {
    let mut set = 0;
    let mut c = from;
    while c <= to {
        set |= 1 << c;
        c += 1;
    }
    set
}
const UPPER: Set = span(b'A', b'Z');
const LOWER: Set = span(b'a', b'z');
const DIGIT: Set = span(b'0', b'9');
const WORD: Set = UPPER | LOWER | DIGIT | 1 << b'_';
const VERTICAL: Set = span(b'\n', b'\r');
const BLANK: Set = 1 << b' ' | 1 << b'\t';
const SPACE: Set = VERTICAL | BLANK;
const GRAPH: Set = span(b'!', b'~');
const CONTROL: Set = span(0, 0x1F) | 1 << 0x7F;
const PUNCT: Set = GRAPH & !(UPPER | LOWER | DIGIT);

fn bit(c: char) -> Set {
    if c.is_ascii() { 1 << c as u32 } else { 0 }
}
/// The set with both cases of its letters.
fn fold(set: Set) -> Set {
    set | (set & UPPER) << 32 | (set & LOWER) >> 32
}

#[derive(Clone, Copy)]
struct Flags {
    any_case: bool,
    comments: bool,
}
struct Parser {
    chars: Vec<char>,
    i: usize,
    flags: Flags,
    groups: usize,
    names: Vec<(String, usize)>,
    repeats: usize,
    refers: bool,
}
impl Parser {
    /// The next character that counts: under `(?x)` blanks and comments don't.
    fn peek(&mut self) -> Option<char> {
        while self.flags.comments {
            match self.chars.get(self.i) {
                Some(c) if c.is_ascii() && SPACE & bit(*c) != 0 => self.i += 1,
                Some('#') => {
                    while self
                        .chars
                        .get(self.i)
                        .is_some_and(|c| *c != '\n' && *c != '\r')
                    {
                        self.i += 1;
                    }
                }
                _ => break,
            }
        }
        self.chars.get(self.i).copied()
    }
    fn next(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.i += 1;
        Some(c)
    }
    fn eat(&mut self, c: char) -> bool {
        let there = self.peek() == Some(c);
        self.i += usize::from(there);
        there
    }
    fn cased(&self, set: Set) -> Set {
        if self.flags.any_case { fold(set) } else { set }
    }

    /// The alternatives up to the end of the source or the `)` of the group, left unread.
    fn alternatives(&mut self) -> Option<Alternatives> {
        let mut out = vec![Vec::new()];
        while let Some(c) = self.peek() {
            match c {
                '|' => {
                    self.i += 1;
                    out.push(Vec::new());
                }
                ')' => break,
                _ => {
                    let node = self.term()?;
                    out.last_mut()?.extend(node);
                }
            }
        }
        Some(out)
    }
    /// The body of a group and its `)`. Flags set inside end with it.
    fn body(&mut self) -> Option<Alternatives> {
        let flags = self.flags;
        let body = self.alternatives()?;
        self.eat(')').then_some(())?;
        self.flags = flags;
        Some(body)
    }
    /// One term with its quantifier; none for flags alone.
    fn term(&mut self) -> Option<Option<Node>> {
        let node = match self.next()? {
            '(' => match self.group()? {
                Some(node) => node,
                None => return Some(None),
            },
            '[' => Node::One(self.class()?),
            '.' => Node::One(!(1 << b'\n' | 1 << b'\r')),
            '^' => Node::At(Edge::Start),
            '$' => Node::At(Edge::End),
            '*' | '+' | '?' => return None,
            // A count with nothing before it repeats nothing.
            '{' => {
                self.i -= 1;
                Node::Group(vec![Vec::new()], None)
            }
            '\\' => self.escape()?,
            c => Node::One(self.cased(bit(c))),
        };
        self.quantified(node).map(Some)
    }
    fn quantified(&mut self, node: Node) -> Option<Node> {
        let (min, max) = match self.peek() {
            Some('*') => (0, usize::MAX),
            Some('+') => (1, usize::MAX),
            Some('?') => (0, 1),
            Some('{') => {
                self.i += 1;
                self.chars.get(self.i)?.is_ascii_digit().then_some(())?;
                let min = self.number()?;
                let max = if !self.eat(',') {
                    min
                } else if self.peek() == Some('}') {
                    usize::MAX
                } else {
                    self.number()?
                };
                (self.peek() == Some('}') && min <= max).then_some(())?;
                (min, max)
            }
            _ => return Some(node),
        };
        self.i += 1;
        let greed = if self.eat('?') {
            Greed::Lazy
        } else if self.eat('+') {
            Greed::Possessive
        } else {
            Greed::Greedy
        };
        self.repeats += 1;
        Some(Node::Repeat {
            id: self.repeats,
            body: vec![vec![node]],
            min,
            max,
            greed,
        })
    }
    fn number(&mut self) -> Option<usize> {
        let mut n = None;
        while let Some(d) = self.peek().and_then(|c| c.to_digit(10)) {
            n = Some(n.unwrap_or(0i32).checked_mul(10)?.checked_add(d as i32)?);
            self.i += 1;
        }
        n.map(|n| n as usize)
    }
    /// What follows a `(`: `Some(None)` for flags alone.
    fn group(&mut self) -> Option<Option<Node>> {
        if self.chars.get(self.i) != Some(&'?') {
            return self.capture().map(Some);
        }
        self.i += 1;
        let c = *self.chars.get(self.i)?;
        self.i += 1;
        Some(Some(match c {
            ':' => Node::Group(self.body()?, None),
            '>' => Node::Atomic(self.body()?),
            '=' | '!' => Node::Look {
                body: self.body()?,
                back: None,
                negate: c == '!',
            },
            '<' if matches!(self.chars.get(self.i), Some('=' | '!')) => {
                let negate = self.chars[self.i] == '!';
                self.i += 1;
                let body = self.body()?;
                let (min, max) = widest(&body);
                Node::Look {
                    body,
                    back: Some((min, max?)),
                    negate,
                }
            }
            '<' => {
                let name = self.name()?;
                if self.names.iter().any(|(n, _)| *n == name) {
                    return None;
                }
                self.names.push((name, self.groups + 1));
                self.capture()?
            }
            _ => {
                self.i -= 1;
                let outer = self.flags;
                let mut on = true;
                loop {
                    let c = *self.chars.get(self.i)?;
                    self.i += 1;
                    match c {
                        'i' => self.flags.any_case = on,
                        'x' => self.flags.comments = on,
                        'c' | 'd' | 'm' | 's' | 'u' | 'U' => {}
                        '-' if on => on = false,
                        ')' => return Some(None),
                        ':' => break,
                        _ => return None,
                    }
                }
                let body = self.body()?;
                self.flags = outer;
                Node::Group(body, None)
            }
        }))
    }
    fn capture(&mut self) -> Option<Node> {
        self.groups += 1;
        let number = self.groups;
        Some(Node::Group(self.body()?, Some(number)))
    }
    /// A group's name and its `>`.
    fn name(&mut self) -> Option<String> {
        let mut name = String::new();
        loop {
            let c = *self.chars.get(self.i)?;
            self.i += 1;
            match c {
                '>' if !name.is_empty() => return Some(name),
                'a'..='z' | 'A'..='Z' => name.push(c),
                '0'..='9' if !name.is_empty() => name.push(c),
                _ => return None,
            }
        }
    }
    /// An escape outside a class, after its `\`.
    fn escape(&mut self) -> Option<Node> {
        let c = *self.chars.get(self.i)?;
        self.i += 1;
        Some(match c {
            'A' | 'G' => Node::At(Edge::Start),
            'Z' | 'z' => Node::At(Edge::End),
            'b' => Node::At(Edge::Word),
            'B' => Node::At(Edge::NotWord),
            // A line break, which no name has, and any one character as it is seen.
            'R' => Node::One(VERTICAL),
            'X' => Node::One(!0),
            'k' => {
                self.refers = true;
                (self.chars.get(self.i) == Some(&'<')).then(|| self.i += 1)?;
                let name = self.name()?;
                let (_, number) = self.names.iter().find(|(n, _)| *n == name)?;
                Node::Again(*number, self.flags.any_case)
            }
            '1'..='9' => {
                self.refers = true;
                let mut number = c.to_digit(10)? as usize;
                // More digits belong to it while there are that many groups.
                while let Some(d) = self.chars.get(self.i).and_then(|c| c.to_digit(10)) {
                    let longer = number * 10 + d as usize;
                    if longer > self.groups {
                        break;
                    }
                    number = longer;
                    self.i += 1;
                }
                Node::Again(number, self.flags.any_case)
            }
            _ => Node::One(self.set_escape(c)?.0),
        })
    }
    /// An escape that stands for characters, and the one character when it is just one.
    fn set_escape(&mut self, c: char) -> Option<(Set, Option<char>)> {
        let set = match c {
            'd' => DIGIT,
            'D' => !DIGIT,
            'w' => WORD,
            'W' => !WORD,
            's' => SPACE,
            'S' => !SPACE,
            'h' => BLANK,
            'H' => !BLANK,
            'v' => VERTICAL,
            'V' => !VERTICAL,
            'p' | 'P' => {
                let set = self.property()?;
                if c == 'P' { !set } else { set }
            }
            _ => {
                let one = self.character(c)?;
                return Some((self.cased(bit(one)), Some(one)));
            }
        };
        Some((set, None))
    }
    /// The one character an escape writes.
    fn character(&mut self, c: char) -> Option<char> {
        let code = match c {
            't' => 9,
            'n' => 10,
            'r' => 13,
            'f' => 12,
            'a' => 7,
            'e' => 27,
            'c' => {
                let c = *self.chars.get(self.i)?;
                self.i += 1;
                c as u32 ^ 64
            }
            '0' => {
                let digit = |p: &Self| p.chars.get(p.i).and_then(|c| c.to_digit(8));
                let mut code = digit(self)?;
                self.i += 1;
                let more = if code <= 3 { 2 } else { 1 };
                for _ in 0..more {
                    let Some(d) = digit(self) else { break };
                    code = code * 8 + d;
                    self.i += 1;
                }
                code
            }
            'x' if self.chars.get(self.i) == Some(&'{') => {
                let end = self.chars[self.i..].iter().position(|c| *c == '}')? + self.i;
                let digits: String = self.chars[self.i + 1..end].iter().collect();
                self.i = end + 1;
                let hex = digits.chars().all(|c| c.is_ascii_hexdigit());
                hex.then(|| u32::from_str_radix(&digits, 16).ok())??
            }
            'x' => self.hex(2)?,
            'u' => self.hex(4)?,
            c if c.is_ascii_alphanumeric() => return None,
            c => return Some(c),
        };
        // Past Unicode it is an error; a lone surrogate is a character no name has.
        (code <= 0x10_FFFF).then(|| char::from_u32(code).unwrap_or(char::REPLACEMENT_CHARACTER))
    }
    fn hex(&mut self, digits: usize) -> Option<u32> {
        (0..digits).try_fold(0, |code, _| {
            let d = self.chars.get(self.i)?.to_digit(16)?;
            self.i += 1;
            Some(code * 16 + d)
        })
    }
    /// The property of a `\p`, `\pL` or `\p{Lower}`.
    fn property(&mut self) -> Option<Set> {
        let name: String = if self.eat('{') {
            let end = self.chars[self.i..].iter().position(|c| *c == '}')? + self.i;
            let name = self.chars[self.i..end].iter().collect();
            self.i = end + 1;
            name
        } else {
            self.next()?.to_string()
        };
        let any_case = self.flags.any_case;
        let letters = |set| if any_case { UPPER | LOWER } else { set };
        let (kind, value) = match name.split_once('=') {
            Some((kind, value)) => (lower(kind), value),
            None => (String::new(), &*name),
        };
        let script = |value: &str| match &*lower(value) {
            "latin" | "latn" => Some(UPPER | LOWER),
            "common" | "zyyy" => Some(!(UPPER | LOWER)),
            _ => None,
        };
        let block = |value: &str| match &*lower(value) {
            "basic latin" | "basiclatin" | "basic_latin" => Some(!0),
            _ => None,
        };
        match &*kind {
            "" => {}
            "sc" | "script" => return script(value),
            "blk" | "block" => return block(value),
            "gc" | "general_category" => return category(value, any_case),
            _ => return None,
        }
        if let Some(rest) = value.strip_prefix("In") {
            return block(rest);
        }
        if let Some(rest) = value.strip_prefix("Is") {
            let binary = match &*lower(rest) {
                "alphabetic" | "letter" => UPPER | LOWER,
                "ideographic"
                | "noncharacter_code_point"
                | "noncharactercodepoint"
                | "titlecase" => 0,
                "lowercase" => letters(LOWER),
                "uppercase" => letters(UPPER),
                "punctuation" => category("P", false)?,
                "control" => CONTROL,
                "white_space" | "whitespace" => SPACE,
                "digit" => DIGIT,
                "hex_digit" | "hexdigit" => HEX,
                "assigned" => !0,
                _ => return category(rest, any_case).or_else(|| script(rest)),
            };
            return Some(binary);
        }
        Some(match value {
            "Lower" => letters(LOWER),
            "Upper" => letters(UPPER),
            "ASCII" => !0,
            "Alpha" => UPPER | LOWER,
            "Digit" => DIGIT,
            "Alnum" => UPPER | LOWER | DIGIT,
            "Punct" => PUNCT,
            "Graph" => GRAPH,
            "Print" => GRAPH | 1 << b' ',
            "Blank" => BLANK,
            "Cntrl" => CONTROL,
            "XDigit" => HEX,
            "Space" => SPACE,
            "javaLowerCase" => letters(LOWER),
            "javaUpperCase" => letters(UPPER),
            "javaAlphabetic" | "javaLetter" => UPPER | LOWER,
            "javaDigit" => DIGIT,
            "javaLetterOrDigit" => UPPER | LOWER | DIGIT,
            "javaWhitespace" => SPACE | span(0x1C, 0x1F),
            "javaSpaceChar" => 1 << b' ',
            "javaISOControl" => CONTROL,
            "javaMirrored" => MIRRORED,
            "javaTitleCase" | "javaIdeographic" => 0,
            "javaDefined" => !0,
            _ => return category(value, any_case),
        })
    }
    /// A class after its `[`, with its `]`.
    fn class(&mut self) -> Option<Set> {
        let negate = self.chars.get(self.i) == Some(&'^');
        self.i += usize::from(negate);
        let set = self.members()?;
        self.eat(']').then_some(())?;
        Some(if negate { !set } else { set })
    }
    /// The members of a class up to its `]`, left unread: their union, met with what follows `&&`.
    fn members(&mut self) -> Option<Set> {
        let mut set: Option<Set> = None;
        loop {
            match self.peek()? {
                ']' if set.is_some() => return set,
                '[' => {
                    self.i += 1;
                    let inner = self.class()?;
                    set = Some(set.unwrap_or(0) | inner);
                }
                '&' if self.chars.get(self.i + 1) == Some(&'&') => {
                    while self.eat('&') {}
                    let right = if self.peek()? == ']' {
                        None
                    } else {
                        Some(self.members()?)
                    };
                    set = match (set, right) {
                        (Some(left), Some(right)) => Some(left & right),
                        (None, None) => return None,
                        (left, right) => left.or(right),
                    };
                }
                _ => {
                    let more = self.member()?;
                    set = Some(set.unwrap_or(0) | more);
                }
            }
        }
    }
    fn member(&mut self) -> Option<Set> {
        let from = match self.next()? {
            '\\' => {
                let c = *self.chars.get(self.i)?;
                self.i += 1;
                match self.set_escape(c)? {
                    (_, Some(one)) => one,
                    (set, None) => return Some(set),
                }
            }
            c => c,
        };
        if self.peek() != Some('-') || matches!(self.chars.get(self.i + 1), None | Some(']' | '['))
        {
            return Some(self.cased(bit(from)));
        }
        self.i += 1;
        let to = match self.next()? {
            '\\' => {
                let c = *self.chars.get(self.i)?;
                self.i += 1;
                self.character(c)?
            }
            c => c,
        };
        (from <= to).then_some(())?;
        let ends = (from as u32, (to as u32).min(127));
        Some(self.cased(if ends.0 <= ends.1 {
            span(ends.0 as u8, ends.1 as u8)
        } else {
            0
        }))
    }
}
const HEX: Set = DIGIT | span(b'a', b'f') | span(b'A', b'F');
const MIRRORED: Set = chars(b"()<>[]{}");
const fn chars(list: &[u8]) -> Set {
    let mut set = 0;
    let mut i = 0;
    while i < list.len() {
        set |= 1 << list[i];
        i += 1;
    }
    set
}
/// The ASCII characters of a Unicode general category.
fn category(name: &str, any_case: bool) -> Option<Set> {
    const OPEN: Set = chars(b"([{");
    const CLOSE: Set = chars(b")]}");
    const OTHER: Set = chars(b"!\"#%&'*,./:;?@\\");
    const MATH: Set = chars(b"+<=>|~");
    const MODIFIER: Set = chars(b"^`");
    Some(match name {
        "Lu" | "Ll" | "Lt" if any_case => UPPER | LOWER,
        "Lu" => UPPER,
        "Ll" => LOWER,
        "LD" => UPPER | LOWER | DIGIT,
        "L1" => !0,
        "L" | "LC" => UPPER | LOWER,
        "N" | "Nd" => DIGIT,
        "P" => OPEN | CLOSE | OTHER | 1 << b'-' | 1 << b'_',
        "Ps" => OPEN,
        "Pe" => CLOSE,
        "Po" => OTHER,
        "Pd" => 1 << b'-',
        "Pc" => 1 << b'_',
        "S" => MATH | MODIFIER | 1 << b'$',
        "Sm" => MATH,
        "Sk" => MODIFIER,
        "Sc" => 1 << b'$',
        "Z" | "Zs" => 1 << b' ',
        "C" | "Cc" => CONTROL,
        "all" => !0,
        "Lt" | "Lm" | "Lo" | "M" | "Mn" | "Mc" | "Me" | "Nl" | "No" | "Pi" | "Pf" | "So" | "Zl"
        | "Zp" | "Cf" | "Co" | "Cs" | "Cn" => 0,
        _ => return None,
    })
}
/// The set of a body that is one character.
fn single(body: &Alternatives) -> Option<Set> {
    match body.first().map(Vec::as_slice) {
        Some([Node::One(set)]) if body.len() == 1 => Some(*set),
        _ => None,
    }
}
/// Whether every way through takes the same rounds: no alternatives, and no repetition with a choice.
/// What is only looked at doesn't count.
fn fixed(alternatives: &Alternatives) -> bool {
    alternatives.len() == 1
        && alternatives[0].iter().all(|node| match node {
            Node::Group(body, _) | Node::Atomic(body) => fixed(body),
            Node::Repeat { body, min, max, .. } => min == max && fixed(body),
            Node::One(_) | Node::At(_) | Node::Look { .. } | Node::Again(..) => true,
        })
}
/// The least and the most characters the nodes take, with the game's own arithmetic: `a+` may take
/// `i32::MAX`, more than that wraps, and a repetition that wraps has no most.
fn lengths(nodes: &[Node]) -> (i32, Option<i32>) {
    nodes.iter().fold((0, Some(0)), |(least, most), node| {
        let (min, max) = match node {
            Node::One(_) => (1, Some(1)),
            Node::At(_) | Node::Look { .. } => (0, Some(0)),
            Node::Again(..) => (0, None),
            Node::Group(body, _) | Node::Atomic(body) => widest(body),
            Node::Repeat {
                body,
                min,
                max,
                greed,
                ..
            } => {
                let (each, mut widest) = widest(body);
                // Rounds that may differ have no most, unless each keeps its first end or there is one at most.
                let kept = *greed == Greed::Possessive || matches!(body[0][0], Node::Atomic(_));
                if !kept && (*min, *max) != (0, 1) && !fixed(body) {
                    widest = None;
                }
                let times = i32::try_from(*max).unwrap_or(i32::MAX);
                let taken = widest.and_then(|widest| {
                    let unchecked = times == 1 && *min == 0
                        || times == i32::MAX && *greed == Greed::Greedy && single(body).is_some();
                    let total = widest.wrapping_mul(times).wrapping_add(most?);
                    (unchecked || total >= most?).then(|| widest.wrapping_mul(times))
                });
                (each.wrapping_mul(*min as i32), taken)
            }
        };
        let most = most.zip(max).map(|(most, max)| most.wrapping_add(max));
        (least.wrapping_add(min), most)
    })
}
fn widest(alternatives: &Alternatives) -> (i32, Option<i32>) {
    if let [nodes] = &alternatives[..] {
        return lengths(nodes);
    }
    let each = alternatives.iter().map(|nodes| lengths(nodes));
    each.fold((i32::MAX, Some(-1)), |(a, b), (c, d)| {
        (a.min(c), b.zip(d).map(|(b, d)| b.max(d)))
    })
}

/// The source with each `\Q…\E` written out as escapes.
fn unquoted(source: &str) -> Vec<char> {
    let mut out = Vec::new();
    let mut chars = source.chars().peekable();
    while let Some(c) = chars.next() {
        out.push(c);
        if c != '\\' {
            continue;
        }
        let Some(c) = chars.next() else { break };
        if c != 'Q' {
            out.push(c);
            continue;
        }
        out.pop();
        while let Some(c) = chars.next() {
            if c == '\\' && chars.next_if_eq(&'E').is_some() {
                break;
            }
            if c.is_ascii() && !c.is_ascii_alphanumeric() {
                out.push('\\');
            }
            out.push(c);
        }
    }
    out
}

impl Pattern {
    /// None when the game doesn't read the source either.
    pub fn new(source: &str) -> Option<Pattern> {
        let mut parser = Parser {
            chars: unquoted(source),
            i: 0,
            flags: Flags {
                any_case: false,
                comments: false,
            },
            groups: 0,
            names: Vec::new(),
            repeats: 0,
            refers: false,
        };
        let alternatives = parser.alternatives()?;
        (parser.i == parser.chars.len()).then_some(Pattern {
            alternatives,
            groups: parser.groups,
            refers: parser.refers,
        })
    }
    pub fn is_match(&self, text: &str) -> bool {
        let search = Search {
            text: text.as_bytes(),
            kept: RefCell::new(vec![None; self.groups + 1]),
            rounds: RefCell::default(),
            failed: (!self.refers).then(RefCell::default),
        };
        (0..=text.len()).any(|at| search.any(&self.alternatives, at, &|_| true))
    }
}
/// A repetition's number, the rounds done of it and of those around it, and the place.
type State = (usize, Vec<(usize, usize)>, usize);
struct Search<'a> {
    text: &'a [u8],
    kept: RefCell<Vec<Option<(usize, usize)>>>,
    rounds: RefCell<Vec<(usize, usize)>>,
    /// The repetitions that led nowhere, so that each is tried once.
    // LOOKUP
    failed: Option<RefCell<FxHashSet<State>>>,
}
/// `String.toLowerCase` of a property's name.
fn lower(name: &str) -> String {
    name.chars().map(to_lower_char).collect()
}
type Then<'a> = &'a dyn Fn(usize) -> bool;
impl Search<'_> {
    fn any(&self, alternatives: &Alternatives, at: usize, then: Then) -> bool {
        alternatives.iter().any(|nodes| self.run(nodes, at, then))
    }
    /// The first end of the alternatives from `at`, tried in their order.
    fn first(&self, alternatives: &Alternatives, at: usize) -> Option<usize> {
        let end = std::cell::Cell::new(None);
        self.any(alternatives, at, &|to| {
            end.set(Some(to));
            true
        });
        end.get()
    }
    fn word(&self, at: Option<usize>) -> bool {
        at.and_then(|at| self.text.get(at))
            .is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_')
    }
    /// Whether the nodes match at `at` and `then` takes where they end.
    fn run(&self, nodes: &[Node], at: usize, then: Then) -> bool {
        let Some((node, rest)) = nodes.split_first() else {
            return then(at);
        };
        let on = |at| self.run(rest, at, then);
        match node {
            Node::One(set) => {
                (self.text.get(at)).is_some_and(|c| c.is_ascii() && set >> c & 1 == 1) && on(at + 1)
            }
            Node::At(edge) => {
                let here = match edge {
                    Edge::Start => at == 0,
                    Edge::End => at == self.text.len(),
                    Edge::Word | Edge::NotWord => {
                        (self.word(at.checked_sub(1)) != self.word(Some(at)))
                            == (*edge == Edge::Word)
                    }
                };
                here && on(at)
            }
            Node::Group(body, None) => self.any(body, at, &on),
            Node::Group(body, Some(number)) => self.any(body, at, &|end| {
                let before = self.kept.borrow_mut()[*number].replace((at, end));
                on(end) || {
                    self.kept.borrow_mut()[*number] = before;
                    false
                }
            }),
            Node::Look { body, back, negate } => {
                let found = match back {
                    None => self.first(body, at).is_some(),
                    Some((min, max)) => {
                        let place = at as i32;
                        let from = place.wrapping_sub(*max).max(0);
                        let last = place.wrapping_sub(*min).min(place);
                        // What led nowhere elsewhere may lead here, to another end.
                        let outside = self.failed.as_ref().map(RefCell::take);
                        let found = (from..=last)
                            .rev()
                            .any(|from| self.any(body, from as usize, &|end| end == at));
                        if let Some((failed, outside)) = self.failed.as_ref().zip(outside) {
                            failed.replace(outside);
                        }
                        found
                    }
                };
                found != *negate && on(at)
            }
            Node::Atomic(body) => self.first(body, at).is_some_and(on),
            Node::Again(number, any_case) => {
                let kept = self.kept.borrow().get(*number).copied().flatten();
                kept.is_some_and(|(from, to)| {
                    let (said, end) = (&self.text[from..to], at + to - from);
                    self.text.get(at..end).is_some_and(|here| {
                        here == said || *any_case && here.eq_ignore_ascii_case(said)
                    }) && on(end)
                })
            }
            Node::Repeat {
                body,
                min,
                max,
                greed,
                ..
            } if single(body).is_some() => {
                let set = single(body).unwrap_or(0);
                let run = self.text[at..]
                    .iter()
                    .take(*max)
                    .take_while(|c| c.is_ascii() && set >> **c & 1 == 1)
                    .count();
                match greed {
                    Greed::Greedy => (*min..=run).rev().any(|n| on(at + n)),
                    Greed::Lazy => (*min..=run).any(|n| on(at + n)),
                    Greed::Possessive => run >= *min && on(at + run),
                }
            }
            Node::Repeat {
                body,
                min,
                max,
                greed: Greed::Possessive,
                ..
            } => {
                // Each round keeps its first end, whatever comes after it.
                let (mut end, mut count) = (at, 0);
                while count < *max {
                    let Some(next) = self.first(body, end) else {
                        break;
                    };
                    count += 1;
                    if next == end {
                        // An empty round is as good as all that are still asked for.
                        count = count.max(*min);
                        break;
                    }
                    end = next;
                }
                count >= *min && on(end)
            }
            Node::Repeat { .. } => self.repeat(node, 0, at, &on),
        }
    }
    /// `count` rounds of the repetition are matched: one more, or on to `then`.
    fn repeat(&self, node: &Node, count: usize, at: usize, then: Then) -> bool {
        let Node::Repeat {
            id,
            body,
            min,
            max,
            greed,
        } = node
        else {
            return false;
        };
        // Without an upper bound the rounds past the least are all alike.
        let round = if *max == usize::MAX {
            count.min(*min)
        } else {
            count
        };
        let state = self.failed.as_ref().map(|failed| {
            let mut state = (*id, self.rounds.borrow().clone(), at);
            state.1.push((*id, round));
            (failed, state)
        });
        if state
            .as_ref()
            .is_some_and(|(failed, state)| failed.borrow().contains(state))
        {
            return false;
        }
        let more = || {
            if count >= *max {
                return false;
            }
            self.rounds.borrow_mut().push((*id, round));
            let found = self.any(body, at, &|end| {
                let inside = self.rounds.borrow_mut().pop();
                // An empty round is the last, as good as all that are still asked for.
                let found = if end == at {
                    then(end)
                } else {
                    self.repeat(node, count + 1, end, then)
                };
                if !found {
                    self.rounds.borrow_mut().extend(inside);
                }
                found
            });
            if !found {
                self.rounds.borrow_mut().pop();
            }
            found
        };
        let on = || count >= *min && then(at);
        let lazy = *greed == Greed::Lazy;
        let found = lazy && on() || more() || !lazy && on();
        if let (false, Some((failed, state))) = (found, state) {
            failed.borrow_mut().insert(state);
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::Pattern;
    fn m(p: &str, t: &str) -> bool {
        Pattern::new(p).unwrap().is_match(t)
    }
    #[test]
    fn a_lookbehind_asks_each_end_anew_and_needs_a_most() {
        for (text, found) in [
            ("recipe/stick", true),
            ("myrecipe/stick", true),
            ("a/recipe/stick", false),
        ] {
            assert_eq!(m("(?<=^(?:my)?recipe/)stick", text), found, "{text}");
            assert_eq!(m("(?<!^(?:my)?recipe/)stick", text), !found, "{text}");
        }
        // The least of two of these is more than an `int`.
        assert!(!m("(?<=a{2000000000,}a{2000000000,})", "aa"));
        for none in [
            "(?<=(?:a|b){1,2})",
            "(?<=(a?){2})",
            "(?<=(?i:a{1,2}){0})",
            "(?x)a{ 2}",
        ] {
            assert!(Pattern::new(none).is_none(), "{none}");
        }
        for some in [
            "(?<=(a|b)?)",
            "(?<=(?>a?){2})",
            "(?<=(a?){2}+)",
            "(?<=(?=a?){2})",
            "(?c)a",
            "(?x)a{2 , 3}",
        ] {
            assert!(Pattern::new(some).is_some(), "{some}");
        }
        // Each round of a possessive repetition keeps its first end.
        assert!(!m("^(?:a|ab){2}+$", "aba") && m("^(?:a|ab){2}$", "aba"));
    }
    #[test]
    fn java_find_semantics() {
        assert!(m("stone", "minecraft/stone_bricks"));
        assert!(!m("^stone$", "stone_bricks"));
        assert!(m("^textures/.*\\.png$", "textures/block/a.png"));
        assert!(!m("^textures/.*\\.png$", "textures/block/a_png"));
        assert!(m("[a-c]+z", "xxabcz"));
        assert!(!m("^[^a]+$", "bab"));
        assert!(m("dirt|grass", "grass_block"));
        assert!(m(".*", ""));
        assert!(m(
            "^(worldgen/noise|dimension)/hidden[.]json$",
            "dimension/hidden.json"
        ));
        assert!(!m(
            "^(worldgen/noise|dimension)/hidden[.]json$",
            "worldgen/noise/kept.json"
        ));
        assert!(m("^a(?:bc)+d$", "abcbcd"));
        assert!(!m("^a(bc)+d$", "ad"));
    }
    /// Each answer is Java's: what a pattern finds, and the sources it refuses.
    #[test]
    fn the_whole_syntax_answers_as_java() {
        for (pattern, found, not) in [
            ("^recipe/(?!stick)", "recipe/oak.json", "recipe/stick.json"),
            ("(?i)^RECIPE", "recipe/a", "tags/a"),
            ("^a{2}$", "aa", "aaa"),
            ("^a{1,2}b", "aab", "aaab"),
            ("^a{2}{3}$", "aa", "aaaaaa"),
            ("^a.*?b$", "axxb", "axx"),
            ("^[\\w]+$", "ab_1", "a-b"),
            ("^\\S+$", "s", "a b"),
            ("\\bstick\\b", "recipe/stick.json", "recipe/sticky.json"),
            ("(?<=item/)planks", "item/planks", "block/planks"),
            ("(?<!item/)planks", "block/planks", "item/planks"),
            ("^(?<n>a|b)-\\k<n>$", "b-b", "a-b"),
            ("^(a|b)\\1$", "aa", "ab"),
            ("^(?>a|ab)c$", "ac", "abc"),
            ("^a++b", "aab", "b"),
            ("^\\Qa.b\\E+$", "a.bb", "aab"),
            ("^[a-z&&[^b]]$", "a", "b"),
            ("^\\p{Lower}\\x61\\u0062$", "zab", "Zab"),
            ("(?x) ^ a # note", "a", "b"),
            ("^(\\w+/?)+[.]json$", "a/b/c.json", "a/b/c.png"),
        ] {
            assert!(m(pattern, found), "{pattern} finds {found}");
            assert!(!m(pattern, not), "{pattern} leaves {not}");
        }
        for refused in [
            "[", "(a", "a)", "*a", "a**", "a{x}", "a{,2}", "a{2,1}", "[z-a]", "(?z)", "\\y",
            "\\k<n>",
        ] {
            assert!(Pattern::new(refused).is_none(), "{refused}");
        }
    }
    /// A repetition inside a repetition tries each place once.
    #[test]
    fn nested_repetitions_that_fail_end() {
        let path = "a".repeat(60);
        assert!(!m("^(a+)+/$", &path));
        assert!(!m("^((a|aa)+b?)+/$", &path));
    }
}
