//! NTLMv2 client messages (MS-NLMP) for HTTP authentication against on-premises Exchange.
//!
//! Only what HTTP `WWW-Authenticate: NTLM` needs: NEGOTIATE (type 1) → parse CHALLENGE (type 2, incl. target info
//! and server timestamp) → AUTHENTICATE (type 3) with an NTLMv2 response. No signing / sealing, no key exchange, no
//! MIC. The password is only used to derive the NT hash and never leaves this module.
use crate::base::util::Result;
use hmac::{Hmac, Mac};
use md4::{Digest, Md4};

type HmacMd5 = Hmac<md5::Md5>;

const SIGNATURE: &[u8; 8] = b"NTLMSSP\0";
const NEGOTIATE_UNICODE: u32 = 0x0000_0001;
const REQUEST_TARGET: u32 = 0x0000_0004;
const NEGOTIATE_NTLM: u32 = 0x0000_0200;
const NEGOTIATE_ALWAYS_SIGN: u32 = 0x0000_8000;
const NEGOTIATE_EXTENDED_SESSIONSECURITY: u32 = 0x0008_0000;
const NEGOTIATE_TARGET_INFO: u32 = 0x0080_0000;
const NEGOTIATE_128: u32 = 0x2000_0000;
const NEGOTIATE_56: u32 = 0x8000_0000;
const CLIENT_FLAGS: u32 = NEGOTIATE_UNICODE | REQUEST_TARGET | NEGOTIATE_NTLM | NEGOTIATE_ALWAYS_SIGN
    | NEGOTIATE_EXTENDED_SESSIONSECURITY | NEGOTIATE_128 | NEGOTIATE_56;
/// AV pair ids (MS-NLMP 2.2.2.1).
const AV_EOL: u16 = 0;
const AV_TIMESTAMP: u16 = 7;
/// Seconds between 1601-01-01 (FILETIME epoch) and 1970-01-01.
const FILETIME_EPOCH_OFFSET: u64 = 11_644_473_600;

/// Login split into NTLM user and domain. `DOMAIN\user` → (`user`, `DOMAIN`); a UPN (`user@example.com`) or bare
/// name is sent as the user with an empty domain, which Active Directory resolves (same as `curl --ntlm`).
pub struct Credentials { pub user: String, pub domain: String, password: String }

impl Credentials {
    pub fn parse(login: &str, password: &str) -> Self {
        let login = login.trim();
        let (domain, user) = login.split_once('\\').unwrap_or(("", login));
        Self { user: user.to_string(), domain: domain.to_string(), password: password.to_string() }
    }
}

impl std::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Credentials").field("user", &self.user).field("domain", &self.domain).finish_non_exhaustive()
    }
}

fn utf16le(s: &str) -> Vec<u8> { s.encode_utf16().flat_map(u16::to_le_bytes).collect() }

pub fn hmac_md5(key: &[u8], parts: &[&[u8]]) -> [u8; 16] {
    let mut mac = HmacMd5::new_from_slice(key).expect("HMAC accepts any key length");
    for p in parts { mac.update(p); }
    mac.finalize().into_bytes().into()
}

/// NTOWFv1: MD4(UTF-16LE(password)).
pub fn nt_hash(password: &str) -> [u8; 16] { Md4::digest(utf16le(password)).into() }

/// NTOWFv2: HMAC-MD5(NT hash, UTF-16LE(UPPER(user) + domain)).
pub fn ntowf_v2(password: &str, user: &str, domain: &str) -> [u8; 16] {
    hmac_md5(&nt_hash(password), &[&utf16le(&format!("{}{domain}", user.to_uppercase()))])
}

/// Type 1: no domain / workstation supplied (the server's challenge names the target).
pub fn negotiate() -> Vec<u8> {
    let mut m = Vec::with_capacity(32);
    m.extend_from_slice(SIGNATURE);
    m.extend_from_slice(&1u32.to_le_bytes());
    m.extend_from_slice(&CLIENT_FLAGS.to_le_bytes());
    for _ in 0..2 { m.extend_from_slice(&[0, 0, 0, 0]); m.extend_from_slice(&32u32.to_le_bytes()); }
    m
}

