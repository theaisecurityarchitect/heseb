//! Office files encrypted with a password.
//!
//! Word, Excel and PowerPoint encrypt a file as a whole: the ZIP archive
//! becomes one stream of an older container, with the key beside it, locked
//! with the password. [MS-OFFCRYPTO] describes the form. This crate writes
//! what a current Office writes, AES-256 with SHA-512 ("agile encryption"),
//! and opens files in that form. Files of Office 2007 and 2010, which hash
//! with SHA-1, are opened as well, but not written.
//!
//! It knows nothing of what the file holds, so it serves documents,
//! workbooks and presentations alike.

mod cfb;

use aes::cipher::block_padding::NoPadding;
use aes::cipher::{BlockCipherDecrypt, BlockModeDecrypt, BlockModeEncrypt, KeyIvInit};
use hmac::{Hmac, KeyInit, Mac};
use sha1::Sha1;
use sha2::{Digest, Sha256, Sha384, Sha512};

/// How often the password is hashed, as Office does it.
const SPINS: u32 = 100_000;
/// The most a file may ask for. It costs whoever opens the file.
const MAX_SPINS: u32 = 1_000_000;
/// The longest password Office takes.
pub const MAX_PASSWORD: usize = 255;
/// The content is encrypted in pieces of this size.
const PIECE: usize = 4096;

const FOR_INPUT: [u8; 8] = [0xfe, 0xa7, 0xd2, 0x76, 0x3b, 0x4b, 0x9e, 0x79];
const FOR_HASH: [u8; 8] = [0xd7, 0xaa, 0x0f, 0x6d, 0x30, 0x61, 0x34, 0x4e];
const FOR_KEY: [u8; 8] = [0x14, 0x6e, 0x0b, 0xe7, 0xab, 0xac, 0xd0, 0xd6];
const FOR_SEAL_KEY: [u8; 8] = [0x5f, 0xb2, 0xad, 0x01, 0x0c, 0xb9, 0xe1, 0xf6];
const FOR_SEAL: [u8; 8] = [0xa0, 0x67, 0x7f, 0x02, 0xb2, 0x2c, 0x84, 0x33];

/// Why a file was not encrypted or opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The file is not encrypted.
    NotLocked,
    /// The password does not open the file.
    WrongPassword,
    /// The password is empty or too long.
    BadPassword,
    /// The file is encrypted in a way this crate does not know.
    Unknown(String),
    /// The file is damaged, or was changed without the password.
    Damaged(String),
    /// The file is too large for the container.
    TooLarge,
    /// The system gave no random numbers.
    NoRandom,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotLocked => f.write_str("the file is not protected with a password"),
            Self::WrongPassword => f.write_str("the password does not open the file"),
            Self::BadPassword => write!(f, "a password has 1 to {MAX_PASSWORD} characters"),
            Self::Unknown(what) => write!(
                f,
                "the file is encrypted in a way that is not known here: {what}"
            ),
            Self::Damaged(what) => write!(f, "the encrypted file is damaged: {what}"),
            Self::TooLarge => f.write_str("the file is too large to be encrypted"),
            Self::NoRandom => f.write_str("the system gave no random numbers"),
        }
    }
}

impl std::error::Error for Error {}

/// The ways to hash a file may name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hash {
    Sha1,
    Sha256,
    Sha384,
    Sha512,
}

impl Hash {
    fn of(self, parts: &[&[u8]]) -> Vec<u8> {
        fn run<D: Digest>(parts: &[&[u8]]) -> Vec<u8> {
            let mut d = D::new();
            for p in parts {
                d.update(p);
            }
            d.finalize().to_vec()
        }
        match self {
            Self::Sha1 => run::<Sha1>(parts),
            Self::Sha256 => run::<Sha256>(parts),
            Self::Sha384 => run::<Sha384>(parts),
            Self::Sha512 => run::<Sha512>(parts),
        }
    }

    /// The seal over some bytes.
    fn seal(self, key: &[u8], data: &[u8]) -> Vec<u8> {
        macro_rules! run {
            ($d:ty) => {{
                let mut m = <Hmac<$d> as KeyInit>::new_from_slice(key).expect("takes any key");
                m.update(data);
                m.finalize().into_bytes().to_vec()
            }};
        }
        match self {
            Self::Sha1 => run!(Sha1),
            Self::Sha256 => run!(Sha256),
            Self::Sha384 => run!(Sha384),
            Self::Sha512 => run!(Sha512),
        }
    }

    const fn size(self) -> usize {
        match self {
            Self::Sha1 => 20,
            Self::Sha256 => 32,
            Self::Sha384 => 48,
            Self::Sha512 => 64,
        }
    }
}

/// Bytes brought to a length: cut, or filled up as the form says.
fn fit(mut b: Vec<u8>, length: usize) -> Vec<u8> {
    b.resize(length, 0x36);
    b
}

