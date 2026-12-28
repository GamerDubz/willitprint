//! A small JSON reader and the string quoting the writer needs.

#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    List(Vec<Json>),
    Map(Vec<(String, Json)>),
}

impl Json {
    pub fn get(&self, key: &str) -> &Json {
        match self {
            Json::Map(m) => m.iter().find(|x| x.0 == key).map_or(&Json::Null, |x| &x.1),
            _ => &Json::Null,
        }
    }
    pub fn str(&self) -> Option<&str> {
        if let Json::Str(s) = self { Some(s) } else { None }
    }
    pub fn num(&self) -> Option<f64> {
        if let Json::Num(n) = self { Some(*n) } else { None }
    }
    pub fn list(&self) -> &[Json] {
        if let Json::List(l) = self { l } else { &[] }
    }
    pub fn parse(s: &str) -> Option<Json> {
        let mut p = Parser { s, at: 0 };
        let v = p.value(0)?;
        p.space();
        (p.at == s.len()).then_some(v)
    }
}

impl std::fmt::Display for Json {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Json::Null => f.write_str("null"),
            Json::Bool(b) => write!(f, "{b}"),
            Json::Num(n) => write!(f, "{n}"),
            Json::Str(s) => f.write_str(&quote(s)),
            Json::List(l) => {
                f.write_str("[")?;
                for (i, v) in l.iter().enumerate() {
                    write!(f, "{}{v}", if i > 0 { "," } else { "" })?;
                }
                f.write_str("]")
            }
            Json::Map(m) => {
                f.write_str("{")?;
                for (i, (k, v)) in m.iter().enumerate() {
                    write!(f, "{}{}:{v}", if i > 0 { "," } else { "" }, quote(k))?;
                }
                f.write_str("}")
            }
        }
    }
}

pub fn quote(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            // `<` too, so that the text can stand inside a <script>.
            c if c < ' ' || c == '<' => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

struct Parser<'a> {
    s: &'a str,
    at: usize,
}
impl Parser<'_> {
    fn peek(&self) -> u8 {
        *self.s.as_bytes().get(self.at).unwrap_or(&0)
    }
    fn space(&mut self) {
        while matches!(self.peek(), b' ' | b'\t' | b'\r' | b'\n') {
            self.at += 1;
        }
    }
    fn eat(&mut self, c: u8) -> bool {
        self.space();
        let hit = self.peek() == c;
        self.at += hit as usize;
        hit
    }
    fn value(&mut self, depth: usize) -> Option<Json> {
        if depth > 64 {
            return None;
        }
        self.space();
        let rest = &self.s[self.at..];
        for (word, v) in [("null", Json::Null), ("true", Json::Bool(true)), ("false", Json::Bool(false))] {
            if rest.starts_with(word) {
                self.at += word.len();
                return Some(v);
            }
        }
        match self.peek() {
            b'"' => self.string().map(Json::Str),
            b'[' => {
                self.at += 1;
                let mut l = vec![];
                if !self.eat(b']') {
                    loop {
                        l.push(self.value(depth + 1)?);
                        if self.eat(b']') {
                            break;
                        }
                        self.eat(b',').then_some(())?;
                    }
                }
                Some(Json::List(l))
            }
            b'{' => {
                self.at += 1;
                let mut m = vec![];
                if !self.eat(b'}') {
                    loop {
                        self.space();
                        let k = self.string()?;
                        self.eat(b':').then_some(())?;
                        m.push((k, self.value(depth + 1)?));
                        if self.eat(b'}') {
                            break;
                        }
                        self.eat(b',').then_some(())?;
                    }
                }
                Some(Json::Map(m))
            }
            _ => {
                let n = rest.bytes().take_while(|c| matches!(c, b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E')).count();
                self.at += n;
                rest[..n].parse().ok().map(Json::Num)
            }
        }
    }
    fn hex(&mut self) -> Option<u32> {
        let v = u32::from_str_radix(self.s.get(self.at..self.at + 4)?, 16).ok()?;
        self.at += 4;
        Some(v)
    }
    fn string(&mut self) -> Option<String> {
        if self.peek() != b'"' {
            return None;
        }
        self.at += 1;
        let mut o = String::new();
        loop {
            let rest = &self.s[self.at..];
            let n = rest.find(['"', '\\'])?;
            o.push_str(&rest[..n]);
            self.at += n + 1;
            if rest.as_bytes()[n] == b'"' {
                return Some(o);
            }
            let c = self.peek();
            self.at += 1;
            o.push(match c {
                b'n' => '\n',
                b't' => '\t',
                b'r' => '\r',
                b'b' => '\u{8}',
                b'f' => '\u{c}',
                b'"' | b'\\' | b'/' => c as char,
                b'u' => {
                    let mut v = self.hex()?;
                    if (0xD800..0xDC00).contains(&v) && self.s[self.at..].starts_with("\\u") {
                        self.at += 2;
                        v = 0x10000 + ((v - 0xD800) << 10) + self.hex()?.checked_sub(0xDC00)?;
                    }
                    char::from_u32(v).unwrap_or('\u{FFFD}')
                }
                _ => return None,
            });
        }
    }
}
