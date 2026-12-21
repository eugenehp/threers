//! An n-gram model with interpolated Kneser–Ney smoothing: counts of the
//! word sequences in a text, and how many different words each was seen
//! after for the shorter ones.
//!
//! ```
//! use threers_swipe::next_word::WordModel;
//! use threers_swipe::ngram::{NgramConfig, NgramModel};
//!
//! let lm = NgramModel::train("I am going to the shop. I am going to bed. Too late.", &NgramConfig::default());
//! let next = lm.predict(&["going"], "", 1);
//! assert_eq!(next[0].0, "to");
//! let p = lm.log_probs(&["am", "going"], &["to", "too"]);
//! assert!(p[0] > p[1]);
//! ```
//!
//! `p(w | h) = max(c(h w) − D, 0) / c(h ·) + D · N₁₊(h ·) / c(h ·) · p(w | h′)`,
//! `h′` being `h` less its oldest word, down to a uniform `1 / V`. The
//! highest order counts what was seen; the lower ones count distinct words
//! seen before (raw counts for those starting a sentence, which nothing
//! precedes).
//!
//! Held as sorted flat arrays per context length, found by bisection.
//! Saved two ways: binary ([`NgramModel::to_bytes`], what
//! [`save`](NgramModel::save) writes: the arrays varint-coded, read back in
//! one pass), or as text: a `#threers-ngram order=N discount=D` line, then
//! one line per highest-order n-gram, `w₁ … wₙ<TAB>count`, sentences padded
//! with `<s>`, everything else rebuilt from those on load, so counts from
//! elsewhere load the same way. [`load`](NgramModel::load) reads either.
//!
//! A third form is for a process short of memory (a keyboard extension):
//! [`to_mapped_bytes`](NgramModel::to_mapped_bytes) writes the arrays as
//! they are held, uncoded, and [`open`](NgramModel::open) maps such a file
//! rather than reading it. The arrays are then the file's pages, read from
//! disk as they are looked at, and the system counts them against no one's
//! memory. The words are mapped too, with where each ends, and a trie of
//! them: a word's id, or the words a prefix begins, a walk of its letters
//! (`Trie`; a file without one bisects the words by spelling). Nothing of
//! the model is held but its header, where read it takes 10–14 MB for
//! 40 000 words. The file is about three and a half times the binary
//! form's size.

use std::collections::HashMap;
use std::path::Path;

use crate::next_word::{normalize, sentences, WordModel, BOS, EOS, UNK};

/// How the model is made from a text.
#[derive(Debug, Clone)]
pub struct NgramConfig {
    /// Words per n-gram: 3 reads the two words before.
    pub order: usize,
    /// Most words kept, the commonest; the rest count as `<unk>`, so the
    /// model learns how often a word it does not know comes (a swipe's
    /// rare words get that share; with every word kept it is only the
    /// smoothing's). 0 keeps all.
    pub vocab: usize,
    /// Highest-order n-grams seen fewer times than this are dropped.
    pub min_count: u32,
    /// Kneser–Ney's absolute discount.
    pub discount: f32,
}

impl Default for NgramConfig {
    fn default() -> Self {
        Self {
            order: 3,
            vocab: 40_000,
            min_count: 1,
            discount: 0.75,
        }
    }
}

/// A file mapped into memory, read-only, for as long as it is held.
struct Mapping {
    ptr: *const u8,
    len: usize,
}

// The pages are read-only and never moved while mapped.
unsafe impl Send for Mapping {}
unsafe impl Sync for Mapping {}

impl Mapping {
    #[cfg(unix)]
    fn open(path: &Path) -> Result<Self, String> {
        use std::os::unix::io::AsRawFd;
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let len = file.metadata().map_err(|e| e.to_string())?.len() as usize;
        if len == 0 {
            return Err("an empty file".into());
        }
        // SAFETY: a fresh read-only private mapping of a file we opened.
        let ptr = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ,
                libc::MAP_PRIVATE,
                file.as_raw_fd(),
                0,
            )
        };
        if ptr == libc::MAP_FAILED {
            return Err(std::io::Error::last_os_error().to_string());
        }
        // Lookups jump about (bisection): read what is touched, not ahead.
        // SAFETY: the range just mapped.
        unsafe { libc::madvise(ptr, len, libc::MADV_RANDOM) };
        Ok(Self {
            ptr: ptr as *const u8,
            len,
        })
    }

    fn bytes(&self) -> &[u8] {
        // SAFETY: mapped `len` bytes, alive as long as `self`.
        unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        #[cfg(unix)]
        // SAFETY: the mapping made in `open`, unmapped once.
        unsafe {
            libc::munmap(self.ptr as *mut libc::c_void, self.len);
        }
    }
}

/// A flat array of ids or counts: held, or a run of a mapped file's
/// little-endian words ([`NgramModel::open`]).
#[derive(Clone)]
enum Ints {
    Held(Vec<u32>),
    Mapped {
        map: std::sync::Arc<Mapping>,
        at: usize,
        len: usize,
    },
}

impl Default for Ints {
    fn default() -> Self {
        Ints::Held(Vec::new())
    }
}

impl std::fmt::Debug for Ints {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Ints::Held(v) => write!(f, "Held({})", v.len()),
            Ints::Mapped { len, .. } => write!(f, "Mapped({len})"),
        }
    }
}

impl From<Vec<u32>> for Ints {
    fn from(v: Vec<u32>) -> Self {
        Ints::Held(v)
    }
}

impl std::ops::Deref for Ints {
    type Target = [u32];
    fn deref(&self) -> &[u32] {
        match self {
            Ints::Held(v) => v,
            Ints::Mapped { map, at, len } => {
                let b = &map.bytes()[*at..*at + *len * 4];
                // SAFETY: `at` is 4-aligned in a page-aligned mapping (checked
                // when opened), and u32 has no invalid bit patterns.
                unsafe { std::slice::from_raw_parts(b.as_ptr() as *const u32, *len) }
            }
        }
    }
}

impl Ints {
    /// To build into: held (a mapped one copied first).
    fn held(&mut self) -> &mut Vec<u32> {
        if let Ints::Mapped { .. } = self {
            *self = Ints::Held(self.to_vec());
        }
        match self {
            Ints::Held(v) => v,
            Ints::Mapped { .. } => unreachable!(),
        }
    }
}

/// The words by id: held, or a mapped file's text and where each word ends
/// in it ([`NgramModel::open`]).
#[derive(Clone)]
enum Words {
    Held(Vec<String>),
    Mapped {
        map: std::sync::Arc<Mapping>,
        text: usize,
        ends: Ints,
    },
}