/// Encrypts whole blocks.
fn encrypt(key: &[u8], iv: &[u8], data: &mut [u8]) {
    let n = data.len();
    debug_assert_eq!(n % 16, 0);
    cbc::Encryptor::<aes::Aes256>::new_from_slices(key, iv)
        .expect("a key of 32 and a start of 16 bytes")
        .encrypt_padded::<NoPadding>(data, n)
        .expect("whole blocks");
}

/// Decrypts whole blocks with a key of any length AES knows.
fn decrypt(key: &[u8], iv: &[u8], data: &mut [u8]) -> Result<(), Error> {
    let bad = || Error::Damaged("a key or a part of it has an odd length".into());
    macro_rules! run {
        ($c:ty) => {
            cbc::Decryptor::<$c>::new_from_slices(key, iv)
                .map_err(|_| bad())?
                .decrypt_padded::<NoPadding>(data)
                .map_err(|_| bad())
                .map(|_| ())
        };
    }
    match key.len() {
        16 => run!(aes::Aes128),
        24 => run!(aes::Aes192),
        32 => run!(aes::Aes256),
        _ => Err(bad()),
    }
}

/// The hash of a password, made slow by going round many times.
fn stretch(hash: Hash, password: &str, salt: &[u8], spins: u32) -> Vec<u8> {
    let letters: Vec<u8> = password
        .encode_utf16()
        .flat_map(|u| u.to_le_bytes())
        .collect();
    let mut h = hash.of(&[salt, &letters]);
    for i in 0..spins {
        h = hash.of(&[&i.to_le_bytes(), &h]);
    }
    h
}

fn check(password: &str) -> Result<(), Error> {
    match password.encode_utf16().count() {
        1..=MAX_PASSWORD => Ok(()),
        _ => Err(Error::BadPassword),
    }
}

/// Whether a file is in the container encrypted files have.
pub fn is_locked(file: &[u8]) -> bool {
    cfb::Container::open(file)
        .is_ok_and(|c| matches!(c.stream("EncryptedPackage"), Ok(Some(_)) | Err(_)))
}

/// Encrypts a file with a password.
pub fn lock(file: &[u8], password: &str) -> Result<Vec<u8>, Error> {
    let mut random = [0u8; 160];
    getrandom::fill(&mut random).map_err(|_| Error::NoRandom)?;
    lock_with(file, password, &random, SPINS)
}

/// The same with given random bytes, so that it can be tested.
fn lock_with(
    file: &[u8],
    password: &str,
    random: &[u8; 160],
    spins: u32,
) -> Result<Vec<u8>, Error> {
    check(password)?;
    if file.len() > 2_000_000_000 {
        return Err(Error::TooLarge);
    }
    let hash = Hash::Sha512;
    let (key, rest) = random.split_at(32);
    let (salt, rest) = rest.split_at(16);
    let (door_salt, rest) = rest.split_at(16);
    let (input, seal_key) = rest.split_at(16);
    let seal_key = &seal_key[..64];

    // The content, piece by piece, after its length.
    let mut content = Vec::with_capacity(file.len() + 64);
    content.extend_from_slice(&(file.len() as u64).to_le_bytes());
    content.extend_from_slice(file);
    content.resize(8 + file.len().next_multiple_of(16), 0);
    for (i, piece) in content[8..].chunks_mut(PIECE).enumerate() {
        let iv = hash.of(&[salt, &(i as u32).to_le_bytes()]);
        encrypt(key, &iv[..16], piece);
    }
    // The seal shows whether somebody changed it.
    let sealed = |what: &[u8], purpose: &[u8; 8]| {
        let mut out = what.to_vec();
        encrypt(key, &hash.of(&[salt, purpose])[..16], &mut out);
        base64(&out)
    };
    let seal = hash.seal(seal_key, &content);
    let (seal_key, seal) = (sealed(seal_key, &FOR_SEAL_KEY), sealed(&seal, &FOR_SEAL));
    // The key, locked with the password.
    let door = stretch(hash, password, door_salt, spins);
    let locked = |what: &[u8], purpose: &[u8; 8]| {
        let mut out = what.to_vec();
        encrypt(&hash.of(&[&door, purpose])[..32], door_salt, &mut out);
        base64(&out)
    };
    let (input, proof, key) = (
        locked(input, &FOR_INPUT),
        locked(&hash.of(&[input]), &FOR_HASH),
        locked(key, &FOR_KEY),
    );
    let kind = "blockSize=\"16\" keyBits=\"256\" hashSize=\"64\" cipherAlgorithm=\"AES\" cipherChaining=\"ChainingModeCBC\" hashAlgorithm=\"SHA512\"";
    let (salt, door_salt) = (base64(salt), base64(door_salt));
    let space = "http://schemas.microsoft.com/office/2006";
    let xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n<encryption xmlns=\"{space}/encryption\" xmlns:p=\"{space}/keyEncryptor/password\" xmlns:c=\"{space}/keyEncryptor/certificate\"><keyData saltSize=\"16\" {kind} saltValue=\"{salt}\"/><dataIntegrity encryptedHmacKey=\"{seal_key}\" encryptedHmacValue=\"{seal}\"/><keyEncryptors><keyEncryptor uri=\"{space}/keyEncryptor/password\"><p:encryptedKey spinCount=\"{spins}\" saltSize=\"16\" {kind} saltValue=\"{door_salt}\" encryptedVerifierHashInput=\"{input}\" encryptedVerifierHashValue=\"{proof}\" encryptedKeyValue=\"{key}\"/></keyEncryptor></keyEncryptors></encryption>"
    );
    let mut info = vec![4, 0, 4, 0, 0x40, 0, 0, 0];
    info.extend_from_slice(xml.as_bytes());
    container(&info, &content)
}

