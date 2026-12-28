//! Pure-Rust RFC 6234 SHA-256 and OAuth2 + PKCE (`S256`) helpers for OGS.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rand::RngCore as _;

use crate::EngineError;

const SHA256_H0: [u32; 8] = [
    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
    0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
];

const SHA256_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

/// Compute RFC 6234 SHA-256 digest of `data` without extra dependencies.
pub fn sha256(data: &[u8]) -> [u8; 32] {
    let mut state = SHA256_H0;
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = Vec::with_capacity(data.len() + 72);
    msg.extend_from_slice(data);
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    let mut w = [0u32; 64];
    for chunk in msg.as_chunks::<64>().0 {
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(SHA256_K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);

            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        state[4] = state[4].wrapping_add(e);
        state[5] = state[5].wrapping_add(f);
        state[6] = state[6].wrapping_add(g);
        state[7] = state[7].wrapping_add(h);
    }

    let mut out = [0u8; 32];
    for (i, word) in state.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

/// Generated OAuth2 PKCE verifier/challenge pair (`method = "S256"`).
#[derive(Clone, PartialEq, Eq)]
pub struct PkceChallenge {
    pub verifier: String,
    pub challenge: String,
    pub method: &'static str,
}

impl std::fmt::Debug for PkceChallenge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PkceChallenge")
            .field("verifier", &"***")
            .field("challenge", &self.challenge)
            .field("method", &self.method)
            .finish()
    }
}

/// Build an S256 challenge from an existing verifier string (RFC 7636).
pub fn pkce_from_verifier(verifier: &str) -> PkceChallenge {
    let digest = sha256(verifier.as_bytes());
    PkceChallenge {
        verifier: verifier.to_string(),
        challenge: URL_SAFE_NO_PAD.encode(digest),
        method: "S256",
    }
}

/// Generate a fresh cryptographic PKCE verifier (32 random bytes -> 43 base64url chars).
pub fn generate_pkce() -> PkceChallenge {
    let mut bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut bytes);
    let verifier = URL_SAFE_NO_PAD.encode(bytes);
    pkce_from_verifier(&verifier)
}

/// Percent-encode a query parameter value per RFC 3986 unreserved characters.
pub fn url_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for b in value.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push('%');
            let hex = b"0123456789ABCDEF";
            out.push(hex[(b >> 4) as usize] as char);
            out.push(hex[(b & 0x0F) as usize] as char);
        }
    }
    out
}

/// Validate that `base_url` uses HTTPS for non-loopback hosts (allows HTTP on loopback for tests).
pub fn validate_ogs_base_url(base_url: &str) -> Result<String, EngineError> {
    let trimmed = base_url.trim().trim_end_matches('/');
    let rest = if let Some(r) = trimmed.strip_prefix("https://") {
        if r.is_empty() || r.contains('@') || r.contains('?') || r.contains('#') {
            return Err(EngineError::Protocol(format!("invalid OGS URL: {trimmed}")));
        }
        return Ok(trimmed.to_string());
    } else if let Some(r) = trimmed.strip_prefix("http://") {
        r
    } else {
        return Err(EngineError::Protocol(
            "OGS base_url must use https:// (or http:// on loopback)".into(),
        ));
    };
    let host_port = rest.split('/').next().unwrap_or("");
    if rest.contains('@') || rest.contains('?') || rest.contains('#') {
        return Err(EngineError::Protocol(format!(
            "invalid OGS URL (userinfo/query/fragment forbidden): {trimmed}"
        )));
    }
    let is_loopback = host_port == "127.0.0.1"
        || host_port.starts_with("127.0.0.1:")
        || host_port == "localhost"
        || host_port.starts_with("localhost:")
        || host_port == "[::1]"
        || host_port.starts_with("[::1]:");
    if !is_loopback {
        return Err(EngineError::Protocol(
            "plain http:// is forbidden for non-loopback OGS endpoints".into(),
        ));
    }
    Ok(trimmed.to_string())
}

/// Construct an OAuth2 + PKCE authorization URL for OGS.
pub fn build_authorize_url(
    base_url: &str,
    client_id: &str,
    redirect_uri: &str,
    state: &str,
    pkce: &PkceChallenge,
) -> Result<String, EngineError> {
    let base = validate_ogs_base_url(base_url)?;
    if client_id.trim().is_empty() {
        return Err(EngineError::Protocol("OGS client_id must not be empty".into()));
    }
    Ok(format!(
        "{base}/oauth2/authorize/?response_type=code&client_id={}&redirect_uri={}&state={}&code_challenge={}&code_challenge_method={}",
        url_encode(client_id.trim()),
        url_encode(redirect_uri.trim()),
        url_encode(state),
        url_encode(&pkce.challenge),
        pkce.method
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn to_hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn sha256_matches_nist_abc_vector() {
        let digest = sha256(b"abc");
        assert_eq!(
            to_hex(&digest),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn pkce_matches_rfc7636_appendix_b() {
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        let pkce = pkce_from_verifier(verifier);
        assert_eq!(pkce.challenge, "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        let dbg = format!("{pkce:?}");
        assert!(!dbg.contains(verifier));
        assert!(dbg.contains("***"));
    }

    #[test]
    fn base_url_and_authorize_url_enforce_https() {
        assert!(validate_ogs_base_url("https://online-go.com/").is_ok());
        assert!(validate_ogs_base_url("http://127.0.0.1:8080").is_ok());
        assert!(validate_ogs_base_url("http://online-go.com").is_err());
        assert!(validate_ogs_base_url("http://127.0.0.1:8080@evil.com").is_err());
        assert!(validate_ogs_base_url("http://[::1]:8080@evil.com").is_err());

        let pkce = generate_pkce();
        assert_eq!(pkce.verifier.len(), 43);
        let url = build_authorize_url(
            "https://online-go.com",
            "kata-client",
            "http://127.0.0.1:9000/cb",
            "xyz",
            &pkce,
        )
        .unwrap();
        assert!(url.contains("code_challenge_method=S256"));
        assert!(url.contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A9000%2Fcb"));
    }
}
