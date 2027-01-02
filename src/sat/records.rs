//! The records of a file, from its text or its bytes.

use std::fmt;

/// Why a file could not be read at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SatError(pub(super) String);

impl fmt::Display for SatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for SatError {}

pub(super) fn fail<T>(m: impl Into<String>) -> Result<T, SatError> {
    Err(SatError(m.into()))
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Token {
    /// A name or a choice; of a binary file's choices, their number.
    Word(String),
    Text(String),
    Num(f64),
    Ref(Option<usize>),
    Open,
    Close,
}

impl Token {
    pub fn num(&self) -> Option<f64> {
        match self {
            Token::Num(x) => Some(*x),
            _ => None,
        }
    }

    pub fn word(&self) -> Option<&str> {
        match self {
            Token::Word(w) => Some(w),
            _ => None,
        }
    }
}

/// One record: `plane-surface` and what it says.
#[derive(Debug, Clone, Default)]
pub(super) struct Record {
    pub name: String,
    pub tokens: Vec<Token>,
}

impl Record {
    /// What it is at bottom: `surface` of `plane-surface`.
    pub fn kind(&self) -> &str {
        self.name.rsplit('-').next().unwrap_or("")
    }

    pub fn refs(&self) -> impl Iterator<Item = usize> + '_ {
        self.tokens.iter().filter_map(|t| match t {
            Token::Ref(r) => *r,
            _ => None,
        })
    }
}

#[derive(Debug, Clone, Default)]
pub(super) struct Records {
    pub version: u32,
    pub unit_mm: Option<f64>,
    pub all: Vec<Record>,
}

pub(super) fn parse(data: &[u8]) -> Result<Records, SatError> {
    if data.starts_with(b"ACIS BinaryFile") || data.starts_with(b"ASM BinaryFile") {
        binary(data)
    } else {
        text(data)
    }
}

/// Past the last record: what comes then is history, or nothing.
fn is_end(name: &str) -> bool {
    name.starts_with("End-of-") || name.starts_with("Begin-of-")
}

// ---- text ----------------------------------------------------------------

struct Cursor<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Cursor<'a> {
    fn word(&mut self) -> Option<&'a [u8]> {
        while self.data.get(self.at)?.is_ascii_whitespace() {
            self.at += 1;
        }
        let from = self.at;
        while self
            .data
            .get(self.at)
            .is_some_and(|c| !c.is_ascii_whitespace())
        {
            self.at += 1;
        }
        Some(&self.data[from..self.at])
    }

    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let out = self.data.get(self.at..self.at.checked_add(n)?)?;
        self.at += n;
        Some(out)
    }

    /// `n` characters after one blank.
    fn counted(&mut self, n: usize) -> Option<String> {
        self.at += 1;
        Some(String::from_utf8_lossy(self.take(n)?).into_owned())
    }
}

fn number(w: &[u8]) -> Option<f64> {
    let first = *w.first()?;
    if !(first.is_ascii_digit() || matches!(first, b'-' | b'+' | b'.')) {
        return None;
    }
    std::str::from_utf8(w).ok()?.parse().ok()
}

fn text(data: &[u8]) -> Result<Records, SatError> {
    let mut c = Cursor { data, at: 0 };
    let mut head = || c.word().and_then(number);
    let (Some(version), Some(_), Some(_), Some(_)) = (head(), head(), head(), head()) else {
        return fail("it does not start as a SAT file does");
    };
    let version = version as u32;
    let mut out = Records {
        version,
        ..Default::default()
    };
    // Who wrote it, with what, and when; the unit and two tolerances.
    if version >= 200 {
        for _ in 0..3 {
            let n = c
                .word()
                .and_then(|w| number(w.strip_prefix(b"@").unwrap_or(w)));
            let n = n.filter(|n| (0.0..1e4).contains(n));
            let n = n.ok_or(SatError("its header is cut short".into()))? as usize;
            c.counted(n)
                .ok_or(SatError("its header is cut short".into()))?;
        }
        let mut three = || c.word().and_then(number);
        let (Some(unit), Some(_), Some(_)) = (three(), three(), three()) else {
            return fail("its header has no unit");
        };
        out.unit_mm = (unit > 0.0).then_some(unit);
    }
    let mut now: Option<Record> = None;
    while let Some(w) = c.word() {
        let Some(r) = &mut now else {
            // A record's own number may stand in front.
            if let Some(n) = number(w) {
                if -n != out.all.len() as f64 {
                    return fail(format!("record {} is out of order", -n));
                }
                continue;
            }
            let name = String::from_utf8_lossy(w).into_owned();
            if is_end(&name) {
                return Ok(out);
            }
            now = Some(Record {
                name,
                tokens: Vec::new(),
            });
            continue;
        };
        let t = match w {
            b"#" => {
                out.all.extend(now.take());
                continue;
            }
            b"{" => Token::Open,
            b"}" => Token::Close,
            [b'$', r @ ..] if number(r).is_some() => {
                let n = number(r).unwrap_or(-1.0);
                Token::Ref((n >= 0.0).then_some(n as usize))
            }
            [b'@', n @ ..] if number(n).is_some() => {
                let n = number(n).unwrap_or(0.0).max(0.0) as usize;
                Token::Text(c.counted(n).ok_or(SatError("a text is cut short".into()))?)
            }
            _ => match number(w) {
                Some(n) => Token::Num(n),
                None => Token::Word(String::from_utf8_lossy(w).into_owned()),
            },
        };
        r.tokens.push(t);
    }
    if out.all.is_empty() {
        return fail("it holds no records");
    }
    Ok(out)
}