/// A text with its length in front, filled up to whole words of 4 bytes.
fn counted(out: &mut Vec<u8>, text: &str) {
    let b: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    out.extend_from_slice(&(b.len() as u32).to_le_bytes());
    out.extend_from_slice(&b);
    out.resize(out.len().next_multiple_of(4), 0);
}

/// The container with the parts Office expects beside the content: they say
/// that the content is encrypted, and by what.
fn container(info: &[u8], content: &[u8]) -> Result<Vec<u8>, Error> {
    let words = |list: &[u32]| -> Vec<u8> { list.iter().flat_map(|n| n.to_le_bytes()).collect() };
    let mut version = Vec::new();
    counted(&mut version, "Microsoft.Container.DataSpaces");
    version.extend(words(&[1, 1, 1]));
    let mut entry = words(&[1, 0]);
    counted(&mut entry, "EncryptedPackage");
    counted(&mut entry, "StrongEncryptionDataSpace");
    let mut map = words(&[8, 1, entry.len() as u32 + 4]);
    map.extend(entry);
    let mut space = words(&[8, 1]);
    counted(&mut space, "StrongEncryptionTransform");
    let mut primary = words(&[0x58, 1]);
    counted(&mut primary, "{FF9A3F03-56EF-4613-BDD5-5A41C1D07246}");
    counted(&mut primary, "Microsoft.Container.EncryptionTransform");
    primary.extend(words(&[1, 1, 1, 0, 0, 0, 4]));
    let e = |name, data, left, right, child, red| cfb::Entry {
        name,
        data,
        left,
        right,
        child,
        red,
    };
    // Within a folder shorter names come first.
    let entries = [
        e("\u{6}DataSpaces", None, None, None, Some(5), true),
        e("EncryptionInfo", Some(info), Some(1), Some(3), None, false),
        e("EncryptedPackage", Some(content), None, None, None, true),
        e("Version", Some(&version[..]), None, None, None, false),
        e(
            "DataSpaceMap",
            Some(&map[..]),
            Some(4),
            Some(6),
            None,
            false,
        ),
        e("DataSpaceInfo", None, None, Some(7), Some(8), false),
        e("TransformInfo", None, None, None, Some(9), true),
        e(
            "StrongEncryptionDataSpace",
            Some(&space[..]),
            None,
            None,
            None,
            false,
        ),
        e(
            "StrongEncryptionTransform",
            None,
            None,
            None,
            Some(10),
            false,
        ),
        e("\u{6}Primary", Some(&primary[..]), None, None, None, false),
    ];
    cfb::write(&entries, 2)
}

/// What an encrypted file says of one of its keys.
struct Way<'a> {
    attrs: &'a str,
    hash: Hash,
    /// The length of the key in bytes.
    key: usize,
    salt: Vec<u8>,
}

/// The most bytes a file may need to say how it is encrypted. Office needs
/// about a thousand, and some more for each certificate.
const MAX_INFO: usize = 256 << 10;
/// Says that a key is locked with a password.
const BY_PASSWORD: &str = "http://schemas.microsoft.com/office/2006/keyEncryptor/password";

fn damaged(what: &str) -> Error {
    Error::Damaged(what.to_owned())
}

/// The elements in their order: the name without its prefix, and the
/// attributes. Each character is looked at once.
fn elements(xml: &str) -> impl Iterator<Item = (&str, &str)> {
    let mut rest = xml;
    std::iter::from_fn(move || {
        let (tag, after) = rest.split_once('<')?.1.split_once('>')?;
        rest = after;
        let full = tag.split([' ', '\t', '\r', '\n', '/']).next().unwrap_or("");
        Some((full.rsplit(':').next().unwrap_or(""), &tag[full.len()..]))
    })
}

/// The attributes of the first element with a name.
fn element<'a>(xml: &'a str, name: &str) -> Result<&'a str, Error> {
    elements(xml)
        .find(|e| e.0 == name)
        .map(|e| e.1)
        .ok_or_else(|| damaged("it does not say how it is encrypted"))
}

