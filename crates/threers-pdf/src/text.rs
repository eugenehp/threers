//! A page's text as it reads: its characters (each with its box) joined
//! into lines and words by where they are, found (any case, any spacing),
//! picked by a point, and copied.

use crate::render::TextChar;

/// A page's text. `string`'s characters are the glyphs' and the spaces and
/// line breaks put between them; `owner` says which glyph each is.
#[derive(Clone, Debug, Default)]
pub struct PageText {
    pub chars: Vec<TextChar>,
    /// The page's text, as one string.
    pub string: String,
    /// Each of `string`'s characters: the glyph it's from (`None`: a space
    /// or a break put in).
    owner: Vec<Option<usize>>,
    /// Each glyph's first character in `string` (characters, not bytes).
    start: Vec<usize>,
}

fn height(r: &[f32; 4]) -> f32 {
    (r[3] - r[1]).max(0.1)
}

/// Whether two boxes are on one line: overlapping in height by half the
/// smaller's.
fn same_line(a: &[f32; 4], b: &[f32; 4]) -> bool {
    let overlap = a[3].min(b[3]) - a[1].max(b[1]);
    overlap > 0.5 * height(a).min(height(b))
}

impl PageText {
    /// The text of `chars` (in the order drawn), within a page `w` × `h`.
    pub fn new(chars: Vec<crate::render::TextChar>, w: f32, h: f32) -> PageText {
        let mut kept: Vec<TextChar> = Vec::with_capacity(chars.len());
        for c in chars {
            // off the page; or drawn twice over itself (a made-up bold)
            if c.rect[2] < 0.0
                || c.rect[0] > w
                || c.rect[3] < 0.0
                || c.rect[1] > h
                || c.text.is_empty()
            {
                continue;
            }
            if kept.last().is_some_and(|p| {
                p.text == c.text
                    && (p.rect[0] - c.rect[0]).abs() < 1.0
                    && (p.rect[1] - c.rect[1]).abs() < 1.0
            }) {
                continue;
            }
            kept.push(c);
        }
        let mut t = PageText {
            chars: Vec::new(),
            string: String::new(),
            owner: Vec::new(),
            start: Vec::new(),
        };
        for (i, c) in kept.iter().enumerate() {
            if let Some(p) = i.checked_sub(1).map(|k| &kept[k]) {
                let ends_white = t.string.ends_with(char::is_whitespace);
                let starts_white = c.text.starts_with(char::is_whitespace);
                if !same_line(&p.rect, &c.rect) {
                    // (a line that ends in a space glyph still ends)
                    if !t.string.ends_with('\n') {
                        t.push_gap('\n');
                    }
                } else if !ends_white && !starts_white {
                    // a gap wider than a quarter of the letters' height: a space
                    let gap = c.rect[0] - p.rect[2];
                    if gap > 0.22 * height(&c.rect).min(height(&p.rect)) || c.rect[2] < p.rect[0] {
                        t.push_gap(' ');
                    }
                }
            }
            t.start.push(t.owner.len());
            for ch in c.text.chars() {
                t.string.push(ch);
                t.owner.push(Some(i));
            }
        }
        t.chars = kept;
        t
    }

    fn push_gap(&mut self, c: char) {
        self.string.push(c);
        self.owner.push(None);
    }

    /// Where `needle` is (ranges of `string`'s characters): any case, and
    /// any white space matching any.
    pub fn find(&self, needle: &str) -> Vec<(usize, usize)> {
        let fold = |c: char| c.to_lowercase().next().unwrap_or(c);
        let hay: Vec<char> = self.string.chars().map(fold).collect();
        let mut want: Vec<char> = needle.trim().chars().map(fold).collect();
        want.dedup_by(|a, b| a.is_whitespace() && b.is_whitespace());
        let mut out = Vec::new();
        if want.is_empty() {
            return out;
        }
        let mut i = 0;
        while i < hay.len() {
            let (mut h, mut k) = (i, 0);
            while k < want.len() && h < hay.len() {
                if want[k].is_whitespace() {
                    if !hay[h].is_whitespace() {
                        break;
                    }
                    while h < hay.len() && hay[h].is_whitespace() {
                        h += 1;
                    }
                    k += 1;
                } else if hay[h] == want[k] {
                    h += 1;
                    k += 1;
                } else {
                    break;
                }
            }
            if k == want.len() {
                out.push((i, h));
                i = h.max(i + 1);
            } else {
                i += 1;
            }
        }
        out
    }

    /// The boxes a range of `string` covers: one a line.
    pub fn rects(&self, (from, to): (usize, usize)) -> Vec<[f32; 4]> {
        let mut out: Vec<[f32; 4]> = Vec::new();
        let mut last = None;
        for g in self.owner[from.min(self.owner.len())..to.min(self.owner.len())]
            .iter()
            .flatten()
        {
            if last == Some(*g) {
                continue;
            }
            last = Some(*g);
            let r = self.chars[*g].rect;
            match out.last_mut() {
                Some(b) if same_line(b, &r) && r[0] >= b[0] - 1.0 => {
                    *b = [
                        b[0].min(r[0]),
                        b[1].min(r[1]),
                        b[2].max(r[2]),
                        b[3].max(r[3]),
                    ];
                }
                _ => out.push(r),
            }
        }
        out
    }

