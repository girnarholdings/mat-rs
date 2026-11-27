use std::fs::{self, File};
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use aes::Aes256;
use anyhow::{Context, Result, anyhow, bail};
use cbc::cipher::{BlockModeDecrypt, BlockModeEncrypt, KeyIvInit, block_padding::Pkcs7};
use flate2::read::GzDecoder;
use hmac::Hmac;
use pbkdf2::pbkdf2;
use rand::Rng;
use rsa::pkcs1::{DecodeRsaPrivateKey, DecodeRsaPublicKey};
use rsa::pkcs8::{DecodePrivateKey, DecodePublicKey};
use rsa::{Oaep, PrivateKey, PublicKey};
use sha1::Sha1;
use sha2::Sha256;
use tar::{Archive, EntryType};

const OPENSSL_SALT_MAGIC: &[u8; 8] = b"Salted__";
const OPENSSL_PBKDF2_ITER: u32 = 10_000;

type Aes256CbcEnc = cbc::Encryptor<Aes256>;
type Aes256CbcDec = cbc::Decryptor<Aes256>;

/// Digest used for RSA-OAEP key wrapping.
///
/// Upstream `scripts/encrypt_results.sh` and `scripts/collect.sh` invoke
/// `openssl pkeyutl -pkeyopt rsa_padding_mode:oaep` without `-pkeyopt rsa_oaep_md`,
/// which defaults to SHA-1 in OpenSSL. `Auto` tries SHA-1 first and falls back to SHA-256.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OaepDigest {
    Auto,
    Sha1,
    Sha256,
}

impl OaepDigest {
    pub fn parse(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "sha1" | "sha-1" => Ok(Self::Sha1),
            "sha256" | "sha-256" => Ok(Self::Sha256),
            other => bail!("unsupported OAEP digest: {other:?} (expected auto, sha1, or sha256)"),
        }
    }
}

pub fn load_private_key_pem(pem: &str) -> Result<PrivateKey> {
    PrivateKey::from_pkcs8_pem(pem)
        .or_else(|_| PrivateKey::from_pkcs1_pem(pem))
        .map_err(|e| anyhow!("failed to parse RSA private key PEM (PKCS#8 or PKCS#1): {e}"))
}

pub fn load_public_key_pem(pem: &str) -> Result<PublicKey> {
    PublicKey::from_public_key_pem(pem)
        .or_else(|_| PublicKey::from_pkcs1_pem(pem))
        .map_err(|e| anyhow!("failed to parse RSA public key PEM (SPKI or PKCS#1): {e}"))
}

pub fn rsa_oaep_encrypt(
    pub_key: &PublicKey,
    plaintext: &[u8],
    digest: OaepDigest,
) -> Result<Vec<u8>> {
    let mut rng = rand::rng();
    match digest {
        OaepDigest::Auto | OaepDigest::Sha1 => pub_key
            .encrypt(&mut rng, Oaep::<Sha1>::new(), plaintext)
            .map_err(|e| anyhow!("RSA-OAEP-SHA1 encrypt failed: {e}")),
        OaepDigest::Sha256 => pub_key
            .encrypt(&mut rng, Oaep::<Sha256>::new(), plaintext)
            .map_err(|e| anyhow!("RSA-OAEP-SHA256 encrypt failed: {e}")),
    }
}

pub fn rsa_oaep_decrypt(
    priv_key: &PrivateKey,
    ciphertext: &[u8],
    digest: OaepDigest,
) -> Result<Vec<u8>> {
    match digest {
        OaepDigest::Sha1 => priv_key
            .decrypt(Oaep::<Sha1>::new(), ciphertext)
            .map_err(|e| anyhow!("RSA-OAEP-SHA1 decrypt failed: {e}")),
        OaepDigest::Sha256 => priv_key
            .decrypt(Oaep::<Sha256>::new(), ciphertext)
            .map_err(|e| anyhow!("RSA-OAEP-SHA256 decrypt failed: {e}")),
        OaepDigest::Auto => priv_key
            .decrypt(Oaep::<Sha1>::new(), ciphertext)
            .or_else(|_| priv_key.decrypt(Oaep::<Sha256>::new(), ciphertext))
            .map_err(|e| anyhow!("RSA-OAEP decrypt failed with both SHA-1 and SHA-256: {e}")),
    }
}

fn derive_openssl_key_iv(passphrase: &[u8], salt: &[u8; 8]) -> ([u8; 32], [u8; 16]) {
    let mut key_iv = [0u8; 48];
    let _ = pbkdf2::<Hmac<Sha256>>(passphrase, salt, OPENSSL_PBKDF2_ITER, &mut key_iv);
    let mut key = [0u8; 32];
    let mut iv = [0u8; 16];
    key.copy_from_slice(&key_iv[..32]);
    iv.copy_from_slice(&key_iv[32..48]);
    (key, iv)
}

/// Encrypts bytes in OpenSSL `enc -aes-256-cbc -pbkdf2 -salt` format.
pub fn openssl_aes256_cbc_encrypt(plaintext: &[u8], passphrase: &[u8]) -> Result<Vec<u8>> {
    let mut salt = [0u8; 8];
    rand::rng().fill_bytes(&mut salt);
    let (key, iv) = derive_openssl_key_iv(passphrase, &salt);

    let ciphertext =
        Aes256CbcEnc::new(&key.into(), &iv.into()).encrypt_padded_vec::<Pkcs7>(plaintext);

    let mut out = Vec::with_capacity(16 + ciphertext.len());
    out.extend_from_slice(OPENSSL_SALT_MAGIC);
    out.extend_from_slice(&salt);
    out.extend_from_slice(&ciphertext);
    Ok(out)
}

