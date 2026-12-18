//! Makes keys, and makes and checks signed OS images. Runs under Linux.
//!
//! It only ever creates new files, so a mistyped name cannot damage a drive.

mod key;
#[cfg(test)]
mod tests;

use chos_abi::image::{HEADER_LEN, Header};
use chos_loader::signature::{PublicKey, key_name};
use chos_loader::stop::{KeyName, Stop};
use chos_loader::trust::Trusted;
use key::PrivateKey;
use sha2::{Digest, Sha256};
use std::error::Error;
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;
use std::process::ExitCode;

const HELP: &str = "use:
  chos-pack make-key PRIVATE PUBLIC
  chos-pack sign PRIVATE VERSION CONTENTS IMAGE
  chos-pack check PUBLIC LOWEST_VERSION IMAGE

PRIVATE is the secret key file. It must stay outside the project folder.
PUBLIC is the matching key that goes into the loader.
VERSION is the version of the OS: a whole number that only ever goes up.";

fn main() -> ExitCode {
    let words: Result<Vec<_>, _> =
        std::env::args_os().skip(1).map(|word| word.into_string()).collect();
    let words = words.unwrap_or_default(); // an unreadable name shows the help
    let words: Vec<_> = words.iter().map(String::as_str).collect();
    let done = match words[..] {
        ["make-key", private, public] => make_key(private.as_ref(), public.as_ref()),
        ["sign", private, version, contents, image] => {
            sign_file(private.as_ref(), version, contents.as_ref(), image.as_ref())
        }
        ["check", public, lowest, image] => check_file(public.as_ref(), lowest, image.as_ref()),
        _ => Err(HELP.into()),
    };
    match done {
        Ok(text) => {
            println!("{text}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

type Answer = Result<String, Box<dyn Error>>;

fn make_key(private: &Path, public: &Path) -> Answer {
    let key = PrivateKey::random()?;
    // The public half goes first: without it, the private half would be useless.
    create(public, &[&key.public()])?;
    if let Err(error) = key.save(private) {
        fs::remove_file(public)?;
        return Err(error);
    }
    Ok(format!("made key {}", KeyName(key_name(&key.public()))))
}

fn sign_file(private: &Path, version: &str, contents: &Path, image: &Path) -> Answer {
    let key = PrivateKey::load(private)?;
    let contents = fs::read(contents)?;
    let header = signed_header(&key, version.parse()?, &contents)?;
    create(image, &[&header, &contents])?;
    Ok(format!("signed with key {}", KeyName(key_name(&key.public()))))
}

fn check_file(public: &Path, lowest: &str, image: &Path) -> Answer {
    let key: PublicKey =
        fs::read(public)?.try_into().map_err(|_| "this is not a public key made by chos-pack")?;
    let trusted = Trusted { keys: &[key], lowest_version: lowest.parse()? };
    let header = check(&trusted, &fs::read(image)?).map_err(|reason| reason.to_string())?;
    Ok(format!("good image, OS version {}", header.os_version))
}

fn create(name: &Path, parts: &[&[u8]]) -> Result<(), Box<dyn Error>> {
    let mut file =
        File::create_new(name).map_err(|error| format!("{}: {error}", name.display()))?;
    for part in parts {
        file.write_all(part)?;
    }
    Ok(())
}

fn signed_header(
    key: &PrivateKey,
    os_version: u64,
    contents: &[u8],
) -> Result<[u8; HEADER_LEN], Box<dyn Error>> {
    let public = key.public();
    let header = Header {
        length: contents.len() as u64,
        sha256: Sha256::digest(contents).into(),
        os_version,
        key_name: key_name(&public),
    };
    let mut bytes = header.to_bytes();
    key.sign_header(&mut bytes)?;
    // Never hand out an image that the loader would refuse.
    let trusted = Trusted { keys: &[public], lowest_version: 0 };
    trusted.check(&bytes, u64::MAX).map_err(|reason| reason.to_string())?;
    Ok(bytes)
}

/// The same checks as the loader makes, in the same order.
fn check(trusted: &Trusted, image: &[u8]) -> Result<Header, Stop> {
    let (header, contents) = image.split_first_chunk::<HEADER_LEN>().ok_or(Stop::NotAnImage)?;
    let header = trusted.check(header, image.len() as u64)?;
    if Sha256::digest(&contents[..header.length as usize])[..] != header.sha256 {
        return Err(Stop::DamagedImage);
    }
    Ok(header)
}
