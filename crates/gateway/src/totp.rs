//! Time-based one-time passwords (RFC 6238) and recovery codes.
//!
//! Codes are what authenticator apps make by default: HMAC-SHA1 over a
//! 30-second time step, six digits. A code of the step before or after the
//! current one is accepted too, for clocks that are a little off; the
//! caller keeps the step of the last accepted code and refuses that step
//! and earlier ones, so a code cannot be used twice.
//!
//! Recovery codes are random, ten letters and digits from an alphabet
//! without look-alikes, shown as `xxxxx-xxxxx`; only their SHA-256 is
//! stored.

use hmac::{Hmac, Mac as _};
use rand::{Rng as _, RngCore as _};
use sha1::Sha1;

/// Seconds per time step.
pub const STEP_SECS: i64 = 30;
/// Digits of a code.
pub const DIGITS: usize = 6;
/// Bytes of a secret: 160 bits, as RFC 4226 recommends for HMAC-SHA1.
const SECRET_LEN: usize = 20;
/// Steps either side of the current one whose codes are accepted.
const SKEW_STEPS: i64 = 1;
/// How many recovery codes a user gets.
pub const RECOVERY_CODES: usize = 10;
/// RFC 4648 base32, used for secrets in `otpauth://` URIs.
const BASE32: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
/// Recovery code letters: digits and lower-case letters without the
/// look-alikes 0/o, 1/l/i and 8/b. Ten of them make about 49 bits.
const RECOVERY_ALPHABET: &[u8] = b"2345679acdefghjkmnpqrstuvwxyz";

/// A new random secret, base32-encoded as authenticator apps take it.
pub fn new_secret() -> String {
    let mut bytes = [0u8; SECRET_LEN];
    rand::rng().fill_bytes(&mut bytes);
    base32_encode(&bytes)
}

/// RFC 4648 base32 without padding.
pub fn base32_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(5) * 8);
    let (mut buffer, mut bits) = (0u32, 0u32);
    for &byte in bytes {
        buffer = (buffer << 8) | u32::from(byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(BASE32[((buffer >> bits) & 31) as usize] as char);
        }
    }
    if bits > 0 {
        out.push(BASE32[((buffer << (5 - bits)) & 31) as usize] as char);
    }
    out
}

/// Decodes base32, ignoring case, spaces and padding.
pub fn base32_decode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 5 / 8);
    let (mut buffer, mut bits) = (0u32, 0u32);
    for c in text.chars().filter(|c| !c.is_whitespace() && *c != '=') {
        let c = c.to_ascii_uppercase() as u8;
        let value = BASE32.iter().position(|&b| b == c)? as u32;
        buffer = (buffer << 5) | value;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
        }
    }
    Some(out)
}

/// The time step of Unix time `unix_secs`.
pub fn step_at(unix_secs: i64) -> i64 {
    unix_secs.div_euclid(STEP_SECS)
}

/// The code for time step `step` (HOTP with the step as counter).
pub fn code_at(secret: &[u8], step: i64) -> String {
    let mut mac = Hmac::<Sha1>::new_from_slice(secret).expect("any key length");
    mac.update(&(step as u64).to_be_bytes());
    let hash = mac.finalize().into_bytes();
    let offset = (hash[hash.len() - 1] & 0x0f) as usize;
    let binary = u32::from_be_bytes([
        hash[offset] & 0x7f,
        hash[offset + 1],
        hash[offset + 2],
        hash[offset + 3],
    ]);
    format!(
        "{:0width$}",
        binary % 10u32.pow(DIGITS as u32),
        width = DIGITS
    )
}

/// Whether `input` looks like a TOTP code (six digits, spaces allowed)
/// rather than a recovery code; the digits if it does.
pub fn as_code(input: &str) -> Option<String> {
    let digits: String = input.chars().filter(|c| !c.is_whitespace()).collect();
    (digits.len() == DIGITS && digits.chars().all(|c| c.is_ascii_digit())).then_some(digits)
}

