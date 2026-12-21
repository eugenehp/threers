//! Simple fonts' encodings (Annex D): a code's glyph name, in the Standard,
//! WinAnsi and MacRoman encodings, and a glyph name's Unicode (the Latin
//! set's names, `uniXXXX` and `uXXXX`).

use threers_font::cff::{STANDARD_ENCODING, STANDARD_STRINGS};

/// The Latin set's names past ASCII (SIDs 96–228) and others, with their
/// characters.
const NAMES: &[(&str, u32)] = &[
    ("exclamdown", 0xA1),
    ("cent", 0xA2),
    ("sterling", 0xA3),
    ("fraction", 0x2044),
    ("yen", 0xA5),
    ("florin", 0x192),
    ("section", 0xA7),
    ("currency", 0xA4),
    ("quotesingle", 0x27),
    ("quotedblleft", 0x201C),
    ("guillemotleft", 0xAB),
    ("guilsinglleft", 0x2039),
    ("guilsinglright", 0x203A),
    ("fi", 0xFB01),
    ("fl", 0xFB02),
    ("endash", 0x2013),
    ("dagger", 0x2020),
    ("daggerdbl", 0x2021),
    ("periodcentered", 0xB7),
    ("paragraph", 0xB6),
    ("bullet", 0x2022),
    ("quotesinglbase", 0x201A),
    ("quotedblbase", 0x201E),
    ("quotedblright", 0x201D),
    ("guillemotright", 0xBB),
    ("ellipsis", 0x2026),
    ("perthousand", 0x2030),
    ("questiondown", 0xBF),
    ("grave", 0x60),
    ("acute", 0xB4),
    ("circumflex", 0x2C6),
    ("tilde", 0x2DC),
    ("macron", 0xAF),
    ("breve", 0x2D8),
    ("dotaccent", 0x2D9),
    ("dieresis", 0xA8),
    ("ring", 0x2DA),
    ("cedilla", 0xB8),
    ("hungarumlaut", 0x2DD),
    ("ogonek", 0x2DB),
    ("caron", 0x2C7),
    ("emdash", 0x2014),
    ("AE", 0xC6),
    ("ordfeminine", 0xAA),
    ("Lslash", 0x141),
    ("Oslash", 0xD8),
    ("OE", 0x152),
    ("ordmasculine", 0xBA),
    ("ae", 0xE6),
    ("dotlessi", 0x131),
    ("lslash", 0x142),
    ("oslash", 0xF8),
    ("oe", 0x153),
    ("germandbls", 0xDF),
    ("onesuperior", 0xB9),
    ("logicalnot", 0xAC),
    ("mu", 0xB5),
    ("trademark", 0x2122),
    ("Eth", 0xD0),
    ("onehalf", 0xBD),
    ("plusminus", 0xB1),
    ("Thorn", 0xDE),
    ("onequarter", 0xBC),
    ("divide", 0xF7),
    ("brokenbar", 0xA6),
    ("degree", 0xB0),
    ("thorn", 0xFE),
    ("threequarters", 0xBE),
    ("twosuperior", 0xB2),
    ("registered", 0xAE),
    ("minus", 0x2212),
    ("eth", 0xF0),
    ("multiply", 0xD7),
    ("threesuperior", 0xB3),
    ("copyright", 0xA9),
    ("Aacute", 0xC1),
    ("Acircumflex", 0xC2),
    ("Adieresis", 0xC4),
    ("Agrave", 0xC0),
    ("Aring", 0xC5),
    ("Atilde", 0xC3),
    ("Ccedilla", 0xC7),
    ("Eacute", 0xC9),
    ("Ecircumflex", 0xCA),
    ("Edieresis", 0xCB),
    ("Egrave", 0xC8),
    ("Iacute", 0xCD),
    ("Icircumflex", 0xCE),
    ("Idieresis", 0xCF),
    ("Igrave", 0xCC),
    ("Ntilde", 0xD1),
    ("Oacute", 0xD3),
    ("Ocircumflex", 0xD4),
    ("Odieresis", 0xD6),
    ("Ograve", 0xD2),
    ("Otilde", 0xD5),
    ("Scaron", 0x160),
    ("Uacute", 0xDA),
    ("Ucircumflex", 0xDB),
    ("Udieresis", 0xDC),
    ("Ugrave", 0xD9),
    ("Yacute", 0xDD),
    ("Ydieresis", 0x178),
    ("Zcaron", 0x17D),
    ("aacute", 0xE1),
    ("acircumflex", 0xE2),
    ("adieresis", 0xE4),
    ("agrave", 0xE0),
    ("aring", 0xE5),
    ("atilde", 0xE3),
    ("ccedilla", 0xE7),
    ("eacute", 0xE9),
    ("ecircumflex", 0xEA),
    ("edieresis", 0xEB),
    ("egrave", 0xE8),
    ("iacute", 0xED),
    ("icircumflex", 0xEE),
    ("idieresis", 0xEF),
    ("igrave", 0xEC),
    ("ntilde", 0xF1),
    ("oacute", 0xF3),
    ("ocircumflex", 0xF4),
    ("odieresis", 0xF6),
    ("ograve", 0xF2),
    ("otilde", 0xF5),
    ("scaron", 0x161),
    ("uacute", 0xFA),
    ("ucircumflex", 0xFB),
    ("udieresis", 0xFC),
    ("ugrave", 0xF9),
    ("yacute", 0xFD),
    ("ydieresis", 0xFF),
    ("zcaron", 0x17E),
    // (beyond the standard set: MacRoman's, and those often met)
    ("Euro", 0x20AC),
    ("ff", 0xFB00),
    ("ffi", 0xFB03),
    ("ffl", 0xFB04),
    ("infinity", 0x221E),
    ("lessequal", 0x2264),
    ("greaterequal", 0x2265),
    ("partialdiff", 0x2202),
    ("summation", 0x2211),
    ("product", 0x220F),
    ("pi", 0x3C0),
    ("integral", 0x222B),
    ("Omega", 0x3A9),
    ("radical", 0x221A),
    ("approxequal", 0x2248),
    ("Delta", 0x2206),
    ("lozenge", 0x25CA),
    ("notequal", 0x2260),
    ("apple", 0xF8FF),
    ("nbspace", 0xA0),
    ("nonbreakingspace", 0xA0),
    ("sfthyphen", 0xAD),
    ("dotlessj", 0x237),
    ("Lcaron", 0x13D),
    ("lcaron", 0x13E),
    ("Ccaron", 0x10C),
    ("ccaron", 0x10D),
    ("Rcaron", 0x158),
    ("rcaron", 0x159),
    ("Ecaron", 0x11A),
    ("ecaron", 0x11B),
    ("Dcaron", 0x10E),
    ("dcaron", 0x10F),
    ("Ncaron", 0x147),
    ("ncaron", 0x148),
    ("Tcaron", 0x164),
    ("tcaron", 0x165),
    ("Uring", 0x16E),
    ("uring", 0x16F),
    ("Ohungarumlaut", 0x150),
    ("ohungarumlaut", 0x151),
    ("Uhungarumlaut", 0x170),
    ("uhungarumlaut", 0x171),
    ("Aogonek", 0x104),
    ("aogonek", 0x105),
    ("Eogonek", 0x118),
    ("eogonek", 0x119),
    ("Sacute", 0x15A),
    ("sacute", 0x15B),
    ("Zacute", 0x179),
    ("zacute", 0x17A),
    ("Zdotaccent", 0x17B),
    ("zdotaccent", 0x17C),
    ("Nacute", 0x143),
    ("nacute", 0x144),
    ("Cacute", 0x106),
    ("cacute", 0x107),
    ("Gbreve", 0x11E),
    ("gbreve", 0x11F),
    ("Idotaccent", 0x130),
    ("Scedilla", 0x15E),
    ("scedilla", 0x15F),
    ("alpha", 0x3B1),
    ("beta", 0x3B2),
    ("gamma", 0x3B3),
    ("delta", 0x3B4),
    ("epsilon", 0x3B5),
    ("theta", 0x3B8),
    ("lambda", 0x3BB),
    ("sigma", 0x3C3),
    ("tau", 0x3C4),
    ("phi", 0x3C6),
    ("omega", 0x3C9),
    ("arrowright", 0x2192),
    ("arrowleft", 0x2190),
    ("arrowup", 0x2191),
    ("arrowdown", 0x2193),
    ("checkmark", 0x2713),
    ("periodcentered", 0x2219),
    ("middot", 0xB7),
    ("hyphensuperior", 0x2D),
    ("quoteleftreversed", 0x201B),
    ("figuredash", 0x2012),
    ("dieresiscase", 0xA8),
    ("commaaccent", 0x326),
    ("space", 0x20),
];

