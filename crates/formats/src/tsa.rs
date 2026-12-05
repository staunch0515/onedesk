//! 7-0 §8.3 (D627): RFC 3161 time-stamp tokens — a public time-stamp service's slip saying “this digest was shown to me
//! at that time”. Here: the request a client sends, the answer read (`TimeStampResp`), and a token checked against the
//! digest it should be of: the CMS signed data (RFC 5652), its `TSTInfo`, the signed attributes, the signature by the
//! certificate the token carries (RSA PKCS#1 v1.5, ECDSA P-256 or P-384). Which service to believe is the reader's: a
//! token names its signer by the SHA-256 of its certificate (spec §27); the certificate chain is not followed.
//!
//! `testing`: a fake service for tests (signs with a test key), never used by the app.

use cms::cert::CertificateChoices;
use cms::content_info::ContentInfo;
use cms::signed_data::{SignedData, SignerIdentifier};
use der::asn1::{Any, ObjectIdentifier, OctetString};
use der::{Decode, Encode, Reader, SliceReader, Tag, Tagged};
use sha2::{Digest, Sha256, Sha384, Sha512};
use x509_cert::Certificate;

use crate::error::{FormatError, Reason};

const ID_SIGNED_DATA: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.7.2");
const ID_CT_TSTINFO: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.9.16.1.4");
const ID_CONTENT_TYPE: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.9.3");
const ID_MESSAGE_DIGEST: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.9.4");
const SHA256: ObjectIdentifier = ObjectIdentifier::new_unwrap("2.16.840.1.101.3.4.2.1");
const SHA384: ObjectIdentifier = ObjectIdentifier::new_unwrap("2.16.840.1.101.3.4.2.2");
const SHA512: ObjectIdentifier = ObjectIdentifier::new_unwrap("2.16.840.1.101.3.4.2.3");
const RSA: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.1.1");
const RSA_SHA256: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.1.11");
const RSA_SHA384: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.1.12");
const RSA_SHA512: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.1.13");
const ECDSA_SHA256: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.10045.4.3.2");
const ECDSA_SHA384: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.10045.4.3.3");
const ECDSA_SHA512: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.10045.4.3.4");
const EC_PUBLIC_KEY: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.10045.2.1");
const P256: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.10045.3.1.7");
const P384: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.3.132.0.34");
const CN: ObjectIdentifier = ObjectIdentifier::new_unwrap("2.5.4.3");

/// The largest answer read (a token with its certificates is a few kilobytes).
pub const MAX_TOKEN: usize = 256 * 1024;

/// A token checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenCheck {
    /// The time it gives (milliseconds since the epoch): `genTime`.
    pub at: i64,
    /// SHA-256 of the signing certificate, lowercase hex: who the reader believes.
    pub cert: String,
    /// The signer's name (its certificate's common name, else the whole subject).
    pub name: String,
    /// The service's policy.
    pub policy: String,
}

fn bad(what: &'static str) -> FormatError {
    FormatError::from(Reason::Schema(what))
}

fn der_bad(what: &'static str) -> impl Fn(der::Error) -> FormatError {
    move |e| FormatError::with(Reason::Schema(what), e.to_string())
}

/// A request for `digest` (SHA-256, 32 bytes), asking for the certificate in the answer; `nonce` makes it one of a kind.
pub fn request(digest: &[u8; 32], nonce: u64) -> Vec<u8> {
    fn tlv(tag: u8, body: &[u8]) -> Vec<u8> {
        let mut out = vec![tag];
        let n = body.len();
        if n < 0x80 {
            out.push(n as u8);
        } else {
            out.extend([0x81, n as u8]);
        }
        out.extend_from_slice(body);
        out
    }
    let alg = tlv(0x30, &[&[0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01][..], &[0x05, 0x00][..]].concat());
    let imprint = tlv(0x30, &[alg, tlv(0x04, digest)].concat());
    let mut n = nonce.to_be_bytes().to_vec();
    while n.len() > 1 && n[0] == 0 && n[1] < 0x80 {
        n.remove(0);
    }
    if n[0] >= 0x80 {
        n.insert(0, 0);
    }
    tlv(0x30, &[tlv(0x02, &[1]), imprint, tlv(0x02, &n), vec![0x01, 0x01, 0xff]].concat())
}

