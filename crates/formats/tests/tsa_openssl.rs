//! 7-0 §8.7 (D627): a token made like the fake service's is accepted by `openssl ts -verify` — the check anyone can run
//! without OneDesk. Skipped (with a note) when `openssl` is not on this machine.
#![cfg(feature = "tsa")]

use onedesk_formats::tsa;
use sha2::{Digest, Sha256};

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!("{}/tests/data/tsa/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

#[test]
fn openssl_accepts_a_token() {
    if std::process::Command::new("openssl").arg("version").output().is_err() {
        eprintln!("NOTE: openssl not found; the openssl ts -verify check is skipped");
        return;
    }
    let statement = b"onedesk-proof/1\nroot sha256 dc200c7e1ba2cde92f9261e2a2742ca3ce7d7193708711d95cedae6b1f0af21e";
    let digest: [u8; 32] = Sha256::digest(statement).into();
    let key = onedesk_formats::keys::unhex(std::str::from_utf8(&fixture("tsa.key.hex")).unwrap().trim()).unwrap();
    let resp = tsa::testing::answer(&key, &fixture("tsa.der"), &tsa::request(&digest, 7), 1_796_600_100_250, 9).unwrap();
    let token = tsa::token_of_response(&resp).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let tok = dir.path().join("token.tst");
    let data = dir.path().join("statement.txt");
    std::fs::write(&tok, &token).unwrap();
    std::fs::write(&data, statement).unwrap();
    let ca = format!("{}/tests/data/tsa/ca.pem", env!("CARGO_MANIFEST_DIR"));
    let out = std::process::Command::new("openssl")
        .args(["ts", "-verify", "-token_in", "-in"])
        .arg(&tok)
        .arg("-data")
        .arg(&data)
        .args(["-CAfile", &ca])
        .output()
        .unwrap();
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success() && text.contains("Verification: OK"), "{text}");
}