#[derive(Debug, Clone, PartialEq)]
pub struct Challenge { pub flags: u32, pub server_challenge: [u8; 8], pub target_info: Vec<u8>, pub timestamp: Option<[u8; 8]> }

fn u16_at(b: &[u8], i: usize) -> Option<u16> { b.get(i..i + 2).map(|x| u16::from_le_bytes([x[0], x[1]])) }
fn u32_at(b: &[u8], i: usize) -> Option<u32> { b.get(i..i + 4).map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]])) }

/// Parses a type 2 message; the target info AV pairs are kept verbatim for the NTLMv2 blob.
pub fn parse_challenge(b: &[u8]) -> Result<Challenge> {
    if b.len() < 32 || &b[..8] != SIGNATURE || u32_at(b, 8) != Some(2) { return Err("invalid NTLM challenge message".into()); }
    let flags = u32_at(b, 20).unwrap_or(0);
    let server_challenge: [u8; 8] = b[24..32].try_into().expect("8 bytes");
    let mut target_info = vec![];
    if b.len() >= 48 && flags & NEGOTIATE_TARGET_INFO != 0 {
        let (len, off) = (u16_at(b, 40).unwrap_or(0) as usize, u32_at(b, 44).unwrap_or(0) as usize);
        target_info = b.get(off..off + len).ok_or("NTLM challenge target info out of bounds")?.to_vec();
    }
    let mut timestamp = None;
    let mut i = 0;
    while let (Some(id), Some(len)) = (u16_at(&target_info, i), u16_at(&target_info, i + 2)) {
        if id == AV_EOL { break; }
        let val = target_info.get(i + 4..i + 4 + len as usize).ok_or("NTLM target info AV pair out of bounds")?;
        if id == AV_TIMESTAMP && len == 8 { timestamp = Some(val.try_into().expect("8 bytes")); }
        i += 4 + len as usize;
    }
    Ok(Challenge { flags, server_challenge, target_info, timestamp })
}

/// Current time as a little-endian FILETIME (100 ns ticks since 1601).
pub fn filetime_now() -> [u8; 8] {
    let d = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    ((d.as_secs() + FILETIME_EPOCH_OFFSET) * 10_000_000 + u64::from(d.subsec_nanos() / 100)).to_le_bytes()
}

pub fn random_challenge() -> [u8; 8] {
    let mut b = [0u8; 8];
    // ring is already linked through rustls; its SystemRandom reads the OS CSPRNG.
    #[allow(deprecated)]
    rustls::crypto::ring::default_provider().secure_random.fill(&mut b).expect("OS random source");
    b
}

/// NTLMv2 responses (MS-NLMP 3.3.2): `(NtChallengeResponse, LmChallengeResponse, NTProofStr)`.
pub fn v2_responses(cred: &Credentials, ch: &Challenge, client_challenge: [u8; 8], now: [u8; 8]) -> (Vec<u8>, Vec<u8>, [u8; 16]) {
    let key = ntowf_v2(&cred.password, &cred.user, &cred.domain);
    let time = ch.timestamp.unwrap_or(now);
    let mut temp = vec![1, 1, 0, 0, 0, 0, 0, 0];
    temp.extend_from_slice(&time);
    temp.extend_from_slice(&client_challenge);
    temp.extend_from_slice(&[0; 4]);
    temp.extend_from_slice(&ch.target_info);
    temp.extend_from_slice(&[0; 4]);
    let proof = hmac_md5(&key, &[&ch.server_challenge, &temp]);
    let mut nt = proof.to_vec();
    nt.extend_from_slice(&temp);
    // With a server timestamp the LMv2 response must be zeros (MS-NLMP 3.1.5.1.2).
    let lm = if ch.timestamp.is_some() { vec![0; 24] } else {
        let mut lm = hmac_md5(&key, &[&ch.server_challenge, &client_challenge]).to_vec();
        lm.extend_from_slice(&client_challenge);
        lm
    };
    (nt, lm, proof)
}

