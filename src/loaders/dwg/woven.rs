//! The pages of the 2007 format: as in the others, but woven together with
//! bytes to mend them by, and packed in a way of their own.

use super::pages::{handles, long, part, Sections};
use super::{fail, DwgError};
use std::collections::HashMap;

type Out<T> = Result<T, DwgError>;

/// A number of eight bytes, which has to be a size or place in the file.
fn size(data: &[u8], at: usize) -> Out<usize> {
    let (low, high) = (long(data, at)?, long(data, at + 4)?);
    if high != 0 || low > 1 << 30 {
        return fail("a part of the file is too big");
    }
    Ok(low)
}

/// The data of `blocks` blocks, `own` bytes of each 255 being data and the
/// rest for mending. The first bytes of all come first, then the second ones.
fn unwoven(data: &[u8], at: usize, blocks: usize, own: usize) -> Out<Vec<u8>> {
    let all = part(data, at, blocks.saturating_mul(255))?;
    let mut out = Vec::with_capacity(blocks * own);
    for b in 0..blocks {
        out.extend((0..own).map(|i| all[i * blocks + b]));
    }
    Ok(out)
}

/// A page that is not of a part, but says where those are.
fn system(data: &[u8], at: usize, pressed: usize, full: usize, times: usize) -> Out<Vec<u8>> {
    let whole = pressed.div_ceil(8) * 8;
    let blocks = whole.saturating_mul(times).div_ceil(239);
    let raw = unwoven(data, at, blocks, 239)?;
    opened(part(&raw, 0, pressed)?, full)
}

fn opened(raw: &[u8], full: usize) -> Out<Vec<u8>> {
    if raw.len() >= full {
        return Ok(raw[..full].to_vec());
    }
    let mut out = Vec::with_capacity(full);
    unpack(raw, full, &mut out)?;
    out.resize(full, 0);
    Ok(out)
}

/// The 2007 format.
pub(super) fn woven(data: &[u8]) -> Out<Sections> {
    let head = unwoven(data, 0x80, 3, 239)?;
    let pressed = long(&head, 0x18)? as u32 as i32;
    let n = pressed.unsigned_abs() as usize;
    let raw = part(&head, 0x20, n)?;
    let head = match pressed > 0 {
        true => opened(raw, 0x110)?,
        false => part(raw, 0, 0x110)?.to_vec(),
    };
    let get = |at: usize| size(&head, at);
    const START: usize = 0x480;
    let pages = system(data, START + get(0x38)?, get(0x50)?, get(0x58)?, get(0x18)?)?;
    let (mut page_at, mut at) = (HashMap::new(), START);
    for p in pages.as_chunks::<16>().0 {
        // A page that is free has its number below zero.
        let id = i64::from_le_bytes([p[8], p[9], p[10], p[11], p[12], p[13], p[14], p[15]]);
        page_at.insert(id.unsigned_abs() as usize, at);
        at = at.saturating_add(size(p, 0)?);
    }
    let missing = || DwgError("a page of the file is missing".into());
    let &at = page_at.get(&get(0xc0)?).ok_or_else(missing)?;
    let map = system(data, at, get(0xb0)?, get(0xc8)?, get(0xd8)?)?;
    let mut sections: HashMap<String, Vec<u8>> = HashMap::new();
    let mut i = 0;
    while i + 64 <= map.len() {
        let full = size(&map, i)?;
        let secret = size(&map, i + 16)? == 1;
        let letters = size(&map, i + 32)?;
        let interleaved = size(&map, i + 48)? == 4;
        let count = size(&map, i + 56)?;
        let name = part(&map, i + 64, letters)?;
        let name: Vec<u16> = (name.as_chunks::<2>().0.iter())
            .map(|b| u16::from_le_bytes(*b))
            .take_while(|c| *c != 0)
            .collect();
        let name = String::from_utf16_lossy(&name);
        i += 64 + letters;
        let wanted = matches!(
            name.as_str(),
            "AcDb:AcDbObjects" | "AcDb:Handles" | "AcDb:Classes"
        );
        // Pages of nothing but zeros are left out.
        let mut all = vec![0; if wanted { full } else { 0 }];
        for _ in 0..count {
            let p = part(&map, i, 56)?;
            i += 56;
            if !wanted {
                continue;
            }
            if secret {
                return fail("the file is locked with a password");
            }
            let (start, id) = (size(p, 0)?, size(p, 16)?);
            let (open, pressed) = (size(p, 24)?, size(p, 32)?);
            let &at = page_at.get(&id).ok_or_else(missing)?;
            let raw = if interleaved {
                let blocks = (pressed.div_ceil(8) * 8).div_ceil(251);
                unwoven(data, at, blocks, 251)?
            } else {
                part(data, at, pressed)?.to_vec()
            };
            let page = opened(part(&raw, 0, pressed)?, open)?;
            let Some(to) = all.get_mut(start..start + open) else {
                return fail("a page of the file is longer than it says");
            };
            to.copy_from_slice(&page);
        }
        if wanted {
            sections.insert(name, all);
        }
    }
    let missing = || DwgError("a part of the file is missing".into());
    Ok(Sections {
        map: handles(&sections.remove("AcDb:Handles").ok_or_else(missing)?)?,
        objects: sections.remove("AcDb:AcDbObjects").ok_or_else(missing)?,
        classes: sections.remove("AcDb:Classes").unwrap_or_default(),
        solids: Vec::new(),
    })
}

