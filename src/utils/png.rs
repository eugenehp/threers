//! Dependency-free PNG encode/decode, plus the DEFLATE codec underneath it.
//!
//! threers renders to RGBA and reads reference imagery back in for comparison,
//! so both directions need to exist without pulling in an image crate. The
//! encoder writes each image in the smallest layout that holds it exactly
//! (grey at 1 to 8 bits, a palette with transparency, RGB, RGBA, or 16 bits a
//! channel from [`encode_png16`]), picks each row's filter as libpng does,
//! and compresses with LZ77 and dynamic Huffman codes. The decoder takes every
//! colour type, bit depth and filter, interlaced (Adam7) or not, with `tRNS`
//! transparency; [`decode_png16`] keeps 16-bit precision.
//!
//! ```ignore
//! use threers::{decode_png, encode_png};
//!
//! let img = decode_png(&std::fs::read("ref.png")?)?;
//! let same = encode_png(img.width, img.height, &img.rgba);
//! ```

/// A decoded image, always 8-bit RGBA.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PngImage {
    pub width: u32,
    pub height: u32,
    /// `width * height * 4` bytes, row-major from the top-left.
    pub rgba: Vec<u8>,
}

impl PngImage {
    /// Pixel at `(x, y)` as `[r, g, b, a]`, or opaque black when out of range.
    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        if x >= self.width || y >= self.height {
            return [0, 0, 0, 255];
        }
        let i = ((y * self.width + x) * 4) as usize;
        [
            self.rgba[i],
            self.rgba[i + 1],
            self.rgba[i + 2],
            self.rgba[i + 3],
        ]
    }

    /// Luminance at `(x, y)` in 0..=1, alpha-composited over white.
    pub fn luma(&self, x: u32, y: u32) -> f32 {
        let [r, g, b, a] = self.pixel(x, y);
        let a = a as f32 / 255.0;
        let l = (0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32) / 255.0;
        l * a + (1.0 - a)
    }
}

// ---------------------------------------------------------------- checksums

pub(crate) fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in data {
        a = (a + byte as u32) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}

// ------------------------------------------------------------ deflate encode

struct BitWriter {
    out: Vec<u8>,
    bit: u32,
    acc: u32,
}

impl BitWriter {
    fn new() -> Self {
        Self {
            out: Vec::new(),
            bit: 0,
            acc: 0,
        }
    }
    /// DEFLATE writes Huffman codes MSB-first but everything else LSB-first;
    /// `push` takes already-reversed bits.
    fn push(&mut self, value: u32, bits: u32) {
        self.acc |= value << self.bit;
        self.bit += bits;
        while self.bit >= 8 {
            self.out.push((self.acc & 0xFF) as u8);
            self.acc >>= 8;
            self.bit -= 8;
        }
    }
    /// Pads to a byte boundary, as a stored block's length must start on one.
    fn align(&mut self) {
        if self.bit > 0 {
            self.push(0, 8 - self.bit);
        }
    }
    fn finish(mut self) -> Vec<u8> {
        if self.bit > 0 {
            self.out.push((self.acc & 0xFF) as u8);
        }
        self.out
    }
}

const LEN_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LEN_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];

/// What the LZ77 pass found, kept rather than emitted, because the Huffman
/// code cannot be chosen until the symbol frequencies are known.
enum Token {
    Lit(u8),
    Match { len: u16, dist: u16 },
}

/// Canonical Huffman code lengths for a set of frequencies, none longer than
/// `max_bits`.
///
/// Built by the usual repeated-merge, then — if anything came out too deep —
/// the frequencies are halved and it runs again. Crude next to package-merge,
/// but it converges quickly (flattening the distribution shortens the tree, and
/// in the limit a balanced tree over 286 symbols is nine deep) and it cannot
/// produce an invalid code, which package-merge implemented in a hurry can.
fn huffman_lengths(freq: &[u32], max_bits: u8) -> Vec<u8> {
    let n = freq.len();
    let mut scaled: Vec<u32> = freq.to_vec();
    loop {
        let used: Vec<usize> = (0..n).filter(|&i| scaled[i] > 0).collect();
        let mut lengths = vec![0u8; n];
        match used.len() {
            0 => return lengths,
            // A code needs at least two symbols; DEFLATE allows a one-symbol
            // alphabet only by giving it a length of 1.
            1 => {
                lengths[used[0]] = 1;
                return lengths;
            }
            _ => {}
        }
        // Merge the two lightest nodes until one remains, tracking depth by
        // incrementing every leaf under each merged node.
        let mut nodes: Vec<(u64, Vec<usize>)> =
            used.iter().map(|&i| (scaled[i] as u64, vec![i])).collect();
        while nodes.len() > 1 {
            nodes.sort_by_key(|n| std::cmp::Reverse(n.0));
            let a = nodes.pop().unwrap();
            let b = nodes.pop().unwrap();
            for &l in a.1.iter().chain(b.1.iter()) {
                lengths[l] += 1;
            }
            let mut merged = a.1;
            merged.extend(b.1);
            nodes.push((a.0 + b.0, merged));
        }
        if lengths.iter().all(|&l| l <= max_bits) {
            return lengths;
        }
        for f in scaled.iter_mut() {
            if *f > 0 {
                *f = (*f).div_ceil(2);
            }
        }
    }
}

/// Canonical codes from lengths, in DEFLATE's order: shorter codes first, and
/// within a length, ascending by symbol.
fn canonical_codes(lengths: &[u8]) -> Vec<u16> {
    let max = *lengths.iter().max().unwrap_or(&0) as usize;
    let mut count = vec![0u16; max + 1];
    for &l in lengths {
        if l > 0 {
            count[l as usize] += 1;
        }
    }
    let mut next = vec![0u16; max + 2];
    let mut code = 0u16;
    for bits in 1..=max {
        code = (code + count[bits - 1]) << 1;
        next[bits] = code;
    }
    let mut codes = vec![0u16; lengths.len()];
    for (sym, &l) in lengths.iter().enumerate() {
        if l > 0 {
            codes[sym] = next[l as usize];
            next[l as usize] += 1;
        }
    }
    codes
}

/// Run-length encode a table of code lengths using DEFLATE's 16/17/18 symbols.
fn rle_code_lengths(lengths: &[u8]) -> Vec<(u8, u8, u8)> {
    // (symbol, extra bits value, extra bit count)
    let mut out = Vec::new();
    let mut i = 0;
    while i < lengths.len() {
        let v = lengths[i];
        let mut run = 1;
        while i + run < lengths.len() && lengths[i + run] == v {
            run += 1;
        }
        if v == 0 {
            while run >= 11 {
                let n = run.min(138);
                out.push((18u8, (n - 11) as u8, 7));
                run -= n;
                i += n;
            }
            while run >= 3 {
                let n = run.min(10);
                out.push((17u8, (n - 3) as u8, 3));
                run -= n;
                i += n;
            }
            for _ in 0..run {
                out.push((0u8, 0, 0));
                i += 1;
            }
        } else {
            out.push((v, 0, 0));
            i += 1;
            run -= 1;
            // 16 repeats the *previous* length, so the first one is literal.
            while run >= 3 {
                let n = run.min(6);
                out.push((16u8, (n - 3) as u8, 2));
                run -= n;
                i += n;
            }
            for _ in 0..run {
                out.push((v, 0, 0));
                i += 1;
            }
        }
    }
    out
}

/// The length symbol (0..29, before the 257 offset) for a match length.
fn len_sym(len: usize) -> usize {
    if len == MAX_MATCH {
        return 28;
    }
    let l = len - 3;
    if l < 8 {
        return l;
    }
    let e = l.ilog2() as usize;
    4 * (e - 1) + ((l >> (e - 2)) & 3)
}

/// The distance symbol (0..30) for a match distance.
fn dist_sym(dist: usize) -> usize {
    let d = dist - 1;
    if d < 4 {
        return d;
    }
    let e = d.ilog2() as usize;
    2 * e + ((d >> (e - 1)) & 1)
}

const WINDOW: usize = 32768;
const MIN_MATCH: usize = 3;
const MAX_MATCH: usize = 258;
const HASH_BITS: u32 = 16;

/// How hard [`deflate`] works.
#[derive(Clone, Copy)]
struct Effort {
    /// Candidates looked at a position: chain links, or tree nodes.
    depth: usize,
    /// A match this long ends the search, and is taken without searching the
    /// positions it covers, or looking past it for a longer one. Flat art is
    /// all such matches, and pricing every length at every position of a
    /// white field is what makes parsing slow.
    nice: usize,
    /// Cheapest-path parses after a lazy one, over matches from [`Trees`].
    /// None is zlib's way: [`Chains`], parsed lazily as they are found.
    passes: usize,
}

impl Effort {
    const FAST: Effort = Effort {
        depth: 32,
        nice: 128,
        passes: 0,
    };
    const SMALL: Effort = Effort {
        depth: 64,
        nice: 128,
        passes: 2,
    };
}
/// Bytes parsed together, and so the most a block can start out covering.
const CHUNK: usize = 1 << 16;
const NONE: u32 = u32::MAX;

fn hash(v: u32) -> usize {
    (v.wrapping_mul(0x9E37_79B1) >> (32 - HASH_BITS)) as usize
}

/// zlib's hash chains: by hash of the next three bytes the newest position,
/// and by position modulo the window the one before it with that hash.
///
/// They miss matches the trees find, a row back behind hundreds of short
/// ones, but a position costs one store to insert, where a tree has to be
/// walked for every byte even inside a match it is skipping. Images are
/// mostly long matches, so this was 2.5 times faster than trees searched
/// as shallowly as was still worth it.
struct Chains {
    effort: Effort,
    head: Vec<u32>,
    prev: Vec<u32>,
}

impl Chains {
    fn new(effort: Effort) -> Self {
        Self {
            effort,
            head: vec![NONE; 1 << HASH_BITS],
            prev: vec![NONE; WINDOW],
        }
    }

    fn insert(&mut self, d: &[u8], i: usize) {
        if i + MIN_MATCH <= d.len() {
            let h = hash((d[i] as u32) << 16 | (d[i + 1] as u32) << 8 | d[i + 2] as u32);
            self.prev[i % WINDOW] = self.head[h];
            self.head[h] = i as u32;
        }
    }

    /// The longest match at `i` no longer than `max`, as (length, distance),
    /// or (0, 0); then inserts `i`.
    fn longest(&mut self, d: &[u8], i: usize, max: usize) -> (usize, usize) {
        let mut best = (0, 0);
        let max = max.min(MAX_MATCH);
        if max >= MIN_MATCH {
            let nice = max.min(self.effort.nice);
            let h = hash((d[i] as u32) << 16 | (d[i + 1] as u32) << 8 | d[i + 2] as u32);
            let mut cand = self.head[h];
            for _ in 0..self.effort.depth {
                // `>=`: the link of a position a whole window back is `i`'s own
                if cand == NONE || i - cand as usize >= WINDOW {
                    break;
                }
                let c = cand as usize;
                // the byte that would make it longer than the best: most
                // candidates fail here, without comparing the rest
                let b = best.0.max(MIN_MATCH - 1);
                if d[c + b] == d[i + b] {
                    let l = common_prefix(d, c, i, 0, max);
                    if l > best.0 {
                        best = (l, i - c);
                        if l >= nice {
                            break;
                        }
                    }
                }
                cand = self.prev[c % WINDOW];
            }
        }
        self.insert(d, i);
        if best.0 >= MIN_MATCH {
            best
        } else {
            (0, 0)
        }
    }

    /// `d[start..end]` parsed lazily, as zlib does: the longest match, unless
    /// the next position has a longer one.
    fn lazy_parse(&mut self, d: &[u8], start: usize, end: usize) -> Vec<Token> {
        let mut tokens = Vec::new();
        let mut p = start;
        let mut cur = self.longest(d, p, end - p);
        while p < end {
            if cur.0 >= MIN_MATCH {
                let look = cur.0 < self.effort.nice && p + 1 < end;
                if look {
                    let next = self.longest(d, p + 1, end - p - 1);
                    if next.0 > cur.0 {
                        tokens.push(Token::Lit(d[p]));
                        p += 1;
                        cur = next;
                        continue;
                    }
                }
                tokens.push(Token::Match {
                    len: cur.0 as u16,
                    dist: cur.1 as u16,
                });
                for q in p + 1 + look as usize..p + cur.0 {
                    self.insert(d, q);
                }
                p += cur.0;
            } else {
                tokens.push(Token::Lit(d[p]));
                p += 1;
            }
            if p < end {
                cur = self.longest(d, p, end - p);
            }
        }
        tokens
    }
}