/// The attributes of the key that a password opens. A file may have others,
/// for certificates.
fn password_key(xml: &str) -> Result<&str, Error> {
    let mut by_password = true;
    let mut others = false;
    for (name, attrs) in elements(xml) {
        match name {
            "keyEncryptor" => {
                by_password = attr(attrs, "uri").map_or(true, |uri| uri == BY_PASSWORD);
            }
            "encryptedKey" if by_password => return Ok(attrs),
            "encryptedKey" => others = true,
            _ => {}
        }
    }
    Err(if others {
        Error::Unknown("it is opened with a certificate, not with a password".into())
    } else {
        damaged("it does not say how it is encrypted")
    })
}

fn attr<'a>(attrs: &'a str, name: &str) -> Result<&'a str, Error> {
    let mut rest = attrs;
    while let Some((key, more)) = rest.split_once('=') {
        let more = more.trim_start();
        let Some(quote) = more.chars().next().filter(|c| matches!(c, '"' | '\'')) else {
            break;
        };
        let Some((value, after)) = more[1..].split_once(quote) else {
            break;
        };
        if key.trim() == name {
            return Ok(value);
        }
        rest = after;
    }
    Err(damaged("it does not say how it is encrypted"))
}

impl<'a> Way<'a> {
    fn read(attrs: &'a str) -> Result<Self, Error> {
        let hash = match attr(attrs, "hashAlgorithm")? {
            "SHA1" | "SHA-1" => Hash::Sha1,
            "SHA256" | "SHA-256" => Hash::Sha256,
            "SHA384" | "SHA-384" => Hash::Sha384,
            "SHA512" | "SHA-512" => Hash::Sha512,
            other => {
                // The name comes from the file and goes to a screen or a log:
                // only plain letters, and not many.
                let name: String = other
                    .chars()
                    .take(20)
                    .map(|c| {
                        if c == ' ' || c.is_ascii_graphic() {
                            c
                        } else {
                            '?'
                        }
                    })
                    .collect();
                return Err(Error::Unknown(format!(
                    "it hashes with {name}; saving it again in a current Office helps"
                )));
            }
        };
        let cipher = attr(attrs, "cipherAlgorithm")?;
        let chaining = attr(attrs, "cipherChaining")?;
        if cipher != "AES" || chaining != "ChainingModeCBC" {
            return Err(Error::Unknown("its cipher is not AES in CBC mode".into()));
        }
        let key = match attr(attrs, "keyBits")?.trim() {
            "128" => 16,
            "192" => 24,
            "256" => 32,
            _ => return Err(damaged("the length of its key is none AES knows")),
        };
        let salt = bytes(attr(attrs, "saltValue")?)?;
        if salt.is_empty() || salt.len() > 65_536 {
            return Err(damaged("its salt has an odd length"));
        }
        Ok(Self {
            attrs,
            hash,
            key,
            salt,
        })
    }

    /// A value decrypted with a key and a start.
    fn value(&self, attrs: &str, name: &str, key: &[u8], iv: &[u8]) -> Result<Vec<u8>, Error> {
        let mut b = bytes(attr(attrs, name)?)?;
        decrypt(key, iv, &mut b)?;
        Ok(b)
    }
}

