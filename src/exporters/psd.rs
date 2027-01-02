//! Layered images out: Photoshop's `.psd` and its large form, `.psb`. The
//! reader is [`crate::loaders::parse_psd`].

use crate::loaders::psd::{Psd, PsdLayer, BLEND_KEYS};

fn be16(out: &mut Vec<u8>, v: u16) {
    out.extend(v.to_be_bytes());
}

fn be32(out: &mut Vec<u8>, v: u32) {
    out.extend(v.to_be_bytes());
}

/// A length: four bytes, or eight in a large document.
fn length(out: &mut Vec<u8>, v: usize, large: bool) {
    if large {
        out.extend((v as u64).to_be_bytes());
    } else {
        be32(
            out,
            u32::try_from(v).expect("a psd's parts are under 4 GB: write a psb"),
        );
    }
}

/// PackBits: runs of three or more the same as a count and the byte, the
/// rest as they are.
fn pack_bits(row: &[u8], out: &mut Vec<u8>) {
    let mut i = 0;
    while i < row.len() {
        let mut run = 1;
        while i + run < row.len() && run < 128 && row[i + run] == row[i] {
            run += 1;
        }
        if run >= 3 {
            out.push((1 - run as i32) as i8 as u8);
            out.push(row[i]);
            i += run;
            continue;
        }
        // As they are, up to the next run of three.
        let start = i;
        while i < row.len() && i - start < 128 {
            let same = i + 2 < row.len() && row[i] == row[i + 1] && row[i] == row[i + 2];
            if same {
                break;
            }
            i += 1;
        }
        out.push((i - start - 1) as u8);
        out.extend_from_slice(&row[start..i]);
    }
}

/// One channel of pixels that are `step` numbers each, run-length packed:
/// its rows' lengths, then the rows.
fn packed(pixels: &[u8], w: usize, h: usize, channel: usize, step: usize) -> (Vec<u32>, Vec<u8>) {
    let (mut counts, mut data) = (Vec::with_capacity(h), Vec::new());
    let mut row = vec![0u8; w];
    for y in 0..h {
        for (x, v) in row.iter_mut().enumerate() {
            *v = pixels[(y * w + x) * step + channel];
        }
        let before = data.len();
        pack_bits(&row, &mut data);
        counts.push((data.len() - before) as u32);
    }
    (counts, data)
}

/// Rows' lengths: two bytes each, or four in a large document.
fn rows(out: &mut Vec<u8>, counts: &[u32], large: bool) {
    for n in counts {
        if large {
            be32(out, *n);
        } else {
            be16(out, *n as u16);
        }
    }
}