/// Binary trees of the positions in the window, one per hash of the next
/// four bytes, each ordered by the bytes from that position on. zlib's hash
/// chains are the easy alternative and are hopeless on images: the match
/// worth having is often a row back, behind hundreds of short ones. A chain
/// searched 4096 deep found it, in 250 s over a set the tree does in seconds.
///
/// Walking down from the newest position, every node passed is the nearest
/// so far to share that many bytes, so the walk yields the nearest match of
/// each length, and inserts the new position as the root on the way by
/// splitting the tree around it — libdeflate's bt_matchfinder.
///
/// Three-byte matches come from a plain table of the last position for each
/// hash of three bytes. Keying the trees on three bytes found the same matches
/// slower: unrelated strings shared a tree and every walk went through them.
struct Trees {
    effort: Effort,
    head3: Vec<u32>,
    head: Vec<u32>,
    /// Two children a node, at `2 * (pos % WINDOW)`: smaller, larger.
    child: Vec<u32>,
}

impl Trees {
    fn new(effort: Effort) -> Self {
        Self {
            effort,
            head3: vec![NONE; 1 << HASH_BITS],
            head: vec![NONE; 1 << HASH_BITS],
            child: vec![NONE; 2 * WINDOW],
        }
    }

    /// Inserts `i`, and appends to `out` the matches there, cut to `max`:
    /// each longer than the one before, so the nearest of its length.
    /// Returns the longest match before the cut.
    fn advance(&mut self, d: &[u8], i: usize, max: usize, out: &mut Vec<(u16, u16)>) -> usize {
        let limit = MAX_MATCH.min(d.len() - i);
        if limit < MIN_MATCH {
            return 0;
        }
        let first = out.len();
        let three = (d[i] as u32) << 16 | (d[i + 1] as u32) << 8 | d[i + 2] as u32;
        let h3 = hash(three);
        let near = self.head3[h3];
        self.head3[h3] = i as u32;
        let mut best = 0;
        if near != NONE
            && i - (near as usize) < WINDOW
            && d[near as usize..near as usize + 3] == d[i..i + 3]
        {
            best = 3;
            if max >= 3 {
                out.push((3, (i - near as usize) as u16));
            }
        }
        if limit < 4 {
            return best;
        }
        let nice = limit.min(self.effort.nice);
        let h = hash(three << 8 | d[i + 3] as u32);
        let mut node = self.head[h];
        self.head[h] = i as u32;
        let slot = 2 * (i % WINDOW);
        // where the next node smaller (lt) or larger (gt) than `i` will hang,
        // and how much every node on that side shares with `i`
        let (mut lt, mut gt) = (slot, slot + 1);
        let (mut lt_len, mut gt_len) = (0, 0);
        for _ in 0..self.effort.depth {
            // `>=`: the slot of a node a whole window back is `i`'s own
            if node == NONE || i - node as usize >= WINDOW {
                break;
            }
            let c = node as usize;
            let cs = 2 * (c % WINDOW);
            let mut l = lt_len.min(gt_len);
            if d[c + l] == d[i + l] {
                l = common_prefix(d, c, i, l + 1, limit);
                if l > best {
                    best = l;
                    let kept = l.min(max);
                    if kept >= MIN_MATCH
                        && (out.len() == first || out[out.len() - 1].0 < kept as u16)
                    {
                        out.push((kept as u16, (i - c) as u16));
                    }
                    if l >= nice {
                        // as long as can be told apart: `i` takes its place
                        self.child[lt] = self.child[cs];
                        self.child[gt] = self.child[cs + 1];
                        return best;
                    }
                }
            }
            if d[c + l] < d[i + l] {
                self.child[lt] = node;
                lt = cs + 1;
                node = self.child[lt];
                lt_len = l;
            } else {
                self.child[gt] = node;
                gt = cs;
                node = self.child[gt];
                gt_len = l;
            }
        }
        self.child[lt] = NONE;
        self.child[gt] = NONE;
        if best >= MIN_MATCH {
            best
        } else {
            0
        }
    }
}

/// How far `d[a..]` and `d[b..]` agree, from `l` on, up to `limit`.
fn common_prefix(d: &[u8], a: usize, b: usize, mut l: usize, limit: usize) -> usize {
    let word = |p: usize| u64::from_le_bytes(d[p..p + 8].try_into().unwrap());
    while l + 8 <= limit {
        let x = word(a + l) ^ word(b + l);
        if x != 0 {
            return l + (x.trailing_zeros() / 8) as usize;
        }
        l += 8;
    }
    while l < limit && d[a + l] == d[b + l] {
        l += 1;
    }
    l
}

/// Bits each symbol is expected to cost, from how often a parse used it.
struct Prices {
    lit: [f32; 256],
    /// By match length, the length symbol and its extra bits.
    len: [f32; MAX_MATCH + 1],
    /// By distance symbol, with its extra bits.
    dist: [f32; 30],
}

impl Prices {
    fn of(lit_freq: &[u32; 286], dist_freq: &[u32; 30]) -> Self {
        // -log2 of the symbol's share; one never used is priced as if used
        // once, so the parse can still reach for it
        let bits = |freq: &[u32]| -> Vec<f32> {
            let total = freq.iter().map(|&f| f.max(1) as f32).sum::<f32>().log2();
            freq.iter()
                .map(|&f| total - (f.max(1) as f32).log2())
                .collect()
        };
        let lb = bits(lit_freq);
        let db = bits(dist_freq);
        let mut p = Prices {
            lit: [0.0; 256],
            len: [0.0; MAX_MATCH + 1],
            dist: [0.0; 30],
        };
        p.lit.copy_from_slice(&lb[..256]);
        for (len, price) in p.len.iter_mut().enumerate().skip(MIN_MATCH) {
            let s = len_sym(len);
            *price = lb[257 + s] + LEN_EXTRA[s] as f32;
        }
        for s in 0..30 {
            p.dist[s] = db[s] + DIST_EXTRA[s] as f32;
        }
        p
    }
}

fn frequencies(tokens: &[Token]) -> ([u32; 286], [u32; 30]) {
    let mut lit = [0u32; 286];
    let mut dist = [0u32; 30];
    for t in tokens {
        match *t {
            Token::Lit(b) => lit[b as usize] += 1,
            Token::Match { len, dist: d } => {
                lit[257 + len_sym(len as usize)] += 1;
                dist[dist_sym(d as usize)] += 1;
            }
        }
    }
    lit[256] = 1; // end of block
    (lit, dist)
}

/// The cheapest way through `d[start..end]` at these prices: literal or one
/// of the found matches, cut to any length, at each position.
#[allow(clippy::too_many_arguments)]
fn cheapest_parse(
    d: &[u8],
    start: usize,
    end: usize,
    at: &[u32],
    found: &[(u16, u16)],
    prices: &Prices,
    cost: &mut Vec<f32>,
    step: &mut Vec<(u16, u16)>,
) -> Vec<Token> {
    let n = end - start;
    cost.clear();
    cost.resize(n + 1, f32::INFINITY);
    step.clear();
    step.resize(n + 1, (0, 0));
    cost[0] = 0.0;
    for p in 0..n {
        let base = cost[p];
        let lit = base + prices.lit[d[start + p] as usize];
        if lit < cost[p + 1] {
            cost[p + 1] = lit;
            step[p + 1] = (1, 0);
        }
        let mut shortest = MIN_MATCH;
        for &(len, dist) in &found[at[p] as usize..at[p + 1] as usize] {
            let from = base + prices.dist[dist_sym(dist as usize)];
            for l in shortest..=len as usize {
                let c = from + prices.len[l];
                if c < cost[p + l] {
                    cost[p + l] = c;
                    step[p + l] = (l as u16, dist);
                }
            }
            shortest = len as usize + 1;
        }
    }
    let mut tokens = Vec::new();
    let mut p = n;
    while p > 0 {
        let (len, dist) = step[p];
        if len == 1 {
            tokens.push(Token::Lit(d[start + p - 1]));
        } else {
            tokens.push(Token::Match { len, dist });
        }
        p -= len as usize;
    }
    tokens.reverse();
    tokens
}

/// A first parse to price the second from: the longest match, unless the
/// next position has a longer one (zlib's lazy matching).
fn lazy_parse(d: &[u8], start: usize, end: usize, at: &[u32], found: &[(u16, u16)]) -> Vec<Token> {
    let longest = |p: usize| {
        let (a, b) = (at[p] as usize, at[p + 1] as usize);
        if a < b {
            found[b - 1]
        } else {
            (0, 0)
        }
    };
    let n = end - start;
    let mut tokens = Vec::new();
    let mut p = 0;
    while p < n {
        let (len, dist) = longest(p);
        if len as usize >= MIN_MATCH && (p + 1 >= n || longest(p + 1).0 <= len) {
            tokens.push(Token::Match { len, dist });
            p += len as usize;
        } else {
            tokens.push(Token::Lit(d[start + p]));
            p += 1;
        }
    }
    tokens
}

/// A dynamic Huffman block's tables, as its header writes them.
struct Code {
    lit_lengths: Vec<u8>,
    dist_lengths: Vec<u8>,
    hlit: usize,
    hdist: usize,
    rle: Vec<(u8, u8, u8)>,
    cl_lengths: Vec<u8>,
    hclen: usize,
}

/// The code-length table is itself written in a fixed, frequency-ordered
/// permutation, so the common entries come first and trailing zeros drop.
const CL_ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

impl Code {
    fn new(lit_freq: &[u32; 286], dist_freq: &[u32; 30]) -> Self {
        let lit_lengths = huffman_lengths(lit_freq, 15);
        let mut dist_freq = *dist_freq;
        // A distance code is required even when nothing used one.
        if dist_freq.iter().all(|&f| f == 0) {
            dist_freq[0] = 1;
        }
        let dist_lengths = huffman_lengths(&dist_freq, 15);
        // HLIT / HDIST: the tables are written truncated to their last used symbol.
        let hlit = (lit_lengths.iter().rposition(|&l| l > 0).unwrap_or(256) + 1).max(257);
        let hdist = (dist_lengths.iter().rposition(|&l| l > 0).unwrap_or(0) + 1).max(1);
        // The two tables are RLE'd together, then that stream gets its own code.
        let mut table: Vec<u8> = lit_lengths[..hlit].to_vec();
        table.extend_from_slice(&dist_lengths[..hdist]);
        let rle = rle_code_lengths(&table);
        let mut cl_freq = vec![0u32; 19];
        for &(sym, _, _) in &rle {
            cl_freq[sym as usize] += 1;
        }
        let cl_lengths = huffman_lengths(&cl_freq, 7);
        let hclen = (CL_ORDER
            .iter()
            .rposition(|&i| cl_lengths[i] > 0)
            .unwrap_or(3)
            + 1)
        .max(4);
        Code {
            lit_lengths,
            dist_lengths,
            hlit,
            hdist,
            rle,
            cl_lengths,
            hclen,
        }
    }

    /// The block's size in bits, header included.
    fn bits(&self, lit_freq: &[u32; 286], dist_freq: &[u32; 30]) -> u64 {
        let mut bits = 3 + 5 + 5 + 4 + 3 * self.hclen as u64;
        for &(sym, _, extra) in &self.rle {
            bits += (self.cl_lengths[sym as usize] + extra) as u64;
        }
        for (s, &f) in lit_freq.iter().enumerate() {
            let extra = if s > 256 { LEN_EXTRA[s - 257] } else { 0 };
            bits += f as u64 * (self.lit_lengths[s] + extra) as u64;
        }
        for (s, &f) in dist_freq.iter().enumerate() {
            bits += f as u64 * (self.dist_lengths[s] + DIST_EXTRA[s]) as u64;
        }
        bits
    }
}

/// Stored blocks for `len` bytes, in bits: each up to 65535 bytes behind a
/// header, padding to a byte, and its length twice.
fn stored_bits(len: usize) -> u64 {
    len.div_ceil(65535).max(1) as u64 * 48 + len as u64 * 8
}

/// A stretch of the input and how it was parsed.
struct Block {
    start: usize,
    end: usize,
    tokens: Vec<Token>,
    lit_freq: [u32; 286],
    dist_freq: [u32; 30],
}

impl Block {
    fn new(start: usize, end: usize, tokens: Vec<Token>) -> Self {
        let (lit_freq, dist_freq) = frequencies(&tokens);
        Block {
            start,
            end,
            tokens,
            lit_freq,
            dist_freq,
        }
    }

    fn bits(&self) -> u64 {
        Code::new(&self.lit_freq, &self.dist_freq)
            .bits(&self.lit_freq, &self.dist_freq)
            .min(stored_bits(self.end - self.start))
    }
}

/// Huffman codes bit-reversed, as `BitWriter::push` takes them.
fn reversed_codes(lengths: &[u8]) -> Vec<u16> {
    canonical_codes(lengths)
        .iter()
        .zip(lengths)
        .map(|(&c, &l)| {
            if l == 0 {
                0
            } else {
                c.reverse_bits() >> (16 - l)
            }
        })
        .collect()
}

