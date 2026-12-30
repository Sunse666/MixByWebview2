//! Proof that a command reached the backend from the injected page script.
//!
//! The injected script runs in the page's own JavaScript world, and Tauri delivers `invoke`
//! through `window.fetch`, which a page may wrap. Anything the script sends is therefore
//! visible to the page it runs in, and a secret it carries is a secret the page can steal
//! and reuse for anything. So the injected script does not carry a bearer token: it signs
//! each request with a key that never leaves its closure, over the arguments the backend
//! is about to act on and a counter that only goes up. A page that reads a proof has a
//! proof for a request that was already made, and cannot turn it into a proof for another
//! action or use it again later.
//!
//! `injected/proof.js` is the other half; `scripts/check-shortcuts.mjs` checks that the two
//! produce the same signature.

use hmac::{Hmac, Mac};
use sha2::Sha256;
use std::collections::VecDeque;
use std::sync::OnceLock;

type HmacSha256 = Hmac<Sha256>;

/// How many documents' counters are remembered: one entry per document that has sent a
/// command, which is far more than a session with a window goes through.
const RING: usize = 256;

/// What the injected script attaches to a command it sends.
#[derive(serde::Deserialize, Clone, Debug)]
pub struct Proof {
    /// Random per document, 32 hex characters.
    pub doc: String,
    /// How many requests this document has sent, counting from one.
    pub seq: u64,
    /// Lower-case hex of the signature.
    pub mac: String,
}

static SECRET: OnceLock<[u8; 32]> = OnceLock::new();
static SEEN: parking_lot::Mutex<VecDeque<(String, u64)>> = parking_lot::Mutex::new(VecDeque::new());

fn secret() -> &'static [u8; 32] {
    SECRET.get_or_init(|| {
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes).expect("the operating system must provide randomness");
        bytes
    })
}

/// The per-run key as the injected wrapper carries it.
pub fn secret_hex() -> String {
    hex(secret())
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if text.len() % 2 != 0 {
        return None;
    }
    let digit = |byte: u8| match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    };
    text.as_bytes()
        .chunks(2)
        .map(|pair| Some(digit(pair[0])? * 16 + digit(pair[1])?))
        .collect()
}

/// The exact bytes a proof signs. `injected/proof.js` builds the same string.
pub fn message(doc: &str, seq: u64, command: &str, bind: &str) -> String {
    format!("mix/1\n{doc}\n{seq}\n{command}\n{bind}")
}

fn mac(key: &[u8], data: &[u8]) -> HmacSha256 {
    let mut mac = HmacSha256::new_from_slice(key).expect("hmac takes a key of any length");
    mac.update(data);
    mac
}

#[cfg(test)]
fn sign(key: &[u8], doc: &str, seq: u64, command: &str, bind: &str) -> Vec<u8> {
    mac(key, message(doc, seq, command, bind).as_bytes())
        .finalize()
        .into_bytes()
        .to_vec()
}

/// A proof for a call made by this process rather than by the injected script.
///
/// Only the debug hooks in `debug.rs` use this, to stand in for the click a person would
/// make on a page. Nothing a page can reach ever gets one: it is minted here, in Rust, and
/// no command takes a proof from anywhere but the caller it is verifying. Compiled with the
/// hooks it serves - they exist only under debug assertions - so a release build is not
/// left holding a function nothing can call.
#[cfg(debug_assertions)]
pub fn minted(command: &str, bind: &str) -> Proof {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).expect("the operating system must provide randomness");
    let doc = hex(&bytes);
    let seq = 1;
    let mac = mac(secret(), message(&doc, seq, command, bind).as_bytes())
        .finalize()
        .into_bytes();
    Proof {
        doc,
        seq,
        mac: hex(&mac),
    }
}

