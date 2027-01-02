//! A line that nobody can listen in on, between people who are known by
//! their keys.
//!
//! The keys are agreed as the Noise protocol has it
//! (`Noise_XXpsk3_25519_ChaChaPoly_SHA256`, by the `snow` crate): each side
//! shows the other its own key, hidden from anyone else, and both have to
//! know the word. What is sent after that is encrypted, and a piece that was
//! changed, left out or sent again on the way is refused.

use super::CadError;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;

/// What both sides say first, so that a line that is sealed is not taken
/// for one that is not.
#[cfg(feature = "sealed")]
const HELLO: &[u8] = b"threers sealed 1\n";
/// The most that goes in one piece, which the protocol limits to 65535 with
/// its 16 of check.
const PIECE: usize = 60_000;

fn fail<T>(m: impl Into<String>) -> Result<T, CadError> {
    Err(CadError(m.into()))
}

fn io(e: std::io::Error) -> CadError {
    CadError(e.to_string())
}

#[cfg(feature = "sealed")]
mod keys {
    use super::{fail, io, CadError, HELLO};
    use sha2::{Digest, Sha256};
    use snow::params::{DHChoice, NoiseParams};
    use snow::resolvers::{CryptoResolver, DefaultResolver};
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpStream;

    const PROTOCOL: &str = "Noise_XXpsk3_25519_ChaChaPoly_SHA256";
    const ABOUT: &[u8] = b"threers meeting 1";

    fn no(e: snow::Error) -> CadError {
        CadError(format!("the line could not be sealed: {e}"))
    }

    fn params() -> Result<NoiseParams, CadError> {
        PROTOCOL.parse().map_err(no)
    }

    /// Who one is on a sealed line: a key of two halves. The public half is
    /// what others know one by, and the secret half is what proves it.
    ///
    /// ```
    /// use threers::cad::Identity;
    ///
    /// let ann = Identity::new()?;
    /// // Kept in a file that nobody else reads, she is the same next time.
    /// let again = Identity::from_secret(ann.secret())?;
    /// assert_eq!(again.public(), ann.public());
    /// assert_eq!(ann.name().len(), 64);
    /// # Ok::<(), threers::cad::CadError>(())
    /// ```
    #[derive(Clone, PartialEq, Eq)]
    pub struct Identity {
        secret: [u8; 32],
        public: [u8; 32],
    }