fn write_block(w: &mut BitWriter, data: &[u8], b: &Block, last: bool) {
    let code = Code::new(&b.lit_freq, &b.dist_freq);
    if stored_bits(b.end - b.start) < code.bits(&b.lit_freq, &b.dist_freq) {
        let bytes = &data[b.start..b.end];
        let pieces: Vec<&[u8]> = if bytes.is_empty() {
            vec![bytes]
        } else {
            bytes.chunks(65535).collect()
        };
        for (i, piece) in pieces.iter().enumerate() {
            w.push((last && i + 1 == pieces.len()) as u32, 1);
            w.push(0, 2); // BTYPE = 00, stored
            w.align();
            w.push(piece.len() as u32, 16);
            w.push(!(piece.len() as u32) & 0xFFFF, 16);
            w.out.extend_from_slice(piece);
        }
        return;
    }
    let lit_codes = reversed_codes(&code.lit_lengths);
    let dist_codes = reversed_codes(&code.dist_lengths);
    let cl_codes = reversed_codes(&code.cl_lengths);
    let (ll, dl) = (&code.lit_lengths, &code.dist_lengths);
    w.push(last as u32, 1); // BFINAL
    w.push(2, 2); // BTYPE = 10, dynamic Huffman
    w.push((code.hlit - 257) as u32, 5);
    w.push((code.hdist - 1) as u32, 5);
    w.push((code.hclen - 4) as u32, 4);
    for &idx in CL_ORDER.iter().take(code.hclen) {
        w.push(code.cl_lengths[idx] as u32, 3);
    }
    for &(sym, extra, bits) in &code.rle {
        w.push(
            cl_codes[sym as usize] as u32,
            code.cl_lengths[sym as usize] as u32,
        );
        if bits > 0 {
            w.push(extra as u32, bits as u32);
        }
    }
    for t in &b.tokens {
        match *t {
            Token::Lit(c) => w.push(lit_codes[c as usize] as u32, ll[c as usize] as u32),
            Token::Match { len, dist } => {
                let li = len_sym(len as usize);
                w.push(lit_codes[257 + li] as u32, ll[257 + li] as u32);
                if LEN_EXTRA[li] > 0 {
                    w.push((len - LEN_BASE[li]) as u32, LEN_EXTRA[li] as u32);
                }
                let di = dist_sym(dist as usize);
                w.push(dist_codes[di] as u32, dl[di] as u32);
                if DIST_EXTRA[di] > 0 {
                    w.push((dist - DIST_BASE[di]) as u32, DIST_EXTRA[di] as u32);
                }
            }
        }
    }
    w.push(lit_codes[256] as u32, ll[256] as u32);
}

/// Appends `block`, or merges it into the last block when one code for both
/// is smaller than two.
fn add_block(blocks: &mut Vec<Block>, block: Block) {
    let Some(prev) = blocks.last_mut() else {
        blocks.push(block);
        return;
    };
    let mut merged = Block {
        start: prev.start,
        end: block.end,
        tokens: Vec::new(),
        lit_freq: prev.lit_freq,
        dist_freq: prev.dist_freq,
    };
    for (m, b) in merged.lit_freq.iter_mut().zip(&block.lit_freq) {
        *m += b;
    }
    merged.lit_freq[256] = 1;
    for (m, b) in merged.dist_freq.iter_mut().zip(&block.dist_freq) {
        *m += b;
    }
    if merged.bits() <= prev.bits() + block.bits() {
        prev.end = block.end;
        prev.tokens.extend(block.tokens);
        prev.lit_freq = merged.lit_freq;
        prev.dist_freq = merged.dist_freq;
    } else {
        blocks.push(block);
    }
}

/// The cheapest-path parse, and what it keeps between chunks: the trees, and
/// buffers for the matches and the path.
struct Parser {
    effort: Effort,
    trees: Trees,
    found: Vec<(u16, u16)>,
    /// Where each position's matches start in `found`.
    at: Vec<u32>,
    cost: Vec<f32>,
    step: Vec<(u16, u16)>,
}

impl Parser {
    fn new(effort: Effort) -> Self {
        Parser {
            effort,
            trees: Trees::new(effort),
            found: Vec::new(),
            at: Vec::new(),
            cost: Vec::new(),
            step: Vec::new(),
        }
    }

    fn parse(&mut self, data: &[u8], start: usize, end: usize) -> Vec<Token> {
        let (found, at) = (&mut self.found, &mut self.at);
        found.clear();
        at.clear();
        let mut p = start;
        while p < end {
            at.push(found.len() as u32);
            let longest = self.trees.advance(data, p, end - p, found);
            if longest >= self.effort.nice {
                // the positions it covers are still inserted, or the trees
                // would lose a window of them; their matches are thrown away
                let keep = found.len();
                for q in p + 1..(p + longest).min(end) {
                    at.push(keep as u32);
                    self.trees.advance(data, q, 0, found);
                    found.truncate(keep);
                }
                p = (p + longest).min(end);
            } else {
                p += 1;
            }
        }
        at.push(found.len() as u32);

        let mut tokens = lazy_parse(data, start, end, at, found);
        for _ in 0..self.effort.passes {
            let (lf, df) = frequencies(&tokens);
            let prices = Prices::of(&lf, &df);
            tokens = cheapest_parse(
                data,
                start,
                end,
                at,
                found,
                &prices,
                &mut self.cost,
                &mut self.step,
            );
        }
        tokens
    }
}

/// LZ77 + dynamic Huffman, parsed for size.
///
/// This used to emit fixed Huffman codes as it went, which is simple and about
/// a third bigger than it needs to be: measured over the baked planet maps,
/// recompressing the very same filtered bytes with a real encoder took 62.7 MB
/// to 45.0 MB. Fixed codes assume a distribution the data does not have — a
/// height map is mostly small deltas and a roughness map is three values, and
/// neither looks anything like the average of all files ever measured in 1990.
///
/// Then it took the longest match at each position into one block, which
/// oxipng beat by 14% on the same filtered bytes (zlib -9 by 7%). Both efforts
/// now start each 64 KiB as its own block with its own code, and neighbours
/// merge while one code for both is smaller than two; noise goes stored.
///
/// [`Effort::FAST`] finds matches as zlib does and parses lazily, which with
/// the blocks is 3.5% smaller at the old speed. [`Effort::SMALL`] closes most
/// of the rest, and most of that is the parse: the longest match is often not
/// the cheapest path, once a short literal run can buy a long match after
/// it. So each chunk is parsed three times — a lazy pass to learn what symbols
/// cost, then the cheapest path through every match found at those prices,
/// then again at the prices that path paid.
fn deflate(data: &[u8], effort: Effort) -> Vec<u8> {
    let mut blocks: Vec<Block> = Vec::new();
    let chunks = (0..data.len())
        .step_by(CHUNK)
        .map(|s| (s, (s + CHUNK).min(data.len())));
    if effort.passes == 0 {
        let mut chains = Chains::new(effort);
        for (start, end) in chunks {
            let tokens = chains.lazy_parse(data, start, end);
            add_block(&mut blocks, Block::new(start, end, tokens));
        }
    } else {
        let mut parser = Parser::new(effort);
        for (start, end) in chunks {
            let tokens = parser.parse(data, start, end);
            add_block(&mut blocks, Block::new(start, end, tokens));
        }
    }
    if blocks.is_empty() {
        blocks.push(Block::new(0, 0, Vec::new()));
    }
    let mut w = BitWriter::new();
    let n = blocks.len();
    for (i, b) in blocks.iter().enumerate() {
        write_block(&mut w, data, b, i + 1 == n);
    }
    w.finish()
}

/// `data` deflated in a zlib stream (RFC 1950), as PNG and PDF carry it.
pub fn zlib(data: &[u8]) -> Vec<u8> {
    zlib_with(data, Effort::FAST)
}

fn zlib_with(data: &[u8], effort: Effort) -> Vec<u8> {
    let mut out = vec![0x78, 0x01];
    out.extend_from_slice(&deflate(data, effort));
    out.extend_from_slice(&adler32(data).to_be_bytes());
    out
}

// ------------------------------------------------------------ deflate decode

struct BitReader<'a> {
    d: &'a [u8],
    pos: usize,
    bit: u32,
}

impl<'a> BitReader<'a> {
    fn new(d: &'a [u8]) -> Self {
        Self { d, pos: 0, bit: 0 }
    }
    fn bits(&mut self, n: u32) -> Result<u32, String> {
        let mut v = 0u32;
        for i in 0..n {
            if self.pos >= self.d.len() {
                return Err("deflate: out of input".into());
            }
            let b = (self.d[self.pos] >> self.bit) & 1;
            v |= (b as u32) << i;
            self.bit += 1;
            if self.bit == 8 {
                self.bit = 0;
                self.pos += 1;
            }
        }
        Ok(v)
    }
    fn align(&mut self) {
        if self.bit > 0 {
            self.bit = 0;
            self.pos += 1;
        }
    }
}

/// Canonical Huffman decoding table built from code lengths.
struct Huffman {
    counts: [u16; 16],
    symbols: Vec<u16>,
}

impl Huffman {
    fn new(lengths: &[u8]) -> Huffman {
        let mut counts = [0u16; 16];
        for &l in lengths {
            counts[l as usize] += 1;
        }
        counts[0] = 0;
        let mut offs = [0u16; 16];
        for i in 1..16 {
            offs[i] = offs[i - 1] + counts[i - 1];
        }
        let mut symbols = vec![0u16; lengths.len()];
        for (sym, &l) in lengths.iter().enumerate() {
            if l != 0 {
                symbols[offs[l as usize] as usize] = sym as u16;
                offs[l as usize] += 1;
            }
        }
        Huffman { counts, symbols }
    }

    fn decode(&self, r: &mut BitReader) -> Result<u16, String> {
        let (mut code, mut first, mut index) = (0i32, 0i32, 0i32);
        for len in 1..16 {
            code |= r.bits(1)? as i32;
            let count = self.counts[len] as i32;
            if code - first < count {
                return Ok(self.symbols[(index + (code - first)) as usize]);
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        Err("deflate: bad Huffman code".into())
    }
}

fn inflate(data: &[u8]) -> Result<Vec<u8>, String> {
    let mut r = BitReader::new(data);
    let mut out: Vec<u8> = Vec::new();
    loop {
        let final_block = r.bits(1)?;
        let btype = r.bits(2)?;
        match btype {
            0 => {
                r.align();
                if r.pos + 4 > r.d.len() {
                    return Err("deflate: truncated stored block".into());
                }
                let len = u16::from_le_bytes([r.d[r.pos], r.d[r.pos + 1]]) as usize;
                r.pos += 4;
                if r.pos + len > r.d.len() {
                    return Err("deflate: truncated stored data".into());
                }
                out.extend_from_slice(&r.d[r.pos..r.pos + len]);
                r.pos += len;
            }
            1 | 2 => {
                let (lit, dist) = if btype == 1 {
                    let mut l = [0u8; 288];
                    for (i, slot) in l.iter_mut().enumerate() {
                        *slot = match i {
                            0..=143 => 8,
                            144..=255 => 9,
                            256..=279 => 7,
                            _ => 8,
                        };
                    }
                    (Huffman::new(&l), Huffman::new(&[5u8; 30]))
                } else {
                    let hlit = r.bits(5)? as usize + 257;
                    let hdist = r.bits(5)? as usize + 1;
                    let hclen = r.bits(4)? as usize + 4;
                    const ORDER: [usize; 19] = [
                        16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
                    ];
                    let mut cl = [0u8; 19];
                    for &o in ORDER.iter().take(hclen) {
                        cl[o] = r.bits(3)? as u8;
                    }
                    let clh = Huffman::new(&cl);
                    let mut lengths = vec![0u8; hlit + hdist];
                    let mut i = 0;
                    while i < lengths.len() {
                        let sym = clh.decode(&mut r)?;
                        match sym {
                            0..=15 => {
                                lengths[i] = sym as u8;
                                i += 1;
                            }
                            16 => {
                                if i == 0 {
                                    return Err("deflate: repeat with no previous length".into());
                                }
                                let prev = lengths[i - 1];
                                let n = 3 + r.bits(2)? as usize;
                                for _ in 0..n {
                                    if i < lengths.len() {
                                        lengths[i] = prev;
                                        i += 1;
                                    }
                                }
                            }
                            17 => {
                                let n = 3 + r.bits(3)? as usize;
                                i = (i + n).min(lengths.len());
                            }
                            18 => {
                                let n = 11 + r.bits(7)? as usize;
                                i = (i + n).min(lengths.len());
                            }
                            _ => return Err("deflate: bad code-length symbol".into()),
                        }
                    }
                    (
                        Huffman::new(&lengths[..hlit]),
                        Huffman::new(&lengths[hlit..]),
                    )
                };

                loop {
                    let sym = lit.decode(&mut r)?;
                    match sym {
                        0..=255 => out.push(sym as u8),
                        256 => break,
                        _ => {
                            let li = sym as usize - 257;
                            if li >= LEN_BASE.len() {
                                return Err("deflate: bad length symbol".into());
                            }
                            let len =
                                LEN_BASE[li] as usize + r.bits(LEN_EXTRA[li] as u32)? as usize;
                            let ds = dist.decode(&mut r)? as usize;
                            if ds >= DIST_BASE.len() {
                                return Err("deflate: bad distance symbol".into());
                            }
                            let d =
                                DIST_BASE[ds] as usize + r.bits(DIST_EXTRA[ds] as u32)? as usize;
                            if d > out.len() {
                                return Err("deflate: distance before start".into());
                            }
                            let start = out.len() - d;
                            for k in 0..len {
                                let b = out[start + k];
                                out.push(b);
                            }
                        }
                    }
                }
            }
            _ => return Err("deflate: reserved block type".into()),
        }
        if final_block == 1 {
            break;
        }
    }
    Ok(out)
}

// ------------------------------------------------------------------ PNG I/O

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let mut crc_in = kind.to_vec();
    crc_in.extend_from_slice(data);
    out.extend_from_slice(&crc32(&crc_in).to_be_bytes());
}

/// Encode 8-bit RGBA pixels as a PNG, in the smallest layout that holds
/// them exactly: grey (at 1, 2, 4 or 8 bits) when every pixel is grey and
/// opaque, grey and alpha when grey, a palette (with `tRNS` for its
/// transparent entries) when there are at most 256 colours and that comes
/// out smaller, else RGB when opaque or RGBA. [`decode_png`] gives back the same pixels.
///
/// Panics if `rgba.len() != width * height * 4`.
pub fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    encode(width, height, rgba, None, PngCompression::Fast)
}

