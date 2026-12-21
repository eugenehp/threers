//! The standard security handler (§7.6): files encrypted with an empty
//! user password (most are: their permissions are what's set), RC4 and
//! AES-128 (revisions 2–4) and AES-256 (5 and 6) — with the MD5, SHA-2,
//! RC4 and AES they need.

use crate::object::{Dict, Obj};

#[derive(Clone, Copy, PartialEq, Debug)]
enum Method {
    None,
    Rc4,
    Aes,
}

pub struct Crypt {
    key: Vec<u8>,
    /// Revision 5 and up: the file's key for every object, as is.
    v5: bool,
    streams: Method,
    strings: Method,
}

const PAD: [u8; 32] = [
    0x28, 0xBF, 0x4E, 0x5E, 0x4E, 0x75, 0x8A, 0x41, 0x64, 0x00, 0x4E, 0x56, 0xFF, 0xFA, 0x01, 0x08,
    0x2E, 0x2E, 0x00, 0xB6, 0xD0, 0x68, 0x3E, 0x80, 0x2F, 0x0C, 0xA9, 0xFE, 0x64, 0x53, 0x69, 0x7A,
];

impl Crypt {
    /// Whether an `/Encrypt` dictionary is one this reads.
    pub fn supported(e: &Dict) -> bool {
        e.name("Filter") == Some("Standard")
    }

    /// The handler for an `/Encrypt` dictionary (resolved) and the file's
    /// first ID; `None` where `password` (the user's or the owner's; empty
    /// for none) doesn't open it.
    pub fn new(e: &Dict, id0: &[u8], password: &[u8]) -> Option<Crypt> {
        if e.name("Filter") != Some("Standard") {
            return None;
        }
        let num = |k: &str| e.get(k).and_then(Obj::as_i64);
        let (v, r) = (num("V").unwrap_or(0), num("R").unwrap_or(2));
        let o = e.get("O").and_then(Obj::as_str).unwrap_or(&[]).to_vec();
        let u = e.get("U").and_then(Obj::as_str).unwrap_or(&[]).to_vec();
        let p = num("P").unwrap_or(0) as i32;
        // the crypt filters named for streams and strings
        let method = |which: &str| -> Method {
            if v < 4 {
                return Method::Rc4;
            }
            let name = e.name(which).unwrap_or("Identity");
            if name == "Identity" {
                return Method::None;
            }
            let cfm = e
                .get("CF")
                .and_then(Obj::as_dict)
                .and_then(|cf| cf.get(name))
                .and_then(Obj::as_dict)
                .and_then(|f| f.name("CFM"))
                .unwrap_or("None");
            match cfm {
                "V2" => Method::Rc4,
                "AESV2" | "AESV3" => Method::Aes,
                _ => Method::None,
            }
        };
        let (streams, strings) = (method("StmF"), method("StrF"));
        if r >= 5 {
            if u.len() < 48 {
                return None;
            }
            let pw = &password[..password.len().min(127)];
            let hash = |salt: &[u8], udata: &[u8]| {
                if r == 5 {
                    sha256(&[pw, salt, udata].concat()).to_vec()
                } else {
                    hash_2b(pw, salt, udata)
                }
            };
            let (ue, oe) = (
                e.get("UE").and_then(Obj::as_str).unwrap_or(&[]),
                e.get("OE").and_then(Obj::as_str).unwrap_or(&[]),
            );
            // the user's password, else the owner's
            let ik = if hash(&u[32..40], &[])[..32] == u[..32] && ue.len() >= 32 {
                aes_cbc_decrypt(&hash(&u[40..48], &[])[..32], &[0; 16], &ue[..32], false)
            } else if o.len() >= 48 && hash(&o[32..40], &u[..48])[..32] == o[..32] && oe.len() >= 32
            {
                aes_cbc_decrypt(
                    &hash(&o[40..48], &u[..48])[..32],
                    &[0; 16],
                    &oe[..32],
                    false,
                )
            } else {
                None
            };
            return ik.map(|key| Crypt {
                key,
                v5: true,
                streams,
                strings,
            });
        }
        let n = if r == 2 {
            5
        } else {
            (num("Length").unwrap_or(40) / 8).clamp(5, 16) as usize
        };
        let padded =
            |pw: &[u8]| -> Vec<u8> { pw.iter().chain(PAD.iter()).take(32).copied().collect() };
        // the file's key from a user password (algorithm 2)
        let key_of = |user: &[u8]| -> Vec<u8> {
            let mut input = padded(user);
            input.extend_from_slice(&o[..o.len().min(32)]);
            input.extend_from_slice(&p.to_le_bytes());
            input.extend_from_slice(id0);
            if r >= 4 && e.get("EncryptMetadata").and_then(Obj::as_bool) == Some(false) {
                input.extend_from_slice(&[0xFF; 4]);
            }
            let mut key = md5(&input).to_vec();
            if r >= 3 {
                for _ in 0..50 {
                    key = md5(&key[..n]).to_vec();
                }
            }
            key.truncate(n);
            key
        };
        // whether a key opens it (algorithms 4 and 5)
        let opens = |key: &[u8]| {
            if r == 2 {
                rc4(key, &PAD) == u.get(..32).unwrap_or(&[])
            } else {
                let mut x = md5(&[&PAD[..], id0].concat()).to_vec();
                x = rc4(key, &x);
                for i in 1..=19u8 {
                    let k: Vec<u8> = key.iter().map(|b| b ^ i).collect();
                    x = rc4(&k, &x);
                }
                u.len() >= 16 && x[..16] == u[..16]
            }
        };
        let key = key_of(password);
        if opens(&key) {
            return Some(Crypt {
                key,
                v5: false,
                streams,
                strings,
            });
        }
        // the owner's password: the user's in O, decrypted with it (algorithm 7)
        let mut k = md5(&padded(password)).to_vec();
        if r >= 3 {
            for _ in 0..50 {
                k = md5(&k).to_vec();
            }
        }
        k.truncate(n);
        let mut user = o[..o.len().min(32)].to_vec();
        if r == 2 {
            user = rc4(&k, &user);
        } else {
            for i in (0..=19u8).rev() {
                let ki: Vec<u8> = k.iter().map(|b| b ^ i).collect();
                user = rc4(&ki, &user);
            }
        }
        let key = key_of(&user);
        opens(&key).then_some(Crypt {
            key,
            v5: false,
            streams,
            strings,
        })
    }

