//! Signatures that show who wrote a piece. Each is two in one, and both must be right: ML-DSA-65 (FIPS 204), which also
//! holds against quantum computers, and Ed25519, which has been in use for longer. So it is enough if one of them holds.
//! The mathematics is from `ml-dsa` and `ed25519-dalek`. Older keys have only Ed25519.

use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use ml_dsa::{EncodedSignature, EncodedVerifyingKey, MlDsa65};

use crate::piece::{EXTENSION, Piece};

/// Private keys start with this, so that they are recognized where they must not be.
pub(crate) const KEY_LABEL: &str = "datapuzz-private-key ";

/// Bytes of a public key and of a signature, each for Ed25519 and for ML-DSA-65.
const KEY: (usize, usize) = (32, 1952);
const SIGNATURE: (usize, usize) = (64, 3309);

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn from_hex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok()).collect()
}

/// What is signed: a fixed label, the name of the piece and its text, with line ends as `\n`. The label differs, so that
/// nobody can take the Ed25519 half of a signature for one of the old kind.
fn message(version: u8, name: &str, text: &str) -> Vec<u8> {
    format!("datapuzz-signature-v{version}\n{name}\n{}", text.replace("\r\n", "\n")).into_bytes()
}

/// The private key of an author.
pub struct PrivateKey {
    old: SigningKey,
    /// Not in older keys.
    new: Option<Box<ml_dsa::SigningKey<MlDsa65>>>,
}

impl PrivateKey {
    /// From 32 random bytes for Ed25519, and 32 more for ML-DSA.
    fn from_seeds(seeds: &[u8]) -> Option<Self> {
        let (old, new) = seeds.split_at_checked(32)?;
        let new = match new.len() {
            0 => None,
            _ => Some(Box::new(ml_dsa::SigningKey::from_seed(&new.try_into().ok()?))),
        };
        Some(Self { old: SigningKey::from_bytes(old.try_into().ok()?), new })
    }

    /// Whether its signatures also hold against quantum computers.
    pub fn is_post_quantum(&self) -> bool {
        self.new.is_some()
    }

    fn public(&self) -> Vec<u8> {
        let mut out = self.old.verifying_key().as_bytes().to_vec();
        if let Some(new) = &self.new {
            out.extend_from_slice(&new.expanded_key().verifying_key().encode());
        }
        out
    }

    fn sign(&self, name: &str, text: &str) -> Result<Vec<u8>> {
        let Some(new) = &self.new else {
            return Ok(self.old.sign(&message(1, name, text)).to_bytes().to_vec());
        };
        let message = message(2, name, text);
        let mut out = self.old.sign(&message).to_bytes().to_vec();
        let new = new.expanded_key().sign_deterministic(&message, &[]);
        out.extend_from_slice(&new.map_err(|e| anyhow!("cannot sign: {e}"))?.encode());
        Ok(out)
    }
}

#[derive(Debug)]
struct PublicKey {
    old: VerifyingKey,
    new: Option<Box<ml_dsa::VerifyingKey<MlDsa65>>>,
}

impl PublicKey {
    fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let (old, new) = bytes.split_at_checked(KEY.0)?;
        let new = match new.len() {
            0 => None,
            _ => Some(Box::new(ml_dsa::VerifyingKey::decode(
                &EncodedVerifyingKey::<MlDsa65>::try_from(new).ok()?,
            ))),
        };
        Some(Self { old: VerifyingKey::from_bytes(old.try_into().ok()?).ok()?, new })
    }

    /// Each kind of key takes only its own kind of signature, so nobody can leave out the stronger half.
    fn accepts(&self, name: &str, text: &str, signature: &[u8]) -> bool {
        let Some((old, new)) = signature.split_at_checked(SIGNATURE.0) else {
            return false;
        };
        let message = message(if self.new.is_some() { 2 } else { 1 }, name, text);
        let old = Signature::from_slice(old).is_ok_and(|s| self.old.verify_strict(&message, &s).is_ok());
        old && match &self.new {
            None => new.is_empty(),
            Some(key) => EncodedSignature::<MlDsa65>::try_from(new)
                .ok()
                .and_then(|s| ml_dsa::Signature::decode(&s))
                .is_some_and(|s| key.verify_with_context(&message, &[], &s)),
        }
    }
}

/// Writes a new private key to `path` and returns the line for the signers file.
pub fn new_key(author: &str, path: &Path) -> Result<String> {
    let author = author.trim();
    if author.is_empty() || author.contains(['\n', '\r']) {
        bail!("give the author's name as it stands in 'by'");
    }
    let mut seeds = [0; 64];
    getrandom::fill(&mut seeds).map_err(|e| anyhow!("no random numbers from the system: {e}"))?;
    let key = PrivateKey::from_seeds(&seeds).context("cannot make a key")?;
    let mut options = fs::OpenOptions::new();
    // Never overwrites a key.
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path).with_context(|| format!("cannot create {}", path.display()))?;
    writeln!(file, "{KEY_LABEL}{}", to_hex(&seeds))?;
    Ok(format!("{} {author}", to_hex(&key.public())))
}

