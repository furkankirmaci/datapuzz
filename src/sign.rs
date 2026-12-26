//! Signatures that show who wrote a piece. The mathematics is standard Ed25519 from `ed25519-dalek`.

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};

use crate::piece::{EXTENSION, Piece};

/// Private keys start with this, so that they are recognized where they must not be.
pub(crate) const KEY_LABEL: &str = "datapuzz-private-key ";

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn from_hex<const N: usize>(text: &str) -> Option<[u8; N]> {
    if text.len() != 2 * N || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut out = [0; N];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

/// What is signed: a fixed label, the name of the piece and its text, with line ends as `\n`.
fn message(name: &str, text: &str) -> Vec<u8> {
    format!("datapuzz-signature-v1\n{name}\n{}", text.replace("\r\n", "\n")).into_bytes()
}

/// Writes a new private key to `path` and returns the line for the signers file.
pub fn new_key(author: &str, path: &Path) -> Result<String> {
    let author = author.trim();
    if author.is_empty() || author.contains(['\n', '\r']) {
        bail!("give the author's name as it stands in 'by'");
    }
    let mut seed = [0; 32];
    getrandom::fill(&mut seed).map_err(|e| anyhow!("no random numbers from the system: {e}"))?;
    let key = SigningKey::from_bytes(&seed);
    let mut options = fs::OpenOptions::new();
    // Never overwrites a key.
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path).with_context(|| format!("cannot create {}", path.display()))?;
    writeln!(file, "{KEY_LABEL}{}", to_hex(&seed))?;
    Ok(format!("{} {author}", to_hex(key.verifying_key().as_bytes())))
}

fn signature_path(piece: &Path) -> PathBuf {
    let mut path = piece.as_os_str().to_owned();
    path.push(".sig");
    path.into()
}

/// Reads a private key that `new_key` wrote.
pub fn read_key(key: &Path) -> Result<SigningKey> {
    let text = fs::read_to_string(key).with_context(|| format!("cannot read {}", key.display()))?;
    let seed = text.trim().strip_prefix(KEY_LABEL).and_then(from_hex);
    Ok(SigningKey::from_bytes(&seed.with_context(|| format!("{} is not a key", key.display()))?))
}

/// Signs a piece. The signature goes into a file beside it, which is returned.
pub fn sign(key: &SigningKey, piece: &Path) -> Result<PathBuf> {
    let file = piece.file_name().unwrap_or_default().to_string_lossy();
    let name = file.strip_suffix(EXTENSION).with_context(|| format!("{file} is not a piece"))?;
    let text = fs::read_to_string(piece).with_context(|| format!("cannot read {}", piece.display()))?;
    let path = signature_path(piece);
    fs::write(&path, to_hex(&key.sign(&message(name, &text)).to_bytes()) + "\n")?;
    Ok(path)
}

/// The public keys of the authors. An author can have several.
#[derive(Debug, Default)]
pub struct Signers(BTreeMap<String, Vec<VerifyingKey>>);

impl Signers {
    /// Each line is `PUBLIC_KEY AUTHOR`. Empty lines and lines that start with `#` are ignored.
    pub fn parse(text: &str) -> Result<Self> {
        let mut out = Self::default();
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
            let (key, author) = line.split_once(' ').unwrap_or((line, ""));
            let key = from_hex(key).and_then(|k| VerifyingKey::from_bytes(&k).ok());
            match key {
                Some(key) if !author.trim().is_empty() => {
                    out.0.entry(author.trim().into()).or_default().push(key);
                }
                _ => bail!("signers line '{line}' must be: PUBLIC_KEY AUTHOR"),
            }
        }
        Ok(out)
    }

    /// Says what is wrong with the signature of a piece, if anything.
    pub fn problem(&self, piece: &Piece, text: &str, signature: Option<&str>) -> Option<String> {
        let Some(keys) = self.0.get(&piece.by) else {
            return Some(format!("there is no key for its author '{}'", piece.by));
        };
        let Some(signature) = signature else {
            return Some("is not signed".into());
        };
        let signature = from_hex(signature.trim()).map(|s| Signature::from_bytes(&s));
        let message = message(&piece.name, text);
        let good = signature.is_some_and(|s| keys.iter().any(|k| k.verify_strict(&message, &s).is_ok()));
        (!good).then(|| format!("the signature is not from {}, or the piece was changed later", piece.by))
    }

    /// Checks the signature file of every piece in `dir`.
    pub fn check<'a>(&self, dir: &Path, pieces: impl Iterator<Item = &'a Piece>) -> Vec<(String, String)> {
        pieces
            .filter(|p| !crate::enforce::is_setup(p))
            .filter_map(|p| {
                let path = dir.join(format!("{}{EXTENSION}", p.name));
                let text = fs::read_to_string(&path).unwrap_or_default();
                let signature = fs::read_to_string(signature_path(&path)).ok();
                Some((p.name.clone(), self.problem(p, &text, signature.as_deref())?))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "---\nby: ann\nintent: question\n---\n## Needs\n- a: b\n";

    #[test]
    fn the_standard_test_vector() {
        // RFC 8032, section 7.1, test 2.
        let seed = from_hex("4ccd089b28ff96da9db6c346ec114e0f5b8a319f35aba624da8cf6ed4fb8a6fb").unwrap();
        let key = SigningKey::from_bytes(&seed);
        let public = "3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c";
        assert_eq!(to_hex(key.verifying_key().as_bytes()), public);
        let signature = to_hex(&key.sign(&[0x72]).to_bytes());
        assert!(signature.starts_with("92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8f"));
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
        assert!(from_hex::<1>("é").is_none());
    }
}