    fn object_key(&self, num: u32, generation: u16, aes: bool) -> Vec<u8> {
        if self.v5 {
            return self.key.clone();
        }
        let mut k = self.key.clone();
        k.extend_from_slice(&num.to_le_bytes()[..3]);
        k.extend_from_slice(&generation.to_le_bytes());
        if aes {
            k.extend_from_slice(b"sAlT");
        }
        let n = (self.key.len() + 5).min(16);
        md5(&k)[..n].to_vec()
    }

    fn decrypt(&self, m: Method, num: u32, generation: u16, data: &[u8]) -> Vec<u8> {
        match m {
            Method::None => data.to_vec(),
            Method::Rc4 => rc4(&self.object_key(num, generation, false), data),
            Method::Aes => {
                if data.len() < 16 {
                    return Vec::new();
                }
                let k = self.object_key(num, generation, true);
                aes_cbc_decrypt(&k, &data[..16], &data[16..], true).unwrap_or_default()
            }
        }
    }

    pub fn stream(&self, num: u32, generation: u16, data: &[u8]) -> Vec<u8> {
        self.decrypt(self.streams, num, generation, data)
    }

    /// Every string in an object, decrypted.
    pub fn strings(&self, num: u32, generation: u16, o: &mut Obj) {
        match o {
            Obj::Str(s) => *s = self.decrypt(self.strings, num, generation, s),
            Obj::Array(a) => a.iter_mut().for_each(|x| self.strings(num, generation, x)),
            Obj::Dict(d) => {
                d.0.iter_mut()
                    .for_each(|(_, x)| self.strings(num, generation, x))
            }
            Obj::Stream(s) => s
                .dict
                .0
                .iter_mut()
                .for_each(|(_, x)| self.strings(num, generation, x)),
            _ => {}
        }
    }
}

/// Algorithm 2.B (revision 6): the password's hash.
fn hash_2b(pw: &[u8], salt: &[u8], udata: &[u8]) -> Vec<u8> {
    let mut k = sha256(&[pw, salt, udata].concat()).to_vec();
    let mut i = 0u32;
    loop {
        let k1: Vec<u8> = [pw, &k, udata].concat().repeat(64);
        let e = aes_cbc_encrypt_raw(&k[..16], &k[16..32], &k1);
        let m = e[..16].iter().map(|&b| b as u32).sum::<u32>() % 3;
        k = match m {
            0 => sha256(&e).to_vec(),
            1 => sha512(&e, true).to_vec(),
            _ => sha512(&e, false).to_vec(),
        };
        i += 1;
        if i >= 64 && (*e.last().unwrap() as u32) <= i - 32 {
            break;
        }
    }
    k.truncate(32);
    k
}