/// Opens a file that is encrypted with a password.
pub fn unlock(file: &[u8], password: &str) -> Result<Vec<u8>, Error> {
    let box_ = cfb::Container::open(file)?;
    let Some(info) = box_.stream("EncryptionInfo")? else {
        return Err(Error::NotLocked);
    };
    if info.len() > MAX_INFO {
        return Err(damaged("what it says about its encryption is too long"));
    }
    match info.first_chunk::<8>() {
        Some([4, 0, 4, 0, ..]) => {}
        Some([2..=4, 0, 2, 0, ..]) => return unlock_2007(&box_, &info, password),
        Some(_) => {
            return Err(Error::Unknown(
                "it has a form older than Office 2007 or one of a program of its own".into(),
            ));
        }
        None => return Err(damaged("it does not say how it is encrypted")),
    }
    let xml = std::str::from_utf8(&info[8..])
        .map_err(|_| damaged("it does not say how it is encrypted"))?;
    let data = Way::read(element(xml, "keyData")?)?;
    let door = Way::read(password_key(xml)?)?;
    let spins: u32 = attr(door.attrs, "spinCount")?
        .trim()
        .parse()
        .map_err(|_| damaged("it does not say how it is encrypted"))?;
    if spins > MAX_SPINS {
        return Err(Error::Unknown(format!(
            "it hashes the password {spins} times; up to {MAX_SPINS} are followed"
        )));
    }
    // No such file has an empty password or a longer one.
    check(password).map_err(|_| Error::WrongPassword)?;

    let stretched = stretch(door.hash, password, &door.salt, spins);
    let door_iv = fit(door.salt.clone(), 16);
    let behind = |name: &str, purpose: &[u8; 8]| {
        let key = fit(door.hash.of(&[&stretched, purpose]), door.key);
        door.value(door.attrs, name, &key, &door_iv)
    };
    let mut input = behind("encryptedVerifierHashInput", &FOR_INPUT)?;
    input.truncate(door.salt.len());
    let mut proof = behind("encryptedVerifierHashValue", &FOR_HASH)?;
    proof.truncate(door.hash.size());
    if proof != door.hash.of(&[&input]) {
        return Err(Error::WrongPassword);
    }
    let mut key = behind("encryptedKeyValue", &FOR_KEY)?;
    if key.len() < data.key {
        return Err(damaged("its key is too short"));
    }
    key.truncate(data.key);

    let mut content = box_
        .stream("EncryptedPackage")?
        .ok_or_else(|| damaged("it has no content"))?;
    // Changed without the password, the seal does not fit any more.
    let seal = element(xml, "dataIntegrity")?;
    let sealed = |name: &str, purpose: &[u8; 8]| {
        let iv = fit(data.hash.of(&[&data.salt, purpose]), 16);
        let mut b = data.value(seal, name, &key, &iv)?;
        b.truncate(data.hash.size());
        Ok::<_, Error>(b)
    };
    let seal_key = sealed("encryptedHmacKey", &FOR_SEAL_KEY)?;
    if sealed("encryptedHmacValue", &FOR_SEAL)? != data.hash.seal(&seal_key, &content) {
        return Err(damaged("its content is not what was encrypted"));
    }
    let Some((head, body)) = content.split_at_mut_checked(8) else {
        return Err(damaged("it has no content"));
    };
    let size = u64::from_le_bytes(head.try_into().expect("eight bytes"));
    let whole = body.len() / 16 * 16;
    let body = &mut body[..whole];
    if size > whole as u64 {
        return Err(damaged("its content is cut off"));
    }
    for (i, piece) in body.chunks_mut(PIECE).enumerate() {
        let iv = fit(data.hash.of(&[&data.salt, &(i as u32).to_le_bytes()]), 16);
        decrypt(&key, &iv, piece)?;
    }
    content.drain(..8);
    content.truncate(size as usize);
    Ok(content)
}

/// The way of Office 2007: AES block by block, the key made with SHA-1. It
/// has no seal, so a change of the content made without the password is not
/// noticed here.
fn unlock_2007(box_: &cfb::Container<'_>, info: &[u8], password: &str) -> Result<Vec<u8>, Error> {
    /// How often the password is hashed there.
    const SPINS: u32 = 50_000;
    let cut = || damaged("it does not say how it is encrypted");
    let word = |b: &[u8], at: usize| -> Result<u32, Error> {
        let b = b.get(at..).and_then(|b| b.first_chunk());
        b.map(|b| u32::from_le_bytes(*b)).ok_or_else(cut)
    };
    let length = word(info, 8)? as usize;
    let (head, rest) = info[12..].split_at_checked(length).ok_or_else(cut)?;
    // AES with 128, 192 or 256 bits and SHA-1 are all this form may name.
    let key = match (word(head, 8)?, word(head, 16)?) {
        (0x660E, 0 | 128) => 16,
        (0x660F, 192) => 24,
        (0x6610, 256) => 32,
        (0x6801, _) => {
            return Err(Error::Unknown(
                "its cipher is RC4, which is not safe".into(),
            ));
        }
        _ => return Err(cut()),
    };
    if !matches!(word(head, 12)?, 0 | 0x8004) {
        return Err(Error::Unknown("it does not hash with SHA-1".into()));
    }
    let (16, Some(salt), Some(input), Some(proof)) = (
        word(rest, 0)?,
        rest.get(4..20),
        rest.get(20..36),
        rest.get(40..72),
    ) else {
        return Err(cut());
    };
    // No such file has an empty password or a longer one.
    check(password).map_err(|_| Error::WrongPassword)?;

    let last = Hash::Sha1.of(&[&stretch(Hash::Sha1, password, salt, SPINS), &[0; 4]]);
    let half = |with: u8| {
        let mut b = [with; 64];
        b.iter_mut().zip(&last).for_each(|(b, l)| *b ^= l);
        Hash::Sha1.of(&[&b])
    };
    let key = &[half(0x36), half(0x5c)].concat()[..key];
    let mut proofs = [input, proof].concat();
    blocks(key, &mut proofs);
    if Hash::Sha1.of(&[&proofs[..16]]) != proofs[16..36] {
        return Err(Error::WrongPassword);
    }
    let mut content = box_
        .stream("EncryptedPackage")?
        .ok_or_else(|| damaged("it has no content"))?;
    let Some((head, body)) = content.split_at_mut_checked(8) else {
        return Err(damaged("it has no content"));
    };
    let size = u64::from_le_bytes(head.try_into().expect("eight bytes"));
    if size > (body.len() / 16 * 16) as u64 {
        return Err(damaged("its content is cut off"));
    }
    blocks(key, body);
    content.drain(..8);
    content.truncate(size as usize);
    Ok(content)
}