impl std::fmt::Debug for Words {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} words", self.len())
    }
}

impl Words {
    fn len(&self) -> usize {
        match self {
            Words::Held(w) => w.len(),
            Words::Mapped { ends, .. } => ends.len(),
        }
    }

    fn get(&self, i: usize) -> &str {
        match self {
            Words::Held(w) => &w[i],
            Words::Mapped { map, text, ends } => {
                // (the newline after the word before skipped)
                let from = if i == 0 { 0 } else { ends[i - 1] as usize + 1 };
                let b = &map.bytes()[text + from..text + ends[i] as usize];
                // SAFETY: the text was checked to be UTF-8 and every end a
                // character boundary when the file was opened.
                unsafe { std::str::from_utf8_unchecked(b) }
            }
        }
    }

    fn iter(&self) -> impl Iterator<Item = &str> + '_ {
        (0..self.len()).map(|i| self.get(i))
    }

    fn join(&self) -> String {
        self.iter().collect::<Vec<_>>().join("\n")
    }
}

/// The words' letters as a trie, in flat arrays (mapped with the rest).
/// Node `n`'s edges are `starts[n]..starts[n + 1]`, by byte, each to
/// `child`; `word[n]` is the id of the word ending there (`u32::MAX` for
/// none), and the words it begins are `by_spelling[lo[n]..hi[n]]` (the
/// trie's depth-first order is the order by spelling). Node 0 is the root.
#[derive(Debug, Clone, Default)]
struct Trie {
    starts: Ints,
    labels: Ints,
    child: Ints,
    word: Ints,
    lo: Ints,
    hi: Ints,
}

impl Trie {
    fn is_empty(&self) -> bool {
        self.word.is_empty()
    }

    /// The node `prefix` leads to.
    fn walk(&self, prefix: &str) -> Option<usize> {
        let mut n = 0usize;
        for b in prefix.bytes() {
            let (from, to) = (self.starts[n] as usize, self.starts[n + 1] as usize);
            let edges = &self.labels[from..to];
            let i = edges.binary_search(&(b as u32)).ok()?;
            n = self.child[from + i] as usize;
        }
        Some(n)
    }

    /// From the words by spelling (`sorted`, ids into `words`).
    fn build(words: &Words, sorted: &[u32]) -> Self {
        struct Node {
            edges: Vec<(u8, u32)>,
            word: u32,
            lo: u32,
            hi: u32,
        }
        fn grow(
            words: &Words,
            sorted: &[u32],
            lo: usize,
            hi: usize,
            depth: usize,
            nodes: &mut Vec<Node>,
        ) -> u32 {
            let me = nodes.len();
            nodes.push(Node {
                edges: vec![],
                word: u32::MAX,
                lo: lo as u32,
                hi: hi as u32,
            });
            let mut i = lo;
            // The word ending here (a repeat of it, in a damaged list, skipped).
            while i < hi && words.get(sorted[i] as usize).len() == depth {
                if nodes[me].word == u32::MAX {
                    nodes[me].word = sorted[i];
                }
                i += 1;
            }
            while i < hi {
                let b = words.get(sorted[i] as usize).as_bytes()[depth];
                let mut j = i + 1;
                while j < hi && words.get(sorted[j] as usize).as_bytes()[depth] == b {
                    j += 1;
                }
                let child = grow(words, sorted, i, j, depth + 1, nodes);
                nodes[me].edges.push((b, child));
                i = j;
            }
            me as u32
        }
        let mut nodes = Vec::new();
        grow(words, sorted, 0, sorted.len(), 0, &mut nodes);
        let mut t = (vec![0u32], vec![], vec![], vec![], vec![], vec![]);
        for n in &nodes {
            for &(b, c) in &n.edges {
                t.1.push(b as u32);
                t.2.push(c);
            }
            t.0.push(t.1.len() as u32);
            t.3.push(n.word);
            t.4.push(n.lo);
            t.5.push(n.hi);
        }
        Trie {
            starts: t.0.into(),
            labels: t.1.into(),
            child: t.2.into(),
            word: t.3.into(),
            lo: t.4.into(),
            hi: t.5.into(),
        }
    }

    /// Every edge and range in bounds, edges sorted: a damaged file cannot
    /// make a walk panic or loop.
    fn checks(&self, n_words: u32, n_sorted: usize) -> bool {
        let nodes = self.word.len();
        let edges = self.labels.len();
        self.starts.len() == nodes + 1
            && self.child.len() == edges
            && self.lo.len() == nodes
            && self.hi.len() == nodes
            && self.starts.first() == Some(&0)
            && self.starts.last().is_some_and(|&e| e as usize == edges)
            && self.starts.windows(2).all(|w| w[0] <= w[1])
            // children come after their parent, so no walk goes round
            && (0..nodes).all(|n| {
                let (a, b) = (self.starts[n] as usize, self.starts[n + 1] as usize);
                self.labels[a..b].windows(2).all(|w| w[0] < w[1])
                    && self.labels[a..b].iter().all(|&l| l < 256)
                    && self.child[a..b].iter().all(|&c| (c as usize) > n && (c as usize) < nodes)
            })
            && self.word.iter().all(|&w| w == u32::MAX || w < n_words)
            && self.lo.iter().zip(self.hi.iter()).all(|(&l, &h)| l <= h && h as usize <= n_sorted)
    }
}

/// The contexts of one length and the words seen after each: sorted flat
/// arrays, searched by bisection.
#[derive(Debug, Clone, Default)]
struct Level {
    /// `k` words a context, the contexts in order.
    contexts: Ints,
    /// Context `c`'s followers are `next[starts[c]..starts[c + 1]]`, by
    /// word id; one more entry than contexts.
    starts: Ints,
    /// Each context's followers' counts summed.
    totals: Ints,
}

impl Level {
    fn len(&self) -> usize {
        self.starts.len().saturating_sub(1)
    }

    /// The index of context `ctx` (as long as this level's), if seen.
    fn find(&self, ctx: &[u32]) -> Option<usize> {
        let k = ctx.len();
        if k == 0 {
            return (self.len() > 0).then_some(0);
        }
        let (mut lo, mut hi) = (0, self.len());
        while lo < hi {
            let mid = (lo + hi) / 2;
            match self.contexts[mid * k..mid * k + k].cmp(ctx) {
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
                std::cmp::Ordering::Equal => return Some(mid),
            }
        }
        None
    }
}

const UNK_ID: u32 = 0;
const BOS_ID: u32 = 1;
const EOS_ID: u32 = 2;
/// The binary form's first bytes.
const MAGIC: &[u8; 5] = b"TNGR\x01";
/// The mapped form's first bytes (padded to 8).
const MAPPED_MAGIC: &[u8; 8] = b"TNGM\x01\0\0\0";