/// A glyph name's character.
pub fn unicode(name: &str) -> Option<u32> {
    let name = name.split('.').next().unwrap_or(name);
    if let Some(sid) = STANDARD_STRINGS[..96].iter().position(|&s| s == name) {
        return match sid {
            0 => None,
            8 => Some(0x2019),
            65 => Some(0x2018),
            s => Some(0x1F + s as u32),
        };
    }
    if let Some(&(_, u)) = NAMES.iter().find(|(n, _)| *n == name) {
        return Some(u);
    }
    let hexval = |s: &str| {
        (s.len() >= 4 && s.len() <= 6 && s.bytes().all(|c| c.is_ascii_hexdigit()))
            .then(|| u32::from_str_radix(s, 16).ok())
            .flatten()
    };
    if let Some(h) = name.strip_prefix("uni") {
        return hexval(&h[..h.len().min(4)]);
    }
    if let Some(h) = name.strip_prefix('u')
        && let Some(v) = hexval(h)
    {
        return Some(v);
    }
    // (`g65`, `cid65`, `a65`, `G41`: no saying)
    None
}

/// A glyph name's text: one character, or several (a ligature's
/// `f_f_i`, `uni00660069`, a name's parts).
pub fn text(name: &str) -> Option<String> {
    let base = name.split('.').next().unwrap_or(name);
    if let Some(h) = base.strip_prefix("uni")
        && h.len() > 4
        && h.len() % 4 == 0
        && h.bytes().all(|c| c.is_ascii_hexdigit())
    {
        return (0..h.len())
            .step_by(4)
            .map(|i| {
                u32::from_str_radix(&h[i..i + 4], 16)
                    .ok()
                    .and_then(char::from_u32)
            })
            .collect();
    }
    if base.contains('_') {
        let parts: Option<String> = base
            .split('_')
            .map(|p| unicode(p).and_then(char::from_u32))
            .collect();
        if parts.is_some() {
            return parts;
        }
    }
    unicode(name).and_then(char::from_u32).map(String::from)
}