fn signature_path(piece: &Path) -> PathBuf {
    let mut path = piece.as_os_str().to_owned();
    path.push(".sig");
    path.into()
}

/// Reads a private key that `new_key` wrote.
pub fn read_key(key: &Path) -> Result<PrivateKey> {
    let text = fs::read_to_string(key).with_context(|| format!("cannot read {}", key.display()))?;
    let seeds = text.trim().strip_prefix(KEY_LABEL).and_then(from_hex);
    seeds.and_then(|s| PrivateKey::from_seeds(&s)).with_context(|| format!("{} is not a key", key.display()))
}

/// Signs a piece. The signature goes into a file beside it, which is returned.
pub fn sign(key: &PrivateKey, piece: &Path) -> Result<PathBuf> {
    let file = piece.file_name().unwrap_or_default().to_string_lossy();
    let name = file.strip_suffix(EXTENSION).with_context(|| format!("{file} is not a piece"))?;
    let text = fs::read_to_string(piece).with_context(|| format!("cannot read {}", piece.display()))?;
    let path = signature_path(piece);
    if fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink()) {
        bail!("{} is a link, and would write to another file", path.display());
    }
    fs::write(&path, to_hex(&key.sign(name, &text)?) + "\n")?;
    Ok(path)
}

/// The public keys of the authors. An author can have several.
#[derive(Debug, Default)]
pub struct Signers(BTreeMap<String, Vec<PublicKey>>);

impl Signers {
    /// Each line is `PUBLIC_KEY AUTHOR`. Empty lines and lines that start with `#` are ignored.
    pub fn parse(text: &str) -> Result<Self> {
        let mut out = Self::default();
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
            let (key, author) = line.split_once(' ').unwrap_or((line, ""));
            let key = from_hex(key).and_then(|k| PublicKey::from_bytes(&k));
            match key {
                Some(key) if !author.trim().is_empty() => {
                    out.0.entry(author.trim().into()).or_default().push(key);
                }
                _ => {
                    let start: String = line.chars().take(80).collect();
                    bail!("signers line '{start}' must be: PUBLIC_KEY AUTHOR")
                }
            }
        }
        Ok(out)
    }

    /// The authors with a key that has only Ed25519.
    pub fn not_post_quantum(&self) -> Vec<&str> {
        let old = self.0.iter().filter(|(_, keys)| keys.iter().any(|k| k.new.is_none()));
        old.map(|(author, _)| author.as_str()).collect()
    }

    /// Says what is wrong with the signature of a piece, if anything.
    pub fn problem(&self, piece: &Piece, text: &str, signature: Option<&str>) -> Option<String> {
        let Some(keys) = self.0.get(&piece.by) else {
            return Some(format!("there is no key for its author '{}'", piece.by));
        };
        let Some(signature) = signature else {
            return Some("is not signed".into());
        };
        let signature = from_hex(signature.trim());
        let good = signature.is_some_and(|s| keys.iter().any(|k| k.accepts(&piece.name, text, &s)));
        (!good).then(|| format!("the signature is not from {}, or the piece was changed later", piece.by))
    }

    /// Checks the signature file of every piece in `dir`.
    pub fn check<'a>(&self, dir: &Path, pieces: impl Iterator<Item = &'a Piece>) -> Vec<(String, String)> {
        pieces
            .filter(|p| !crate::piece::is_setup(p))
            .filter_map(|p| {
                let path = dir.join(format!("{}{EXTENSION}", p.name));
                let text = fs::read_to_string(&path).unwrap_or_default();
                let signature = fs::read_to_string(signature_path(&path)).ok();
                Some((p.name.clone(), self.problem(p, &text, signature.as_deref())?))
            })
            .collect()
    }
}