/// An interpolated Kneser–Ney n-gram model.
#[derive(Debug, Clone)]
pub struct NgramModel {
    order: usize,
    discount: f32,
    /// By id: `<unk>`, `<s>`, `</s>`, then the words, commonest first.
    words: Words,
    /// Ids by word, for a held model; a mapped one bisects `by_spelling`.
    ids: HashMap<String, u32>,
    /// By context length, 0 to order − 1; the top one's counts are the
    /// raw counts, the others' Kneser–Ney's adjusted ones.
    levels: Vec<Level>,
    /// Every level's followers, word id and count.
    next: Ints,
    counts: Ints,
    /// Word ids by spelling, for completions.
    by_spelling: Ints,
    /// Word ids by how many words they follow, for a next word with no
    /// context to go on.
    by_count: Ints,
    /// The words as a trie, in a mapped model ([module docs](self)).
    trie: Trie,
}

/// A context found in the model: its level (length) and index there.
type Found = (usize, usize);

impl NgramModel {
    /// Counts `text`'s sentences.
    pub fn train(text: &str, config: &NgramConfig) -> Self {
        Self::train_sentences(&sentences(text), config)
    }

    /// Counts sentences already split into words.
    pub fn train_sentences(sentences: &[Vec<String>], config: &NgramConfig) -> Self {
        let order = config.order.max(1);
        let mut freq: HashMap<&str, u64> = HashMap::new();
        for s in sentences {
            for w in s {
                *freq.entry(w.as_str()).or_default() += 1;
            }
        }
        let mut vocab: Vec<(&str, u64)> = freq.into_iter().collect();
        vocab.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        if config.vocab > 0 {
            vocab.truncate(config.vocab);
        }
        let mut words: Vec<String> = [UNK, BOS, EOS].map(String::from).to_vec();
        words.extend(vocab.iter().map(|(w, _)| w.to_string()));
        let ids: HashMap<&str, u32> = words
            .iter()
            .enumerate()
            .map(|(i, w)| (w.as_str(), i as u32))
            .collect();
        let mut counts: HashMap<Box<[u32]>, u32> = HashMap::new();
        let mut padded = vec![];
        for s in sentences {
            padded.clear();
            padded.resize(order - 1, BOS_ID);
            padded.extend(
                s.iter()
                    .map(|w| ids.get(w.as_str()).copied().unwrap_or(UNK_ID)),
            );
            padded.push(EOS_ID);
            for g in padded.windows(order) {
                *counts.entry(g.into()).or_default() += 1;
            }
        }
        let grams = counts
            .into_iter()
            .filter(|(_, c)| *c >= config.min_count)
            .collect();
        Self::build(order, config.discount, words, grams)
    }

    /// From the highest-order counts: the lower orders' adjusted counts,
    /// then every level laid out.
    fn build(
        order: usize,
        discount: f32,
        words: Vec<String>,
        grams: Vec<(Box<[u32]>, u32)>,
    ) -> Self {
        let mut by_length: Vec<Vec<(Box<[u32]>, u32)>> = vec![vec![]; order + 1];
        by_length[order] = grams;
        for n in (1..order).rev() {
            let mut lower: HashMap<Box<[u32]>, u32> = HashMap::new();
            for (g, c) in &by_length[n + 1] {
                // Nothing precedes a sentence's start: count it as seen.
                let add = if g[1] == BOS_ID { *c } else { 1 };
                *lower.entry(g[1..].into()).or_default() += add;
            }
            by_length[n] = lower.into_iter().collect();
        }
        let mut model = Self::empty(order, discount, words);
        for (n, mut grams) in by_length.into_iter().enumerate().skip(1) {
            grams.sort_unstable();
            let k = n - 1;
            let level = &mut model.levels[k];
            let (next, counts) = (model.next.held(), model.counts.held());
            level.starts.held().push(next.len() as u32);
            let mut i = 0;
            while i < grams.len() {
                let ctx = &grams[i].0[..k];
                let mut total = 0u32;
                while i < grams.len() && &grams[i].0[..k] == ctx {
                    next.push(grams[i].0[k]);
                    counts.push(grams[i].1);
                    total += grams[i].1;
                    i += 1;
                }
                level.contexts.held().extend_from_slice(ctx);
                level.starts.held().push(next.len() as u32);
                level.totals.held().push(total);
            }
        }
        model.index();
        model
    }

    fn empty(order: usize, discount: f32, words: Vec<String>) -> Self {
        Self {
            order,
            discount,
            ids: HashMap::new(),
            words: Words::Held(words),
            levels: vec![Level::default(); order],
            next: Ints::default(),
            counts: Ints::default(),
            by_spelling: Ints::default(),
            by_count: Ints::default(),
            trie: Trie::default(),
        }
    }

    /// The ids by word.
    fn index_ids(&mut self) {
        self.ids = self
            .words
            .iter()
            .enumerate()
            .map(|(i, w)| (w.to_owned(), i as u32))
            .collect();
    }

    /// The lookups derived from the levels: ids, spellings, commonest.
    fn index(&mut self) {
        self.index_ids();
        let words = &self.words;
        let mut by_spelling: Vec<u32> = (EOS_ID + 1..words.len() as u32).collect();
        by_spelling.sort_unstable_by(|&a, &b| words.get(a as usize).cmp(words.get(b as usize)));
        self.by_spelling = by_spelling.into();
        let mut by_count: Vec<(u32, u32)> =
            self.followers(0, 0).filter(|&(w, _)| w > EOS_ID).collect();
        by_count.sort_unstable_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        self.by_count = by_count.into_iter().map(|e| e.0).collect::<Vec<_>>().into();
    }