pub fn rc4(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut s: [u8; 256] = std::array::from_fn(|i| i as u8);
    let mut j = 0u8;
    for i in 0..256 {
        j = j.wrapping_add(s[i]).wrapping_add(key[i % key.len().max(1)]);
        s.swap(i, j as usize);
    }
    let (mut i, mut j) = (0u8, 0u8);
    data.iter()
        .map(|&b| {
            i = i.wrapping_add(1);
            j = j.wrapping_add(s[i as usize]);
            s.swap(i as usize, j as usize);
            b ^ s[s[i as usize].wrapping_add(s[j as usize]) as usize]
        })
        .collect()
}

pub fn md5(data: &[u8]) -> [u8; 16] {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5,
        9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10,
        15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    let k: [u32; 64] =
        std::array::from_fn(|i| ((i as f64 + 1.0).sin().abs() * 4294967296.0) as u32);
    let mut h: [u32; 4] = [0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476];
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&((data.len() as u64).wrapping_mul(8)).to_le_bytes());
    for chunk in msg.as_chunks::<64>().0 {
        let m: [u32; 16] = std::array::from_fn(|i| {
            u32::from_le_bytes([
                chunk[4 * i],
                chunk[4 * i + 1],
                chunk[4 * i + 2],
                chunk[4 * i + 3],
            ])
        });
        let [mut a, mut b, mut c, mut d] = h;
        for i in 0..64 {
            let (f, g) = match i / 16 {
                0 => ((b & c) | (!b & d), i),
                1 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                2 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), (7 * i) % 16),
            };
            let t = d;
            d = c;
            c = b;
            b = b.wrapping_add(
                a.wrapping_add(f)
                    .wrapping_add(k[i])
                    .wrapping_add(m[g])
                    .rotate_left(S[i]),
            );
            a = t;
        }
        for (x, y) in h.iter_mut().zip([a, b, c, d]) {
            *x = x.wrapping_add(y);
        }
    }
    let mut out = [0u8; 16];
    for (i, v) in h.iter().enumerate() {
        out[4 * i..4 * i + 4].copy_from_slice(&v.to_le_bytes());
    }
    out
}

pub fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&((data.len() as u64) * 8).to_be_bytes());
    for chunk in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[4 * i],
                chunk[4 * i + 1],
                chunk[4 * i + 2],
                chunk[4 * i + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let mut v = h;
        for i in 0..64 {
            let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
            let ch = (v[4] & v[5]) ^ (!v[4] & v[6]);
            let t1 = v[7]
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
            let maj = (v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]);
            let t2 = s0.wrapping_add(maj);
            v = [
                t1.wrapping_add(t2),
                v[0],
                v[1],
                v[2],
                v[3].wrapping_add(t1),
                v[4],
                v[5],
                v[6],
            ];
        }
        for (x, y) in h.iter_mut().zip(v) {
            *x = x.wrapping_add(y);
        }
    }
    let mut out = [0u8; 32];
    for (i, x) in h.iter().enumerate() {
        out[4 * i..4 * i + 4].copy_from_slice(&x.to_be_bytes());
    }
    out
}

