//! The parts of a file: one after the other in the 2000 format, in packed
//! pages since the 2004 one.

use super::bits::Bits;
use super::{fail, DwgError};
use std::collections::HashMap;

type Out<T> = Result<T, DwgError>;

/// The parts of a file that are read.
pub(super) struct Sections {
    /// Where each object is in [`Self::objects`], by handle.
    pub map: Vec<(u64, usize)>,
    pub objects: Vec<u8>,
    pub classes: Vec<u8>,
    /// The solids, where a file keeps them apart.
    pub solids: Vec<u8>,
}

pub(super) fn long(data: &[u8], at: usize) -> Out<usize> {
    match at.checked_add(4).and_then(|e| data.get(at..e)) {
        Some(b) => Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize),
        None => fail("the file is cut short"),
    }
}

pub(super) fn part(data: &[u8], at: usize, size: usize) -> Out<&[u8]> {
    let end = at.checked_add(size);
    match end.and_then(|e| data.get(at..e)) {
        Some(p) => Ok(p),
        None => fail("the file is cut short"),
    }
}

/// The 2000 format: a table of where things are.
pub(super) fn plain(data: &[u8]) -> Out<Sections> {
    let n = long(data, 0x15)?.min(16);
    let mut at = HashMap::new();
    for i in 0..n {
        let r = part(data, 0x19 + 9 * i, 9)?;
        at.insert(r[0], (long(r, 1)?, long(r, 5)?));
    }
    let get = |k: u8| -> Out<&[u8]> {
        let &(from, size) = at
            .get(&k)
            .ok_or(DwgError("a part of the file is missing".into()))?;
        part(data, from, size)
    };
    Ok(Sections {
        map: handles(get(2)?)?,
        // Objects are where the map says, from the start of the file.
        objects: data.to_vec(),
        classes: get(1)?.to_vec(),
        solids: Vec::new(),
    })
}

/// Handles and places, each by how much more it is than the one before.
pub(super) fn handles(data: &[u8]) -> Out<Vec<(u64, usize)>> {
    let mut out = Vec::new();
    let mut at = 0;
    loop {
        let head = part(data, at, 2)?;
        let size = usize::from(u16::from_be_bytes([head[0], head[1]]));
        if size <= 2 {
            return Ok(out);
        }
        let mut b = Bits::new(part(data, at + 2, size - 2)?);
        let (mut handle, mut place) = (0u64, 0i64);
        while b.at + 16 <= b.end {
            handle = handle.wrapping_add(b.mc(false)? as u64);
            place = place.wrapping_add(b.mc(true)?);
            if let Ok(p) = usize::try_from(place) {
                out.push((handle, p));
            }
        }
        at += size + 2;
    }
}

/// The 2004 format and those after 2007.
pub(super) fn packed(data: &[u8]) -> Out<Sections> {
    let mut head = part(data, 0x80, 0x6c)?.to_vec();
    let mut seed = 1u32;
    for b in &mut head {
        seed = seed.wrapping_mul(0x343fd).wrapping_add(0x269ec3);
        *b ^= (seed >> 16) as u8;
    }
    if !head.starts_with(b"AcFssFcAJMB") {
        return fail("the file's header is none");
    }
    let (map_at, map_id) = (long(&head, 0x54)? + 0x100, long(&head, 0x5c)?);
    let system = |at: usize| -> Out<Vec<u8>> {
        let (full, size) = (long(data, at + 4)?, long(data, at + 8)?);
        let mut out = vec![0; full.min(1 << 28)];
        unpack(part(data, at + 20, size)?, &mut out)?;
        Ok(out)
    };
    // Where each page is: one after the other, gaps among them.
    let pages = system(map_at)?;
    let (mut i, mut at) = (0, 0x100);
    let mut page_at = HashMap::new();
    while i + 8 <= pages.len() {
        let (id, size) = (long(&pages, i)? as u32 as i32, long(&pages, i + 4)?);
        i += 8;
        if id < 0 {
            i += 16;
        } else {
            page_at.insert(id as usize, at);
        }
        at += size;
    }
    let &at = page_at
        .get(&map_id)
        .ok_or(DwgError("a part of the file is missing".into()))?;
    let map = system(at)?;
    let mut sections: HashMap<String, Vec<u8>> = HashMap::new();
    let n = long(&map, 0)?;
    let mut i = 20;
    for _ in 0..n.min(1000) {
        let count = long(&map, i + 8)?;
        let most = long(&map, i + 12)?;
        let pressed = long(&map, i + 20)? == 2;
        let secret = long(&map, i + 28)? == 1;
        let name = part(&map, i + 32, 64)?;
        let name =
            String::from_utf8_lossy(name.split(|b| *b == 0).next().unwrap_or(&[])).into_owned();
        i += 96;
        let wanted = matches!(
            name.as_str(),
            "AcDb:AcDbObjects" | "AcDb:Handles" | "AcDb:Classes" | "AcDb:AcDsPrototype_1b"
        );
        let mut all = Vec::new();
        for _ in 0..count {
            let (id, start) = (long(&map, i)?, long(&map, i + 8)?);
            i += 16;
            if !wanted || secret {
                continue;
            }
            let Some(&at) = page_at.get(&id) else {
                return fail("a page of the file is missing");
            };
            let mask = 0x4164_536b ^ at;
            let size = (long(data, at + 8)? ^ mask) & 0xffff_ffff;
            let body = part(data, at + 32, size)?;
            let end = start.saturating_add(most);
            if end > 1 << 30 {
                return fail("a part of the file is too big");
            }
            if all.len() < end {
                all.resize(end, 0);
            }
            if pressed {
                unpack(body, &mut all[start..end])?;
            } else {
                let n = body.len().min(most);
                all[start..start + n].copy_from_slice(&body[..n]);
            }
        }
        if wanted {
            sections.insert(name, all);
        }
    }
    let mut get = |k: &str| sections.remove(k);
    let missing = || DwgError("a part of the file is missing".into());
    Ok(Sections {
        map: handles(&get("AcDb:Handles").ok_or_else(missing)?)?,
        objects: get("AcDb:AcDbObjects").ok_or_else(missing)?,
        classes: get("AcDb:Classes").unwrap_or_default(),
        solids: get("AcDb:AcDsPrototype_1b").unwrap_or_default(),
    })
}

