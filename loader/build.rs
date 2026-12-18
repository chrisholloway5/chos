//! Puts the public keys and the lowest allowed OS version into the loader.
//!
//! `CHOS_PUBLIC_KEYS`: full names of the public key files, with `:` in between.
//! `CHOS_LOWEST_VERSION`: a number. Needed with keys, so that nobody forgets it and
//! lets old versions back in.
//!
//! Without keys the loader still builds, but refuses every image.

use std::collections::BTreeSet;
use std::path::Path;
use std::{env, fs};

const KEY_LEN: usize = 1984; // PUBLIC_KEY_LEN
const MAX_KEYS: usize = 4;

fn main() {
    for name in ["CHOS_PUBLIC_KEYS", "CHOS_LOWEST_VERSION"] {
        println!("cargo::rerun-if-env-changed={name}");
    }
    println!("cargo::rerun-if-changed=build.rs");
    let out = env::var("OUT_DIR").expect("cargo sets this");
    let out = Path::new(&out);

    let names = env::var("CHOS_PUBLIC_KEYS").unwrap_or_default();
    if !names.is_empty() {
        // Cargo only looks at file times. An older file moved over a key would go
        // unnoticed, and the loader would still trust the old key. So name a file
        // that never exists, which makes Cargo run this every time.
        println!("cargo::rerun-if-changed=always-read-the-keys-again");
    }
    let mut keys = BTreeSet::new();
    let mut slots = String::new();
    for name in names.split(':').filter(|name| !name.is_empty()) {
        assert!(Path::new(name).is_absolute(), "{name}: give the full name of the key file");
        let key = fs::read(name).unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_eq!(key.len(), KEY_LEN, "{name} is not a public key made by chos-pack");
        fs::write(out.join(format!("key{}", keys.len())), &key).expect("write the key");
        slots += &format!("*include_bytes!(\"key{}\"),", keys.len());
        assert!(keys.insert(key), "{name} is in the list twice");
    }
    assert!(keys.len() <= MAX_KEYS, "there is room for {MAX_KEYS} keys");

    let lowest = match env::var("CHOS_LOWEST_VERSION") {
        Ok(lowest) => lowest.parse().expect("CHOS_LOWEST_VERSION must be a number"),
        Err(_) => {
            assert!(keys.is_empty(), "give CHOS_LOWEST_VERSION too, the lowest version to allow");
            u64::MAX // there are no keys, so nothing can start anyway
        }
    };
    let text = format!(
        "pub static KEYS: [PublicKey; {}] = [{slots}];\npub const LOWEST_VERSION: u64 = {lowest};\n",
        keys.len()
    );
    fs::write(out.join("trusted.rs"), text).expect("write the list of keys");
}