/// How hard [`encode_png_with`] works at making the file small. Either way
/// the pixels come back exactly; only the size and the time differ.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PngCompression {
    /// What [`encode_png`] does, and the choice for animation frames. Over
    /// 40 renders, plots and screenshots it took 2.6 s and wrote 13.8 MB,
    /// against 2.6 s and 14.3 MB for the encoder before it.
    #[default]
    Fast,
    /// For files that are kept: about nine times slower than `Fast` and 13%
    /// smaller on the same 40 images (24 s, 12.0 MB), where oxipng's default
    /// level wrote 11.7 MB.
    Small,
}

/// [`encode_png`], working as hard as `compression` says.
///
/// Panics if `rgba.len() != width * height * 4`.
pub fn encode_png_with(
    width: u32,
    height: u32,
    rgba: &[u8],
    compression: PngCompression,
) -> Vec<u8> {
    encode(width, height, rgba, None, compression)
}

/// Encode 8-bit RGBA pixels as a PNG that says its resolution: `dpi` dots
/// an inch (a `pHYs` chunk, in pixels a metre), as print and figure
/// workflows read it.
///
/// Panics if `rgba.len() != width * height * 4`.
pub fn encode_png_with_dpi(width: u32, height: u32, rgba: &[u8], dpi: f64) -> Vec<u8> {
    encode_png_dpi(width, height, rgba, dpi, PngCompression::Fast)
}

/// [`encode_png_with_dpi`], working as hard as `compression` says.
pub(crate) fn encode_png_dpi(
    width: u32,
    height: u32,
    rgba: &[u8],
    dpi: f64,
    compression: PngCompression,
) -> Vec<u8> {
    encode(
        width,
        height,
        rgba,
        Some((dpi / 0.0254).round().max(1.0) as u32),
        compression,
    )
}

/// Encode 16-bit RGBA pixels as a PNG: 16 bits a channel (grey, grey and
/// alpha, RGB or RGBA, whichever holds them exactly), or [`encode_png`]'s
/// 8-bit layouts when every sample is an 8-bit value widened (`v * 257`).
///
/// Panics if `rgba.len() != width * height * 4`.
pub fn encode_png16(width: u32, height: u32, rgba: &[u16]) -> Vec<u8> {
    assert_eq!(
        rgba.len(),
        (width as usize) * (height as usize) * 4,
        "rgba size mismatch"
    );
    if rgba.iter().all(|&v| v % 257 == 0) {
        let narrow: Vec<u8> = rgba.iter().map(|&v| (v / 257) as u8).collect();
        return encode(width, height, &narrow, None, PngCompression::Fast);
    }
    let px = rgba.as_chunks::<4>().0;
    let grey = px.iter().all(|p| p[0] == p[1] && p[1] == p[2]);
    let opaque = px.iter().all(|p| p[3] == u16::MAX);
    let (colour, take): (u8, &[usize]) = match (grey, opaque) {
        (true, true) => (0, &[0]),
        (true, false) => (4, &[0, 3]),
        (false, true) => (2, &[0, 1, 2]),
        (false, false) => (6, &[0, 1, 2, 3]),
    };
    let w = width as usize;
    let rows: Vec<Vec<u8>> = (0..height as usize)
        .map(|y| {
            px[y * w..(y + 1) * w]
                .iter()
                .flat_map(|p| take.iter().flat_map(move |&c| p[c].to_be_bytes()))
                .collect()
        })
        .collect();
    write_png(
        width,
        height,
        16,
        colour,
        &[],
        &[],
        &zlib(&filtered(&rows, take.len() * 2, RowFilter::MinSum)),
        None,
    )
}

/// The 8-bit layout [`encode_png`] picks for an image, and its rows packed.
struct Layout {
    depth: u8,
    colour: u8,
    palette: Vec<u8>,
    trns: Vec<u8>,
    rows: Vec<Vec<u8>>,
    /// Bytes a pixel, which the filters step back by (1 for packed pixels).
    bpp: usize,
}

fn layout(width: u32, height: u32, rgba: &[u8], allow_palette: bool) -> Layout {
    let w = width as usize;
    let px = rgba.as_chunks::<4>().0;
    let grey = px.iter().all(|p| p[0] == p[1] && p[1] == p[2]);
    let opaque = px.iter().all(|p| p[3] == 255);
    let rows_of = |f: &dyn Fn(&[[u8; 4]]) -> Vec<u8>| {
        (0..height as usize)
            .map(|y| f(&px[y * w..(y + 1) * w]))
            .collect::<Vec<_>>()
    };
    if grey && opaque {
        // the smallest depth whose levels hit every grey exactly
        let depth = [1u8, 2, 4].into_iter().find(|&d| {
            let step = 255 / ((1u16 << d) - 1) as u8;
            px.iter().all(|p| p[0] % step == 0)
        });
        return match depth {
            Some(d) => {
                let step = 255 / ((1u16 << d) - 1) as u8;
                let rows = rows_of(&|r| pack(r.iter().map(|p| p[0] / step), d));
                Layout {
                    depth: d,
                    colour: 0,
                    palette: Vec::new(),
                    trns: Vec::new(),
                    rows,
                    bpp: 1,
                }
            }
            None => Layout {
                depth: 8,
                colour: 0,
                palette: Vec::new(),
                trns: Vec::new(),
                rows: rows_of(&|r| r.iter().map(|p| p[0]).collect()),
                bpp: 1,
            },
        };
    }
    if let Some(colours) = palette_of(px).filter(|_| allow_palette) {
        let index: std::collections::HashMap<[u8; 4], u8> = colours
            .iter()
            .enumerate()
            .map(|(k, c)| (*c, k as u8))
            .collect();
        let depth = match colours.len() {
            0..=2 => 1,
            3..=4 => 2,
            5..=16 => 4,
            _ => 8,
        };
        let palette = colours.iter().flat_map(|c| [c[0], c[1], c[2]]).collect();
        // transparent entries come first, so tRNS stops at the last of them
        let trns: Vec<u8> = colours
            .iter()
            .take_while(|c| c[3] < 255)
            .map(|c| c[3])
            .collect();
        let rows = rows_of(&|r| pack(r.iter().map(|p| index[p]), depth));
        return Layout {
            depth,
            colour: 3,
            palette,
            trns,
            rows,
            bpp: 1,
        };
    }
    let (colour, take): (u8, &[usize]) = match (grey, opaque) {
        (true, _) => (4, &[0, 3]),
        (false, true) => (2, &[0, 1, 2]),
        (false, false) => (6, &[0, 1, 2, 3]),
    };
    let rows = rows_of(&|r| {
        r.iter()
            .flat_map(|p| take.iter().map(move |&c| p[c]))
            .collect()
    });
    Layout {
        depth: 8,
        colour,
        palette: Vec::new(),
        trns: Vec::new(),
        rows,
        bpp: take.len(),
    }
}

/// The image's colours when there are at most 256: transparent ones first,
/// each group in order of first appearance.
fn palette_of(px: &[[u8; 4]]) -> Option<Vec<[u8; 4]>> {
    let mut seen = std::collections::HashSet::new();
    let mut order = Vec::new();
    for p in px {
        if seen.insert(*p) {
            if order.len() == 256 {
                return None;
            }
            order.push(*p);
        }
    }
    let (mut colours, opaque): (Vec<_>, Vec<_>) = order.into_iter().partition(|c| c[3] < 255);
    colours.extend(opaque);
    Some(colours)
}

/// Samples of `depth` bits (1, 2, 4 or 8) packed into bytes, most
/// significant first.
fn pack(samples: impl Iterator<Item = u8>, depth: u8) -> Vec<u8> {
    if depth == 8 {
        return samples.collect();
    }
    let per = 8 / depth as usize;
    let mut out = Vec::new();
    for (k, s) in samples.enumerate() {
        if k % per == 0 {
            out.push(0);
        }
        *out.last_mut().unwrap() |= s << (8 - depth as usize * (k % per + 1));
    }
    out
}

const SMALL_FILTERS: [RowFilter; 3] = [RowFilter::Fixed(0), RowFilter::Entropy, RowFilter::Bigrams];

fn encode(
    width: u32,
    height: u32,
    rgba: &[u8],
    pixels_per_metre: Option<u32>,
    compression: PngCompression,
) -> Vec<u8> {
    assert_eq!(
        rgba.len(),
        (width as usize) * (height as usize) * 4,
        "rgba size mismatch"
    );
    let mut layouts = vec![layout(width, height, rgba, true)];
    if layouts[0].colour == 3 {
        // A palette is not always smaller: the indices of a smooth gradient go
        // unfiltered, where its colours filter to almost nothing (580 bytes as
        // RGB against 1341 as a palette, for a 37x23 swirl). So both, and the
        // smaller; only images of 256 colours or fewer pay for the second try.
        layouts.push(layout(width, height, rgba, false));
    }
    let mut candidates = Vec::new();
    for (k, l) in layouts.iter().enumerate() {
        // libpng's advice: palette and packed images compress best unfiltered
        let adaptive = l.colour != 3 && l.depth >= 8;
        let first = if adaptive {
            RowFilter::MinSum
        } else {
            RowFilter::Fixed(0)
        };
        candidates.push((k, filtered(&l.rows, l.bpp, first)));
        // Nor is the filter heuristic always right: a flat screenshot came
        // out at half the size with no filter at all, its rows repeating
        // where filtered they no longer did.
        if adaptive && compression == PngCompression::Small {
            for how in SMALL_FILTERS {
                candidates.push((k, filtered(&l.rows, l.bpp, how)));
            }
        }
    }
    // Candidates are told apart by the fast coder, which ranks them as the
    // slow one does, and only the winner pays for the slow one.
    let ranked: Vec<_> = candidates
        .into_iter()
        .map(|(k, raw)| {
            let fast = zlib_with(&raw, Effort::FAST);
            let l = &layouts[k];
            // what the file grows by: PLTE and tRNS cost a chunk each
            let chunks = [&l.palette, &l.trns]
                .iter()
                .filter(|c| !c.is_empty())
                .map(|c| 12 + c.len())
                .sum::<usize>();
            (fast.len() + chunks, k, raw, fast)
        })
        .collect();
    let (_, k, raw, fast) = ranked.into_iter().min_by_key(|c| c.0).unwrap();
    let idat = match compression {
        PngCompression::Fast => fast,
        PngCompression::Small => zlib_with(&raw, Effort::SMALL),
    };
    let l = &layouts[k];
    write_png(
        width,
        height,
        l.depth,
        l.colour,
        &l.palette,
        &l.trns,
        &idat,
        pixels_per_metre,
    )
}

#[allow(clippy::too_many_arguments)]
fn write_png(
    width: u32,
    height: u32,
    depth: u8,
    colour: u8,
    palette: &[u8],
    trns: &[u8],
    idat: &[u8],
    pixels_per_metre: Option<u32>,
) -> Vec<u8> {
    let mut png = Vec::new();
    png.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[depth, colour, 0, 0, 0]); // deflate, adaptive filtering, no interlace
    chunk(&mut png, b"IHDR", &ihdr);
    if let Some(ppm) = pixels_per_metre {
        let mut phys = Vec::with_capacity(9);
        phys.extend_from_slice(&ppm.to_be_bytes());
        phys.extend_from_slice(&ppm.to_be_bytes());
        phys.push(1); // the unit: the metre
        chunk(&mut png, b"pHYs", &phys);
    }
    if !palette.is_empty() {
        chunk(&mut png, b"PLTE", palette);
    }
    if !trns.is_empty() {
        chunk(&mut png, b"tRNS", trns);
    }
    chunk(&mut png, b"IDAT", idat);
    chunk(&mut png, b"IEND", &[]);
    png
}