/// What a layer is in the list: itself, or an end of a group.
enum Entry<'a> {
    Layer(&'a PsdLayer),
    /// Where a group starts, from the bottom.
    Bottom,
    /// Where it ends, with its name.
    Top(&'a str),
}

fn record(out: &mut Vec<u8>, entry: &Entry, lengths: &[usize], large: bool) {
    let (rect, name, blend, opacity, hidden, section): ([i32; 4], &str, &[u8; 4], u8, bool, u32) =
        match entry {
            Entry::Layer(l) => {
                let key = BLEND_KEYS.iter().find(|k| k.0 == l.blend);
                let key = key.map_or(b"norm", |k| k.1);
                let opacity = (l.opacity.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                let rect = [
                    l.top,
                    l.left,
                    l.top + l.height as i32,
                    l.left + l.width as i32,
                ];
                (rect, l.name.as_str(), key, opacity, !l.visible, 0)
            }
            Entry::Bottom => ([0; 4], "</Layer group>", b"norm", 255, false, 3),
            Entry::Top(name) => ([0; 4], *name, b"pass", 255, false, 1),
        };
    for v in rect {
        out.extend(v.to_be_bytes());
    }
    // How clear it is, its colours, and its mask if it has one.
    be16(out, lengths.len() as u16);
    for (id, len) in [-1i16, 0, 1, 2, -2].into_iter().zip(lengths) {
        out.extend(id.to_be_bytes());
        length(out, *len, large);
    }
    out.extend(b"8BIM");
    out.extend(blend);
    // Opacity, no clipping, flags (2 hides), and a filler.
    out.extend([opacity, 0, if hidden { 2 } else { 0 }, 0]);
    let mut extra = Vec::new();
    match entry {
        Entry::Layer(PsdLayer { mask: Some(m), .. }) => {
            // Its place in the image, what is outside it, its flags (2 is
            // disabled), and two to fill.
            be32(&mut extra, 20);
            for v in [
                m.top,
                m.left,
                m.top + m.height as i32,
                m.left + m.width as i32,
            ] {
                extra.extend(v.to_be_bytes());
            }
            extra.extend([m.outside, if m.disabled { 2 } else { 0 }, 0, 0]);
        }
        _ => be32(&mut extra, 0),
    }
    // No blending ranges.
    be32(&mut extra, 0);
    // The name in one-byte letters, with its length, to a multiple of four.
    let plain: Vec<u8> = name
        .chars()
        .map(|c| if c.is_ascii() { c as u8 } else { b'?' })
        .take(255)
        .collect();
    extra.push(plain.len() as u8);
    extra.extend(&plain);
    while extra.len() % 4 != 0 {
        extra.push(0);
    }
    // And as it is.
    let units: Vec<u16> = name.encode_utf16().collect();
    let padded = units.len() + units.len() % 2;
    extra.extend(b"8BIMluni");
    be32(&mut extra, (4 + 2 * padded) as u32);
    be32(&mut extra, units.len() as u32);
    for i in 0..padded {
        be16(&mut extra, units.get(i).copied().unwrap_or(0));
    }
    if let Entry::Layer(PsdLayer {
        adjustment: Some(a),
        ..
    }) = entry
    {
        // As the file it came from had it, to an even count of bytes.
        extra.extend(b"8BIM");
        extra.extend(a.key);
        be32(&mut extra, a.data.len() as u32);
        extra.extend(&a.data);
        if a.data.len() % 2 == 1 {
            extra.push(0);
        }
    }
    if section != 0 {
        extra.extend(b"8BIMlsct");
        be32(&mut extra, 4);
        be32(&mut extra, section);
    }
    be32(out, extra.len() as u32);
    out.extend(extra);
}

/// The layers' one picture, where a file was given none.
pub(crate) fn flattened(psd: &Psd) -> Vec<u8> {
    let mut out = vec![0u8; psd.width as usize * psd.height as usize * 4];
    for l in psd.layers.iter().filter(|l| l.visible && l.opacity > 0.0) {
        if let Some(adjustment) = l.adjustment.as_ref().filter(|_| l.rgba.is_empty()) {
            // It changes what is under it, where its mask lets it.
            let mask = l.mask.as_ref().filter(|m| !m.disabled);
            let shows = mask.map(|m| m.spread(psd.width, psd.height));
            adjustment.apply(&mut out, l.opacity, shows.as_deref());
            continue;
        }
        let over = l.masked_spread(psd.width, psd.height);
        for (u, o) in out
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(over.as_chunks::<4>().0)
        {
            let mixed = l.blend.pixel(
                [u[0], u[1], u[2], u[3]],
                [o[0], o[1], o[2], o[3]],
                l.opacity,
            );
            u.copy_from_slice(&mixed);
        }
    }
    out
}

/// Writes a layered image as a `.psd` file: RGB with transparency, 8 bits a
/// channel, run-length packed. Each layer keeps its name, place, opacity,
/// visibility, blend mode and mask, and the groups it is in are written as
/// groups; the one flat picture is [`Psd::composite`], or the layers mixed
/// by their modes and masks if there is none.
///
/// # Panics
/// If a layer's or a mask's pixels are not as many as its size says, or the
/// image is over 30 000 pixels a side or its layers over 4 GB, which the
/// format does not hold: [`write_psb`] does.
pub fn write_psd(psd: &Psd) -> Vec<u8> {
    write(psd, false)
}

/// [`write_psd`] for large documents, a `.psb` file: up to 300 000 pixels a
/// side and any size of layers.
///
/// # Panics
/// If a layer's or a mask's pixels are not as many as its size says, or the
/// image is over 300 000 pixels a side.
pub fn write_psb(psd: &Psd) -> Vec<u8> {
    write(psd, true)
}

fn write(psd: &Psd, large: bool) -> Vec<u8> {
    let (w, h) = (psd.width as usize, psd.height as usize);
    let most = if large { 300_000 } else { 30_000 };
    assert!(
        (1..=most).contains(&w) && (1..=most).contains(&h),
        "an image written so is 1 to {most} pixels a side, not {w} by {h}"
    );
    let mut out = Vec::new();
    out.extend(b"8BPS");
    be16(&mut out, if large { 2 } else { 1 });
    out.extend([0; 6]);
    be16(&mut out, 4);
    be32(&mut out, psd.height);
    be32(&mut out, psd.width);
    be16(&mut out, 8);
    be16(&mut out, 3);
    // No palette and no resources.
    be32(&mut out, 0);
    be32(&mut out, 0);

    // The layers from the bottom, with the ends of their groups between.
    let mut entries = Vec::new();
    let mut open: &[String] = &[];
    for l in &psd.layers {
        assert_eq!(
            l.rgba.len(),
            l.width as usize * l.height as usize * 4,
            "layer {:?} has other pixels than its size",
            l.name
        );
        let shared = open
            .iter()
            .zip(&l.group)
            .take_while(|(a, b)| a == b)
            .count();
        for name in open[shared..].iter().rev() {
            entries.push(Entry::Top(name));
        }
        for _ in &l.group[shared..] {
            entries.push(Entry::Bottom);
        }
        open = &l.group;
        entries.push(Entry::Layer(l));
    }
    for name in open.iter().rev() {
        entries.push(Entry::Top(name));
    }

    let mut info = Vec::new();
    if !entries.is_empty() {
        // Below zero: the flat picture's fourth channel is how clear it is.
        info.extend((-(entries.len() as i16)).to_be_bytes());
        let mut pixels = Vec::new();
        let per_row = if large { 4 } else { 2 };
        for e in &entries {
            let mut lengths = vec![2usize; 4];
            match e {
                Entry::Layer(l) => {
                    let (lw, lh) = (l.width as usize, l.height as usize);
                    // Transparency first, then red, green and blue.
                    for (slot, c) in [3usize, 0, 1, 2].into_iter().enumerate() {
                        let (counts, data) = packed(&l.rgba, lw, lh, c, 4);
                        be16(&mut pixels, 1);
                        rows(&mut pixels, &counts, large);
                        lengths[slot] = 2 + counts.len() * per_row + data.len();
                        pixels.extend(data);
                    }
                    if let Some(m) = &l.mask {
                        let (mw, mh) = (m.width as usize, m.height as usize);
                        assert_eq!(
                            m.pixels.len(),
                            mw * mh,
                            "the mask of layer {:?} has other pixels than its size",
                            l.name
                        );
                        let (counts, data) = packed(&m.pixels, mw, mh, 0, 1);
                        be16(&mut pixels, 1);
                        rows(&mut pixels, &counts, large);
                        lengths.push(2 + counts.len() * per_row + data.len());
                        pixels.extend(data);
                    }
                }
                // No pixels: each channel is only how it is not packed.
                _ => pixels.extend([0u8; 8]),
            }
            record(&mut info, e, &lengths, large);
        }
        info.extend(pixels);
        if info.len() % 2 == 1 {
            info.push(0);
        }
    }
    if info.is_empty() {
        length(&mut out, 0, large);
    } else {
        // The layers with their length, and no mask for all of them.
        let own = if large { 8 } else { 4 };
        length(&mut out, info.len() + own + 4, large);
        length(&mut out, info.len(), large);
        out.extend(info);
        be32(&mut out, 0);
    }

    let whole = match &psd.composite {
        Some(c) => {
            assert_eq!(
                c.len(),
                w * h * 4,
                "the flat picture has other pixels than the image"
            );
            c.clone()
        }
        None => flattened(psd),
    };
    // Where it is clear it is kept over white, as the format has it: a
    // reader takes the white off again.
    let mut whole = whole;
    for p in whole.as_chunks_mut::<4>().0 {
        let a = u32::from(p[3]);
        if a < 255 {
            for c in &mut p[..3] {
                *c = ((u32::from(*c) * a + 127) / 255 + 255 - a) as u8;
            }
        }
    }
    be16(&mut out, 1);
    let planes: Vec<(Vec<u32>, Vec<u8>)> = (0..4).map(|c| packed(&whole, w, h, c, 4)).collect();
    for (counts, _) in &planes {
        rows(&mut out, counts, large);
    }
    for (_, data) in planes {
        out.extend(data);
    }
    out
}