// ---- binary --------------------------------------------------------------

fn binary(data: &[u8]) -> Result<Records, SatError> {
    let mut c = Cursor { data, at: 15 };
    // Some write their whole numbers in eight bytes, and say so.
    if data.starts_with(b"ASM") {
        c.at = 14;
    }
    let wide = match data.get(c.at) {
        Some(b'8') => 8,
        _ => 4,
    };
    if matches!(data.get(c.at), Some(b'4' | b'8')) {
        c.at += 1;
    }
    let cut = || SatError("it is cut short".into());
    let whole = |c: &mut Cursor, n: usize| -> Result<i64, SatError> {
        let b = c.take(n).ok_or_else(cut)?;
        let mut all = [if b[n - 1] & 0x80 != 0 { 0xff } else { 0 }; 8];
        all[..n].copy_from_slice(b);
        Ok(i64::from_le_bytes(all))
    };
    let real = |c: &mut Cursor| -> Result<f64, SatError> {
        let b = c.take(8).ok_or_else(cut)?;
        let mut all = [0; 8];
        all.copy_from_slice(b);
        Ok(f64::from_le_bytes(all))
    };
    let version = whole(&mut c, wide)? as u32;
    for _ in 0..3 {
        whole(&mut c, wide)?;
    }
    let mut out = Records {
        version,
        ..Default::default()
    };
    let mut now = Record::default();
    let mut names: Vec<String> = Vec::new();
    // Three texts and three numbers come first, tagged as the rest.
    let mut head = Vec::new();
    while let Some(&tag) = data.get(c.at) {
        c.at += 1;
        let word = |s: &str| Token::Word(s.into());
        let token = match tag {
            2 => Token::Num(whole(&mut c, 1)? as f64),
            3 => Token::Num(whole(&mut c, 2)? as f64),
            4 => Token::Num(whole(&mut c, wide)? as f64),
            23 => Token::Num(whole(&mut c, 8)? as f64),
            5 => {
                let b = c.take(4).ok_or_else(cut)?;
                Token::Num(f64::from(f32::from_le_bytes([b[0], b[1], b[2], b[3]])))
            }
            6 => Token::Num(real(&mut c)?),
            7 | 8 | 9 | 18 | 13 | 14 => {
                let size = match tag {
                    8 => 2,
                    9 | 18 => 4,
                    _ => 1,
                };
                let b = c.take(size).ok_or_else(cut)?;
                let n = b.iter().rev().fold(0usize, |n, b| n << 8 | usize::from(*b));
                let t = String::from_utf8_lossy(c.take(n).ok_or_else(cut)?).into_owned();
                match tag {
                    // A name comes in parts, the last of them by another tag.
                    14 if now.name.is_empty() => {
                        names.push(t);
                        continue;
                    }
                    13 if now.name.is_empty() && head.len() >= 6 => {
                        names.push(t);
                        now.name = std::mem::take(&mut names).join("-");
                        if is_end(&now.name) {
                            return Ok(out);
                        }
                        continue;
                    }
                    13 | 14 => Token::Word(t),
                    _ => Token::Text(t),
                }
            }
            // For which way round it is, and whether a range has an end.
            10 => word("reversed"),
            11 => word("forward"),
            12 => {
                let n = whole(&mut c, wide)?;
                Token::Ref(usize::try_from(n).ok())
            }
            15 => Token::Open,
            16 => Token::Close,
            17 => {
                out.all.push(std::mem::take(&mut now));
                continue;
            }
            19 | 20 => {
                for _ in 0..3 {
                    now.tokens.push(Token::Num(real(&mut c)?));
                }
                continue;
            }
            21 => Token::Word(format!("{}", whole(&mut c, wide)?)),
            22 => {
                for _ in 0..2 {
                    now.tokens.push(Token::Num(real(&mut c)?));
                }
                continue;
            }
            t => return fail(format!("there is no tag {t}")),
        };
        if head.len() < 6 {
            if head.len() == 3 {
                out.unit_mm = token.num().filter(|u| *u > 0.0);
            }
            head.push(token);
        } else {
            now.tokens.push(token);
        }
    }
    if out.all.is_empty() {
        return fail("it holds no records");
    }
    Ok(out)
}