/// How [`filtered`] picks each row's filter.
#[derive(Clone, Copy, PartialEq)]
enum RowFilter {
    /// The same filter on every row.
    Fixed(u8),
    /// libpng's heuristic: the filter whose bytes, read as signed, sum
    /// smallest in magnitude.
    ///
    /// Measured against Sub on every row (the previous encoder's usual
    /// pick), it wins on renders and photographs; on synthetic noise it
    /// can lose, as libpng's does. An entropy estimate to choose between
    /// the two per image picked wrong as often as right, so it is not here.
    MinSum,
    /// The filter whose bytes have the least Shannon entropy.
    Entropy,
    /// The filter whose bytes have the fewest distinct pairs.
    Bigrams,
}

/// The rows filtered, each after its filter type.
fn filtered(rows: &[Vec<u8>], bpp: usize, how: RowFilter) -> Vec<u8> {
    let mut out = Vec::with_capacity(rows.iter().map(|r| r.len() + 1).sum());
    let empty = Vec::new();
    let mut trial: [Vec<u8>; 5] = Default::default();
    let mut pairs = vec![0u64; 1024];
    for (y, row) in rows.iter().enumerate() {
        let prev = if y > 0 { &rows[y - 1] } else { &empty };
        let best = match how {
            RowFilter::Fixed(f) => f,
            RowFilter::MinSum => {
                // scored without writing the rows out: this is every
                // `Fast` encode, so it stays one pass
                let mut score = [0u64; 5];
                for x in 0..row.len() {
                    let (a, b, c) = neighbours(row, prev, bpp, x);
                    let v = row[x];
                    for (f, p) in [0, a, b, ((a as u16 + b as u16) / 2) as u8, paeth(a, b, c)]
                        .into_iter()
                        .enumerate()
                    {
                        score[f] += (v.wrapping_sub(p) as i8).unsigned_abs() as u64;
                    }
                }
                (0..5).min_by_key(|&f| score[f]).unwrap() as u8
            }
            RowFilter::Entropy | RowFilter::Bigrams => {
                let mut best = 0;
                let mut lowest = f64::INFINITY;
                for f in 0..5u8 {
                    let t = &mut trial[f as usize];
                    t.clear();
                    filter_row(row, prev, bpp, f, t);
                    let score = if how == RowFilter::Entropy {
                        entropy(t)
                    } else {
                        distinct_pairs(t, &mut pairs) as f64
                    };
                    if score < lowest {
                        (best, lowest) = (f, score);
                    }
                }
                best
            }
        };
        out.push(best);
        filter_row(row, prev, bpp, best, &mut out);
    }
    out
}

/// `row` filtered with filter type `f`, appended to `out`.
fn filter_row(row: &[u8], prev: &[u8], bpp: usize, f: u8, out: &mut Vec<u8>) {
    let n = row.len();
    let up = |x: usize| if prev.is_empty() { 0 } else { prev[x] };
    match f {
        0 => out.extend_from_slice(row),
        1 => {
            out.extend((0..n).map(|x| row[x].wrapping_sub(if x >= bpp { row[x - bpp] } else { 0 })))
        }
        2 => out.extend((0..n).map(|x| row[x].wrapping_sub(up(x)))),
        _ => out.extend((0..n).map(|x| {
            let (a, b, c) = neighbours(row, prev, bpp, x);
            let p = if f == 3 {
                ((a as u16 + b as u16) / 2) as u8
            } else {
                paeth(a, b, c)
            };
            row[x].wrapping_sub(p)
        })),
    }
}

/// Shannon entropy of the bytes, in bits, all told.
fn entropy(t: &[u8]) -> f64 {
    let mut hist = [0u32; 256];
    for &v in t {
        hist[v as usize] += 1;
    }
    let n = t.len() as f64;
    hist.iter()
        .filter(|&&c| c > 0)
        .map(|&c| -(c as f64) * (c as f64 / n).log2())
        .sum()
}

/// How many different pairs of neighbouring bytes there are.
fn distinct_pairs(t: &[u8], seen: &mut [u64]) -> usize {
    seen.fill(0);
    let mut distinct = 0;
    for w in t.windows(2) {
        let k = (w[0] as usize) << 8 | w[1] as usize;
        let bit = 1u64 << (k % 64);
        if seen[k / 64] & bit == 0 {
            seen[k / 64] |= bit;
            distinct += 1;
        }
    }
    distinct
}

/// The bytes left, above and above-left of byte `x`, zero past the edges.
fn neighbours(row: &[u8], prev: &[u8], bpp: usize, x: usize) -> (u8, u8, u8) {
    let a = if x >= bpp { row[x - bpp] } else { 0 };
    let b = prev.get(x).copied().unwrap_or(0);
    let c = if x >= bpp {
        prev.get(x - bpp).copied().unwrap_or(0)
    } else {
        0
    };
    (a, b, c)
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let (pa, pb, pc) = (a as i16, b as i16, c as i16);
    let p = pa + pb - pc;
    let (da, db, dc) = ((p - pa).abs(), (p - pb).abs(), (p - pc).abs());
    if da <= db && da <= dc {
        a
    } else if db <= dc {
        b
    } else {
        c
    }
}

/// A decoded image at 16 bits a channel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PngImage16 {
    pub width: u32,
    pub height: u32,
    /// `width * height * 4` samples, row-major from the top-left; a narrower
    /// file's samples scaled to the full range (`v * 257` for 8 bits).
    pub rgba: Vec<u16>,
}

/// Decode a PNG into 8-bit RGBA; 16-bit samples keep their high byte.
pub fn decode_png(bytes: &[u8]) -> Result<PngImage, String> {
    let c = chunks(bytes)?;
    // The common case — 8-bit RGB or RGBA, not interlaced, no colour key —
    // straight to bytes, without a 16-bit image in between.
    let simple =
        c.depth == 8 && c.interlace == 0 && (c.colour == 6 || (c.colour == 2 && c.trns.is_empty()));
    if simple && c.idat.len() >= 2 && c.w > 0 && c.h > 0 {
        let (w, h) = (c.w as usize, c.h as usize);
        let channels = if c.colour == 6 { 4 } else { 3 };
        let raw = inflate(&c.idat[2..])?; // skip the 2-byte zlib header
        let lines = unfilter(&raw, w * channels, h, channels)?;
        let rgba = if channels == 4 {
            lines
        } else {
            let mut out = Vec::with_capacity(w * h * 4);
            for p in lines.as_chunks::<3>().0 {
                out.extend_from_slice(&[p[0], p[1], p[2], 255]);
            }
            out
        };
        return Ok(PngImage {
            width: c.w,
            height: c.h,
            rgba,
        });
    }
    let img = decode_chunks16(
        c.w,
        c.h,
        c.depth,
        c.colour,
        c.interlace,
        c.idat,
        c.palette,
        c.trns,
    )?;
    Ok(PngImage {
        width: img.width,
        height: img.height,
        rgba: img.rgba.iter().map(|&v| (v >> 8) as u8).collect(),
    })
}

/// Decode a PNG into 16-bit RGBA, keeping a 16-bit file's precision.
///
/// Every colour type and bit depth the specification allows, interlaced
/// (Adam7) or not, with `tRNS` transparency for palettes and for the one
/// grey or RGB value it names.
pub fn decode_png16(bytes: &[u8]) -> Result<PngImage16, String> {
    let Chunks {
        w,
        h,
        depth,
        colour,
        interlace,
        idat,
        palette,
        trns,
    } = chunks(bytes)?;
    decode_chunks16(w, h, depth, colour, interlace, idat, palette, trns)
}

/// Whether `bytes` are a PNG every decoder reads to the same opaque pixels:
/// 8-bit grey or RGB with no `tRNS` key, so no alpha to premultiply and no
/// depth to round. Only the chunks before the image data are read.
pub fn is_plain_opaque(bytes: &[u8]) -> bool {
    if bytes.len() < 33
        || bytes[..8] != [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]
        || &bytes[12..16] != b"IHDR"
    {
        return false;
    }
    if bytes[24] != 8 || !matches!(bytes[25], 0 | 2) {
        return false;
    }
    let mut p = 8usize;
    while p + 8 <= bytes.len() {
        let len = u32::from_be_bytes([bytes[p], bytes[p + 1], bytes[p + 2], bytes[p + 3]]) as usize;
        match &bytes[p + 4..p + 8] {
            b"tRNS" => return false,
            b"IDAT" => return true,
            _ => p += 12 + len,
        }
    }
    false
}

/// A PNG's header fields and the chunks a decode needs.
struct Chunks {
    w: u32,
    h: u32,
    depth: u8,
    colour: u8,
    interlace: u8,
    idat: Vec<u8>,
    palette: Vec<[u8; 3]>,
    trns: Vec<u8>,
}

fn chunks(bytes: &[u8]) -> Result<Chunks, String> {
    if bytes.len() < 8 || bytes[..8] != [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A] {
        return Err("not a PNG".into());
    }
    let (mut w, mut h, mut depth, mut colour, mut interlace) = (0u32, 0u32, 0u8, 0u8, 0u8);
    let mut idat: Vec<u8> = Vec::new();
    let mut palette: Vec<[u8; 3]> = Vec::new();
    let mut trns: Vec<u8> = Vec::new();
    let mut p = 8usize;
    while p + 8 <= bytes.len() {
        let len = u32::from_be_bytes([bytes[p], bytes[p + 1], bytes[p + 2], bytes[p + 3]]) as usize;
        let kind = &bytes[p + 4..p + 8];
        let data = bytes
            .get(p + 8..p + 8 + len)
            .ok_or("PNG: truncated chunk")?;
        match kind {
            b"IHDR" => {
                if data.len() < 13 {
                    return Err("PNG: short IHDR".into());
                }
                w = u32::from_be_bytes([data[0], data[1], data[2], data[3]]);
                h = u32::from_be_bytes([data[4], data[5], data[6], data[7]]);
                depth = data[8];
                colour = data[9];
                interlace = data[12];
            }
            b"PLTE" => {
                palette = data
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .map(|c| [c[0], c[1], c[2]])
                    .collect()
            }
            b"tRNS" => trns = data.to_vec(),
            b"IDAT" => idat.extend_from_slice(data),
            b"IEND" => break,
            _ => {}
        }
        p += 12 + len;
    }
    Ok(Chunks {
        w,
        h,
        depth,
        colour,
        interlace,
        idat,
        palette,
        trns,
    })
}