/// Type 3 message (no MIC, no session key exchange).
pub fn authenticate(cred: &Credentials, ch: &Challenge, client_challenge: [u8; 8], now: [u8; 8]) -> Vec<u8> {
    let (nt, lm, _) = v2_responses(cred, ch, client_challenge, now);
    let flags = (CLIENT_FLAGS & ch.flags) | NEGOTIATE_UNICODE | NEGOTIATE_NTLM | (ch.flags & NEGOTIATE_TARGET_INFO);
    let (domain, user) = (utf16le(&cred.domain), utf16le(&cred.user));
    // Header order: LM, NT, domain, user, workstation, session key; payload order follows the spec examples.
    let payload: [&[u8]; 6] = [&domain, &user, &[], &lm, &nt, &[]];
    let mut offsets = [0u32; 6];
    let mut off = 64u32;
    for (i, p) in payload.iter().enumerate() { offsets[i] = off; off += p.len() as u32; }
    let mut m = Vec::with_capacity(off as usize);
    m.extend_from_slice(SIGNATURE);
    m.extend_from_slice(&3u32.to_le_bytes());
    for i in [3, 4, 0, 1, 2, 5] {
        let len = payload[i].len() as u16;
        m.extend_from_slice(&len.to_le_bytes());
        m.extend_from_slice(&len.to_le_bytes());
        m.extend_from_slice(&offsets[i].to_le_bytes());
    }
    m.extend_from_slice(&flags.to_le_bytes());
    for p in payload { m.extend_from_slice(p); }
    m
}