/// SHA-384 (`short`) or SHA-512.
pub fn sha512(data: &[u8], short: bool) -> Vec<u8> {
    const K: [u64; 80] = [
        0x428a2f98d728ae22,
        0x7137449123ef65cd,
        0xb5c0fbcfec4d3b2f,
        0xe9b5dba58189dbbc,
        0x3956c25bf348b538,
        0x59f111f1b605d019,
        0x923f82a4af194f9b,
        0xab1c5ed5da6d8118,
        0xd807aa98a3030242,
        0x12835b0145706fbe,
        0x243185be4ee4b28c,
        0x550c7dc3d5ffb4e2,
        0x72be5d74f27b896f,
        0x80deb1fe3b1696b1,
        0x9bdc06a725c71235,
        0xc19bf174cf692694,
        0xe49b69c19ef14ad2,
        0xefbe4786384f25e3,
        0x0fc19dc68b8cd5b5,
        0x240ca1cc77ac9c65,
        0x2de92c6f592b0275,
        0x4a7484aa6ea6e483,
        0x5cb0a9dcbd41fbd4,
        0x76f988da831153b5,
        0x983e5152ee66dfab,
        0xa831c66d2db43210,
        0xb00327c898fb213f,
        0xbf597fc7beef0ee4,
        0xc6e00bf33da88fc2,
        0xd5a79147930aa725,
        0x06ca6351e003826f,
        0x142929670a0e6e70,
        0x27b70a8546d22ffc,
        0x2e1b21385c26c926,
        0x4d2c6dfc5ac42aed,
        0x53380d139d95b3df,
        0x650a73548baf63de,
        0x766a0abb3c77b2a8,
        0x81c2c92e47edaee6,
        0x92722c851482353b,
        0xa2bfe8a14cf10364,
        0xa81a664bbc423001,
        0xc24b8b70d0f89791,
        0xc76c51a30654be30,
        0xd192e819d6ef5218,
        0xd69906245565a910,
        0xf40e35855771202a,
        0x106aa07032bbd1b8,
        0x19a4c116b8d2d0c8,
        0x1e376c085141ab53,
        0x2748774cdf8eeb99,
        0x34b0bcb5e19b48a8,
        0x391c0cb3c5c95a63,
        0x4ed8aa4ae3418acb,
        0x5b9cca4f7763e373,
        0x682e6ff3d6b2b8a3,
        0x748f82ee5defb2fc,
        0x78a5636f43172f60,
        0x84c87814a1f0ab72,
        0x8cc702081a6439ec,
        0x90befffa23631e28,
        0xa4506cebde82bde9,
        0xbef9a3f7b2c67915,
        0xc67178f2e372532b,
        0xca273eceea26619c,
        0xd186b8c721c0c207,
        0xeada7dd6cde0eb1e,
        0xf57d4f7fee6ed178,
        0x06f067aa72176fba,
        0x0a637dc5a2c898a6,
        0x113f9804bef90dae,
        0x1b710b35131c471b,
        0x28db77f523047d84,
        0x32caab7b40c72493,
        0x3c9ebe0a15c9bebc,
        0x431d67c49c100d4c,
        0x4cc5d4becb3e42b6,
        0x597f299cfc657e2a,
        0x5fcb6fab3ad6faec,
        0x6c44198c4a475817,
    ];
    let mut h: [u64; 8] = if short {
        [
            0xcbbb9d5dc1059ed8,
            0x629a292a367cd507,
            0x9159015a3070dd17,
            0x152fecd8f70e5939,
            0x67332667ffc00b31,
            0x8eb44a8768581511,
            0xdb0c2e0d64f98fa7,
            0x47b5481dbefa4fa4,
        ]
    } else {
        [
            0x6a09e667f3bcc908,
            0xbb67ae8584caa73b,
            0x3c6ef372fe94f82b,
            0xa54ff53a5f1d36f1,
            0x510e527fade682d1,
            0x9b05688c2b3e6c1f,
            0x1f83d9abfb41bd6b,
            0x5be0cd19137e2179,
        ]
    };
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 128 != 112 {
        msg.push(0);
    }
    msg.extend_from_slice(&((data.len() as u128) * 8).to_be_bytes());
    for chunk in msg.as_chunks::<128>().0 {
        let mut w = [0u64; 80];
        for i in 0..16 {
            w[i] = u64::from_be_bytes(chunk[8 * i..8 * i + 8].try_into().unwrap());
        }
        for i in 16..80 {
            let s0 = w[i - 15].rotate_right(1) ^ w[i - 15].rotate_right(8) ^ (w[i - 15] >> 7);
            let s1 = w[i - 2].rotate_right(19) ^ w[i - 2].rotate_right(61) ^ (w[i - 2] >> 6);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let mut v = h;
        for i in 0..80 {
            let s1 = v[4].rotate_right(14) ^ v[4].rotate_right(18) ^ v[4].rotate_right(41);
            let ch = (v[4] & v[5]) ^ (!v[4] & v[6]);
            let t1 = v[7]
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = v[0].rotate_right(28) ^ v[0].rotate_right(34) ^ v[0].rotate_right(39);
            let maj = (v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]);
            v = [
                t1.wrapping_add(s0.wrapping_add(maj)),
                v[0],
                v[1],
                v[2],
                v[3].wrapping_add(t1),
                v[4],
                v[5],
                v[6],
            ];
        }
        for (x, y) in h.iter_mut().zip(v) {
            *x = x.wrapping_add(y);
        }
    }
    let out: Vec<u8> = h.iter().flat_map(|x| x.to_be_bytes()).collect();
    out[..if short { 48 } else { 64 }].to_vec()
}