#[allow(clippy::too_many_arguments)]
fn decode_chunks16(
    w: u32,
    h: u32,
    depth: u8,
    colour: u8,
    interlace: u8,
    idat: Vec<u8>,
    palette: Vec<[u8; 3]>,
    trns: Vec<u8>,
) -> Result<PngImage16, String> {
    let channels = match colour {
        0 => 1, // grey
        2 => 3, // rgb
        3 => 1, // palette index
        4 => 2, // grey + alpha
        6 => 4, // rgba
        _ => return Err(format!("PNG: unsupported colour type {colour}")),
    };
    // the specification's table of allowed depths
    let allowed = match colour {
        0 => matches!(depth, 1 | 2 | 4 | 8 | 16),
        3 => matches!(depth, 1 | 2 | 4 | 8),
        _ => matches!(depth, 8 | 16),
    };
    if !allowed {
        return Err(format!(
            "PNG: unsupported bit depth {depth} for colour type {colour}"
        ));
    }
    if interlace > 1 {
        return Err(format!("PNG: unknown interlace method {interlace}"));
    }
    if idat.len() < 2 {
        return Err("PNG: no image data".into());
    }
    let raw = inflate(&idat[2..])?; // skip the 2-byte zlib header
    let bits_per_px = channels * depth as usize;
    // The filters look one whole pixel back, or one byte for packed pixels.
    let bpp = (bits_per_px / 8).max(1);
    let (wu, hu) = (w as usize, h as usize);

    // tRNS for grey and RGB: the one sample value that is transparent
    let key: Option<[u32; 3]> = match (colour, trns.len()) {
        (0, 2..) => Some([u16::from_be_bytes([trns[0], trns[1]]) as u32; 3]),
        (2, 6..) => Some([
            u16::from_be_bytes([trns[0], trns[1]]) as u32,
            u16::from_be_bytes([trns[2], trns[3]]) as u32,
            u16::from_be_bytes([trns[4], trns[5]]) as u32,
        ]),
        _ => None,
    };
    let max = (1u32 << depth) - 1;
    // a sample widened to 16 bits: 1, 2, 4 and 8-bit levels land exactly
    let widen = |v: u32| (v * 65535 / max) as u16;

    let mut rgba = vec![u16::MAX; wu * hu * 4];
    // (x0, y0, dx, dy) per pass: Adam7's seven, or the whole image once
    let passes: &[(usize, usize, usize, usize)] = if interlace == 1 {
        &[
            (0, 0, 8, 8),
            (4, 0, 8, 8),
            (0, 4, 4, 8),
            (2, 0, 4, 4),
            (0, 2, 2, 4),
            (1, 0, 2, 2),
            (0, 1, 1, 2),
        ]
    } else {
        &[(0, 0, 1, 1)]
    };
    let mut at = 0usize;
    for &(x0, y0, dx, dy) in passes {
        let pw = if wu > x0 { (wu - x0).div_ceil(dx) } else { 0 };
        let ph = if hu > y0 { (hu - y0).div_ceil(dy) } else { 0 };
        if pw == 0 || ph == 0 {
            continue;
        }
        let stride = (pw * bits_per_px).div_ceil(8);
        let need = (stride + 1) * ph;
        let src = raw.get(at..at + need).ok_or("PNG: short image data")?;
        at += need;
        let lines = unfilter(src, stride, ph, bpp)?;
        // a sample: packed most significant first, or one or two bytes
        let sample = |line: &[u8], k: usize| -> u32 {
            match depth {
                16 => u16::from_be_bytes([line[2 * k], line[2 * k + 1]]) as u32,
                8 => line[k] as u32,
                d => {
                    let bit = k * d as usize;
                    ((line[bit / 8] >> (8 - d as usize - bit % 8)) as u32) & max
                }
            }
        };
        for py in 0..ph {
            let line = &lines[py * stride..(py + 1) * stride];
            let y = y0 + py * dy;
            for px in 0..pw {
                let o = (y * wu + x0 + px * dx) * 4;
                let s = px * channels;
                let out = &mut rgba[o..o + 4];
                match colour {
                    0 => {
                        let g = sample(line, s);
                        out[..3].fill(widen(g));
                        if key.is_some_and(|k| k[0] == g) {
                            out[3] = 0;
                        }
                    }
                    2 => {
                        let c = [sample(line, s), sample(line, s + 1), sample(line, s + 2)];
                        for (o, v) in out.iter_mut().zip(c) {
                            *o = widen(v);
                        }
                        if key == Some(c) {
                            out[3] = 0;
                        }
                    }
                    3 => {
                        let idx = sample(line, s) as usize;
                        let c = palette.get(idx).copied().unwrap_or([0, 0, 0]);
                        for k in 0..3 {
                            out[k] = c[k] as u16 * 257;
                        }
                        out[3] = trns.get(idx).copied().unwrap_or(255) as u16 * 257;
                    }
                    4 => {
                        out[..3].fill(widen(sample(line, s)));
                        out[3] = widen(sample(line, s + 1));
                    }
                    _ => {
                        for (k, o) in out.iter_mut().enumerate() {
                            *o = widen(sample(line, s + k));
                        }
                    }
                }
            }
        }
    }
    Ok(PngImage16 {
        width: w,
        height: h,
        rgba,
    })
}

/// `rows` scanlines of `stride` bytes, each after its filter type byte,
/// with the filters undone.
fn unfilter(src: &[u8], stride: usize, rows: usize, bpp: usize) -> Result<Vec<u8>, String> {
    if src.len() < rows * (stride + 1) {
        return Err("PNG: image data ends early".into());
    }
    let mut lines: Vec<u8> = vec![0; stride * rows];
    // The row above the first is zeros, as the specification has it.
    let zeros = vec![0u8; stride];
    // One filter a row, so the choice is made per row and each loop below is
    // a straight pass over slices (the per-byte form was most of a decode).
    for y in 0..rows {
        let ft = src[y * (stride + 1)];
        let row = &src[y * (stride + 1) + 1..y * (stride + 1) + 1 + stride];
        let (done, rest) = lines.split_at_mut(y * stride);
        let up: &[u8] = if y > 0 {
            &done[(y - 1) * stride..]
        } else {
            &zeros
        };
        let cur = &mut rest[..stride];
        let lead = bpp.min(stride);
        match ft {
            0 => cur.copy_from_slice(row),
            1 => {
                cur[..lead].copy_from_slice(&row[..lead]);
                for x in lead..stride {
                    cur[x] = row[x].wrapping_add(cur[x - bpp]);
                }
            }
            2 => {
                for ((o, &r), &b) in cur.iter_mut().zip(row).zip(up) {
                    *o = r.wrapping_add(b);
                }
            }
            3 => {
                for x in 0..lead {
                    cur[x] = row[x].wrapping_add(up[x] / 2);
                }
                for x in lead..stride {
                    cur[x] = row[x].wrapping_add(((cur[x - bpp] as u16 + up[x] as u16) / 2) as u8);
                }
            }
            4 => {
                for x in 0..lead {
                    cur[x] = row[x].wrapping_add(up[x]); // paeth(0, b, 0) is b
                }
                for x in lead..stride {
                    cur[x] = row[x].wrapping_add(paeth(cur[x - bpp], up[x], up[x - bpp]));
                }
            }
            _ => return Err(format!("PNG: bad filter type {ft}")),
        }
    }
    Ok(lines)
}

