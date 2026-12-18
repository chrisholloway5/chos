//! Private keys, and signing with them.
//!
//! A private key is 64 random bytes: one half for ML-DSA-65, then one half for
//! Ed25519, as RFC 10073 stores them. Both halves are always made together and
//! used only for this. They are never shown and are wiped from memory after use.

use chos_abi::image::{self, CLASSIC_LEN, HEADER_LEN, POST_QUANTUM_LEN, SIGNATURE_LEN, Signature};
use chos_loader::signature::{LABEL, PUBLIC_KEY_LEN, PURPOSE, PublicKey, bind};
use ed25519_dalek::Signer;
use ml_dsa::{EncodedVerifyingKey, MlDsa65};
use std::error::Error;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;
use zeroize::Zeroizing;

pub const PRIVATE_KEY_LEN: usize = 64;

pub struct PrivateKey {
    bytes: Zeroizing<[u8; PRIVATE_KEY_LEN]>,
}

impl PrivateKey {
    pub fn from_bytes(bytes: Zeroizing<[u8; PRIVATE_KEY_LEN]>) -> Self {
        PrivateKey { bytes }
    }

    pub fn random() -> Result<Self, Box<dyn Error>> {
        let mut bytes = Zeroizing::new([0; PRIVATE_KEY_LEN]);
        getrandom::fill(&mut *bytes)?;
        Ok(Self::from_bytes(bytes))
    }

    fn post_quantum(&self) -> ml_dsa::SigningKey<MlDsa65> {
        let seed: &ml_dsa::Seed = self.bytes[..32].try_into().expect("32 bytes");
        ml_dsa::SigningKey::from_seed(seed)
    }

    fn classic(&self) -> ed25519_dalek::SigningKey {
        let seed: &[u8; 32] = self.bytes[32..].try_into().expect("32 bytes");
        ed25519_dalek::SigningKey::from_bytes(seed)
    }

    pub fn public(&self) -> PublicKey {
        let post_quantum: EncodedVerifyingKey<MlDsa65> =
            self.post_quantum().expanded_key().verifying_key().encode();
        let classic = self.classic().verifying_key().to_bytes();
        let mut key = [0; PUBLIC_KEY_LEN];
        key[..post_quantum.len()].copy_from_slice(&post_quantum);
        key[post_quantum.len()..].copy_from_slice(&classic);
        key
    }

    /// The same key and message always give the same signature, so that anyone
    /// with the key can make exactly the same image again.
    pub fn sign(&self, purpose: &[u8], message: &[u8]) -> Result<Signature, Box<dyn Error>> {
        let bound = bind(purpose, message).ok_or("the purpose is too long")?;
        let post_quantum =
            self.post_quantum().expanded_key().sign_deterministic(bound.bytes(), LABEL)?.encode();
        let classic: [u8; CLASSIC_LEN] = self.classic().sign(bound.bytes()).to_bytes();
        let mut signature = [0; SIGNATURE_LEN];
        signature[..POST_QUANTUM_LEN].copy_from_slice(&post_quantum);
        signature[POST_QUANTUM_LEN..].copy_from_slice(&classic);
        Ok(signature)
    }

    pub fn sign_header(&self, header: &mut [u8; HEADER_LEN]) -> Result<(), Box<dyn Error>> {
        let signature = self.sign(PURPOSE, &image::signed_part(header))?;
        image::set_signature(header, &signature);
        Ok(())
    }

    /// Creates a new file that only its owner can read.
    pub fn save(&self, name: &Path) -> Result<(), Box<dyn Error>> {
        refuse_project_folder(name)?;
        let mut file = OpenOptions::new().write(true).create_new(true).mode(0o600).open(name)?;
        // Some drives cannot keep a file private, such as C: seen from WSL. So
        // look before anything secret is written.
        let saved = check_private(&file)
            .and_then(|()| Ok(file.write_all(&*self.bytes)?))
            .and_then(|()| Ok(file.sync_all()?));
        if saved.is_err() {
            fs::remove_file(name)?;
        }
        saved
    }

    pub fn load(name: &Path) -> Result<Self, Box<dyn Error>> {
        refuse_project_folder(&fs::canonicalize(name)?)?;
        let mut file = File::open(name)?;
        check_private(&file)?;
        if file.metadata()?.len() != PRIVATE_KEY_LEN as u64 {
            return Err("this is not a private key made by chos-pack".into());
        }
        let mut bytes = Zeroizing::new([0; PRIVATE_KEY_LEN]);
        file.read_exact(&mut *bytes)?;
        Ok(Self::from_bytes(bytes))
    }
}

fn check_private(file: &File) -> Result<(), Box<dyn Error>> {
    if file.metadata()?.mode() & 0o077 != 0 {
        return Err("other people on this PC could read the private key file. Keep it in a \
                    folder under your Linux home folder, with permission 600"
            .into());
    }
    Ok(())
}

/// A private key in a project folder is one mistake away from being published.
fn refuse_project_folder(name: &Path) -> Result<(), Box<dyn Error>> {
    let folder = match name.parent() {
        Some(folder) if folder != Path::new("") => folder,
        _ => Path::new("."),
    };
    for folder in fs::canonicalize(folder)?.ancestors() {
        if folder.join(".git").exists() || folder.join("abi/src/image.rs").exists() {
            let folder = folder.display();
            return Err(format!("keep private keys outside the project folder {folder}").into());
        }
    }
    Ok(())
}