/// Reads a security buffer (len, offset) at header position `at` of a type 3 message.
pub fn field(msg: &[u8], at: usize) -> Option<&[u8]> {
    let (len, off) = (u16_at(msg, at)? as usize, u32_at(msg, at + 4)? as usize);
    msg.get(off..off + len)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Type 2 message with target info (`EXAMPLE` domain + a server timestamp), as a server would send it.
    pub fn challenge_message(server_challenge: [u8; 8]) -> Vec<u8> {
        let mut ti = vec![];
        for (id, val) in [(2u16, utf16le("EXAMPLE")), (7, vec![1, 2, 3, 4, 5, 6, 7, 8]), (0, vec![])] {
            ti.extend_from_slice(&id.to_le_bytes()); ti.extend_from_slice(&(val.len() as u16).to_le_bytes()); ti.extend_from_slice(&val);
        }
        let mut t2 = SIGNATURE.to_vec();
        t2.extend_from_slice(&2u32.to_le_bytes());
        t2.extend_from_slice(&[0, 0, 0, 0, 48, 0, 0, 0]);
        t2.extend_from_slice(&(CLIENT_FLAGS | NEGOTIATE_TARGET_INFO).to_le_bytes());
        t2.extend_from_slice(&server_challenge);
        t2.extend_from_slice(&[0; 8]);
        t2.extend_from_slice(&(ti.len() as u16).to_le_bytes()); t2.extend_from_slice(&(ti.len() as u16).to_le_bytes());
        t2.extend_from_slice(&48u32.to_le_bytes());
        t2.extend_from_slice(&ti);
        t2
    }

    fn hex(s: &str) -> Vec<u8> {
        let s: String = s.split_whitespace().collect();
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }

    /// MS-NLMP 4.2.4.3 CHALLENGE_MESSAGE (NTLMv2 example).
    const SPEC_CHALLENGE: &str = "4e544c4d53535000 02000000 0c000c00 38000000 33828ae2 0123456789abcdef 0000000000000000 24002400 44000000
        060070170000000f 530065007200760065007200
        02000c0044006f006d00610069006e00 01000c00530065007200760065007200 00000000";

    #[test]
    fn ms_nlmp_ntlmv2_test_vectors() {
        // 4.2.1: NTOWFv1("Password").
        assert_eq!(nt_hash("Password").to_vec(), hex("a4f49c406510bdcab6824ee7c30fd852"));
        // 4.2.4.1.1: NTOWFv2("Password", "User", "Domain").
        assert_eq!(ntowf_v2("Password", "User", "Domain").to_vec(), hex("0c868a403bfd7a93a3001ef22ef02e3f"));
        let ch = parse_challenge(&hex(SPEC_CHALLENGE)).unwrap();
        assert_eq!(ch.server_challenge.to_vec(), hex("0123456789abcdef"));
        assert_eq!(ch.target_info, hex("02000c0044006f006d00610069006e0001000c00530065007200760065007200 00000000"));
        assert_eq!(ch.timestamp, None);
        let cred = Credentials::parse("Domain\\User", "Password");
        let (nt, lm, proof) = v2_responses(&cred, &ch, [0xaa; 8], [0; 8]);
        // 4.2.4.2.2 LMv2 response and 4.2.4.2.1 NTProofStr; the blob is `temp` from 4.2.4.1.3 (time 0, client
        // challenge aa…aa, target info from the challenge).
        assert_eq!(lm, hex("86c35097ac9cec102554764a57cccc19aaaaaaaaaaaaaaaa"));
        assert_eq!(proof.to_vec(), hex("68cd0ab851e51c96aabc927bebef6a1c"));
        assert_eq!(nt[..16], proof);
        assert_eq!(nt[16..], hex("0101000000000000 0000000000000000 aaaaaaaaaaaaaaaa 00000000
            02000c0044006f006d00610069006e0001000c00530065007200760065007200 00000000 00000000")[..]);
        // 4.2.4.1.2: SessionBaseKey = HMAC_MD5(ResponseKeyNT, NTProofStr).
        assert_eq!(hmac_md5(&ntowf_v2("Password", "User", "Domain"), &[&proof]).to_vec(), hex("8de40ccadbc14a82f15cb0ad0de95ca3"));
    }

    #[test]
    fn messages_round_trip_and_login_forms() {
        let t1 = negotiate();
        assert_eq!((&t1[..8], t1.len(), u32_at(&t1, 8)), (&SIGNATURE[..], 32, Some(1)));
        let c = Credentials::parse("EXAMPLE\\jdoe", "pw");
        assert_eq!((c.user.as_str(), c.domain.as_str()), ("jdoe", "EXAMPLE"));
        let c = Credentials::parse(" jdoe@example.com ", "pw");
        assert_eq!((c.user.as_str(), c.domain.as_str()), ("jdoe@example.com", ""));
        assert!(!format!("{c:?}").contains("pw"));

        // A challenge carrying a server timestamp: zero LMv2, the server time inside the blob.
        let t2 = challenge_message([9; 8]);
        let ch = parse_challenge(&t2).unwrap();
        assert_eq!(ch.timestamp, Some([1, 2, 3, 4, 5, 6, 7, 8]));
        let t3 = authenticate(&c, &ch, [7; 8], [0; 8]);
        assert_eq!((&t3[..8], u32_at(&t3, 8)), (&SIGNATURE[..], Some(3)));
        assert_eq!(field(&t3, 12).unwrap(), &[0u8; 24][..]);
        assert_eq!(field(&t3, 36).unwrap(), utf16le("jdoe@example.com"));
        assert_eq!(field(&t3, 28).unwrap(), b"");
        let nt = field(&t3, 20).unwrap();
        // Blob: proof(16) | 0x0101 + reserved (8) | server timestamp (8) | client challenge (8) | …
        assert_eq!(&nt[24..32], &[1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(&nt[32..40], &[7; 8]);
        // The secret never appears in any message.
        assert!(!t3.windows(4).any(|w| w == utf16le("pw")));
        assert!(parse_challenge(b"NTLMSSP\0\x01\0\0\0").is_err());
        let mut bad = t2.clone(); bad[44] = 200;
        assert!(parse_challenge(&bad).is_err());
    }
}