    /// Context `c` of level `k`'s followers: (word, count) by word id.
    fn followers(&self, k: usize, c: usize) -> impl Iterator<Item = (u32, u32)> + '_ {
        let range = self.levels[k]
            .starts
            .get(c..c + 2)
            .map_or(0..0, |s| s[0] as usize..s[1] as usize);
        self.next[range.clone()]
            .iter()
            .copied()
            .zip(self.counts[range].iter().copied())
    }

    /// Highest-order n-grams and their counts, word by word, as the saved
    /// file has them; vocabulary and all else follow from them.
    pub fn from_counts<S: AsRef<str>>(
        order: usize,
        discount: f32,
        counts: impl IntoIterator<Item = (Vec<S>, u32)>,
    ) -> Result<Self, String> {
        let order = order.max(1);
        let mut words: Vec<String> = [UNK, BOS, EOS].map(String::from).to_vec();
        let mut ids: HashMap<String, u32> = words
            .iter()
            .enumerate()
            .map(|(i, w)| (w.clone(), i as u32))
            .collect();
        let mut freq: Vec<u64> = vec![0; 3];
        let mut grams: HashMap<Box<[u32]>, u32> = HashMap::new();
        for (g, c) in counts {
            if g.len() != order {
                return Err(format!(
                    "an n-gram of {} words in an order-{order} model",
                    g.len()
                ));
            }
            let g: Box<[u32]> = g
                .iter()
                .map(|w| {
                    let w = w.as_ref();
                    let w = if [UNK, BOS, EOS].contains(&w) {
                        w.to_owned()
                    } else {
                        normalize(w)
                    };
                    let id = *ids.entry(w.clone()).or_insert_with(|| {
                        words.push(w);
                        freq.push(0);
                        (words.len() - 1) as u32
                    });
                    freq[id as usize] += c as u64;
                    id
                })
                .collect();
            *grams.entry(g).or_default() += c;
        }
        // Commonest first, as from a text.
        let mut order_ids: Vec<u32> = (3..words.len() as u32).collect();
        order_ids.sort_by(|&a, &b| {
            freq[b as usize]
                .cmp(&freq[a as usize])
                .then(words[a as usize].cmp(&words[b as usize]))
        });
        let mut remap: Vec<u32> = (0..words.len() as u32).collect();
        let mut sorted: Vec<String> = words[..3].to_vec();
        for (new, &old) in order_ids.iter().enumerate() {
            remap[old as usize] = new as u32 + 3;
            sorted.push(words[old as usize].clone());
        }
        let grams = grams
            .into_iter()
            .map(|(g, c)| (g.iter().map(|&w| remap[w as usize]).collect(), c))
            .collect();
        Ok(Self::build(order, discount, sorted, grams))
    }

    /// Reads the text form ([module docs](self)).
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut lines = text.lines();
        let header = lines.next().unwrap_or_default();
        let mut order = None;
        let mut discount = 0.75;
        let Some(fields) = header.strip_prefix("#threers-ngram") else {
            return Err("not a threers n-gram file: no `#threers-ngram` line".into());
        };
        for f in fields.split_whitespace() {
            match f.split_once('=') {
                Some(("order", v)) => order = v.parse::<usize>().ok(),
                Some(("discount", v)) => {
                    discount = v.parse().map_err(|_| format!("discount `{v}`"))?
                }
                _ => {}
            }
        }
        let order = order.ok_or("no order in the header")?;
        let mut counts = vec![];
        for (i, line) in lines.enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            let (g, c) = line
                .rsplit_once('\t')
                .ok_or_else(|| format!("line {}: no tab before the count", i + 2))?;
            let c: u32 = c
                .trim()
                .parse()
                .map_err(|_| format!("line {}: count `{c}`", i + 2))?;
            counts.push((g.split(' ').collect::<Vec<_>>(), c));
        }
        Self::from_counts(order, discount, counts)
    }

    /// The text form ([module docs](self)): the highest order's counts.
    pub fn to_text(&self) -> String {
        let mut out = format!(
            "#threers-ngram order={} discount={}\n",
            self.order, self.discount
        );
        let k = self.order - 1;
        let top = &self.levels[k];
        for c in 0..top.len() {
            let ctx: Vec<&str> = top.contexts[c * k..c * k + k]
                .iter()
                .map(|&w| self.words.get(w as usize))
                .collect();
            for (w, n) in self.followers(k, c) {
                for x in &ctx {
                    out.push_str(x);
                    out.push(' ');
                }
                out.push_str(self.words.get(w as usize));
                out.push('\t');
                out.push_str(&n.to_string());
                out.push('\n');
            }
        }
        out
    }

    /// The binary form: every level as it is held, varint-coded (each
    /// context's followers by the difference of their ids), so a load is
    /// one pass with nothing to sort or hash but the words.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        put(&mut out, self.order as u64);
        out.extend_from_slice(&self.discount.to_le_bytes());
        let words = self.words.join();
        put(&mut out, self.words.len() as u64);
        put(&mut out, words.len() as u64);
        out.extend_from_slice(words.as_bytes());
        for (k, level) in self.levels.iter().enumerate() {
            put(&mut out, level.len() as u64);
            for c in 0..level.len() {
                for &w in &level.contexts[c * k..c * k + k] {
                    put(&mut out, w as u64);
                }
                let (lo, hi) = (level.starts[c] as usize, level.starts[c + 1] as usize);
                put(&mut out, (hi - lo) as u64);
                let mut last = 0u32;
                for i in lo..hi {
                    put(&mut out, (self.next[i] - last) as u64);
                    put(&mut out, self.counts[i] as u64);
                    last = self.next[i];
                }
            }
        }
        out
    }

    /// A saved model's bytes, either form.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        if bytes.starts_with(MAPPED_MAGIC) {
            return Self::read_mapped(bytes, None)
                .ok_or_else(|| "a damaged mapped n-gram file".to_owned());
        }
        match bytes.strip_prefix(MAGIC) {
            Some(rest) => {
                Self::read_binary(rest).ok_or_else(|| "a damaged binary n-gram file".to_owned())
            }
            None => Self::parse(std::str::from_utf8(bytes).map_err(|e| e.to_string())?),
        }
    }

    fn read_binary(b: &[u8]) -> Option<Self> {
        let mut at = 0usize;
        let order = get(b, &mut at)? as usize;
        if order == 0 || order > 16 {
            return None;
        }
        let discount = f32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?);
        at += 4;
        let n_words = get(b, &mut at)? as usize;
        let len = get(b, &mut at)? as usize;
        let text = std::str::from_utf8(b.get(at..at.checked_add(len)?)?).ok()?;
        at += len;
        let words: Vec<String> = text.split('\n').map(str::to_owned).collect();
        if words.len() != n_words || n_words < 3 {
            return None;
        }
        let mut m = Self::empty(order, discount, words);
        let v = n_words as u64;
        for k in 0..order {
            let n = get(b, &mut at)? as usize;
            // Each context takes a byte at least: a bound before reserving.
            if n > b.len() {
                return None;
            }
            let level = &mut m.levels[k];
            let (contexts, starts, totals) = (
                level.contexts.held(),
                level.starts.held(),
                level.totals.held(),
            );
            let (next, counts) = (m.next.held(), m.counts.held());
            contexts.reserve(n * k);
            starts.reserve(n + 1);
            totals.reserve(n);
            starts.push(next.len() as u32);
            for _ in 0..n {
                for _ in 0..k {
                    let w = get(b, &mut at)?;
                    (w < v).then_some(())?;
                    contexts.push(w as u32);
                }
                let f = get(b, &mut at)? as usize;
                (f <= b.len()).then_some(())?;
                let (mut last, mut total) = (0u64, 0u64);
                for _ in 0..f {
                    last += get(b, &mut at)?;
                    let c = get(b, &mut at)?;
                    (last < v && c <= u32::MAX as u64).then_some(())?;
                    next.push(last as u32);
                    counts.push(c as u32);
                    total += c;
                }
                starts.push(next.len() as u32);
                totals.push(u32::try_from(total).ok()?);
            }
        }
        (at == b.len()).then_some(())?;
        m.index();
        Some(m)
    }

    /// The mapped form ([module docs](self)): every array as it is held,
    /// little-endian, each at a multiple of 4 bytes, for
    /// [`open`](Self::open) to map.
    ///
    /// ```
    /// use threers_swipe::next_word::WordModel;
    /// use threers_swipe::ngram::{NgramConfig, NgramModel};
    ///
    /// let lm = NgramModel::train("I am going to the shop. I am going to bed.", &NgramConfig::default());
    /// let path = std::env::temp_dir().join(format!("threers-ngram-doc-{}.tngm", std::process::id()));
    /// lm.save_mapped(&path).unwrap();
    /// let mapped = NgramModel::open(&path).unwrap();
    /// assert!(mapped.is_mapped() || !cfg!(unix));
    /// assert_eq!(mapped.predict(&["going"], "", 2), lm.predict(&["going"], "", 2));
    /// assert_eq!(mapped.to_bytes(), lm.to_bytes(), "the same model");
    /// std::fs::remove_file(path).unwrap();
    /// ```
    pub fn to_mapped_bytes(&self) -> Vec<u8> {
        let mut out = MAPPED_MAGIC.to_vec();
        let word = |out: &mut Vec<u8>, v: u32| out.extend_from_slice(&v.to_le_bytes());
        let ints = |out: &mut Vec<u8>, v: &[u32]| {
            out.extend_from_slice(&(v.len() as u32).to_le_bytes());
            for x in v {
                out.extend_from_slice(&x.to_le_bytes());
            }
        };
        word(&mut out, self.order as u32);
        word(&mut out, self.discount.to_bits());
        let words = self.words.join();
        word(&mut out, self.words.len() as u32);
        word(&mut out, words.len() as u32);
        out.extend_from_slice(words.as_bytes());
        while !out.len().is_multiple_of(4) {
            out.push(0);
        }
        // Where each word ends in the text (the newlines between them kept,
        // so the next starts one past).
        let mut ends = Vec::with_capacity(self.words.len());
        let mut at = 0u32;
        for w in self.words.iter() {
            ends.push(at + w.len() as u32);
            at += w.len() as u32 + 1;
        }
        ints(&mut out, &ends);
        for level in &self.levels {
            ints(&mut out, &level.contexts);
            ints(&mut out, &level.starts);
            ints(&mut out, &level.totals);
        }
        for v in [&self.next, &self.counts, &self.by_spelling, &self.by_count] {
            ints(&mut out, v);
        }
        let trie = if self.trie.is_empty() {
            Trie::build(&self.words, &self.by_spelling)
        } else {
            self.trie.clone()
        };
        for v in [
            &trie.starts,
            &trie.labels,
            &trie.child,
            &trie.word,
            &trie.lo,
            &trie.hi,
        ] {
            ints(&mut out, v);
        }
        out
    }

    /// Saves the mapped form ([`to_mapped_bytes`](Self::to_mapped_bytes)).
    pub fn save_mapped(&self, path: impl AsRef<Path>) -> Result<(), String> {
        std::fs::write(path, self.to_mapped_bytes()).map_err(|e| e.to_string())
    }

    /// A saved model, mapped if it is in the mapped form (on Unix, on a
    /// little-endian machine), else read as [`load`](Self::load) reads it.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, String> {
        let p = path.as_ref();
        #[cfg(all(unix, target_endian = "little"))]
        {
            let mut head = [0u8; 8];
            let is_mapped = std::fs::File::open(p)
                .and_then(|mut f| std::io::Read::read_exact(&mut f, &mut head))
                .is_ok()
                && &head == MAPPED_MAGIC;
            if is_mapped {
                let map = std::sync::Arc::new(
                    Mapping::open(p).map_err(|e| format!("{}: {e}", p.display()))?,
                );
                return Self::read_mapped(map.bytes(), Some(&map))
                    .ok_or_else(|| format!("{}: a damaged mapped n-gram file", p.display()));
            }
        }
        Self::load(p)
    }

    /// Whether it finds words through a trie (a mapped form's; see the
    /// [module docs](self)).
    pub fn has_trie(&self) -> bool {
        !self.trie.is_empty()
    }

    /// Whether its arrays are a mapped file's ([`open`](Self::open)).
    pub fn is_mapped(&self) -> bool {
        matches!(self.next, Ints::Mapped { .. })
    }

    /// The mapped form from `b`: its arrays and words left in `map` (whose
    /// bytes `b` is) when given, else copied out.
    fn read_mapped(b: &[u8], map: Option<&std::sync::Arc<Mapping>>) -> Option<Self> {
        let ints = |at: usize, len: usize| match map {
            Some(map) => Ints::Mapped {
                map: map.clone(),
                at,
                len,
            },
            None => Ints::Held(
                b[at..at + len * 4]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|&c| u32::from_le_bytes(c))
                    .collect(),
            ),
        };
        let mut at = MAPPED_MAGIC.len();
        let word = |at: &mut usize| -> Option<u32> {
            let v = u32::from_le_bytes(b.get(*at..*at + 4)?.try_into().ok()?);
            *at += 4;
            Some(v)
        };
        let order = word(&mut at)? as usize;
        if order == 0 || order > 16 {
            return None;
        }
        let discount = f32::from_bits(word(&mut at)?);
        let n_words = word(&mut at)? as usize;
        let len = word(&mut at)? as usize;
        let text_at = at;
        let text = std::str::from_utf8(b.get(at..at.checked_add(len)?)?).ok()?;
        at = at.checked_add(len.next_multiple_of(4))?;
        if n_words < 3 {
            return None;
        }
        let array = |at: &mut usize| -> Option<Ints> {
            let n = u32::from_le_bytes(b.get(*at..*at + 4)?.try_into().ok()?) as usize;
            let start = *at + 4;
            let end = start.checked_add(n.checked_mul(4)?)?;
            (end <= b.len() && start.is_multiple_of(4)).then_some(())?;
            *at = end;
            Some(ints(start, n))
        };
        // Each word's end: rising, on a character boundary, a newline (or
        // the text's end) after it.
        let ends = array(&mut at)?;
        (ends.len() == n_words).then_some(())?;
        let mut from = 0usize;
        for (i, &e) in ends.iter().enumerate() {
            let e = e as usize;
            let next = if i + 1 == n_words { len } else { e + 1 };
            let fits = e >= from
                && next <= len
                && text.is_char_boundary(e)
                && (i + 1 == n_words || text.as_bytes()[e] == b'\n');
            fits.then_some(())?;
            from = next;
        }
        let words = match map {
            Some(map) => Words::Mapped {
                map: map.clone(),
                text: text_at,
                ends,
            },
            None => Words::Held(
                (0..n_words)
                    .map(|i| {
                        let from = if i == 0 { 0 } else { ends[i - 1] as usize + 1 };
                        text[from..ends[i] as usize].to_owned()
                    })
                    .collect(),
            ),
        };
        let mut m = Self::empty(order, discount, Vec::new());
        m.words = words;
        for (k, level) in m.levels.iter_mut().enumerate() {
            let contexts = array(&mut at)?;
            let starts = array(&mut at)?;
            let totals = array(&mut at)?;
            let n = starts.len().checked_sub(1)?;
            (contexts.len() == n * k && totals.len() == n).then_some(())?;
            *level = Level {
                contexts,
                starts,
                totals,
            };
        }
        m.next = array(&mut at)?;
        m.counts = array(&mut at)?;
        m.by_spelling = array(&mut at)?;
        m.by_count = array(&mut at)?;
        // The trie, in files that have one.
        if at < b.len() {
            let mut t = Trie::default();
            for a in [
                &mut t.starts,
                &mut t.labels,
                &mut t.child,
                &mut t.word,
                &mut t.lo,
                &mut t.hi,
            ] {
                *a = array(&mut at)?;
            }
            t.checks(n_words as u32, m.by_spelling.len())
                .then_some(())?;
            m.trie = t;
        }
        (at == b.len() && m.next.len() == m.counts.len()).then_some(())?;
        // Every id and range in bounds, so a damaged file cannot make a
        // lookup panic.
        let v = n_words as u32;
        let ok_ids = |a: &[u32]| a.iter().all(|&w| w < v);
        (ok_ids(&m.next) && ok_ids(&m.by_spelling) && ok_ids(&m.by_count)).then_some(())?;
        for level in &m.levels {
            ok_ids(&level.contexts).then_some(())?;
            let s: &[u32] = &level.starts;
            (s.windows(2).all(|w| w[0] <= w[1])
                && s.last().is_none_or(|&e| e as usize <= m.next.len()))
            .then_some(())?;
        }
        // A held model finds words by hashing; a mapped one bisects.
        if map.is_none() {
            m.index_ids();
        }
        Some(m)
    }

    pub fn load(path: impl AsRef<Path>) -> Result<Self, String> {
        let p = path.as_ref();
        std::fs::read(p)
            .map_err(|e| format!("{}: {e}", p.display()))
            .and_then(|b| Self::from_bytes(&b))
            .map_err(|e| format!("{}: {e}", p.display()))
    }

    /// Saves the binary form ([`to_bytes`](Self::to_bytes)).
    pub fn save(&self, path: impl AsRef<Path>) -> Result<(), String> {
        std::fs::write(path, self.to_bytes()).map_err(|e| e.to_string())
    }

    /// Saves the text form ([`to_text`](Self::to_text)).
    pub fn save_text(&self, path: impl AsRef<Path>) -> Result<(), String> {
        std::fs::write(path, self.to_text()).map_err(|e| e.to_string())
    }

    pub fn order(&self) -> usize {
        self.order
    }

    /// Words known, `<unk>`, `<s>` and `</s>` not counted.
    pub fn vocab_len(&self) -> usize {
        self.words.len() - 3
    }

    fn id(&self, word: &str) -> u32 {
        self.find_id(word).unwrap_or(UNK_ID)
    }

    /// `word`'s id, if known: from the ids held, or for a mapped model by
    /// bisecting the words by spelling.
    fn find_id(&self, word: &str) -> Option<u32> {
        if !self.ids.is_empty() {
            return self.ids.get(word).copied();
        }
        if let Some(i) = [UNK, BOS, EOS].iter().position(|t| *t == word) {
            return Some(i as u32);
        }
        if !self.trie.is_empty() {
            let w = self.trie.word[self.trie.walk(word)?];
            return (w != u32::MAX).then_some(w);
        }
        let s = &self.by_spelling;
        let i = s.partition_point(|&w| self.words.get(w as usize) < word);
        s.get(i)
            .copied()
            .filter(|&w| self.words.get(w as usize) == word)
    }

    /// The last `order − 1` words of `context` as ids, a sentence's start
    /// padded with `<s>` as in training.
    fn context_ids(&self, context: &[&str]) -> Vec<u32> {
        let keep = context.len().min(self.order - 1);
        let mut ids: Vec<u32> = context[context.len() - keep..]
            .iter()
            .map(|w| self.id(w))
            .collect();
        if ids.first() == Some(&BOS_ID) {
            let pad = self.order - 1 - ids.len();
            ids.splice(0..0, std::iter::repeat_n(BOS_ID, pad));
        }
        ids
    }

    /// The suffixes of `ctx` seen, shortest first, found once for every
    /// word scored after them.
    fn found(&self, ctx: &[u32]) -> Vec<Found> {
        let mut out = vec![];
        for k in 0..=ctx.len() {
            match self.levels[k].find(&ctx[ctx.len() - k..]) {
                Some(c) if self.levels[k].totals[c] > 0 => out.push((k, c)),
                _ => break,
            }
        }
        out
    }

    fn prob_found(&self, found: &[Found], w: u32) -> f64 {
        let d = self.discount as f64;
        // Uniform over every word that can follow: all but `<s>`.
        let mut p = 1.0 / (self.words.len() - 1) as f64;
        for &(k, c) in found {
            let level = &self.levels[k];
            let (lo, hi) = (level.starts[c] as usize, level.starts[c + 1] as usize);
            let count = self.next[lo..hi]
                .binary_search(&w)
                .map_or(0, |i| self.counts[lo + i]) as f64;
            p = ((count - d).max(0.0) + d * (hi - lo) as f64 * p) / level.totals[c] as f64;
        }
        p
    }

    #[cfg(test)]
    fn prob(&self, ctx: &[u32], w: u32) -> f64 {
        self.prob_found(&self.found(ctx), w)
    }

    /// Word ids spelled with `prefix`, from the spelling index.
    fn spelled(&self, prefix: &str) -> &[u32] {
        if !self.trie.is_empty() {
            return match self.trie.walk(prefix) {
                Some(n) => &self.by_spelling[self.trie.lo[n] as usize..self.trie.hi[n] as usize],
                None => &[],
            };
        }
        let lo = self
            .by_spelling
            .partition_point(|&w| self.words.get(w as usize) < prefix);
        let hi = lo
            + self.by_spelling[lo..]
                .partition_point(|&w| self.words.get(w as usize).starts_with(prefix));
        &self.by_spelling[lo..hi]
    }
}