#[cfg(test)]
mod tests {
    /// An APNG of `frames` on a `w`×`h` canvas: each a rectangle
    /// (x, y, w, h), its RGBA, dispose and blend; the first is the default
    /// image when `default_is_first`.
    fn apng(
        w: u32,
        h: u32,
        frames: &[((u32, u32, u32, u32), Vec<u8>, u8, u8)],
        default_is_first: bool,
    ) -> Vec<u8> {
        let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        let mut ihdr = vec![];
        ihdr.extend_from_slice(&w.to_be_bytes());
        ihdr.extend_from_slice(&h.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        chunk(&mut out, b"IHDR", &ihdr);
        let mut actl = (frames.len() as u32).to_be_bytes().to_vec();
        actl.extend_from_slice(&2u32.to_be_bytes());
        chunk(&mut out, b"acTL", &actl);
        let mut seq = 0u32;
        let raw = |fw: u32, rgba: &[u8]| -> Vec<u8> {
            let mut r = vec![];
            for row in rgba.chunks(fw as usize * 4) {
                r.push(0);
                r.extend_from_slice(row);
            }
            zlib(&r)
        };
        if !default_is_first {
            chunk(&mut out, b"IDAT", &raw(w, &vec![9u8; (w * h * 4) as usize]));
        }
        for (k, ((x, y, fw, fh), rgba, dispose, blend)) in frames.iter().enumerate() {
            let mut fc = seq.to_be_bytes().to_vec();
            seq += 1;
            for v in [*fw, *fh, *x, *y] {
                fc.extend_from_slice(&v.to_be_bytes());
            }
            fc.extend_from_slice(&[0, 10, 0, 100, *dispose, *blend]);
            chunk(&mut out, b"fcTL", &fc);
            if k == 0 && default_is_first {
                chunk(&mut out, b"IDAT", &raw(*fw, rgba));
            } else {
                let mut fd = seq.to_be_bytes().to_vec();
                seq += 1;
                fd.extend_from_slice(&raw(*fw, rgba));
                chunk(&mut out, b"fdAT", &fd);
            }
        }
        chunk(&mut out, b"IEND", &[]);
        out
    }

    fn solid(w: u32, h: u32, px: [u8; 4]) -> Vec<u8> {
        px.repeat((w * h) as usize)
    }

    #[test]
    fn apng_frames_blend_and_dispose_as_specified() {
        let red = [255, 0, 0, 255];
        let half_blue = [0, 0, 255, 128];
        let green = [0, 255, 0, 255];
        let a = apng(
            4,
            2,
            &[
                // the whole canvas red, then left alone
                ((0, 0, 4, 2), solid(4, 2, red), 0, 0),
                // half-see-through blue over its left half, then put back
                ((0, 0, 2, 2), solid(2, 2, half_blue), 2, 1),
                // green on the right half, then cleared
                ((2, 0, 2, 2), solid(2, 2, green), 1, 0),
                // nothing new: what the last left
                ((0, 0, 1, 1), solid(1, 1, [0, 0, 0, 0]), 0, 1),
            ],
            true,
        );
        let d = decode_apng(&a).unwrap();
        assert_eq!((d.width, d.height, d.plays, d.frames.len()), (4, 2, 2, 4));
        assert!((d.frames[0].delay - 0.1).abs() < 1e-9);
        let px = |f: usize, x: usize, y: usize| -> [u8; 4] {
            d.frames[f].rgba[(y * 4 + x) * 4..][..4].try_into().unwrap()
        };
        assert_eq!(px(0, 3, 1), red);
        // blue over red, half and half
        assert_eq!(px(1, 0, 0), [127, 0, 128, 255]);
        assert_eq!(px(1, 3, 0), red);
        // the blue put back to red; green on the right
        assert_eq!(px(2, 0, 0), red);
        assert_eq!(px(2, 3, 0), green);
        // the green cleared to transparent
        assert_eq!(px(3, 3, 0), [0, 0, 0, 0]);
        assert_eq!(px(3, 1, 1), red);
    }

    #[test]
    fn an_apng_default_image_outside_the_animation_is_left_out() {
        let a = apng(
            2,
            2,
            &[((0, 0, 2, 2), solid(2, 2, [1, 2, 3, 255]), 0, 0)],
            false,
        );
        let d = decode_apng(&a).unwrap();
        assert_eq!(d.frames.len(), 1);
        assert_eq!(&d.frames[0].rgba[..4], &[1, 2, 3, 255]);
        // A still PNG is one frame.
        let still = encode_png(3, 1, &solid(3, 1, [5, 6, 7, 255]));
        let d = decode_apng(&still).unwrap();
        assert_eq!((d.frames.len(), d.plays), (1, 1));
        assert_eq!(&d.frames[0].rgba[..4], &[5, 6, 7, 255]);
        assert!(decode_apng(b"GIF89a").is_err());
    }

    use super::*;

    /// The filters undone byte by byte, as the specification states them.
    fn unfilter_reference(src: &[u8], stride: usize, rows: usize, bpp: usize) -> Vec<u8> {
        let mut lines = vec![0u8; stride * rows];
        for y in 0..rows {
            let ft = src[y * (stride + 1)];
            for x in 0..stride {
                let r = src[y * (stride + 1) + 1 + x];
                let a = if x >= bpp {
                    lines[y * stride + x - bpp]
                } else {
                    0
                };
                let b = if y > 0 {
                    lines[(y - 1) * stride + x]
                } else {
                    0
                };
                let c = if x >= bpp && y > 0 {
                    lines[(y - 1) * stride + x - bpp]
                } else {
                    0
                };
                lines[y * stride + x] = match ft {
                    0 => r,
                    1 => r.wrapping_add(a),
                    2 => r.wrapping_add(b),
                    3 => r.wrapping_add(((a as u16 + b as u16) / 2) as u8),
                    _ => r.wrapping_add(paeth(a, b, c)),
                };
            }
        }
        lines
    }

    #[test]
    fn unfiltering_by_rows_matches_the_specification() {
        let mut seed = 12345u32;
        let mut next = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 24) as u8
        };
        for (stride, rows, bpp) in [
            (1, 1, 1),
            (3, 5, 3),
            (40, 9, 4),
            (37, 6, 1),
            (64, 7, 8),
            (2, 3, 4),
        ] {
            let mut src = Vec::new();
            for y in 0..rows {
                src.push((y % 5) as u8); // every filter type in turn
                src.extend((0..stride).map(|_| next()));
            }
            assert_eq!(
                unfilter(&src, stride, rows, bpp).unwrap(),
                unfilter_reference(&src, stride, rows, bpp),
                "{stride}×{rows} bpp {bpp}"
            );
        }
        assert!(
            unfilter(&[0, 1, 2], 4, 1, 1).is_err(),
            "short data is an error, not a panic"
        );
    }

    #[test]
    fn plain_opaque_pngs_are_told_apart() {
        let rgb = encode_png(4, 4, &[10, 20, 30, 255].repeat(16));
        let rgba = encode_png(4, 4, &[10, 20, 30, 128].repeat(16));
        let many: Vec<u8> = (0..64u32)
            .flat_map(|i| [(i * 4) as u8, (i * 3) as u8, (i * 7) as u8, 255])
            .collect();
        assert!(is_plain_opaque(&rgb));
        assert!(is_plain_opaque(&encode_png(8, 8, &many)));
        assert!(!is_plain_opaque(&rgba));
        assert!(!is_plain_opaque(b"not a png at all, not at all"));
        assert!(!is_plain_opaque(&rgb[..20]));
    }

    #[test]
    fn eight_bit_files_decode_the_same_by_either_path() {
        for (w, h, opaque) in [(37u32, 23u32, true), (16, 16, false), (1, 1, true)] {
            let px: Vec<u8> = (0..w * h * 4)
                .map(|i| {
                    if opaque && i % 4 == 3 {
                        255
                    } else {
                        ((i * 37) ^ (i / 7)) as u8
                    }
                })
                .collect();
            let png = encode_png(w, h, &px);
            let fast = decode_png(&png).unwrap();
            let wide = decode_png16(&png).unwrap();
            assert_eq!(fast.rgba, px);
            assert_eq!(
                fast.rgba,
                wide.rgba
                    .iter()
                    .map(|&v| (v >> 8) as u8)
                    .collect::<Vec<_>>()
            );
        }
    }

    // 9x7 Adam7-interlaced PNGs and ImageMagick 7's own decode of each, as
    // RGBA: `magick -size 9x7 gradient:red-blue -swirl 120 -strip
    // -define png:color-type=2 -depth 8 -interlace PNG`, then that converted to
    // 2-bit grey (`-colorspace gray -depth 2 -define png:bit-depth=2
    // -define png:color-type=0`), and `magick f.png -depth 8 rgba:f.rgba`.
    const FX_RGB_IL: [u8; 221] = [
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 9, 0, 0, 0, 7, 8, 2,
        0, 0, 1, 34, 254, 192, 161, 0, 0, 0, 164, 73, 68, 65, 84, 8, 215, 53, 203, 177, 74, 66, 97,
        24, 128, 225, 231, 247, 252, 21, 168, 5, 97, 132, 83, 152, 67, 139, 53, 119, 21, 45, 193,
        185, 148, 110, 162, 75, 81, 112, 233, 38, 218, 203, 165, 65, 163, 73, 34, 9, 202, 19, 100,
        231, 244, 181, 216, 250, 242, 188, 41, 128, 32, 149, 198, 67, 243, 7, 23, 105, 27, 111,
        220, 94, 186, 79, 99, 229, 129, 143, 119, 135, 75, 253, 190, 37, 162, 165, 201, 126, 8,
        226, 95, 131, 60, 117, 221, 181, 126, 114, 182, 231, 59, 223, 185, 26, 154, 63, 58, 127,
        113, 130, 216, 177, 217, 62, 51, 35, 36, 191, 133, 166, 81, 108, 236, 134, 148, 213, 45,
        145, 39, 202, 182, 170, 103, 149, 196, 179, 193, 194, 233, 151, 118, 215, 250, 216, 107,
        26, 153, 21, 234, 125, 159, 29, 85, 45, 191, 57, 90, 233, 37, 209, 81, 253, 1, 44, 52, 57,
        1, 88, 112, 120, 155, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
    ];
    const FX_RGB_IL_RGBA: [u8; 252] = [
        255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0,
        255, 255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255, 213, 0, 43, 255, 213, 0, 43, 255, 214,
        0, 41, 255, 217, 0, 38, 255, 214, 0, 41, 255, 208, 0, 47, 255, 207, 0, 48, 255, 211, 0, 44,
        255, 213, 0, 43, 255, 170, 0, 85, 255, 173, 0, 82, 255, 184, 0, 71, 255, 185, 0, 70, 255,
        167, 0, 88, 255, 147, 0, 108, 255, 143, 0, 112, 255, 154, 0, 101, 255, 167, 0, 88, 255,
        128, 0, 128, 255, 138, 0, 117, 255, 157, 0, 98, 255, 158, 0, 97, 255, 126, 0, 129, 255, 93,
        0, 162, 255, 83, 0, 172, 255, 95, 0, 160, 255, 117, 0, 138, 255, 85, 0, 170, 255, 96, 0,
        159, 255, 117, 0, 138, 255, 130, 0, 125, 255, 119, 0, 136, 255, 86, 0, 169, 255, 55, 0,
        200, 255, 56, 0, 199, 255, 74, 0, 181, 255, 43, 0, 213, 255, 46, 0, 209, 255, 59, 0, 196,
        255, 70, 0, 185, 255, 66, 0, 189, 255, 46, 0, 209, 255, 27, 0, 228, 255, 28, 0, 227, 255,
        39, 0, 216, 255, 0, 0, 255, 255, 0, 0, 255, 255, 2, 0, 253, 255, 5, 0, 250, 255, 4, 0, 251,
        255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255, 255,
    ];

    const FX_G2_IL: [u8; 87] = [
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 9, 0, 0, 0, 7, 2, 0,
        0, 0, 1, 194, 71, 16, 139, 0, 0, 0, 30, 73, 68, 65, 84, 8, 215, 99, 8, 96, 112, 96, 96, 96,
        8, 0, 98, 1, 6, 16, 8, 5, 179, 129, 116, 168, 3, 3, 20, 0, 0, 50, 204, 2, 128, 98, 150,
        141, 20, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
    ];
    const FX_G2_IL_RGBA: [u8; 252] = [
        85, 85, 85, 255, 85, 85, 85, 255, 85, 85, 85, 255, 85, 85, 85, 255, 85, 85, 85, 255, 85,
        85, 85, 255, 85, 85, 85, 255, 85, 85, 85, 255, 85, 85, 85, 255, 85, 85, 85, 255, 85, 85,
        85, 255, 85, 85, 85, 255, 85, 85, 85, 255, 85, 85, 85, 255, 85, 85, 85, 255, 85, 85, 85,
        255, 85, 85, 85, 255, 85, 85, 85, 255, 0, 0, 0, 255, 85, 85, 85, 255, 85, 85, 85, 255, 85,
        85, 85, 255, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0,
        255, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255, 0,
        0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0,
        255, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255, 0,
        0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0,
        255, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255, 0,
        0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255,
    ];

    #[test]
    fn interlaced_images_decode_as_imagemagick_decodes_them() {
        for (png, want) in [
            (&FX_RGB_IL[..], &FX_RGB_IL_RGBA[..]),
            (&FX_G2_IL[..], &FX_G2_IL_RGBA[..]),
        ] {
            assert_eq!(png[28], 1, "the fixture is interlaced");
            let img = decode_png(png).unwrap();
            assert_eq!((img.width, img.height), (9, 7));
            assert_eq!(img.rgba, want);
        }
    }

    /// The colour type and bit depth an encoded PNG chose.
    fn header(png: &[u8]) -> (u8, u8) {
        (png[25], png[24])
    }

    #[test]
    fn each_image_takes_the_smallest_exact_layout() {
        let (w, h) = (16u32, 4u32);
        let px = |f: &dyn Fn(u32) -> [u8; 4]| (0..w * h).flat_map(f).collect::<Vec<u8>>();
        let cases: Vec<(&str, Vec<u8>, (u8, u8))> = vec![
            (
                "black and white",
                px(&|i| if i % 3 == 0 { [255; 4] } else { [0, 0, 0, 255] }),
                (0, 1),
            ),
            (
                "four greys",
                px(&|i| {
                    let g = [0, 85, 170, 255][(i % 4) as usize];
                    [g, g, g, 255]
                }),
                (0, 2),
            ),
            (
                "sixteen greys",
                px(&|i| {
                    let g = (i % 16) as u8 * 17;
                    [g, g, g, 255]
                }),
                (0, 4),
            ),
            (
                "grey",
                px(&|i| {
                    let g = (i * 7) as u8 + 1;
                    [g, g, g, 255]
                }),
                (0, 8),
            ),
        ];
        for (name, rgba, want) in cases {
            let png = encode_png(w, h, &rgba);
            assert_eq!(header(&png), want, "{name}");
            assert_eq!(decode_png(&png).unwrap().rgba, rgba, "{name} round trip");
        }
        // two colours, one clear, scattered over enough pixels that the
        // palette's own chunks pay for themselves: 1-bit indices and tRNS
        let (pw, ph) = (64u32, 32u32);
        let two: Vec<u8> = (0..pw * ph)
            .flat_map(|i| {
                if (i * i / 3 + i / 5) % 7 < 3 {
                    [1, 2, 3, 0]
                } else {
                    [200, 0, 0, 255]
                }
            })
            .collect();
        let png = encode_png(pw, ph, &two);
        assert_eq!(header(&png), (3, 1));
        assert!(png.windows(4).any(|c| c == b"tRNS"));
        assert_eq!(decode_png(&png).unwrap().rgba, two);
        // 64 colours: a palette or grey and alpha, whichever deflates smaller
        let few = px(&|i| [9, 9, 9, (i * 3) as u8]);
        let png = encode_png(w, h, &few);
        assert!(
            matches!(header(&png), (3, 8) | (4, 8)),
            "{:?}",
            header(&png)
        );
        assert_eq!(decode_png(&png).unwrap().rgba, few);
        // more than 256 colours: RGB when opaque, RGBA when not, grey and alpha when grey
        let (w, h) = (32u32, 16u32);
        let many: Vec<u8> = (0..w * h)
            .flat_map(|i| [(i % 251) as u8, (i / 7) as u8, (i % 13) as u8, 255])
            .collect();
        let png = encode_png(w, h, &many);
        assert_eq!(header(&png), (2, 8));
        assert_eq!(decode_png(&png).unwrap().rgba, many);
        let clear: Vec<u8> = many
            .chunks(4)
            .enumerate()
            .flat_map(|(k, p)| [p[0], p[1], p[2], (k % 200) as u8])
            .collect();
        let png = encode_png(w, h, &clear);
        assert_eq!(header(&png), (6, 8));
        assert_eq!(decode_png(&png).unwrap().rgba, clear);
        let grey_alpha: Vec<u8> = (0..w * h)
            .flat_map(|i| {
                let g = (i % 256) as u8;
                [g, g, g, (i / 2 % 256) as u8]
            })
            .collect();
        let png = encode_png(w, h, &grey_alpha);
        assert_eq!(header(&png), (4, 8));
        assert_eq!(decode_png(&png).unwrap().rgba, grey_alpha);
    }

    #[test]
    fn sixteen_bits_survive_and_narrow_when_they_can() {
        let rgba16: Vec<u16> = (0..24u32)
            .flat_map(|i| {
                [
                    (i * 2741) as u16,
                    1000,
                    (i * 97) as u16,
                    if i % 2 == 0 { 65535 } else { 1234 },
                ]
            })
            .collect();
        let png = encode_png16(6, 4, &rgba16);
        assert_eq!(header(&png), (6, 16));
        assert_eq!(decode_png16(&png).unwrap().rgba, rgba16);
        assert_eq!(
            decode_png(&png).unwrap().rgba,
            rgba16.iter().map(|v| (v >> 8) as u8).collect::<Vec<_>>()
        );
        // 8-bit values widened go out as 8-bit
        let wide: Vec<u16> = [10u16, 20, 30, 255].iter().map(|v| v * 257).collect();
        assert_eq!(header(&encode_png16(1, 1, &wide)).1, 8);
    }

    #[test]
    fn a_grey_or_rgb_colour_key_is_transparent() {
        // 2x1 RGB, 8-bit, tRNS naming (1, 2, 3)
        let mut png = Vec::new();
        png.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
        chunk(&mut png, b"IHDR", &[0, 0, 0, 2, 0, 0, 0, 1, 8, 2, 0, 0, 0]);
        chunk(&mut png, b"tRNS", &[0, 1, 0, 2, 0, 3]);
        chunk(&mut png, b"IDAT", &zlib(&[0, 1, 2, 3, 4, 5, 6]));
        chunk(&mut png, b"IEND", &[]);
        assert_eq!(
            decode_png(&png).unwrap().rgba,
            vec![1, 2, 3, 0, 4, 5, 6, 255]
        );
    }

    #[test]
    fn a_png_says_its_dpi() {
        let png = encode_png_with_dpi(2, 1, &[255, 0, 0, 255, 0, 0, 255, 255], 300.0);
        let at = png
            .windows(4)
            .position(|w| w == b"pHYs")
            .expect("a pHYs chunk");
        let ppm = u32::from_be_bytes(png[at + 4..at + 8].try_into().unwrap());
        assert_eq!(ppm, (300.0f64 / 0.0254).round() as u32);
        assert_eq!(png[at + 12], 1, "per metre");
        let back = decode_png(&png).unwrap();
        assert_eq!(
            (back.width, back.height, &back.rgba[..4]),
            (2, 1, &[255, 0, 0, 255][..])
        );
    }

    /// A palette image packed `depth` bits a pixel, as OpenStreetMap serves
    /// its sea tiles: each row a filter byte and the packed indices.
    fn packed_palette_png(depth: u8, w: u32, indices: &[u8], palette: &[[u8; 3]]) -> Vec<u8> {
        let h = indices.len() as u32 / w;
        let stride = (w as usize * depth as usize).div_ceil(8);
        let mut raw = Vec::new();
        for row in indices.chunks(w as usize) {
            raw.push(0); // no filter
            let mut bytes = vec![0u8; stride];
            for (x, &v) in row.iter().enumerate() {
                let bit = x * depth as usize;
                bytes[bit / 8] |= v << (8 - depth as usize - bit % 8);
            }
            raw.extend(bytes);
        }
        let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(&w.to_be_bytes());
        ihdr.extend_from_slice(&h.to_be_bytes());
        ihdr.extend_from_slice(&[depth, 3, 0, 0, 0]);
        chunk(&mut out, b"IHDR", &ihdr);
        chunk(&mut out, b"PLTE", &palette.concat());
        chunk(&mut out, b"IDAT", &zlib(&raw));
        chunk(&mut out, b"IEND", &[]);
        out
    }

    #[test]
    fn packed_palette_images_decode() {
        let pal = [[10, 20, 30], [200, 100, 50], [0, 255, 0], [9, 9, 9]];
        for (depth, colours) in [(1u8, 2u8), (2, 4), (4, 4)] {
            // Five pixels a row: the last byte of each row is part padding.
            let idx: Vec<u8> = (0..15).map(|i| (i % colours as u32) as u8).collect();
            let img = decode_png(&packed_palette_png(
                depth,
                5,
                &idx,
                &pal[..colours as usize],
            ))
            .unwrap_or_else(|e| panic!("{depth}-bit: {e}"));
            assert_eq!((img.width, img.height), (5, 3));
            for (i, &k) in idx.iter().enumerate() {
                let c = pal[k as usize];
                assert_eq!(
                    &img.rgba[i * 4..i * 4 + 4],
                    &[c[0], c[1], c[2], 255],
                    "{depth}-bit pixel {i}"
                );
            }
        }
    }

    fn sample(w: u32, h: u32) -> Vec<u8> {
        let mut v = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                // flat runs plus a gradient, so both literals and matches appear
                let band = if (x / 7 + y / 5) % 3 == 0 { 200 } else { 32 };
                v.extend_from_slice(&[band, (x % 256) as u8, (y % 256) as u8, 255]);
            }
        }
        v
    }

    #[test]
    fn deflate_inflate_roundtrip() {
        for data in [
            vec![],
            vec![7u8; 1],
            vec![0u8; 5000],
            (0..40_000u32).map(|i| (i % 251) as u8).collect::<Vec<u8>>(),
            sample(64, 64),
        ] {
            for effort in [Effort::FAST, Effort::SMALL] {
                let packed = deflate(&data, effort);
                let back = inflate(&packed).expect("inflate");
                assert_eq!(back, data, "roundtrip failed for {} bytes", data.len());
            }
        }
    }

    /// Bytes from a seeded generator, smooth to noisy as `step` grows.
    fn wander(n: usize, seed: u32, step: u32) -> Vec<u8> {
        let mut s = seed;
        let mut v = 128u8;
        (0..n)
            .map(|_| {
                s = s.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                v = v
                    .wrapping_add(((s >> 16) % (2 * step + 1)) as u8)
                    .wrapping_sub(step as u8);
                v
            })
            .collect()
    }

    #[test]
    fn deflate_blocks_roundtrip_across_chunks() {
        // noise needs stored blocks, runs need long matches, and a mix
        // across several chunks needs blocks that split and merge
        let mut mixed = wander(70_000, 1, 128);
        mixed.extend(vec![9u8; 100_000]);
        mixed.extend(wander(90_000, 2, 3));
        mixed.extend(wander(20_000, 3, 128));
        for data in [wander(200_000, 4, 128), wander(150_000, 5, 1), mixed] {
            for effort in [Effort::FAST, Effort::SMALL] {
                let packed = deflate(&data, effort);
                assert_eq!(inflate(&packed).expect("inflate"), data);
                // noise may grow by no more than stored blocks' 5 bytes a
                // block, where a Huffman header alone is 50 or more
                assert!(packed.len() <= data.len() + data.len() / 10_000 + 16);
            }
        }
    }

    #[test]
    fn both_compressions_give_back_the_pixels() {
        let (w, h) = (300u32, 200u32);
        let n = (w * h * 4) as usize;
        for (k, rgba) in [
            sample(w, h),
            wander(n, 6, 2),
            wander(n, 7, 40),
            wander(n, 8, 128),
        ]
        .into_iter()
        .enumerate()
        {
            let fast = encode_png_with(w, h, &rgba, PngCompression::Fast);
            let small = encode_png_with(w, h, &rgba, PngCompression::Small);
            assert_eq!(fast, encode_png(w, h, &rgba));
            assert_eq!(decode_png(&fast).unwrap().rgba, rgba, "image {k}, fast");
            assert_eq!(decode_png(&small).unwrap().rgba, rgba, "image {k}, small");
            assert!(
                small.len() <= fast.len(),
                "image {k}: {} > {}",
                small.len(),
                fast.len()
            );
        }
    }

    #[test]
    fn png_roundtrip() {
        let (w, h) = (57u32, 31u32);
        let rgba = sample(w, h);
        let png = encode_png(w, h, &rgba);
        let img = decode_png(&png).expect("decode");
        assert_eq!((img.width, img.height), (w, h));
        assert_eq!(img.rgba, rgba);
    }

    #[test]
    fn png_compresses_flat_art() {
        let (w, h) = (256u32, 256u32);
        let rgba = vec![255u8; (w * h * 4) as usize];
        let png = encode_png(w, h, &rgba);
        assert!(
            png.len() < (w * h * 4) as usize / 20,
            "flat white took {} bytes",
            png.len()
        );
        assert_eq!(decode_png(&png).unwrap().rgba, rgba);
    }

    #[test]
    fn rejects_non_png() {
        assert!(decode_png(b"not a png at all").is_err());
    }
}