/// Undoes a page's packing: runs of bytes, and copies of earlier ones.
fn unpack(from: &[u8], to: &mut [u8]) -> Out<()> {
    struct In<'a>(&'a [u8], usize);
    impl In<'_> {
        fn next(&mut self) -> Out<usize> {
            self.1 += 1;
            match self.0.get(self.1 - 1) {
                Some(b) => Ok(usize::from(*b)),
                None => fail("a page of the file is cut short"),
            }
        }

        /// How many bytes come as they are, and the next code where it was
        /// read instead.
        fn plain(&mut self) -> Out<(usize, usize)> {
            let b = self.next()?;
            Ok(match b {
                0 => (self.long(0x0f)? + 3, 0),
                1..=15 => (b + 3, 0),
                _ => (0, b),
            })
        }

        fn long(&mut self, mut sum: usize) -> Out<usize> {
            loop {
                match self.next()? {
                    0 => sum += 0xff,
                    b => return Ok(sum + b),
                }
            }
        }

        /// How far back, and how many as they are come after.
        fn back(&mut self) -> Out<(usize, usize)> {
            let (a, b) = (self.next()?, self.next()?);
            Ok((a >> 2 | b << 6, a & 3))
        }
    }
    let mut r = In(from, 0);
    let mut at = 0;
    let (mut n, mut code) = r.plain()?;
    loop {
        let b = part(r.0, r.1, n)?;
        let Some(out) = to.get_mut(at..at + n) else {
            return fail("a page of the file is longer than it says");
        };
        out.copy_from_slice(b);
        r.1 += n;
        at += n;
        if code == 0 {
            code = r.next()?;
        }
        let (size, far, after);
        match code {
            0x11 => return Ok(()),
            0x40.. => {
                size = (code >> 4) - 1;
                let b = r.next()?;
                far = b << 2 | (code & 0x0c) >> 2;
                after = code & 3;
            }
            0x21..=0x3f => {
                size = code - 0x1e;
                (far, after) = r.back()?;
            }
            0x20 => {
                size = r.long(0x21)?;
                (far, after) = r.back()?;
            }
            0x12..=0x1f => {
                size = (code & 15) + 2;
                let (f, a) = r.back()?;
                (far, after) = (f + 0x3fff, a);
            }
            0x10 => {
                size = r.long(9)?;
                let (f, a) = r.back()?;
                (far, after) = (f + 0x3fff, a);
            }
            _ => return fail("a page of the file is packed in no way known"),
        }
        let Some(start) = at.checked_sub(far + 1) else {
            return fail("a page of the file goes back before its start");
        };
        if at + size > to.len() {
            return fail("a page of the file is longer than it says");
        }
        for i in 0..size {
            to[at + i] = to[start + i];
        }
        at += size;
        (n, code) = if after > 0 { (after, 0) } else { r.plain()? };
    }
}