/// The time step whose code `code` is, within the accepted skew around
/// `unix_secs` and after `last_step`; `None` when the code is wrong or was
/// used already.
pub fn verify(
    secret_base32: &str,
    code: &str,
    unix_secs: i64,
    last_step: Option<i64>,
) -> Option<i64> {
    let secret = base32_decode(secret_base32)?;
    let code = as_code(code)?;
    let now = step_at(unix_secs);
    (now - SKEW_STEPS..=now + SKEW_STEPS)
        .filter(|step| last_step.is_none_or(|last| *step > last))
        .find(|step| constant_time_eq(code_at(&secret, *step).as_bytes(), code.as_bytes()))
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// The `otpauth://` URI authenticator apps scan: `issuer` names the
/// service and `account` the user in the app's list.
pub fn otpauth_uri(issuer: &str, account: &str, secret_base32: &str) -> String {
    let label = format!("{issuer}:{account}");
    let query = form_urlencoded::Serializer::new(String::new())
        .append_pair("secret", secret_base32)
        .append_pair("issuer", issuer)
        .append_pair("algorithm", "SHA1")
        .append_pair("digits", &DIGITS.to_string())
        .append_pair("period", &STEP_SECS.to_string())
        .finish();
    format!("otpauth://totp/{}?{query}", percent_encode_path(&label))
}

/// Percent-encodes everything but unreserved characters and `:`.
fn percent_encode_path(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~:".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// `text` as a QR code in SVG, for the enrollment page.
pub fn qr_svg(text: &str) -> anyhow::Result<String> {
    let code = qrcode::QrCode::with_error_correction_level(text, qrcode::EcLevel::M)
        .map_err(|err| anyhow::anyhow!("making a QR code: {err:?}"))?;
    Ok(code
        .render::<qrcode::render::svg::Color>()
        .min_dimensions(200, 200)
        .quiet_zone(true)
        .build())
}

/// A new set of recovery codes, shown as `xxxxx-xxxxx`.
pub fn new_recovery_codes() -> Vec<String> {
    (0..RECOVERY_CODES)
        .map(|_| {
            let mut rng = rand::rng();
            let letters: String = (0..10)
                .map(|_| RECOVERY_ALPHABET[rng.random_range(0..RECOVERY_ALPHABET.len())] as char)
                .collect();
            format!("{}-{}", &letters[..5], &letters[5..])
        })
        .collect()
}

/// The stored form of a recovery code: SHA-256 of its letters, so that
/// case, spaces and dashes do not matter.
pub fn recovery_code_hash(code: &str) -> String {
    let normalized: String = code
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    crate::auth::token_hash(&normalized)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The SHA-1 key of RFC 6238, appendix B.
    const RFC_KEY: &[u8] = b"12345678901234567890";

    #[test]
    fn codes_match_rfc_6238() {
        // Appendix B lists eight digits; six are their last six.
        for (time, code) in [
            (59, "287082"),
            (1_111_111_109, "081804"),
            (1_111_111_111, "050471"),
            (1_234_567_890, "005924"),
            (2_000_000_000, "279037"),
            (20_000_000_000, "353130"),
        ] {
            assert_eq!(code_at(RFC_KEY, step_at(time)), code, "{time}");
        }
    }

    #[test]
    fn base32_matches_rfc_4648() {
        for (plain, encoded) in [
            ("", ""),
            ("f", "MY"),
            ("fo", "MZXQ"),
            ("foo", "MZXW6"),
            ("foob", "MZXW6YQ"),
            ("fooba", "MZXW6YTB"),
            ("foobar", "MZXW6YTBOI"),
        ] {
            assert_eq!(base32_encode(plain.as_bytes()), encoded);
            assert_eq!(base32_decode(encoded).unwrap(), plain.as_bytes());
        }
        assert_eq!(base32_decode("mzxw 6ytb oi======").unwrap(), b"foobar");
        assert_eq!(base32_decode("MZXW1"), None);
        let secret = new_secret();
        assert_eq!(secret.len(), 32);
        assert_eq!(base32_decode(&secret).unwrap().len(), SECRET_LEN);
        assert_ne!(secret, new_secret());
    }

    #[test]
    fn accepts_a_step_either_side_once() {
        let secret = base32_encode(RFC_KEY);
        let now = 1_111_111_109;
        let step = step_at(now);
        let code = |step| code_at(RFC_KEY, step);
        assert_eq!(verify(&secret, &code(step), now, None), Some(step));
        assert_eq!(verify(&secret, &code(step - 1), now, None), Some(step - 1));
        assert_eq!(verify(&secret, &code(step + 1), now, None), Some(step + 1));
        assert_eq!(verify(&secret, &code(step - 2), now, None), None);
        assert_eq!(verify(&secret, &code(step + 2), now, None), None);
        // Used already: that step and earlier ones are refused.
        assert_eq!(verify(&secret, &code(step), now, Some(step)), None);
        assert_eq!(verify(&secret, &code(step - 1), now, Some(step)), None);
        assert_eq!(
            verify(&secret, &code(step + 1), now, Some(step)),
            Some(step + 1)
        );
        // Spaces are fine; other lengths and letters are not codes.
        let spaced = format!("{} {}", &code(step)[..3], &code(step)[3..]);
        assert_eq!(verify(&secret, &spaced, now, None), Some(step));
        assert_eq!(verify(&secret, "12345", now, None), None);
        assert_eq!(verify(&secret, "abcdef", now, None), None);
        assert_eq!(verify("not base32!", &code(step), now, None), None);
    }

    #[test]
    fn tells_codes_from_recovery_codes() {
        assert_eq!(as_code(" 123 456 ").as_deref(), Some("123456"));
        assert_eq!(as_code("1234567"), None);
        assert_eq!(as_code("abcde-fghjk"), None);
    }

    #[test]
    fn recovery_codes_are_random_and_forgiving() {
        let codes = new_recovery_codes();
        assert_eq!(codes.len(), RECOVERY_CODES);
        for code in &codes {
            assert_eq!(code.len(), 11);
            assert_eq!(&code[5..6], "-");
            assert!(
                code.chars()
                    .filter(|c| *c != '-')
                    .all(|c| RECOVERY_ALPHABET.contains(&(c as u8)))
            );
        }
        let mut unique = codes.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), codes.len());
        assert_eq!(
            recovery_code_hash("abcde-fghjk"),
            recovery_code_hash(" ABCDE FGHJK ")
        );
        assert_ne!(
            recovery_code_hash("abcde-fghjk"),
            recovery_code_hash("abcde-fghjm")
        );
    }

    #[test]
    fn uri_and_qr_code() {
        let uri = otpauth_uri("molcajete lab", "ada@example", "JBSWY3DPEHPK3PXP");
        assert_eq!(
            uri,
            "otpauth://totp/molcajete%20lab:ada%40example?secret=JBSWY3DPEHPK3PXP\
             &issuer=molcajete+lab&algorithm=SHA1&digits=6&period=30"
        );
        let svg = qr_svg(&uri).unwrap();
        assert!(svg.contains("<svg"));
    }
}