pub(crate) fn is_private_key(path: &Path) -> bool {
    let mut start = Vec::new();
    let read = fs::File::open(path).and_then(|f| f.take(KEY_LABEL.len() as u64).read_to_end(&mut start));
    read.is_ok() && start == KEY_LABEL.as_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "---\nby: ann\nintent: question\n---\n## Needs\n- a: b\n";

    #[test]
    fn the_standard_test_vector() {
        // RFC 8032, section 7.1, test 2.
        let seed = from_hex("4ccd089b28ff96da9db6c346ec114e0f5b8a319f35aba624da8cf6ed4fb8a6fb").unwrap();
        let key = PrivateKey::from_seeds(&seed).unwrap().old;
        let public = "3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c";
        assert_eq!(to_hex(key.verifying_key().as_bytes()), public);
        let signature = to_hex(&key.sign(&[0x72]).to_bytes());
        assert!(signature.starts_with("92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8f"));
    }

    #[test]
    fn the_same_as_openssl() {
        // Made with OpenSSL 3.5 from the same seed: the public key, and a deterministic signature of "datapuzz".
        let hash = |bytes: &[u8]| to_hex(&<sha2::Sha256 as sha2::Digest>::digest(bytes));
        let seeds: Vec<u8> = (0..64).collect();
        let key = PrivateKey::from_seeds(&seeds).unwrap();
        assert_eq!(key.public().len(), KEY.0 + KEY.1);
        assert_eq!(
            hash(&key.public()[KEY.0..]),
            "408071bcaf4fe051b0b68f8e5b2a9dbbc15dabd9440757bf197a677bbca50b9b"
        );
        let signature =
            key.new.unwrap().expanded_key().sign_deterministic(b"datapuzz", &[]).unwrap().encode();
        assert_eq!(signature.len(), SIGNATURE.1);
        assert_eq!(hash(&signature), "f87122868e8a236e0aeea2aa7c34312950eca843575895e4080fced90308d9ef");
    }

    #[test]
    fn both_halves_must_be_right() {
        let seeds: Vec<u8> = (0..64).collect();
        let (new, old) =
            (PrivateKey::from_seeds(&seeds).unwrap(), PrivateKey::from_seeds(&seeds[..32]).unwrap());
        assert!(new.is_post_quantum() && !old.is_post_quantum());
        let [new_public, old_public] = [&new, &old].map(|k| PublicKey::from_bytes(&k.public()).unwrap());
        let good = new.sign("q", TEXT).unwrap();
        assert!(new_public.accepts("q", TEXT, &good));
        for i in [0, SIGNATURE.0 - 1, SIGNATURE.0, good.len() - 1] {
            let mut bad = good.clone();
            bad[i] ^= 1;
            assert!(!new_public.accepts("q", TEXT, &bad), "byte {i}");
        }
        // Old keys go on, but neither kind passes for the other, although both have the same Ed25519 key.
        let before = old.sign("q", TEXT).unwrap();
        assert!(old_public.accepts("q", TEXT, &before));
        assert!(!new_public.accepts("q", TEXT, &before) && !old_public.accepts("q", TEXT, &good));
        assert!(!old_public.accepts("q", TEXT, &good[..SIGNATURE.0]));
        let forged = [&before[..], &good[SIGNATURE.0..]].concat();
        assert!(!new_public.accepts("q", TEXT, &forged));
        for length in [0, 31, 33, 63, 65] {
            assert!(PrivateKey::from_seeds(&vec![1; length]).is_none(), "{length}");
        }
        let signers = format!("{} ann\n{} bob", to_hex(&old.public()), to_hex(&new.public()));
        assert_eq!(Signers::parse(&signers).unwrap().not_post_quantum(), ["ann"]);
    }

    #[test]
    fn only_the_author_can_sign() {
        let dir = std::env::temp_dir().join(format!("datapuzz-sign-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let (ann, bob, file) = (dir.join("ann.key"), dir.join("bob.key"), dir.join("q.puzz.md"));
        let signers = new_key("ann", &ann).unwrap() + "\n# note\n" + &new_key("bob", &bob).unwrap();
        assert!(new_key("ann", &ann).is_err(), "a key is never overwritten");
        let signers = Signers::parse(&signers).unwrap();
        fs::write(&file, TEXT).unwrap();
        let check = |name: &str, text: &str| {
            let signature = fs::read_to_string(dir.join("q.puzz.md.sig")).ok();
            signers.problem(&Piece::parse(name, text).unwrap(), text, signature.as_deref())
        };
        assert_eq!(check("q", TEXT).unwrap(), "is not signed");
        sign(&read_key(&bob).unwrap(), &file).unwrap();
        assert!(check("q", TEXT).unwrap().contains("not from ann"));
        sign(&read_key(&ann).unwrap(), &file).unwrap();
        assert_eq!(check("q", TEXT), None);
        assert_eq!(check("q", &TEXT.replace('\n', "\r\n")), None);
        assert!(check("q", &TEXT.replace("a: b", "a: c")).is_some());
        assert!(check("other", TEXT).is_some(), "a signature is for one name");
        assert!(check("q", &TEXT.replace("ann", "bob")).is_some());
        assert!(check("q", &TEXT.replace("ann", "eve")).unwrap().contains("no key"));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn bad_signers_are_errors() {
        assert!(Signers::parse("abc ann").is_err());
        assert!(Signers::parse(&"00".repeat(32)).is_err());
        assert!(Signers::parse(&format!("{} ann", "00".repeat(100))).is_err());
        assert!(from_hex("é").is_none() && from_hex("0").is_none());
    }
}