// --- AES ---------------------------------------------------------------------

fn sboxes() -> ([u8; 256], [u8; 256]) {
    let mut sbox = [0u8; 256];
    let mut inv = [0u8; 256];
    let (mut p, mut q) = (1u8, 1u8);
    loop {
        // p ×3, q ÷3 in GF(2^8)
        p = p ^ (p << 1) ^ if p & 0x80 != 0 { 0x1B } else { 0 };
        q ^= q << 1;
        q ^= q << 2;
        q ^= q << 4;
        if q & 0x80 != 0 {
            q ^= 0x09;
        }
        let x =
            q ^ q.rotate_left(1) ^ q.rotate_left(2) ^ q.rotate_left(3) ^ q.rotate_left(4) ^ 0x63;
        sbox[p as usize] = x;
        inv[x as usize] = p;
        if p == 1 {
            break;
        }
    }
    sbox[0] = 0x63;
    inv[0x63] = 0;
    (sbox, inv)
}

fn xtime(x: u8) -> u8 {
    (x << 1) ^ if x & 0x80 != 0 { 0x1B } else { 0 }
}

fn gmul(mut a: u8, mut b: u8) -> u8 {
    let mut p = 0;
    while b != 0 {
        if b & 1 != 0 {
            p ^= a;
        }
        a = xtime(a);
        b >>= 1;
    }
    p
}

/// Round keys, 16 bytes each, for a 16- or 32-byte key.
fn expand(key: &[u8], sbox: &[u8; 256]) -> Vec<[u8; 16]> {
    let nk = key.len() / 4;
    let nr = nk + 6;
    let mut w: Vec<[u8; 4]> = key
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| [c[0], c[1], c[2], c[3]])
        .collect();
    let mut rcon = 1u8;
    for i in nk..4 * (nr + 1) {
        let mut t = w[i - 1];
        if i % nk == 0 {
            t = [
                sbox[t[1] as usize] ^ rcon,
                sbox[t[2] as usize],
                sbox[t[3] as usize],
                sbox[t[0] as usize],
            ];
            rcon = xtime(rcon);
        } else if nk > 6 && i % nk == 4 {
            t = t.map(|b| sbox[b as usize]);
        }
        let prev = w[i - nk];
        w.push([
            prev[0] ^ t[0],
            prev[1] ^ t[1],
            prev[2] ^ t[2],
            prev[3] ^ t[3],
        ]);
    }
    w.as_chunks::<4>()
        .0
        .iter()
        .map(|c| std::array::from_fn(|i| c[i / 4][i % 4]))
        .collect()
}

fn encrypt_block(b: &mut [u8; 16], rk: &[[u8; 16]], sbox: &[u8; 256]) {
    let nr = rk.len() - 1;
    for i in 0..16 {
        b[i] ^= rk[0][i];
    }
    // the rounds as FIPS 197 numbers them, `rk[r]` each
    #[allow(clippy::needless_range_loop)]
    for r in 1..=nr {
        for x in b.iter_mut() {
            *x = sbox[*x as usize];
        }
        let s = *b;
        for c in 0..4 {
            for row in 0..4 {
                b[c * 4 + row] = s[((c + row) % 4) * 4 + row];
            }
        }
        if r != nr {
            for c in 0..4 {
                let a = [b[c * 4], b[c * 4 + 1], b[c * 4 + 2], b[c * 4 + 3]];
                b[c * 4] = xtime(a[0]) ^ xtime(a[1]) ^ a[1] ^ a[2] ^ a[3];
                b[c * 4 + 1] = a[0] ^ xtime(a[1]) ^ xtime(a[2]) ^ a[2] ^ a[3];
                b[c * 4 + 2] = a[0] ^ a[1] ^ xtime(a[2]) ^ xtime(a[3]) ^ a[3];
                b[c * 4 + 3] = xtime(a[0]) ^ a[0] ^ a[1] ^ a[2] ^ xtime(a[3]);
            }
        }
        for i in 0..16 {
            b[i] ^= rk[r][i];
        }
    }
}