/// `v` as a LEB128 varint.
fn put(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push(v as u8 | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

/// The varint at `at`, `at` moved past it.
fn get(b: &[u8], at: &mut usize) -> Option<u64> {
    let mut v = 0u64;
    for shift in (0..64).step_by(7) {
        let byte = *b.get(*at)?;
        *at += 1;
        v |= ((byte & 0x7f) as u64) << shift;
        if byte < 0x80 {
            return Some(v);
        }
    }
    None
}

/// Candidates from each seen context: its commonest followers, this many.
const PER_CONTEXT: usize = 32;

impl WordModel for NgramModel {
    fn context_len(&self) -> usize {
        self.order - 1
    }

    fn unknown_log_prob(&self, context: &[&str]) -> Option<f32> {
        let found = self.found(&self.context_ids(context));
        Some(self.prob_found(&found, UNK_ID).ln() as f32)
    }

    fn log_probs(&self, context: &[&str], words: &[&str]) -> Vec<Option<f32>> {
        let found = self.found(&self.context_ids(context));
        words
            .iter()
            .map(|w| {
                let id = self.find_id(w)?;
                (id > EOS_ID).then(|| self.prob_found(&found, id).ln() as f32)
            })
            .collect()
    }

    fn predict(&self, context: &[&str], prefix: &str, n: usize) -> Vec<(String, f32)> {
        if n == 0 {
            return vec![];
        }
        let prefix = normalize(prefix);
        let found = self.found(&self.context_ids(context));
        let fits = |w: u32| w > EOS_ID && self.words.get(w as usize).starts_with(&prefix);
        // The words seen after each longer context (the commonest of them
        // with no letters to go on), then the commonest words.
        let mut cands: Vec<u32> = vec![];
        let keep = PER_CONTEXT.max(4 * n);
        for &(k, c) in found.iter().filter(|f| f.0 > 0) {
            let mut seen: Vec<(u32, u32)> =
                self.followers(k, c).filter(|&(w, _)| fits(w)).collect();
            if seen.len() > keep {
                seen.select_nth_unstable_by(keep, |a, b| b.1.cmp(&a.1));
                seen.truncate(keep);
            }
            cands.extend(seen.iter().map(|e| e.0));
        }
        if prefix.is_empty() {
            cands.extend(self.by_count.iter().take(keep));
        } else {
            let spelled = self.spelled(&prefix);
            if spelled.len() <= 4096 {
                cands.extend(spelled);
            } else {
                cands.extend(self.by_count.iter().filter(|&&w| fits(w)).take(keep));
            }
        }
        cands.sort_unstable();
        cands.dedup();
        let mut scored: Vec<(u32, f64)> = cands
            .into_iter()
            .map(|w| (w, self.prob_found(&found, w)))
            .collect();
        let best = |a: &(u32, f64), b: &(u32, f64)| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0));
        if scored.len() > n {
            scored.select_nth_unstable_by(n, best);
            scored.truncate(n);
        }
        scored.sort_by(best);
        scored
            .into_iter()
            .map(|(w, p)| (self.words.get(w as usize).to_owned(), p.ln() as f32))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "I am going to the shop. I am going to bed. \
        It is too late. Me too. I want to go to the park. \
        Going to the beach is fun. I am going to swim.";

    fn lm() -> NgramModel {
        NgramModel::train(TEXT, &NgramConfig::default())
    }

    #[test]
    fn sums_to_one() {
        let lm = lm();
        let all: Vec<&str> = lm.words.iter().skip(3).collect();
        for ctx in [
            &[][..],
            &["going"],
            &["am", "going"],
            &["<s>"],
            &["never", "seen"],
        ] {
            let p: f64 = lm
                .log_probs(ctx, &all)
                .iter()
                .map(|l| (l.unwrap() as f64).exp())
                .sum::<f64>()
                + lm.prob(&lm.context_ids(ctx), EOS_ID)
                + lm.prob(&lm.context_ids(ctx), UNK_ID);
            assert!((p - 1.0).abs() < 1e-4, "{ctx:?}: {p}");
        }
    }

    #[test]
    fn context_decides() {
        let lm = lm();
        let p = lm.log_probs(&["am", "going"], &["to", "too"]);
        assert!(p[0].unwrap() > p[1].unwrap() + 1.0);
        let p = lm.log_probs(&["me"], &["to", "too"]);
        assert!(p[1].unwrap() > p[0].unwrap());
        assert_eq!(lm.log_probs(&[], &["zebra", "<s>"]), [None, None]);
        let next: Vec<String> = lm
            .predict(&["going", "to"], "", 2)
            .into_iter()
            .map(|e| e.0)
            .collect();
        assert_eq!(next[0], "the");
        let next = lm.predict(&["<s>"], "", 1);
        assert_eq!(next[0].0, "i", "sentences start with I here");
        let done = lm.predict(&["to", "the"], "pa", 3);
        assert_eq!(done[0].0, "park");
        assert!(done.iter().all(|e| e.0.starts_with("pa")));
    }

    #[test]
    fn saves_and_loads() {
        let lm = lm();
        let back = NgramModel::parse(&lm.to_text()).unwrap();
        assert_eq!(back.vocab_len(), lm.vocab_len());
        for ctx in [&["am", "going"][..], &["<s>"], &[]] {
            assert_eq!(
                lm.log_probs(ctx, &["to", "the", "late"]),
                back.log_probs(ctx, &["to", "the", "late"])
            );
        }
        assert!(NgramModel::parse("the 3\n").is_err());
        assert!(NgramModel::parse("#threers-ngram order=2\na b c\t1\n").is_err());
    }

    #[test]
    fn the_binary_form_is_the_same_model() {
        for order in [1, 2, 3, 4] {
            let lm = NgramModel::train(
                TEXT,
                &NgramConfig {
                    order,
                    ..Default::default()
                },
            );
            let bytes = lm.to_bytes();
            let back = NgramModel::from_bytes(&bytes).unwrap();
            assert_eq!(back.to_text(), lm.to_text(), "order {order}");
            for ctx in [&["am", "going"][..], &["<s>"], &[], &["zzz", "to"]] {
                assert_eq!(
                    back.log_probs(ctx, &["to", "the", "late"]),
                    lm.log_probs(ctx, &["to", "the", "late"])
                );
                assert_eq!(back.predict(ctx, "", 3), lm.predict(ctx, "", 3));
            }
            assert!(
                bytes.len() < lm.to_text().len(),
                "{} vs {}",
                bytes.len(),
                lm.to_text().len()
            );
        }
    }

    #[test]
    fn the_mapped_form_is_the_same_model_mapped_or_read() {
        let m = lm();
        let path =
            std::env::temp_dir().join(format!("threers-ngram-test-{}.tngm", std::process::id()));
        m.save_mapped(&path).unwrap();
        let mapped = NgramModel::open(&path).unwrap();
        let read = NgramModel::from_bytes(&std::fs::read(&path).unwrap()).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(
            mapped.is_mapped(),
            cfg!(all(unix, target_endian = "little"))
        );
        if mapped.is_mapped() {
            assert!(
                mapped.ids.is_empty(),
                "words found in the file, not a table held"
            );
            assert!(matches!(mapped.words, Words::Mapped { .. }));
            assert!(mapped.has_trie());
        }
        assert!(!read.is_mapped());
        for other in [&mapped, &read] {
            assert_eq!(other.to_bytes(), m.to_bytes());
            for (ctx, prefix) in [
                (vec!["going"], ""),
                (vec!["<s>"], "t"),
                (vec!["am", "going"], ""),
            ] {
                assert_eq!(other.predict(&ctx, prefix, 3), m.predict(&ctx, prefix, 3));
            }
            assert_eq!(
                other.log_probs(&["am", "going"], &["to", "bed"]),
                m.log_probs(&["am", "going"], &["to", "bed"])
            );
        }
        // A file opened that is not the mapped form is read as before.
        let binary =
            std::env::temp_dir().join(format!("threers-ngram-test-{}.ngram", std::process::id()));
        m.save(&binary).unwrap();
        let opened = NgramModel::open(&binary).unwrap();
        std::fs::remove_file(&binary).unwrap();
        assert!(!opened.is_mapped());
        assert_eq!(opened.to_bytes(), m.to_bytes());
    }

    #[test]
    fn the_trie_finds_what_bisection_does() {
        let m = lm();
        let full = m.to_mapped_bytes();
        // The same file without its trie (as written before there was one).
        let trie = Trie::build(&m.words, &m.by_spelling);
        let trie_len: usize = [
            &trie.starts,
            &trie.labels,
            &trie.child,
            &trie.word,
            &trie.lo,
            &trie.hi,
        ]
        .iter()
        .map(|a| 4 + 4 * a.len())
        .sum();
        let bare = &full[..full.len() - trie_len];
        let dir = std::env::temp_dir();
        let (a, b) = (
            dir.join(format!("threers-trie-{}.tngm", std::process::id())),
            dir.join(format!("threers-bare-{}.tngm", std::process::id())),
        );
        std::fs::write(&a, &full).unwrap();
        std::fs::write(&b, bare).unwrap();
        let (with, without) = (NgramModel::open(&a).unwrap(), NgramModel::open(&b).unwrap());
        std::fs::remove_file(&a).unwrap();
        std::fs::remove_file(&b).unwrap();
        assert!(with.has_trie() && !without.has_trie());
        let mut probes: Vec<String> = m.words.iter().map(str::to_owned).collect();
        probes.extend(["", "goi", "goingg", "zzz", "t", "<s", "é"].map(String::from));
        for w in &probes {
            assert_eq!(with.find_id(w), without.find_id(w), "{w:?}");
            assert_eq!(with.spelled(w), without.spelled(w), "{w:?}");
            if let Some(id) = with.find_id(w) {
                assert_eq!(with.words.get(id as usize), w);
            }
        }
    }

    #[test]
    fn a_damaged_mapped_file_is_refused_not_panicked_on() {
        let m = lm();
        let bytes = m.to_mapped_bytes();
        // Cut where the trie starts, it is a whole file without one.
        let trie = Trie::build(&m.words, &m.by_spelling);
        let bare = bytes.len()
            - [
                &trie.starts,
                &trie.labels,
                &trie.child,
                &trie.word,
                &trie.lo,
                &trie.hi,
            ]
            .iter()
            .map(|a| 4 + 4 * a.len())
            .sum::<usize>();
        for cut in 0..bytes.len() {
            let read = NgramModel::from_bytes(&bytes[..cut]);
            assert_eq!(read.is_ok(), cut == bare, "cut at {cut}");
        }
        let mut rng = crate::synth::Rng::new(5);
        for _ in 0..2000 {
            let mut b = bytes.clone();
            for _ in 0..1 + rng.next_u64() % 4 {
                let i = 8 + (rng.next_u64() as usize) % (b.len() - 8);
                b[i] = rng.next_u64() as u8;
            }
            if let Ok(m) = NgramModel::from_bytes(&b) {
                let _ = m.predict(&["going", "to"], "", 3);
                let _ = m.predict(&["<s>"], "t", 3);
                let _ = m.to_text();
                // the trie's own walks, whatever it read
                for w in ["going", "t", "", "zz"] {
                    if let Some(n) = m.trie.walk(w) {
                        let _ = (m.trie.word[n], m.trie.lo[n], m.trie.hi[n]);
                    }
                }
            }
        }
    }

    #[test]
    fn damaged_files_are_refused_not_panicked_on() {
        let bytes = lm().to_bytes();
        for cut in 0..bytes.len() {
            assert!(
                NgramModel::from_bytes(&bytes[..cut]).is_err(),
                "cut at {cut}"
            );
        }
        let mut rng = crate::synth::Rng::new(3);
        for _ in 0..2000 {
            let mut b = bytes.clone();
            for _ in 0..1 + rng.next_u64() % 4 {
                let i = 5 + (rng.next_u64() as usize) % (b.len() - 5);
                b[i] = rng.next_u64() as u8;
            }
            if let Ok(m) = NgramModel::from_bytes(&b) {
                // Whatever it read, it answers without panicking.
                let _ = m.predict(&["going", "to"], "", 3);
                let _ = m.predict(&["<s>"], "t", 3);
                let _ = m.to_text();
            }
        }
    }

    #[test]
    fn unigram_and_vocab_limit() {
        let lm = NgramModel::train(
            TEXT,
            &NgramConfig {
                order: 1,
                vocab: 3,
                ..Default::default()
            },
        );
        assert_eq!(lm.vocab_len(), 3);
        assert_eq!(lm.predict(&["anything"], "", 1)[0].0, "to");
    }
}