/// Decrypts bytes produced by `openssl enc -aes-256-cbc -pbkdf2 -salt`.
pub fn openssl_aes256_cbc_decrypt(ciphertext: &[u8], passphrase: &[u8]) -> Result<Vec<u8>> {
    if ciphertext.len() < 16 || &ciphertext[..8] != OPENSSL_SALT_MAGIC {
        bail!("invalid OpenSSL salted ciphertext: missing 'Salted__' header");
    }
    let mut salt = [0u8; 8];
    salt.copy_from_slice(&ciphertext[8..16]);
    let body = &ciphertext[16..];
    if body.is_empty() || !body.len().is_multiple_of(16) {
        bail!("invalid AES-256-CBC ciphertext length: {}", body.len());
    }
    let (key, iv) = derive_openssl_key_iv(passphrase, &salt);
    Aes256CbcDec::new(&key.into(), &iv.into())
        .decrypt_padded_vec::<Pkcs7>(body)
        .map_err(|_| anyhow!("AES-256-CBC decryption failed (wrong passphrase or corrupted data)"))
}

/// Validates a tar entry path to guarantee no path traversal or absolute paths.
pub fn validate_archive_path(path: &Path) -> Result<PathBuf> {
    let mut clean = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::Normal(part) => clean.push(part),
            Component::CurDir => {}
            Component::ParentDir => {
                bail!(
                    "refusing archive member escaping output directory: {}",
                    path.display()
                );
            }
            Component::RootDir | Component::Prefix(_) => {
                bail!("refusing absolute archive member path: {}", path.display());
            }
        }
    }
    if clean.as_os_str().is_empty() {
        bail!("refusing empty archive member path");
    }
    Ok(clean)
}

/// Safely extracts a `.tar.gz` stream into `out_dir`, rejecting `..` traversal,
/// absolute paths, symlinks, hardlinks, and special device entries.
pub fn safe_extract_tar_gz<R: Read>(reader: R, out_dir: &Path) -> Result<Vec<PathBuf>> {
    fs::create_dir_all(out_dir)
        .with_context(|| format!("failed to create output dir {}", out_dir.display()))?;
    let gz = GzDecoder::new(reader);
    let mut archive = Archive::new(gz);
    let mut extracted = Vec::new();

    for entry in archive.entries().context("failed to read tar entries")? {
        let mut entry = entry.context("corrupt tar entry")?;
        let entry_type = entry.header().entry_type();
        if entry_type == EntryType::Symlink || entry_type == EntryType::Link {
            let p = entry.path().unwrap_or_default();
            bail!("refusing symlink/hardlink in archive: {}", p.display());
        }
        let raw_path = entry
            .path()
            .context("invalid UTF-8/path in tar header")?
            .into_owned();
        // Allow root `./` directory entries silently.
        if raw_path == Path::new(".") || raw_path == Path::new("./") {
            continue;
        }
        let rel = validate_archive_path(&raw_path)?;
        let dest = out_dir.join(&rel);

        match entry_type {
            EntryType::Directory => {
                fs::create_dir_all(&dest)?;
            }
            EntryType::Regular | EntryType::Continuous => {
                if let Some(parent) = dest.parent() {
                    fs::create_dir_all(parent)?;
                }
                let mut out_file = File::create(&dest)
                    .with_context(|| format!("failed to create {}", dest.display()))?;
                std::io::copy(&mut entry, &mut out_file)?;
                extracted.push(dest);
            }
            other => {
                bail!(
                    "refusing unsupported tar entry type {other:?} for {}",
                    raw_path.display()
                );
            }
        }
    }

    Ok(extracted)
}

/// Decrypts a hybrid-encrypted artifact pair (`<name>.key.bin` + `<name>.tgz.enc`)
/// produced by `scripts/encrypt_results.sh` and safely extracts it to `out_dir`.
pub fn decrypt_and_extract_artifact(
    key_bin_path: &Path,
    tgz_enc_path: &Path,
    private_key_pem_path: &Path,
    out_dir: &Path,
    digest: OaepDigest,
) -> Result<Vec<PathBuf>> {
    let pem = fs::read_to_string(private_key_pem_path).with_context(|| {
        format!(
            "failed to read private key {}",
            private_key_pem_path.display()
        )
    })?;
    let priv_key = load_private_key_pem(&pem)?;
    let enc_key = fs::read(key_bin_path)
        .with_context(|| format!("failed to read wrapped key {}", key_bin_path.display()))?;
    let passphrase = rsa_oaep_decrypt(&priv_key, &enc_key, digest)?;

    let enc_tgz = fs::read(tgz_enc_path).with_context(|| {
        format!(
            "failed to read encrypted archive {}",
            tgz_enc_path.display()
        )
    })?;
    let tgz_bytes = openssl_aes256_cbc_decrypt(&enc_tgz, &passphrase)?;

    safe_extract_tar_gz(&tgz_bytes[..], out_dir)
}