/// The name of a character (the first that has it).
pub fn name_of(u: u32) -> Option<&'static str> {
    match u {
        0x2019 => return Some("quoteright"),
        0x2018 => return Some("quoteleft"),
        0x27 => return Some("quotesingle"),
        0x60 => return Some("grave"),
        0x20..=0x7E => return Some(STANDARD_STRINGS[(u - 0x1F) as usize]),
        _ => {}
    }
    NAMES.iter().find(|(_, c)| *c == u).map(|(n, _)| *n)
}

const WIN_HIGH: [u32; 32] = [
    0x20AC, 0x2022, 0x201A, 0x192, 0x201E, 0x2026, 0x2020, 0x2021, 0x2C6, 0x2030, 0x160, 0x2039,
    0x152, 0x2022, 0x17D, 0x2022, 0x2022, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014,
    0x2DC, 0x2122, 0x161, 0x203A, 0x153, 0x2022, 0x17E, 0x178,
];

const MAC_HIGH: [u32; 128] = [
    0xC4, 0xC5, 0xC7, 0xC9, 0xD1, 0xD6, 0xDC, 0xE1, 0xE0, 0xE2, 0xE4, 0xE3, 0xE5, 0xE7, 0xE9, 0xE8,
    0xEA, 0xEB, 0xED, 0xEC, 0xEE, 0xEF, 0xF1, 0xF3, 0xF2, 0xF4, 0xF6, 0xF5, 0xFA, 0xF9, 0xFB, 0xFC,
    0x2020, 0xB0, 0xA2, 0xA3, 0xA7, 0x2022, 0xB6, 0xDF, 0xAE, 0xA9, 0x2122, 0xB4, 0xA8, 0x2260,
    0xC6, 0xD8, 0x221E, 0xB1, 0x2264, 0x2265, 0xA5, 0xB5, 0x2202, 0x2211, 0x220F, 0x3C0, 0x222B,
    0xAA, 0xBA, 0x3A9, 0xE6, 0xF8, 0xBF, 0xA1, 0xAC, 0x221A, 0x192, 0x2248, 0x2206, 0xAB, 0xBB,
    0x2026, 0xA0, 0xC0, 0xC3, 0xD5, 0x152, 0x153, 0x2013, 0x2014, 0x201C, 0x201D, 0x2018, 0x2019,
    0xF7, 0x25CA, 0xFF, 0x178, 0x2044, 0xA4, 0x2039, 0x203A, 0xFB01, 0xFB02, 0x2021, 0xB7, 0x201A,
    0x201E, 0x2030, 0xC2, 0xCA, 0xC1, 0xCB, 0xC8, 0xCD, 0xCE, 0xCF, 0xCC, 0xD3, 0xD4, 0xF8FF, 0xD2,
    0xDA, 0xDB, 0xD9, 0x131, 0x2C6, 0x2DC, 0xAF, 0x2D8, 0x2D9, 0x2DA, 0xB8, 0x2DD, 0x2DB, 0x2C7,
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Base {
    Standard,
    WinAnsi,
    MacRoman,
    MacExpert,
}

pub fn base(name: &str) -> Option<Base> {
    match name {
        "StandardEncoding" => Some(Base::Standard),
        "WinAnsiEncoding" => Some(Base::WinAnsi),
        "MacRomanEncoding" => Some(Base::MacRoman),
        "MacExpertEncoding" => Some(Base::MacExpert),
        _ => None,
    }
}

/// A code's character in an encoding.
fn char_of(b: Base, c: u8) -> Option<u32> {
    match b {
        Base::Standard | Base::MacExpert => {
            let sid = STANDARD_ENCODING[c as usize];
            (sid != 0)
                .then(|| unicode(STANDARD_STRINGS[sid as usize]))
                .flatten()
        }
        Base::WinAnsi => match c {
            0x20..=0x7E => Some(c as u32),
            0x7F => Some(0x2022),
            0x80..=0x9F => Some(WIN_HIGH[(c - 0x80) as usize]),
            0xA0 => Some(0x20),
            0xAD => Some(0x2D),
            0xA1..=0xFF => Some(c as u32),
            _ => None,
        },
        Base::MacRoman => match c {
            0x20..=0x7E => Some(c as u32),
            0x80..=0xFF => Some(MAC_HIGH[(c - 0x80) as usize]),
            _ => None,
        },
    }
}

/// An encoding's names, one a code.
pub fn names(b: Base) -> Vec<Option<String>> {
    (0..=255u8)
        .map(|c| match b {
            Base::Standard | Base::MacExpert => {
                let sid = STANDARD_ENCODING[c as usize];
                (sid != 0).then(|| STANDARD_STRINGS[sid as usize].to_owned())
            }
            _ => match (b, c) {
                // (as the tables in Annex D name them)
                (Base::WinAnsi, 0xA0) => Some("space".to_owned()),
                (Base::WinAnsi, 0xAD) => Some("hyphen".to_owned()),
                _ => char_of(b, c).and_then(name_of).map(str::to_owned),
            },
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_characters_meet() {
        assert_eq!(unicode("A"), Some(0x41));
        assert_eq!(unicode("quoteright"), Some(0x2019));
        assert_eq!(unicode("uni20AC"), Some(0x20AC));
        assert_eq!(unicode("eacute.sc"), Some(0xE9));
        let win = names(Base::WinAnsi);
        assert_eq!(win[0x80].as_deref(), Some("Euro"));
        assert_eq!(win[0xE9].as_deref(), Some("eacute"));
        assert_eq!(win[0x27].as_deref(), Some("quotesingle"));
        let mac = names(Base::MacRoman);
        assert_eq!(mac[0xA5].as_deref(), Some("bullet"));
        let std = names(Base::Standard);
        assert_eq!(std[0x27].as_deref(), Some("quoteright"));
    }
}