    impl std::fmt::Debug for Identity {
        /// The public half alone.
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "Identity({})", self.name())
        }
    }

    impl Identity {
        /// A new one, from the system's random numbers.
        pub fn new() -> Result<Identity, CadError> {
            let pair = snow::Builder::new(params()?)
                .generate_keypair()
                .map_err(no)?;
            match (pair.private.try_into(), pair.public.try_into()) {
                (Ok(secret), Ok(public)) => Ok(Identity { secret, public }),
                _ => fail("a key is not 32 bytes long"),
            }
        }

        /// The one with this secret half: see [`secret`](Self::secret).
        pub fn from_secret(secret: [u8; 32]) -> Result<Identity, CadError> {
            let curve = DefaultResolver.resolve_dh(&DHChoice::Curve25519);
            let Some(mut curve) = curve else {
                return fail("there is no Curve25519 here");
            };
            curve.set(&secret);
            match curve.pubkey().try_into() {
                Ok(public) => Ok(Identity { secret, public }),
                Err(_) => fail("a key is not 32 bytes long"),
            }
        }

        /// The half to keep to oneself. Whoever has it is this one.
        pub fn secret(&self) -> [u8; 32] {
            self.secret
        }

        /// The half to give to others.
        pub fn public(&self) -> [u8; 32] {
            self.public
        }

        /// The public half as 64 letters, to read out or to paste.
        pub fn name(&self) -> String {
            self.public.iter().map(|b| format!("{b:02x}")).collect()
        }

        /// The public half from its 64 letters.
        pub fn named(name: &str) -> Result<[u8; 32], CadError> {
            let name = name.trim();
            let mut out = [0u8; 32];
            if name.len() != 64 || !name.is_ascii() {
                return fail("a key's name is 64 letters, 0 to 9 and a to f");
            }
            for (o, pair) in out.iter_mut().zip(name.as_bytes().chunks(2)) {
                let pair = std::str::from_utf8(pair).unwrap_or("");
                *o = u8::from_str_radix(pair, 16).map_err(|_| {
                    CadError("a key's name is 64 letters, 0 to 9 and a to f".into())
                })?;
            }
            Ok(out)
        }
    }

    /// The keys of a line once they are agreed.
    pub struct Cipher {
        state: snow::StatelessTransportState,
        peer: [u8; 32],
    }

    impl Cipher {
        /// Whose key is at the other end.
        pub fn peer(&self) -> [u8; 32] {
            self.peer
        }

        pub fn seal(&self, n: u64, plain: &[u8], out: &mut Vec<u8>) -> Result<(), CadError> {
            let at = out.len();
            out.resize(at + plain.len() + 16, 0);
            let wrote = self.state.write_message(n, plain, &mut out[at..]);
            out.truncate(at + wrote.map_err(no)?);
            Ok(())
        }

        pub fn open(&self, n: u64, sealed: &[u8]) -> Result<Vec<u8>, CadError> {
            let mut out = vec![0; sealed.len()];
            let read = self.state.read_message(n, sealed, &mut out);
            let Ok(read) = read else {
                return fail("what came on the sealed line was not what was sent");
            };
            out.truncate(read);
            Ok(out)
        }
    }

    fn send(out: &mut TcpStream, piece: &[u8]) -> Result<(), CadError> {
        let mut all = (piece.len() as u16).to_be_bytes().to_vec();
        all.extend_from_slice(piece);
        out.write_all(&all).map_err(io)
    }

    fn take(from: &mut BufReader<TcpStream>) -> Result<Vec<u8>, CadError> {
        let mut long = [0u8; 2];
        from.read_exact(&mut long).map_err(io)?;
        let mut piece = vec![0; usize::from(u16::from_be_bytes(long))];
        from.read_exact(&mut piece).map_err(io)?;
        Ok(piece)
    }

    fn first(from: &mut BufReader<TcpStream>) -> Result<Vec<u8>, CadError> {
        let mut said = Vec::new();
        from.by_ref()
            .take(1 << 16)
            .read_until(b'\n', &mut said)
            .map_err(io)?;
        Ok(said)
    }

    fn start<'a>(word: &'a [u8; 32], me: &'a Identity) -> Result<snow::Builder<'a>, CadError> {
        snow::Builder::new(params()?)
            .local_private_key(&me.secret)
            .and_then(|b| b.psk(3, word))
            .and_then(|b| b.prologue(ABOUT))
            .map_err(no)
    }

    /// The word as a key: both sides have to have the same.
    fn key(word: &str) -> [u8; 32] {
        let mut h = Sha256::new();
        h.update(ABOUT);
        h.update([0]);
        h.update(word.as_bytes());
        h.finalize().into()
    }

    fn done(state: snow::HandshakeState) -> Result<Cipher, CadError> {
        let peer = state.get_remote_static().and_then(|k| k.try_into().ok());
        let Some(peer) = peer else {
            return fail("the other side showed no key");
        };
        let state = state.into_stateless_transport_mode().map_err(no)?;
        Ok(Cipher { state, peer })
    }

    /// The side that is called: agrees the keys with who calls.
    pub fn answer(
        from: &mut BufReader<TcpStream>,
        out: &mut TcpStream,
        word: &str,
        me: &Identity,
    ) -> Result<Cipher, CadError> {
        if first(from)? != HELLO {
            let no = "{\"no\":\"lines are sealed here: join_sealed\"}\n";
            let _ = out.write_all(no.as_bytes());
            return fail("a line that is not sealed");
        }
        out.write_all(HELLO).map_err(io)?;
        let word = key(word);
        let mut state = start(&word, me)?.build_responder().map_err(no)?;
        let mut room = vec![0; 1024];
        state.read_message(&take(from)?, &mut room).map_err(no)?;
        let n = state.write_message(&[], &mut room).map_err(no)?;
        send(out, &room[..n])?;
        // Here it fails for who does not know the word.
        state.read_message(&take(from)?, &mut room).map_err(no)?;
        done(state)
    }

    /// The side that calls. With `host`, only that one is spoken to.
    pub fn call(
        from: &mut BufReader<TcpStream>,
        out: &mut TcpStream,
        word: &str,
        me: &Identity,
        host: Option<[u8; 32]>,
    ) -> Result<Cipher, CadError> {
        out.write_all(HELLO).map_err(io)?;
        if first(from)? != HELLO {
            return fail("the host there does not seal its lines: join it, not join_sealed");
        }
        let word = key(word);
        let mut state = start(&word, me)?.build_initiator().map_err(no)?;
        let mut room = vec![0; 1024];
        let n = state.write_message(&[], &mut room).map_err(no)?;
        send(out, &room[..n])?;
        let theirs = take(from)?;
        state.read_message(&theirs, &mut room).map_err(no)?;
        let shown = state.get_remote_static().map(<[u8]>::to_vec);
        if let Some(host) = host
            && shown.as_deref() != Some(&host[..])
        {
            return fail("the host there is not the one that was asked for");
        }
        let n = state.write_message(&[], &mut room).map_err(no)?;
        send(out, &room[..n])?;
        done(state)
    }
}