/// Checks a proof and marks its counter as used.
///
/// `bind` is the part of the request the backend acts on: a proof made for one combination
/// or one address is not a proof for another.
pub fn verify(proof: &Proof, command: &str, bind: &str) -> Result<(), String> {
    let malformed = || "malformed proof".to_string();
    if proof.doc.len() != 32 || !proof.doc.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(malformed());
    }
    if proof.seq == 0 || proof.seq > u32::MAX as u64 {
        return Err(malformed());
    }
    let given = unhex(&proof.mac).ok_or_else(malformed)?;
    mac(
        secret(),
        message(&proof.doc, proof.seq, command, bind).as_bytes(),
    )
    .verify_slice(&given)
    .map_err(|_| "proof does not match".to_string())?;
    // Only a proof that matched may touch the counters: a page could otherwise push the
    // real documents out of the ring with made-up ones and have an old proof accepted.
    let mut seen = SEEN.lock();
    match seen.iter_mut().find(|(doc, _)| *doc == proof.doc) {
        Some((_, last)) if proof.seq > *last => {
            *last = proof.seq;
            Ok(())
        }
        Some(_) => Err("proof has already been used".to_string()),
        None => {
            if seen.len() >= RING {
                seen.pop_front();
            }
            seen.push_back((proof.doc.clone(), proof.seq));
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

    fn proof_for(doc: &str, seq: u64, command: &str, bind: &str) -> Proof {
        Proof {
            doc: doc.to_string(),
            seq,
            mac: hex(&sign(secret(), doc, seq, command, bind)),
        }
    }

    #[test]
    fn the_hmac_matches_the_published_vectors() {
        // RFC 4231, cases 1, 2 and 6 (a key longer than the block size).
        let key = unhex("0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b");
        assert_eq!(
            hex(&mac(&key.unwrap(), b"Hi There").finalize().into_bytes()),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
        assert_eq!(
            hex(&mac(b"Jefe", b"what do ya want for nothing?")
                .finalize()
                .into_bytes()),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
        let long = unhex(&"aa".repeat(131)).unwrap();
        assert_eq!(
            hex(&mac(
                &long,
                b"Test Using Larger Than Block-Size Key - Hash Key First"
            )
            .finalize()
            .into_bytes()),
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );
    }

    #[test]
    fn the_injected_script_signs_the_same_bytes() {
        // The same key, message and answer that scripts/check-shortcuts.mjs computes with
        // the JavaScript in injected/proof.js. If either side changes its message format,
        // this is the test that notices.
        assert_eq!(
            message("0123456789abcdef0123456789abcdef", 1, "shortcut", "ctrl+t"),
            "mix/1\n0123456789abcdef0123456789abcdef\n1\nshortcut\nctrl+t"
        );
        assert_eq!(
            hex(&sign(
                &unhex(KEY).unwrap(),
                "0123456789abcdef0123456789abcdef",
                1,
                "shortcut",
                "ctrl+t"
            )),
            "2dfb15a73f13edd8099d90b72389421c8f72843a248d219bc9b4ea3ce9443aa8"
        );
    }

    #[test]
    fn a_proof_the_script_signed_is_accepted() {
        let doc = "11111111111111111111111111111111";
        assert!(verify(
            &proof_for(doc, 1, "shortcut", "ctrl+t"),
            "shortcut",
            "ctrl+t"
        )
        .is_ok());
        assert!(verify(
            &proof_for(doc, 2, "shortcut", "ctrl+t"),
            "shortcut",
            "ctrl+t"
        )
        .is_ok());
    }

    #[test]
    fn a_proof_for_another_command_or_argument_is_refused() {
        let doc = "22222222222222222222222222222222";
        let proof = proof_for(doc, 1, "shortcut", "ctrl+t");
        assert!(verify(&proof, "video_download", "ctrl+t").is_err());
        // The page's own events are what a proof cannot be re-pointed at: this is the
        // key press the reader made turned into closing the window.
        assert!(verify(&proof, "shortcut", "ctrl+q").is_err());
        assert!(verify(&proof, "shortcut", "").is_err());
        assert!(verify(
            &proof_for(doc, 1, "shortcut", "ctrl+q"),
            "shortcut",
            "ctrl+t"
        )
        .is_err());
    }

    #[test]
    fn a_made_up_signature_is_refused() {
        let doc = "33333333333333333333333333333333";
        let mut proof = proof_for(doc, 1, "shortcut", "ctrl+t");
        proof.mac = "00".repeat(32);
        assert!(verify(&proof, "shortcut", "ctrl+t").is_err());
        proof.mac = "zz".to_string();
        assert!(verify(&proof, "shortcut", "ctrl+t").is_err());
        proof.mac = String::new();
        assert!(verify(&proof, "shortcut", "ctrl+t").is_err());
    }

    #[test]
    fn a_counter_never_goes_back() {
        let doc = "44444444444444444444444444444444";
        assert!(verify(&proof_for(doc, 3, "shortcut", "a"), "shortcut", "a").is_ok());
        // The page saw the request go out and sent it again.
        assert!(verify(&proof_for(doc, 3, "shortcut", "a"), "shortcut", "a").is_err());
        assert!(verify(&proof_for(doc, 2, "shortcut", "a"), "shortcut", "a").is_err());
        assert!(verify(&proof_for(doc, 4, "shortcut", "a"), "shortcut", "a").is_ok());
    }

    #[test]
    fn a_proof_of_another_document_is_not_taken_for_a_new_one() {
        // Each document has its own counter, so a proof from a document the ring has
        // forgotten cannot be presented as the first of a new one.
        let doc = "55555555555555555555555555555555";
        assert!(verify(&proof_for(doc, 9, "shortcut", "a"), "shortcut", "a").is_ok());
        let other = "66666666666666666666666666666666";
        assert!(verify(&proof_for(other, 1, "shortcut", "a"), "shortcut", "a").is_ok());
        assert!(verify(&proof_for(doc, 9, "shortcut", "a"), "shortcut", "a").is_err());
        assert!(verify(&proof_for(other, 1, "shortcut", "a"), "shortcut", "a").is_err());
    }

    #[test]
    fn a_malformed_proof_is_refused() {
        let doc = "77777777777777777777777777777777";
        let good = proof_for(doc, 1, "shortcut", "ctrl+t");
        for bad in [
            Proof {
                doc: String::new(),
                ..good.clone()
            },
            Proof {
                doc: "0123456789abcdef".to_string(),
                ..good.clone()
            },
            Proof {
                doc: "0123456789abcdef0123456789abcdg".to_string(),
                ..good.clone()
            },
            Proof {
                seq: 0,
                ..good.clone()
            },
            Proof {
                seq: u64::MAX,
                ..good.clone()
            },
        ] {
            assert_eq!(
                verify(&bad, "shortcut", "ctrl+t").unwrap_err(),
                "malformed proof",
                "{bad:?}"
            );
        }
    }

    #[test]
    fn hex_round_trips() {
        assert_eq!(unhex("00ff10").unwrap(), vec![0, 255, 16]);
        assert_eq!(hex(&[0, 255, 16]), "00ff10");
        assert!(unhex("0").is_none());
        assert!(unhex("0g").is_none());
    }
}
