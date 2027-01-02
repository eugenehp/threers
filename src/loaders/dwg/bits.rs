//! Numbers packed by the bit.

use super::{fail, DwgError};

/// A row of bits, and where it is read on.
#[derive(Clone)]
pub(super) struct Bits<'a> {
    pub data: &'a [u8],
    pub at: usize,
    pub end: usize,
}

type Out<T> = Result<T, DwgError>;

/// A pointer to another object: how, and its number or how far off it is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Handle {
    pub code: u8,
    pub value: u64,
}

impl Handle {
    /// The object meant, from the one that says it.
    pub fn from(self, own: u64) -> u64 {
        match self.code {
            6 => own.wrapping_add(1),
            8 => own.wrapping_sub(1),
            10 => own.wrapping_add(self.value),
            12 => own.wrapping_sub(self.value),
            _ => self.value,
        }
    }
}

impl<'a> Bits<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Bits {
            data,
            at: 0,
            end: data.len() * 8,
        }
    }

    pub fn bit(&mut self) -> Out<bool> {
        if self.at >= self.end {
            return fail("an object is cut short");
        }
        let b = self.data[self.at / 8] >> (7 - self.at % 8) & 1;
        self.at += 1;
        Ok(b == 1)
    }

    pub fn two(&mut self) -> Out<u8> {
        Ok(u8::from(self.bit()?) << 1 | u8::from(self.bit()?))
    }

    pub fn byte(&mut self) -> Out<u8> {
        if self.at + 8 > self.end {
            return fail("an object is cut short");
        }
        let (i, s) = (self.at / 8, self.at % 8);
        self.at += 8;
        Ok(if s == 0 {
            self.data[i]
        } else {
            self.data[i] << s | self.data[i + 1] >> (8 - s)
        })
    }

    pub fn bytes<const N: usize>(&mut self) -> Out<[u8; N]> {
        let mut out = [0; N];
        for b in &mut out {
            *b = self.byte()?;
        }
        Ok(out)
    }

    /// Two bytes as they are.
    pub fn rs(&mut self) -> Out<u16> {
        Ok(u16::from_le_bytes(self.bytes()?))
    }

    pub fn rl(&mut self) -> Out<u32> {
        Ok(u32::from_le_bytes(self.bytes()?))
    }

    pub fn rd(&mut self) -> Out<f64> {
        let x = f64::from_le_bytes(self.bytes()?);
        if x.is_finite() {
            Ok(x)
        } else {
            fail("a number of an object is none")
        }
    }

    /// Short and long ones with the usual ones shorter.
    pub fn bs(&mut self) -> Out<u16> {
        Ok(match self.two()? {
            0 => self.rs()?,
            1 => u16::from(self.byte()?),
            2 => 0,
            _ => 256,
        })
    }

    pub fn bl(&mut self) -> Out<u32> {
        match self.two()? {
            0 => self.rl(),
            1 => Ok(u32::from(self.byte()?)),
            2 => Ok(0),
            _ => fail("a count of an object is none"),
        }
    }

    pub fn bll(&mut self) -> Out<u64> {
        let n = self.two()? << 1 | u8::from(self.bit()?);
        (0..n).try_fold(0, |x, i| Ok(x | u64::from(self.byte()?) << (8 * i)))
    }

    /// How many of something there are, each of so many bits at least.
    pub fn count(&mut self, least: usize) -> Out<usize> {
        let n = self.bl()? as usize;
        self.fits(n, least)
    }

    pub fn fits(&self, n: usize, least: usize) -> Out<usize> {
        if n.saturating_mul(least) > self.end.saturating_sub(self.at) {
            return fail("a count of an object is more than it can hold");
        }
        Ok(n)
    }

    pub fn bd(&mut self) -> Out<f64> {
        match self.two()? {
            0 => self.rd(),
            1 => Ok(1.0),
            2 => Ok(0.0),
            _ => fail("a number of an object is none"),
        }
    }

    /// A number near another.
    pub fn dd(&mut self, near: f64) -> Out<f64> {
        let mut b = near.to_le_bytes();
        match self.two()? {
            0 => return Ok(near),
            1 => b[..4].copy_from_slice(&self.bytes::<4>()?),
            2 => {
                b[4..6].copy_from_slice(&self.bytes::<2>()?);
                b[..4].copy_from_slice(&self.bytes::<4>()?);
            }
            _ => return self.rd(),
        }
        let x = f64::from_le_bytes(b);
        if x.is_finite() {
            Ok(x)
        } else {
            fail("a number of an object is none")
        }
    }

    pub fn rd2(&mut self) -> Out<[f64; 2]> {
        Ok([self.rd()?, self.rd()?])
    }

    pub fn bd3(&mut self) -> Out<[f64; 3]> {
        Ok([self.bd()?, self.bd()?, self.bd()?])
    }

    pub fn thickness(&mut self) -> Out<f64> {
        if self.bit()? {
            Ok(0.0)
        } else {
            self.bd()
        }
    }

    /// Which way is up, mostly z.
    pub fn up(&mut self) -> Out<[f64; 3]> {
        if self.bit()? {
            Ok([0.0, 0.0, 1.0])
        } else {
            self.bd3()
        }
    }

    pub fn handle(&mut self) -> Out<Handle> {
        let b = self.byte()?;
        let n = b & 15;
        if n > 8 {
            return fail("a pointer of an object is none");
        }
        let value = (0..n).try_fold(0u64, |x, _| Ok(x << 8 | u64::from(self.byte()?)))?;
        Ok(Handle {
            code: b >> 4,
            value,
        })
    }

    /// Seven bits a byte, with a sign in the last where there is one.
    pub fn mc(&mut self, signed: bool) -> Out<i64> {
        let mut out = 0i64;
        for shift in (0..56).step_by(7) {
            let b = self.byte()?;
            if b & 0x80 == 0 {
                if signed && b & 0x40 != 0 {
                    return Ok(-(out | i64::from(b & 0x3f) << shift));
                }
                return Ok(out | i64::from(b) << shift);
            }
            out |= i64::from(b & 0x7f) << shift;
        }
        fail("a number of an object has no end")
    }

    /// Fifteen bits in two bytes.
    pub fn ms(&mut self) -> Out<usize> {
        let a = usize::from(self.rs()?);
        if a & 0x8000 == 0 {
            return Ok(a);
        }
        Ok(a & 0x7fff | usize::from(self.rs()?) << 15)
    }

    /// Text of one byte a letter, or of two.
    pub fn text(&mut self, wide: bool) -> Out<String> {
        let n = usize::from(self.bs()?);
        let n = self.fits(n, if wide { 16 } else { 8 })?;
        let raw = if wide {
            let all: Vec<u16> = (0..n).map(|_| self.rs()).collect::<Out<_>>()?;
            String::from_utf16_lossy(&all)
        } else {
            (0..n)
                .map(|_| Ok(western(self.byte()?)))
                .collect::<Out<String>>()?
        };
        Ok(unescaped(raw.trim_end_matches('\0')))
    }
}

/// Windows' western letters, which is what most files without Unicode have.
fn western(b: u8) -> char {
    const MORE: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž',
        '\u{8f}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}',
        'ž', 'Ÿ',
    ];
    match b {
        0x80..=0x9f => MORE[usize::from(b) - 0x80],
        _ => b.into(),
    }
}

/// With each `\U+00C4` as the letter it is.
fn unescaped(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find("\\U+") {
        out.push_str(&rest[..i]);
        let hex = rest.get(i + 3..i + 7);
        let c = hex
            .and_then(|h| u32::from_str_radix(h, 16).ok())
            .and_then(char::from_u32);
        match c {
            Some(c) => {
                out.push(c);
                rest = &rest[i + 7..];
            }
            None => {
                out.push_str("\\U+");
                rest = &rest[i + 3..];
            }
        }
    }
    out.push_str(rest);
    out
}