/// In which order `n` bytes, 1 to 31, are kept: pieces of them, each by its
/// length and where it is in the file.
fn order(n: usize) -> &'static [(u8, u8)] {
    const ALL: [&[(u8, u8)]; 32] = [
        &[],
        &[(1, 0)],
        &[(1, 1), (1, 0)],
        &[(1, 2), (1, 1), (1, 0)],
        &[(4, 0)],
        &[(1, 4), (4, 0)],
        &[(1, 5), (4, 1), (1, 0)],
        &[(1, 6), (1, 5), (4, 1), (1, 0)],
        &[(8, 0)],
        &[(1, 8), (8, 0)],
        &[(1, 9), (8, 1), (1, 0)],
        &[(1, 10), (1, 9), (8, 1), (1, 0)],
        &[(4, 8), (8, 0)],
        &[(1, 12), (4, 8), (8, 0)],
        &[(1, 13), (4, 9), (8, 1), (1, 0)],
        &[(1, 14), (1, 13), (4, 9), (8, 1), (1, 0)],
        &[(8, 8), (8, 0)],
        &[(8, 9), (1, 8), (8, 0)],
        &[(1, 17), (8, 9), (8, 1), (1, 0)],
        &[(1, 18), (1, 17), (1, 16), (8, 8), (8, 0)],
        &[(4, 16), (8, 8), (8, 0)],
        &[(1, 20), (4, 16), (8, 8), (8, 0)],
        &[(1, 21), (1, 20), (4, 16), (8, 8), (8, 0)],
        &[(1, 22), (1, 21), (1, 20), (4, 16), (8, 8), (8, 0)],
        &[(8, 16), (8, 8), (8, 0)],
        &[(8, 17), (1, 16), (8, 8), (8, 0)],
        &[(1, 25), (8, 17), (1, 16), (8, 8), (8, 0)],
        &[(1, 26), (1, 25), (8, 17), (1, 16), (8, 8), (8, 0)],
        &[(4, 24), (8, 16), (8, 8), (8, 0)],
        &[(1, 28), (4, 24), (8, 16), (8, 8), (8, 0)],
        &[(1, 29), (1, 28), (4, 24), (8, 16), (8, 8), (8, 0)],
        &[(1, 30), (4, 26), (8, 18), (8, 10), (8, 2), (1, 1), (1, 0)],
    ];
    ALL[n]
}

/// Undoes a page's packing, up to `most` bytes.
fn unpack(from: &[u8], most: usize, to: &mut Vec<u8>) -> Out<()> {
    struct In<'a>(&'a [u8], usize);
    impl In<'_> {
        fn next(&mut self) -> Out<usize> {
            self.1 += 1;
            match self.0.get(self.1 - 1) {
                Some(b) => Ok(usize::from(*b)),
                None => fail("a page of the file is cut short"),
            }
        }

        /// How many bytes to take again, and how far back they are.
        fn back(&mut self, code: &mut usize) -> Out<(usize, usize)> {
            let low = *code & 15;
            Ok(match *code >> 4 {
                0 => {
                    let far = self.next()?;
                    *code = self.next()?;
                    let n = low + 0x13 + (*code >> 3 & 0x10);
                    (n, far + ((*code & 0x78) << 5) + 1)
                }
                1 => {
                    let far = self.next()?;
                    *code = self.next()?;
                    (low + 3, far + ((*code & 0xf8) << 5) + 1)
                }
                2 => {
                    let far = self.next()? | self.next()? << 8;
                    if low & 8 == 0 {
                        *code = self.next()?;
                        ((low & 7) + (*code & 0xf8), far)
                    } else {
                        let n = (low & 7) + (self.next()? << 3) + 0x100;
                        *code = self.next()?;
                        (n + ((*code & 0xf8) << 8), far + 1)
                    }
                }
                n => {
                    *code = self.next()?;
                    (n, low + ((*code & 0xf8) << 1) + 1)
                }
            })
        }
    }
    let mut r = In(from, 0);
    let mut code = r.next()?;
    let mut n = 0;
    if code >> 4 == 2 {
        r.1 += 2;
        n = r.next()? & 7;
    }
    while r.1 < from.len() {
        if n == 0 {
            n = code + 8;
            if n == 0x17 {
                let mut more = r.next()?;
                n += more;
                if more == 0xff {
                    loop {
                        more = r.next()? | r.next()? << 8;
                        n += more;
                        if more != 0xffff {
                            break;
                        }
                    }
                }
            }
        }
        let fresh = part(from, r.1, n)?;
        if to.len() + n > most {
            return fail("a page of the file is longer than it says");
        }
        let (whole, rest) = fresh.as_chunks::<32>();
        for c in whole {
            for i in [24, 16, 8, 0] {
                to.extend(&c[i..i + 8]);
            }
        }
        for &(n, i) in order(rest.len()) {
            to.extend(&rest[usize::from(i)..usize::from(i + n)]);
        }
        r.1 += n;
        if r.1 >= from.len() {
            break;
        }
        code = r.next()?;
        loop {
            let (again, far) = r.back(&mut code)?;
            let Some(start) = to.len().checked_sub(far).filter(|_| far > 0) else {
                return fail("a page of the file goes back before its start");
            };
            if to.len() + again > most {
                return fail("a page of the file is longer than it says");
            }
            for i in start..start + again {
                to.push(to[i]);
            }
            n = code & 7;
            if n != 0 || r.1 >= from.len() {
                break;
            }
            code = r.next()?;
            if code >> 4 == 0 {
                break;
            }
            if code >> 4 == 15 {
                code &= 15;
            }
        }
    }
    Ok(())
}