/// One frame of an animated PNG: the whole canvas as it shows then, and how
/// long it shows.
#[derive(Debug, Clone, PartialEq)]
pub struct ApngFrame {
    /// `width * height * 4` bytes, straight alpha.
    pub rgba: Vec<u8>,
    /// Seconds it shows (a delay of 0 is 0: players show such a frame
    /// briefly, as for a GIF).
    pub delay: f64,
}

/// An animated PNG, decoded: its frames composited onto the canvas, as the
/// specification has it.
#[derive(Debug, Clone, PartialEq)]
pub struct Apng {
    pub width: u32,
    pub height: u32,
    /// Times it plays through (0: for ever).
    pub plays: u32,
    pub frames: Vec<ApngFrame>,
}

/// Decodes an animated PNG (APNG): each frame's image (every colour type
/// and depth a PNG has) put at its place with its blend (source, or over)
/// and the dispose of the frame before (none, background, previous). A
/// still PNG is one frame. A default image that is not part of the
/// animation (no `fcTL` before its `IDAT`) is left out, as players leave it.
pub fn decode_apng(bytes: &[u8]) -> Result<Apng, String> {
    if bytes.len() < 8 || bytes[..8] != [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A] {
        return Err("not a PNG".into());
    }
    struct Fc {
        w: u32,
        h: u32,
        x: u32,
        y: u32,
        delay: f64,
        dispose: u8,
        blend: u8,
        data: Vec<u8>,
    }
    let (mut w, mut h, mut depth, mut colour, mut interlace) = (0u32, 0u32, 0u8, 0u8, 0u8);
    let mut palette: Vec<[u8; 3]> = Vec::new();
    let mut trns: Vec<u8> = Vec::new();
    let mut plays = 0u32;
    let mut animated = false;
    let mut frames: Vec<Fc> = Vec::new();
    let mut idat: Vec<u8> = Vec::new();
    let mut seen_idat = false;
    let be = |d: &[u8], at: usize| u32::from_be_bytes([d[at], d[at + 1], d[at + 2], d[at + 3]]);
    let mut p = 8usize;
    while p + 8 <= bytes.len() {
        let len = be(bytes, p) as usize;
        let kind = &bytes[p + 4..p + 8];
        let data = bytes
            .get(p + 8..p + 8 + len)
            .ok_or("PNG: truncated chunk")?;
        match kind {
            b"IHDR" if data.len() >= 13 => {
                w = be(data, 0);
                h = be(data, 4);
                depth = data[8];
                colour = data[9];
                interlace = data[12];
            }
            b"PLTE" => {
                palette = data
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .map(|c| [c[0], c[1], c[2]])
                    .collect()
            }
            b"tRNS" => trns = data.to_vec(),
            b"acTL" if data.len() >= 8 => {
                animated = true;
                plays = be(data, 4);
            }
            b"fcTL" if data.len() >= 26 => {
                let num = u16::from_be_bytes([data[20], data[21]]) as f64;
                let den = match u16::from_be_bytes([data[22], data[23]]) {
                    0 => 100.0,
                    d => d as f64,
                };
                frames.push(Fc {
                    w: be(data, 4),
                    h: be(data, 8),
                    x: be(data, 12),
                    y: be(data, 16),
                    delay: num / den,
                    dispose: data[24],
                    blend: data[25],
                    data: Vec::new(),
                });
            }
            b"IDAT" => {
                seen_idat = true;
                idat.extend_from_slice(data);
                // The default image is the first frame when an fcTL came
                // before it.
                if frames.len() == 1 {
                    frames[0].data.extend_from_slice(data);
                }
            }
            b"fdAT" if data.len() >= 4 => {
                if let Some(f) = frames.last_mut() {
                    f.data.extend_from_slice(&data[4..]);
                }
            }
            b"IEND" => break,
            _ => {}
        }
        p += 12 + len;
    }
    if w == 0 || h == 0 {
        return Err("PNG: no header".into());
    }
    if !animated || frames.is_empty() {
        if !seen_idat {
            return Err("PNG: no image data".into());
        }
        let img = decode_chunks16(w, h, depth, colour, interlace, idat, palette, trns)?;
        return Ok(Apng {
            width: w,
            height: h,
            plays: 1,
            frames: vec![ApngFrame {
                rgba: img.rgba.iter().map(|&v| (v >> 8) as u8).collect(),
                delay: 0.0,
            }],
        });
    }
    let (wu, hu) = (w as usize, h as usize);
    let mut canvas = vec![0u8; wu * hu * 4];
    let mut out = Vec::with_capacity(frames.len());
    for (k, f) in frames.into_iter().enumerate() {
        if f.w == 0 || f.h == 0 || f.x + f.w > w || f.y + f.h > h {
            return Err(format!("APNG: frame {k} is outside the canvas"));
        }
        let img = decode_chunks16(
            f.w,
            f.h,
            depth,
            colour,
            interlace,
            f.data,
            palette.clone(),
            trns.clone(),
        )?;
        // What `dispose previous` puts back.
        let before = (f.dispose == 2).then(|| canvas.clone());
        for y in 0..f.h as usize {
            for x in 0..f.w as usize {
                let s = &img.rgba[(y * f.w as usize + x) * 4..][..4];
                let src = [
                    (s[0] >> 8) as u8,
                    (s[1] >> 8) as u8,
                    (s[2] >> 8) as u8,
                    (s[3] >> 8) as u8,
                ];
                let o = ((f.y as usize + y) * wu + f.x as usize + x) * 4;
                let dst = &mut canvas[o..o + 4];
                if f.blend == 0 || src[3] == 255 {
                    dst.copy_from_slice(&src);
                } else if src[3] > 0 {
                    // Over, in straight alpha.
                    let sa = src[3] as f32 / 255.0;
                    let da = dst[3] as f32 / 255.0;
                    let a = sa + da * (1.0 - sa);
                    for c in 0..3 {
                        let v = (src[c] as f32 * sa + dst[c] as f32 * da * (1.0 - sa)) / a;
                        dst[c] = v.round().clamp(0.0, 255.0) as u8;
                    }
                    dst[3] = (a * 255.0).round() as u8;
                }
            }
        }
        out.push(ApngFrame {
            rgba: canvas.clone(),
            delay: f.delay,
        });
        match f.dispose {
            // to transparent black (the first frame's `previous` too)
            1 => clear(&mut canvas, wu, (f.x, f.y, f.w, f.h)),
            2 => match before {
                Some(b) if k > 0 => {
                    for y in f.y as usize..(f.y + f.h) as usize {
                        let r = (y * wu + f.x as usize) * 4..(y * wu + (f.x + f.w) as usize) * 4;
                        canvas[r.clone()].copy_from_slice(&b[r]);
                    }
                }
                _ => clear(&mut canvas, wu, (f.x, f.y, f.w, f.h)),
            },
            _ => {}
        }
    }
    Ok(Apng {
        width: w,
        height: h,
        plays,
        frames: out,
    })
}

/// A rectangle of an RGBA canvas `wu` wide made transparent black.
fn clear(canvas: &mut [u8], wu: usize, (x, y, w, h): (u32, u32, u32, u32)) {
    for row in y as usize..(y + h) as usize {
        canvas[(row * wu + x as usize) * 4..(row * wu + (x + w) as usize) * 4].fill(0);
    }
}