    /// `string`'s characters in a range.
    pub fn slice(&self, (from, to): (usize, usize)) -> String {
        self.string
            .chars()
            .skip(from)
            .take(to.saturating_sub(from))
            .collect()
    }

    /// The character at a point of the page, or the nearest on its line
    /// (its start, or its end where the point's past its middle).
    pub fn at(&self, x: f32, y: f32) -> Option<usize> {
        let mut best: Option<(f32, usize, bool)> = None;
        for (i, c) in self.chars.iter().enumerate() {
            let r = c.rect;
            let dy = if y < r[1] {
                r[1] - y
            } else if y > r[3] {
                y - r[3]
            } else {
                0.0
            };
            let dx = if x < r[0] {
                r[0] - x
            } else if x > r[2] {
                x - r[2]
            } else {
                0.0
            };
            // (another line is farther than any of this one)
            let d = dy * 4.0 + dx;
            if best.is_none_or(|b| d < b.0) {
                best = Some((d, i, x > (r[0] + r[2]) / 2.0));
            }
        }
        let (d, g, after) = best?;
        (d < 60.0).then(|| {
            if after {
                self.start.get(g + 1).copied().unwrap_or(self.owner.len())
            } else {
                self.start[g]
            }
        })
    }

    /// How many characters `string` has.
    pub fn len(&self) -> usize {
        self.owner.len()
    }

    pub fn is_empty(&self) -> bool {
        self.owner.is_empty()
    }

    /// The caret's box before character `i` of `string` (at its end: after
    /// the last glyph): its glyph's left edge (a part of the way across one
    /// that's several characters, a ligature's), else the edge of the glyph
    /// beside it.
    pub fn caret(&self, i: usize) -> Option<[f32; 4]> {
        let bar = |x: f32, r: &[f32; 4]| [x, r[1], x + 1.0, r[3]];
        match self.owner.get(i).copied().flatten() {
            Some(g) => {
                let r = &self.chars[g].rect;
                // (how far into its glyph: a ligature's later letters)
                let first = self.start[g];
                let n = self.chars[g].text.chars().count().max(1) as f32;
                Some(bar(r[0] + (r[2] - r[0]) * (i - first) as f32 / n, r))
            }
            None => {
                // a space or a break put in: after the glyph before it, else before the next
                if let Some(g) = self.owner[..i.min(self.owner.len())]
                    .iter()
                    .rev()
                    .flatten()
                    .next()
                {
                    let r = &self.chars[*g].rect;
                    return Some(bar(r[2], r));
                }
                let g = self.owner.get(i..)?.iter().flatten().next()?;
                let r = &self.chars[*g].rect;
                Some(bar(r[0], r))
            }
        }
    }

    /// The word round a character (letters and digits; else the character).
    pub fn word(&self, at: usize) -> (usize, usize) {
        let cs: Vec<char> = self.string.chars().collect();
        if at >= cs.len() {
            return (at, at);
        }
        let w = |c: char| c.is_alphanumeric() || c == '\'' || c == '’';
        if !w(cs[at]) {
            return (at, at + 1);
        }
        let (mut a, mut b) = (at, at);
        while a > 0 && w(cs[a - 1]) {
            a -= 1;
        }
        while b < cs.len() && w(cs[b]) {
            b += 1;
        }
        (a, b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ch(t: &str, x: f32, y: f32) -> TextChar {
        TextChar {
            text: t.into(),
            rect: [x, y, x + 6.0, y + 10.0],
        }
    }

    #[test]
    fn letters_make_words_and_lines_by_where_they_are() {
        let mut cs = Vec::new();
        for (i, c) in "Hello".chars().enumerate() {
            cs.push(ch(&c.to_string(), 10.0 + 6.0 * i as f32, 10.0));
        }
        for (i, c) in "world".chars().enumerate() {
            cs.push(ch(&c.to_string(), 50.0 + 6.0 * i as f32, 10.0));
        }
        for (i, c) in "Next".chars().enumerate() {
            cs.push(ch(&c.to_string(), 10.0 + 6.0 * i as f32, 30.0));
        }
        let t = PageText::new(cs, 200.0, 200.0);
        assert_eq!(t.string, "Hello world\nNext");
        // found any case, across the line's break as a space
        assert_eq!(t.find("WORLD next"), vec![(6, 16)]);
        let r = t.rects((6, 16));
        assert_eq!(r.len(), 2, "one box a line");
        assert_eq!(r[0], [50.0, 10.0, 80.0, 20.0]);
        assert_eq!(t.slice((0, 5)), "Hello");
        // a point on "w": its start; past the word's middle letter: after it
        assert_eq!(t.at(51.0, 15.0), Some(6));
        assert_eq!(t.word(8), (6, 11));
        // carets: before "w", after "world" (the break put in), at the end
        assert_eq!(t.caret(6).map(|r| r[0]), Some(50.0));
        assert_eq!(t.caret(11).map(|r| r[0]), Some(80.0));
        assert_eq!(t.caret(t.len()).map(|r| r[0]), Some(34.0));
    }
}