/// Decrypts whole blocks, each by itself.
fn blocks(key: &[u8], data: &mut [u8]) {
    use aes::cipher::KeyInit;
    macro_rules! run {
        ($c:ty) => {{
            let c = <$c>::new_from_slice(key).expect("a key of a length AES knows");
            for b in data.as_chunks_mut::<16>().0 {
                c.decrypt_block(b.into());
            }
        }};
    }
    match key.len() {
        16 => run!(aes::Aes128),
        24 => run!(aes::Aes192),
        _ => run!(aes::Aes256),
    }
}

const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn base64(b: &[u8]) -> String {
    let mut out = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = (0..3).fold(0u32, |n, i| {
            n << 8 | u32::from(c.get(i).copied().unwrap_or(0))
        });
        for i in 0..4 {
            if i <= c.len() {
                out.push(char::from(LETTERS[(n >> (18 - 6 * i)) as usize & 63]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn bytes(text: &str) -> Result<Vec<u8>, Error> {
    let bad = || damaged("a value in it cannot be read");
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut n, mut bits) = (0u32, 0);
    for b in text.bytes().filter(|b| !b.is_ascii_whitespace()) {
        if b == b'=' {
            break;
        }
        let v = LETTERS.iter().position(|l| *l == b).ok_or_else(bad)?;
        n = n << 6 | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((n >> bits) as u8);
            n &= (1 << bits) - 1;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Encrypts whole blocks with 128 bits, in a chain or each by itself.
    fn encrypt_128(key: &[u8], iv: Option<&[u8]>, data: &mut [u8]) {
        use aes::cipher::{BlockCipherEncrypt, KeyInit};
        let c = aes::Aes128::new_from_slice(key).expect("a key");
        let mut last: [u8; 16] = iv.map_or([0; 16], |iv| iv.try_into().expect("a start"));
        for b in data.as_chunks_mut::<16>().0 {
            if iv.is_some() {
                b.iter_mut().zip(last).for_each(|(b, l)| *b ^= l);
            }
            c.encrypt_block(b.into());
            last = *b;
        }
    }

    fn words(list: &[u32]) -> Vec<u8> {
        list.iter().flat_map(|n| n.to_le_bytes()).collect()
    }

    fn whole(file: &[u8]) -> Vec<u8> {
        let mut content = [&(file.len() as u64).to_le_bytes(), file].concat();
        content.resize(8 + file.len().next_multiple_of(16), 0);
        content
    }

    /// A file as Office 2007 writes it.
    fn like_2007(file: &[u8], password: &str) -> Vec<u8> {
        let salt = &RANDOM[..16];
        let sha = |parts: &[&[u8]]| Hash::Sha1.of(parts);
        let mut h = stretch(Hash::Sha1, password, salt, 50_000);
        h.extend([0; 4]);
        let mut b = [0x36; 64];
        b.iter_mut().zip(sha(&[&h])).for_each(|(b, h)| *b ^= h);
        let key = &sha(&[&b])[..16];
        let mut input = RANDOM[16..32].to_vec();
        let mut proof = sha(&[&input]);
        proof.resize(32, 0);
        encrypt_128(key, None, &mut input);
        encrypt_128(key, None, &mut proof);
        let name = "Microsoft Enhanced RSA and AES Cryptographic Provider\0";
        let name: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let mut head = words(&[0x24, 0, 0x660E, 0x8004, 128, 0x18, 0, 0]);
        head.extend(name);
        let mut info = words(&[0x0002_0003, 0x24, head.len() as u32]);
        info.extend(head);
        info.extend(words(&[16]));
        info.extend([salt, &input].concat());
        info.extend(words(&[20]));
        info.extend(proof);
        let mut content = whole(file);
        encrypt_128(key, None, &mut content[8..]);
        container(&info, &content).expect("a file")
    }

    /// A file as Office 2010 writes it.
    fn like_2010(file: &[u8], password: &str) -> Vec<u8> {
        let sha = |parts: &[&[u8]]| Hash::Sha1.of(parts);
        let (key, salt, door_salt) = (&RANDOM[..16], &RANDOM[16..32], &RANDOM[32..48]);
        let chained = |key: &[u8], iv: &[u8], what: &[u8]| {
            let mut out = what.to_vec();
            out.resize(what.len().next_multiple_of(16), 0);
            encrypt_128(key, Some(&iv[..16]), &mut out);
            out
        };
        let mut content = whole(file);
        for (i, piece) in content[8..].chunks_mut(PIECE).enumerate() {
            let iv = sha(&[salt, &(i as u32).to_le_bytes()]);
            encrypt_128(key, Some(&iv[..16]), piece);
        }
        let sealed = |what: &[u8], purpose| base64(&chained(key, &sha(&[salt, purpose]), what));
        let seal = Hash::Sha1.seal(&RANDOM[48..68], &content);
        let (seal_key, seal) = (
            sealed(&RANDOM[48..68], &FOR_SEAL_KEY),
            sealed(&seal, &FOR_SEAL),
        );
        let door = stretch(Hash::Sha1, password, door_salt, SPINS);
        let locked = |what: &[u8], purpose: &[u8]| {
            base64(&chained(&sha(&[&door, purpose])[..16], door_salt, what))
        };
        let input = &RANDOM[70..86];
        let (proof, key) = (locked(&sha(&[input]), &FOR_HASH), locked(key, &FOR_KEY));
        let input = locked(input, &FOR_INPUT);
        let kind = "saltSize=\"16\" blockSize=\"16\" keyBits=\"128\" hashSize=\"20\" cipherAlgorithm=\"AES\" cipherChaining=\"ChainingModeCBC\" hashAlgorithm=\"SHA1\"";
        let (salt, door_salt) = (base64(salt), base64(door_salt));
        let space = "http://schemas.microsoft.com/office/2006";
        let xml = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n<encryption xmlns=\"{space}/encryption\" xmlns:p=\"{space}/keyEncryptor/password\"><keyData {kind} saltValue=\"{salt}\"/><dataIntegrity encryptedHmacKey=\"{seal_key}\" encryptedHmacValue=\"{seal}\"/><keyEncryptors><keyEncryptor uri=\"{space}/keyEncryptor/password\"><p:encryptedKey spinCount=\"100000\" {kind} saltValue=\"{door_salt}\" encryptedVerifierHashInput=\"{input}\" encryptedVerifierHashValue=\"{proof}\" encryptedKeyValue=\"{key}\"/></keyEncryptor></keyEncryptors></encryption>"
        );
        let info = [&[4, 0, 4, 0, 0x40, 0, 0, 0], xml.as_bytes()].concat();
        container(&info, &content).expect("a file")
    }

    #[test]
    fn older_files_are_opened() {
        // With a workbook named there, the files are kept, to be opened in
        // Office: the password is "Grüße".
        let given = std::env::var("OLDER").ok();
        let file = match &given {
            Some(path) => std::fs::read(path).expect("the workbook"),
            None => (0..5000).map(|i| (i % 253) as u8).collect(),
        };
        for (year, locked) in [
            ("2007", like_2007(&file, "Grüße")),
            ("2010", like_2010(&file, "Grüße")),
        ] {
            if let Some(path) = &given {
                std::fs::write(format!("{path}.{year}.xlsx"), &locked).expect("written");
            }
            assert!(is_locked(&locked), "{year}");
            assert!(unlock(&locked, "Grüße").expect("opened") == file, "{year}");
            assert_eq!(unlock(&locked, "Gruesse"), Err(Error::WrongPassword));
        }
    }

    #[test]
    fn broken_older_files_never_panic() {
        let locked = like_2007(&[7; 100], "a");
        let info = |change: &dyn Fn(&mut Vec<u8>)| {
            let c = cfb::Container::open(&locked).expect("a container");
            let mut info = c.stream("EncryptionInfo").expect("read").expect("there");
            change(&mut info);
            let content = c.stream("EncryptedPackage").expect("read").expect("there");
            unlock(&container(&info, &content).expect("a file"), "a")
        };
        assert_eq!(info(&|_| {}), Ok(vec![7; 100]));
        let full = 12 + 32 + 108 + 72;
        for n in (0..full).step_by(3) {
            assert!(info(&|i| i.truncate(n)).is_err(), "{n}");
        }
        // Where the key is made anew for each, some are enough.
        for at in (0..48).chain((48..full).step_by(11)) {
            for new in [0, 1, 0x7f, 0xff] {
                let _ = info(&|i| i[at] = new);
            }
        }
        // RC4 is not opened.
        let rc4 = info(&|i| i[20..24].copy_from_slice(&0x6801u32.to_le_bytes()));
        assert!(matches!(rc4, Err(Error::Unknown(_))));
    }

    const RANDOM: [u8; 160] = {
        let mut r = [0u8; 160];
        let mut i = 0;
        while i < 160 {
            r[i] = (i * 37 % 256) as u8;
            i += 1;
        }
        r
    };

    #[test]
    fn a_file_is_opened_again() {
        for size in [0, 1, 15, 16, 17, 4095, 4096, 4097, 100_000] {
            let file: Vec<u8> = (0..size).map(|i| (i % 253) as u8).collect();
            let locked = lock_with(&file, "Grüße 🔒", &RANDOM, 10).expect("locked");
            assert!(is_locked(&locked) && !is_locked(&file));
            assert!(
                unlock(&locked, "Grüße 🔒").expect("opened") == file,
                "{size}"
            );
            assert_eq!(unlock(&locked, "grüße 🔒"), Err(Error::WrongPassword));
            assert_eq!(unlock(&locked, ""), Err(Error::WrongPassword));
        }
        assert_eq!(unlock(b"PK\x03\x04", "x"), Err(Error::NotLocked));
        assert_eq!(lock(b"x", ""), Err(Error::BadPassword));
        assert_eq!(lock(b"x", &"x".repeat(256)), Err(Error::BadPassword));
        // The same file never gives the same bytes.
        let twice = [lock(b"x", "a"), lock(b"x", "a")].map(|l| l.expect("locked"));
        assert_ne!(twice[0], twice[1]);
        assert_eq!(unlock(&twice[0], "a").expect("opened"), b"x");
    }

    #[test]
    fn what_was_changed_is_not_opened() {
        let file = vec![5u8; 50_000];
        let locked = lock_with(&file, "a", &RANDOM, 10).expect("locked");
        let at = locked
            .windows(8)
            .position(|w| w == 50_000u64.to_le_bytes())
            .expect("the content");
        for (i, bit) in [(at, 1), (at + 8, 1), (at + 40_000, 0x80)] {
            let mut bad = locked.clone();
            bad[i] ^= bit;
            assert!(matches!(unlock(&bad, "a"), Err(Error::Damaged(_))), "{i}");
        }
        // Whatever is broken, nothing panics.
        let mut seed = 7u32;
        for _ in 0..5000 {
            let mut bad = locked.clone();
            for _ in 0..2 {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let i = (seed >> 4) as usize % (bad.len() - 50_000);
                let i = if i < at { i } else { i + 50_000 };
                bad[i] = (seed >> 24) as u8;
            }
            if let Ok(open) = unlock(&bad, "a") {
                assert!(open == file);
            }
        }
    }

    #[test]
    fn what_is_said_about_the_encryption() {
        // Elements without an end are looked at once.
        let start = std::time::Instant::now();
        for xml in ["<".repeat(200_000), format!("{}>", "<".repeat(200_000))] {
            assert!(element(&xml, "keyData").is_err());
            assert!(password_key(&xml).is_err());
            let info = [&[4, 0, 4, 0, 0x40, 0, 0, 0], xml.as_bytes()].concat();
            let file = container(&info, &[0; 8]).expect("a file");
            assert!(matches!(unlock(&file, "x"), Err(Error::Damaged(_))));
        }
        assert!(start.elapsed().as_secs() < 5, "{:?}", start.elapsed());

        // A key for a certificate may stand before the one for the password.
        let other = "<keyEncryptor uri=\"http://schemas.microsoft.com/office/2006/keyEncryptor/certificate\"><c:encryptedKey a=\"1\"/></keyEncryptor>";
        let ours =
            format!("<keyEncryptor uri=\"{BY_PASSWORD}\"><p:encryptedKey a=\"2\"/></keyEncryptor>");
        let key = password_key(&format!("{other}{ours}")).map(|a| attr(a, "a").map(str::to_owned));
        assert_eq!(key, Ok(Ok("2".to_owned())));
        assert!(matches!(password_key(other), Err(Error::Unknown(_))));
    }

    #[test]
    fn letters_for_bytes() {
        for (b, t) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
        ] {
            assert_eq!(base64(b.as_bytes()), t);
            assert_eq!(bytes(t).expect("bytes"), b.as_bytes());
        }
        assert!(bytes("Zm9*").is_err());
    }

    #[test]
    fn a_file_cannot_ask_for_endless_work() {
        let locked = lock_with(b"x", "a", &RANDOM, 10).expect("locked");
        let text = b"spinCount=\"10\" saltSize=\"16\"";
        let at = locked
            .windows(text.len())
            .position(|w| w == text)
            .expect("the count");
        let mut slow = locked.clone();
        slow[at..at + text.len()].copy_from_slice(b"spinCount=\"4000000000\"      ");
        assert!(matches!(unlock(&slow, "a"), Err(Error::Unknown(_))));
    }

    #[test]
    fn names_from_the_file_do_not_steer_a_terminal() {
        let name = format!("\u{1b}[2J\u{202e}MD5\n\u{200b}ü{}", "x".repeat(5000));
        let said = Way::read(&format!("hashAlgorithm=\"{name}\""))
            .err()
            .expect("an unknown way")
            .to_string();
        assert!(
            said.contains("it hashes with ?[2J?MD5???xxxxxxxxx;"),
            "{said}"
        );
        assert!(said.chars().all(|c| c == ' ' || c.is_ascii_graphic()));
    }
}