/// The token of a service's answer (`TimeStampResp`): refused (`badSignature`) when the service said no.
pub fn token_of_response(resp: &[u8]) -> Result<Vec<u8>, FormatError> {
    if resp.len() > MAX_TOKEN {
        return Err(Reason::TooBig.into());
    }
    let mut r = SliceReader::new(resp).map_err(der_bad("timeStampResp"))?;
    let token = r
        .sequence(|r| {
            let status: Any = r.decode()?;
            let mut s = SliceReader::new(status.value())?;
            let code: u8 = s.decode()?;
            let token: Option<Any> = if r.is_finished() { None } else { Some(r.decode()?) };
            while !r.is_finished() {
                let _: Any = r.decode()?;
            }
            Ok((code, token))
        })
        .map_err(der_bad("timeStampResp"))?;
    match token {
        (0 | 1, Some(t)) => t.to_der().map_err(der_bad("timeStampResp")),
        _ => Err(Reason::BadSignature.into()),
    }
}

/// `YYYYMMDDHHMMSS[.f…]Z` → milliseconds.
fn gen_time(bytes: &[u8]) -> Option<i64> {
    let s = std::str::from_utf8(bytes).ok()?.strip_suffix('Z')?;
    let (whole, frac) = s.split_once('.').unwrap_or((s, ""));
    if whole.len() != 14 || !whole.bytes().all(|b| b.is_ascii_digit()) || !frac.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n = |a: usize, b: usize| whole[a..b].parse::<i64>().ok();
    let (y, mo, d, h, mi, sec) = (n(0, 4)?, n(4, 6)?, n(6, 8)?, n(8, 10)?, n(10, 12)?, n(12, 14)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || sec > 60 {
        return None;
    }
    // Days from the civil date (Howard Hinnant's algorithm).
    let (yy, mm) = if mo <= 2 { (y - 1, mo + 9) } else { (y, mo - 3) };
    let era = yy.div_euclid(400);
    let yoe = yy - era * 400;
    let doy = (153 * mm + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let ms: i64 = format!("{:0<3}", &frac[..frac.len().min(3)]).parse().unwrap_or(0);
    Some(((days * 24 + h) * 60 + mi) * 60_000 + sec * 1000 + ms)
}

fn hash_with(alg: &ObjectIdentifier, data: &[u8]) -> Option<Vec<u8>> {
    Some(match *alg {
        SHA256 => Sha256::digest(data).to_vec(),
        SHA384 => Sha384::digest(data).to_vec(),
        SHA512 => Sha512::digest(data).to_vec(),
        _ => return None,
    })
}

/// The fields of a `TSTInfo` this needs: policy, message imprint, time.
struct TstInfo {
    policy: ObjectIdentifier,
    imprint_alg: ObjectIdentifier,
    imprint: Vec<u8>,
    at: i64,
}

fn tst_info(bytes: &[u8]) -> Result<TstInfo, FormatError> {
    let mut r = SliceReader::new(bytes).map_err(der_bad("tstInfo"))?;
    let (policy, imprint_alg, imprint, time) = r
        .sequence(|r| {
            let _version: u8 = r.decode()?;
            let policy: ObjectIdentifier = r.decode()?;
            let (alg, digest) = r.sequence(|r| {
                let alg: x509_cert::spki::AlgorithmIdentifierOwned = r.decode()?;
                let digest: OctetString = r.decode()?;
                Ok((alg.oid, digest.into_bytes()))
            })?;
            let _serial: Any = r.decode()?;
            let time: Any = r.decode()?;
            while !r.is_finished() {
                let _: Any = r.decode()?;
            }
            Ok((policy, alg, digest, time))
        })
        .map_err(der_bad("tstInfo"))?;
    if time.tag() != Tag::GeneralizedTime {
        return Err(bad("genTime"));
    }
    let at = gen_time(time.value()).ok_or_else(|| bad("genTime"))?;
    Ok(TstInfo { policy, imprint_alg, imprint, at })
}

fn name_of(cert: &Certificate) -> String {
    for rdn in cert.tbs_certificate.subject.0.iter() {
        for atv in rdn.0.iter() {
            if atv.oid == CN {
                if let Ok(s) = der::asn1::Utf8StringRef::try_from(&atv.value) {
                    return s.as_str().to_string();
                }
                if let Ok(s) = der::asn1::PrintableStringRef::try_from(&atv.value) {
                    return s.as_str().to_string();
                }
            }
        }
    }
    cert.tbs_certificate.subject.to_string()
}

/// Checks `sig` over `signed` by the certificate's key, with the digest `alg` and the signature algorithm `sig_alg`.
fn verify(cert: &Certificate, alg: &ObjectIdentifier, sig_alg: &ObjectIdentifier, signed: &[u8], sig: &[u8]) -> bool {
    let spki = &cert.tbs_certificate.subject_public_key_info;
    let Some(key) = spki.subject_public_key.as_bytes() else { return false };
    let Some(hashed) = hash_with(alg, signed) else { return false };
    match *sig_alg {
        RSA | RSA_SHA256 | RSA_SHA384 | RSA_SHA512 => {
            use rsa::pkcs1::DecodeRsaPublicKey;
            let Ok(pk) = rsa::RsaPublicKey::from_pkcs1_der(key) else { return false };
            let scheme = match *alg {
                SHA256 => rsa::Pkcs1v15Sign::new::<Sha256>(),
                SHA384 => rsa::Pkcs1v15Sign::new::<Sha384>(),
                SHA512 => rsa::Pkcs1v15Sign::new::<Sha512>(),
                _ => return false,
            };
            pk.verify(scheme, &hashed, sig).is_ok()
        }
        ECDSA_SHA256 | ECDSA_SHA384 | ECDSA_SHA512 => {
            use p256::ecdsa::signature::hazmat::PrehashVerifier;
            if spki.algorithm.oid != EC_PUBLIC_KEY {
                return false;
            }
            let curve = spki.algorithm.parameters.as_ref().and_then(|p| p.decode_as::<ObjectIdentifier>().ok());
            // The digest the signature algorithm names is what was signed.
            let named = match *sig_alg {
                ECDSA_SHA256 => SHA256,
                ECDSA_SHA384 => SHA384,
                _ => SHA512,
            };
            let Some(pre) = hash_with(&named, signed) else { return false };
            match curve {
                Some(P256) => {
                    let (Ok(vk), Ok(s)) = (p256::ecdsa::VerifyingKey::from_sec1_bytes(key), p256::ecdsa::Signature::from_der(sig)) else { return false };
                    vk.verify_prehash(&pre, &s).is_ok()
                }
                Some(P384) => {
                    let (Ok(vk), Ok(s)) = (p384::ecdsa::VerifyingKey::from_sec1_bytes(key), p384::ecdsa::Signature::from_der(sig)) else { return false };
                    vk.verify_prehash(&pre, &s).is_ok()
                }
                _ => false,
            }
        }
        _ => false,
    }
}

/// Checks a token (DER `ContentInfo`) of `digest` (the SHA-256 of what was stamped). `badSignature` when it is not
/// a good signature over that digest; `schema` when it is not a token at all.
pub fn check(token: &[u8], digest: &[u8; 32]) -> Result<TokenCheck, FormatError> {
    if token.len() > MAX_TOKEN {
        return Err(Reason::TooBig.into());
    }
    let ci = ContentInfo::from_der(token).map_err(der_bad("token"))?;
    if ci.content_type != ID_SIGNED_DATA {
        return Err(bad("token"));
    }
    let sd: SignedData = ci.content.decode_as().map_err(der_bad("signedData"))?;
    if sd.encap_content_info.econtent_type != ID_CT_TSTINFO {
        return Err(bad("token"));
    }
    let content = sd.encap_content_info.econtent.as_ref().ok_or_else(|| bad("tstInfo"))?;
    let content = OctetString::from_der(&content.to_der().map_err(der_bad("tstInfo"))?).map_err(der_bad("tstInfo"))?.into_bytes();
    let info = tst_info(&content)?;
    if info.imprint_alg != SHA256 || info.imprint != digest[..] {
        return Err(Reason::BadSignature.into());
    }
    let certs: Vec<&Certificate> = sd
        .certificates
        .as_ref()
        .map(|s| s.0.iter().filter_map(|c| if let CertificateChoices::Certificate(c) = c { Some(c) } else { None }).collect())
        .unwrap_or_default();
    let si = sd.signer_infos.0.iter().next().ok_or_else(|| bad("signerInfo"))?;
    let cert = certs
        .iter()
        .find(|c| match &si.sid {
            SignerIdentifier::IssuerAndSerialNumber(i) => c.tbs_certificate.issuer == i.issuer && c.tbs_certificate.serial_number == i.serial_number,
            SignerIdentifier::SubjectKeyIdentifier(k) => c
                .tbs_certificate
                .extensions
                .as_ref()
                .is_some_and(|ex| ex.iter().any(|e| e.extn_id == ObjectIdentifier::new_unwrap("2.5.29.14") && OctetString::from_der(e.extn_value.as_bytes()).is_ok_and(|v| v.as_bytes() == k.0.as_bytes()))),
        })
        .ok_or_else(|| FormatError::from(Reason::BadSignature))?;
    let attrs = si.signed_attrs.as_ref().ok_or_else(|| FormatError::from(Reason::BadSignature))?;
    let mut digest_ok = false;
    let mut type_ok = false;
    for a in attrs.iter() {
        let Some(v) = a.values.iter().next() else { continue };
        if a.oid == ID_MESSAGE_DIGEST {
            digest_ok = v.decode_as::<OctetString>().is_ok_and(|d| Some(d.as_bytes().to_vec()) == hash_with(&si.digest_alg.oid, &content));
        } else if a.oid == ID_CONTENT_TYPE {
            type_ok = v.decode_as::<ObjectIdentifier>().is_ok_and(|o| o == ID_CT_TSTINFO);
        }
    }
    let signed = attrs.to_der().map_err(der_bad("signedAttrs"))?;
    if !digest_ok || !type_ok || !verify(cert, &si.digest_alg.oid, &si.signature_algorithm.oid, &signed, si.signature.as_bytes()) {
        return Err(Reason::BadSignature.into());
    }
    let cert_der = cert.to_der().map_err(der_bad("certificate"))?;
    Ok(TokenCheck { at: info.at, cert: crate::keys::sha256_hex(&cert_der), name: name_of(cert), policy: info.policy.to_string() })
}

/// The digest a request was made for (to answer it): the message imprint of a `TimeStampReq`, SHA-256 only.
pub fn digest_of_request(req: &[u8]) -> Result<([u8; 32], Option<Vec<u8>>), FormatError> {
    let mut r = SliceReader::new(req).map_err(der_bad("timeStampReq"))?;
    let (alg, digest, nonce) = r
        .sequence(|r| {
            let _version: u8 = r.decode()?;
            let (alg, digest) = r.sequence(|r| {
                let alg: x509_cert::spki::AlgorithmIdentifierOwned = r.decode()?;
                let digest: OctetString = r.decode()?;
                Ok((alg.oid, digest.into_bytes()))
            })?;
            let mut nonce = None;
            while !r.is_finished() {
                let a: Any = r.decode()?;
                if a.tag() == Tag::Integer && nonce.is_none() {
                    nonce = Some(a.value().to_vec());
                }
            }
            Ok((alg, digest, nonce))
        })
        .map_err(der_bad("timeStampReq"))?;
    if alg != SHA256 || digest.len() != 32 {
        return Err(bad("timeStampReq"));
    }
    let mut d = [0u8; 32];
    d.copy_from_slice(&digest);
    Ok((d, nonce))
}

/// A fake time-stamp service, for tests: it signs with a P-256 test key and its certificate (the fixtures in
/// `tests/data/tsa/`). Its tokens are made as a real service's are, so `check` and `openssl ts -verify` read them.
pub mod testing {
    use super::*;
    use cms::cert::{CertificateChoices, IssuerAndSerialNumber};
    use cms::content_info::CmsVersion;
    use cms::signed_data::{CertificateSet, EncapsulatedContentInfo, SignedAttributes, SignerInfo, SignerInfos};
    use der::asn1::SetOfVec;
    use p256::ecdsa::signature::Signer;
    use x509_cert::spki::AlgorithmIdentifierOwned;
    use x509_cert::attr::Attribute;

    const TEST_POLICY: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.3.6.1.4.1.99999.1");

    fn tlv(tag: u8, body: &[u8]) -> Vec<u8> {
        let mut out = vec![tag];
        let n = body.len();
        if n < 0x80 {
            out.push(n as u8);
        } else if n < 0x100 {
            out.extend([0x81, n as u8]);
        } else {
            out.extend([0x82, (n >> 8) as u8, n as u8]);
        }
        out.extend_from_slice(body);
        out
    }

    fn time_text(ms: i64) -> String {
        let days = ms.div_euclid(86_400_000);
        let rest = ms.rem_euclid(86_400_000);
        // Civil date from days (Howard Hinnant's algorithm).
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        let y = yoe + era * 400 + i64::from(m <= 2);
        format!("{y:04}{m:02}{d:02}{:02}{:02}{:02}.{:03}Z", rest / 3_600_000, rest / 60_000 % 60, rest / 1000 % 60, rest % 1000)
    }

    /// SHA-1, only for the fake service's ESS attribute (no package for one test attribute).
    fn sha1(data: &[u8]) -> [u8; 20] {
        let mut h: [u32; 5] = [0x6745_2301, 0xEFCD_AB89, 0x98BA_DCFE, 0x1032_5476, 0xC3D2_E1F0];
        let mut m = data.to_vec();
        let bits = (data.len() as u64).wrapping_mul(8);
        m.push(0x80);
        while m.len() % 64 != 56 {
            m.push(0);
        }
        m.extend(bits.to_be_bytes());
        for block in m.chunks(64) {
            let mut w = [0u32; 80];
            for i in 0..16 {
                w[i] = u32::from_be_bytes([block[4 * i], block[4 * i + 1], block[4 * i + 2], block[4 * i + 3]]);
            }
            for i in 16..80 {
                w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
            }
            let [mut a, mut b, mut c, mut d, mut e] = h;
            for (i, wi) in w.iter().enumerate() {
                let (f, k) = match i {
                    0..=19 => ((b & c) | (!b & d), 0x5A82_7999),
                    20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                    40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                    _ => (b ^ c ^ d, 0xCA62_C1D6),
                };
                let t = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(*wi);
                (e, d, c, b, a) = (d, c, b.rotate_left(30), a, t);
            }
            for (x, y) in h.iter_mut().zip([a, b, c, d, e]) {
                *x = x.wrapping_add(y);
            }
        }
        let mut out = [0u8; 20];
        for (i, x) in h.iter().enumerate() {
            out[4 * i..4 * i + 4].copy_from_slice(&x.to_be_bytes());
        }
        out
    }

    /// A token of `digest` at `at`, signed by `key` (32 bytes) for `cert` (DER).
    pub fn sign(key: &[u8], cert: &[u8], digest: &[u8; 32], at: i64, serial: u64, nonce: Option<&[u8]>) -> Result<Vec<u8>, FormatError> {
        let sk = p256::ecdsa::SigningKey::from_slice(key).map_err(|_| bad("key"))?;
        let cert = Certificate::from_der(cert).map_err(der_bad("certificate"))?;
        // TSTInfo, written by hand (its fields are few).
        let policy = TEST_POLICY.to_der().map_err(der_bad("policy"))?;
        let alg = tlv(0x30, &[&[0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01][..], &[0x05, 0x00][..]].concat());
        let imprint = tlv(0x30, &[alg, tlv(0x04, digest)].concat());
        let serial = serial.to_der().map_err(der_bad("serial"))?;
        let mut body = [tlv(0x02, &[1]), policy, imprint, serial, tlv(0x18, time_text(at).as_bytes())].concat();
        if let Some(n) = nonce {
            body.extend(tlv(0x02, n));
        }
        let tst = tlv(0x30, &body);
        let sha = |oid| AlgorithmIdentifierOwned { oid, parameters: None };
        let attr = |oid, v: Any| Attribute { oid, values: SetOfVec::try_from(vec![v]).expect("one value") };
        let content_type = Any::from_der(&ID_CT_TSTINFO.to_der().map_err(der_bad("oid"))?).map_err(der_bad("oid"))?;
        let md = Any::from_der(&OctetString::new(Sha256::digest(&tst).to_vec()).map_err(der_bad("digest"))?.to_der().map_err(der_bad("digest"))?).map_err(der_bad("digest"))?;
        // ESS signing certificate (RFC 2634, by SHA-1; what LibreSSL's `ts -verify` asks for) and its second version
        // (RFC 5035, by SHA-256).
        let cert_der = cert.to_der().map_err(der_bad("certificate"))?;
        let ess1 = Any::from_der(&tlv(0x30, &tlv(0x30, &tlv(0x30, &tlv(0x04, &sha1(&cert_der)))))).map_err(der_bad("ess"))?;
        let ess2 = Any::from_der(&tlv(0x30, &tlv(0x30, &tlv(0x30, &tlv(0x04, &Sha256::digest(&cert_der)))))).map_err(der_bad("ess"))?;
        let ess1_oid = ObjectIdentifier::new_unwrap("1.2.840.113549.1.9.16.2.12");
        let ess2_oid = ObjectIdentifier::new_unwrap("1.2.840.113549.1.9.16.2.47");
        let attrs: SignedAttributes = SetOfVec::try_from(vec![attr(ID_CONTENT_TYPE, content_type), attr(ID_MESSAGE_DIGEST, md), attr(ess1_oid, ess1), attr(ess2_oid, ess2)]).map_err(der_bad("attrs"))?;
        let sig: p256::ecdsa::Signature = sk.sign(&attrs.to_der().map_err(der_bad("attrs"))?);
        let si = SignerInfo {
            version: CmsVersion::V1,
            sid: SignerIdentifier::IssuerAndSerialNumber(IssuerAndSerialNumber { issuer: cert.tbs_certificate.issuer.clone(), serial_number: cert.tbs_certificate.serial_number.clone() }),
            digest_alg: sha(SHA256),
            signed_attrs: Some(attrs),
            signature_algorithm: sha(ECDSA_SHA256),
            signature: OctetString::new(sig.to_der().as_bytes().to_vec()).map_err(der_bad("signature"))?,
            unsigned_attrs: None,
        };
        let sd = SignedData {
            version: CmsVersion::V3,
            digest_algorithms: SetOfVec::try_from(vec![sha(SHA256)]).map_err(der_bad("algs"))?,
            encap_content_info: EncapsulatedContentInfo { econtent_type: ID_CT_TSTINFO, econtent: Some(Any::new(Tag::OctetString, tst).map_err(der_bad("tstInfo"))?) },
            certificates: Some(CertificateSet(SetOfVec::try_from(vec![CertificateChoices::Certificate(cert)]).map_err(der_bad("certs"))?)),
            crls: None,
            signer_infos: SignerInfos(SetOfVec::try_from(vec![si]).map_err(der_bad("signers"))?),
        };
        let ci = ContentInfo { content_type: ID_SIGNED_DATA, content: Any::from_der(&sd.to_der().map_err(der_bad("signedData"))?).map_err(der_bad("signedData"))? };
        ci.to_der().map_err(der_bad("token"))
    }

    /// The answer to a request (`TimeStampResp` with status granted and the token).
    pub fn answer(key: &[u8], cert: &[u8], req: &[u8], at: i64, serial: u64) -> Result<Vec<u8>, FormatError> {
        let (digest, nonce) = digest_of_request(req)?;
        let token = sign(key, cert, &digest, at, serial, nonce.as_deref())?;
        Ok(tlv(0x30, &[tlv(0x30, &tlv(0x02, &[0])), token].concat()))
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn sha1_is_sha1() {
            assert_eq!(crate::keys::hex(&super::sha1(b"abc")), "a9993e364706816aba3e25717850c26c9cd0d89d");
        }

        #[test]
        fn times_round_trip() {
            for ms in [0, 1_796_600_100_123, 951_782_400_000] {
                assert_eq!(super::super::gen_time(super::time_text(ms).as_bytes()), Some(ms));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Vec<u8> {
        std::fs::read(format!("{}/tests/data/tsa/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    fn key() -> Vec<u8> {
        crate::keys::unhex(std::str::from_utf8(&fixture("tsa.key.hex")).unwrap().trim()).unwrap()
    }

    #[test]
    fn a_token_from_the_fake_service_checks_and_gives_its_time() {
        let digest: [u8; 32] = Sha256::digest(b"onedesk-proof/1\nroot sha256 00").into();
        let req = request(&digest, 0x1234_5678_9abc);
        let resp = testing::answer(&key(), &fixture("tsa.der"), &req, 1_796_600_100_250, 42).unwrap();
        let token = token_of_response(&resp).unwrap();
        let c = check(&token, &digest).unwrap();
        assert_eq!(c.at, 1_796_600_100_250);
        assert_eq!(c.name, "OneDesk Test TSA");
        assert_eq!(c.cert, crate::keys::sha256_hex(&fixture("tsa.der")));
        // Another digest, or one byte of the token changed: not good.
        let other: [u8; 32] = Sha256::digest(b"other").into();
        assert!(check(&token, &other).is_err());
        let mut bent = token.clone();
        let i = bent.len() - 10;
        bent[i] ^= 1;
        assert!(check(&bent, &digest).is_err());
    }

    #[test]
    fn a_refused_answer_has_no_token() {
        // status 2 (rejection), no token.
        assert!(token_of_response(&[0x30, 0x05, 0x30, 0x03, 0x02, 0x01, 0x02]).is_err());
    }
}