fn decrypt_block(b: &mut [u8; 16], rk: &[[u8; 16]], inv: &[u8; 256]) {
    let nr = rk.len() - 1;
    for i in 0..16 {
        b[i] ^= rk[nr][i];
    }
    for r in (0..nr).rev() {
        let s = *b;
        for c in 0..4 {
            for row in 0..4 {
                b[((c + row) % 4) * 4 + row] = s[c * 4 + row];
            }
        }
        for x in b.iter_mut() {
            *x = inv[*x as usize];
        }
        for i in 0..16 {
            b[i] ^= rk[r][i];
        }
        if r != 0 {
            for c in 0..4 {
                let a = [b[c * 4], b[c * 4 + 1], b[c * 4 + 2], b[c * 4 + 3]];
                b[c * 4] = gmul(a[0], 14) ^ gmul(a[1], 11) ^ gmul(a[2], 13) ^ gmul(a[3], 9);
                b[c * 4 + 1] = gmul(a[0], 9) ^ gmul(a[1], 14) ^ gmul(a[2], 11) ^ gmul(a[3], 13);
                b[c * 4 + 2] = gmul(a[0], 13) ^ gmul(a[1], 9) ^ gmul(a[2], 14) ^ gmul(a[3], 11);
                b[c * 4 + 3] = gmul(a[0], 11) ^ gmul(a[1], 13) ^ gmul(a[2], 9) ^ gmul(a[3], 14);
            }
        }
    }
}

/// AES-CBC decrypted (`unpad`: its PKCS #7 padding taken off).
pub fn aes_cbc_decrypt(key: &[u8], iv: &[u8], data: &[u8], unpad: bool) -> Option<Vec<u8>> {
    if !matches!(key.len(), 16 | 32) || iv.len() < 16 {
        return None;
    }
    let (sbox, inv) = sboxes();
    let rk = expand(key, &sbox);
    let mut prev: [u8; 16] = iv[..16].try_into().ok()?;
    let mut out = Vec::with_capacity(data.len());
    for c in data.as_chunks::<16>().0 {
        let mut b: [u8; 16] = *c;
        decrypt_block(&mut b, &rk, &inv);
        for i in 0..16 {
            b[i] ^= prev[i];
        }
        prev.copy_from_slice(c);
        out.extend_from_slice(&b);
    }
    if unpad
        && let Some(&n) = out.last()
        && (1..=16).contains(&n)
        && out.len() >= n as usize
    {
        out.truncate(out.len() - n as usize);
    }
    Some(out)
}

/// AES-128-CBC encrypted, no padding (whole blocks).
fn aes_cbc_encrypt_raw(key: &[u8], iv: &[u8], data: &[u8]) -> Vec<u8> {
    let (sbox, _) = sboxes();
    let rk = expand(key, &sbox);
    let mut prev: [u8; 16] = iv[..16].try_into().unwrap();
    let mut out = Vec::with_capacity(data.len());
    for c in data.as_chunks::<16>().0 {
        let mut b: [u8; 16] = std::array::from_fn(|i| c[i] ^ prev[i]);
        encrypt_block(&mut b, &rk, &sbox);
        prev = b;
        out.extend_from_slice(&b);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn the_hashes_match_their_test_vectors() {
        assert_eq!(
            md5(b"abc").to_vec(),
            hex("900150983cd24fb0d6963f7d28e17f72")
        );
        assert_eq!(
            sha256(b"abc").to_vec(),
            hex("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
        );
        assert_eq!(sha512(b"abc", true), hex("cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7"));
        assert_eq!(
            &sha512(b"abc", false)[..16],
            &hex("ddaf35a193617abacc417349ae204131")[..]
        );
        assert_eq!(rc4(b"Key", b"Plaintext"), hex("bbf316e8d940af0ad3"));
    }

    #[test]
    fn aes_matches_fips_197() {
        let (sbox, inv) = sboxes();
        let pt: [u8; 16] = hex("00112233445566778899aabbccddeeff").try_into().unwrap();
        for (key, ct) in [
            (
                "000102030405060708090a0b0c0d0e0f",
                "69c4e0d86a7b0430d8cdb78070b4c55a",
            ),
            (
                "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f",
                "8ea2b7ca516745bfeafc49904b496089",
            ),
        ] {
            let rk = expand(&hex(key), &sbox);
            let mut b = pt;
            encrypt_block(&mut b, &rk, &sbox);
            assert_eq!(b.to_vec(), hex(ct));
            decrypt_block(&mut b, &rk, &inv);
            assert_eq!(b, pt);
        }
    }
}