#[cfg(feature = "sealed")]
pub use keys::{answer, call, Cipher, Identity};

/// Without the feature there is no such line, and nothing makes one.
#[cfg(not(feature = "sealed"))]
pub enum Cipher {}

#[cfg(not(feature = "sealed"))]
impl Cipher {
    pub fn peer(&self) -> [u8; 32] {
        match *self {}
    }

    pub fn seal(&self, _: u64, _: &[u8], _: &mut Vec<u8>) -> Result<(), CadError> {
        match *self {}
    }

    pub fn open(&self, _: u64, _: &[u8]) -> Result<Vec<u8>, CadError> {
        match *self {}
    }
}

/// Who a host is, and whom it lets in.
#[cfg(feature = "sealed")]
pub struct Keys {
    pub me: Identity,
    /// `None` lets in whoever knows the word.
    pub only: Option<Vec<[u8; 32]>>,
}

#[cfg(not(feature = "sealed"))]
pub enum Keys {}

/// A line of text as sealed pieces, each with its length before it. The
/// first byte inside a piece says whether it is the last of its line.
pub fn write(
    out: &mut TcpStream,
    cipher: &Cipher,
    n: &mut u64,
    text: &[u8],
) -> std::io::Result<()> {
    let mut all = Vec::with_capacity(text.len() + 64);
    let mut pieces = text.chunks(PIECE).peekable();
    // A line of nothing is still a line.
    let empty: &[u8] = &[];
    let mut next = pieces.next().or(Some(empty));
    while let Some(piece) = next {
        let mut plain = vec![u8::from(pieces.peek().is_none())];
        plain.extend_from_slice(piece);
        let at = all.len();
        all.extend_from_slice(&[0, 0]);
        cipher
            .seal(*n, &plain, &mut all)
            .map_err(|e| std::io::Error::other(e.0))?;
        *n += 1;
        let long = (all.len() - at - 2) as u16;
        all[at..at + 2].copy_from_slice(&long.to_be_bytes());
        next = pieces.next();
    }
    out.write_all(&all)
}

/// The next line, or `None` at the end.
pub fn read(
    from: &mut BufReader<TcpStream>,
    cipher: &Cipher,
    n: &mut u64,
    most: u64,
) -> Result<Option<Vec<u8>>, CadError> {
    let mut line = Vec::new();
    loop {
        // The end, if it comes between two lines.
        if line.is_empty() && from.fill_buf().map_err(io)?.is_empty() {
            return Ok(None);
        }
        let mut long = [0u8; 2];
        if from.read_exact(&mut long).is_err() {
            return Ok(None);
        }
        let mut piece = vec![0; usize::from(u16::from_be_bytes(long))];
        if from.read_exact(&mut piece).is_err() {
            return Ok(None);
        }
        let plain = cipher.open(*n, &piece)?;
        *n += 1;
        let Some((last, text)) = plain.split_first() else {
            return fail("a sealed piece was empty");
        };
        line.extend_from_slice(text);
        if line.len() as u64 >= most {
            return fail("a message is too long");
        }
        if *last == 1 {
            return Ok(Some(line));
        }
    }
}
