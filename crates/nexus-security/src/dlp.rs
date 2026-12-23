//! Deterministic Data Loss Prevention (DLP) redactor applied before text
//! leaves the local daemon to external LLMs, CLIs, or logs.

use std::sync::OnceLock;

use nexus_protocol::DlpConfig;
use regex::Regex;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DlpError {
    #[error("blocked outbound content: PEM private key detected")]
    PrivateKeyBlocked,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RedactionResult {
    pub text: String,
    pub redactions: usize,
}

#[derive(Debug, Clone)]
pub struct DlpRedactor {
    config: DlpConfig,
}

impl DlpRedactor {
    pub fn new(config: DlpConfig) -> Self {
        Self { config }
    }

    pub fn enabled(&self) -> bool {
        self.config.enabled
    }

    /// Scans and redacts `input`. Returns `Err(DlpError::PrivateKeyBlocked)`
    /// when `block_on_private_key` is active and a PEM private key block is
    /// found; otherwise replaces matched secrets with `[REDACTED_SECRET_N]`.
    pub fn redact(&self, input: &str) -> Result<RedactionResult, DlpError> {
        if !self.config.enabled {
            return Ok(RedactionResult {
                text: input.to_owned(),
                redactions: 0,
            });
        }

        if self.config.block_on_private_key && private_key_material_re().is_match(input) {
            return Err(DlpError::PrivateKeyBlocked);
        }

        let mut text = input.to_owned();
        let mut count = 0usize;

        let has = |pat: &str| self.config.redact_patterns.iter().any(|p| p == pat);

        // Private keys (when block_on_private_key is false, still redact them).
        text = replace_all(&text, private_key_block_re(), &mut count);

        if has("aws_keys") {
            text = replace_all(&text, aws_access_key_re(), &mut count);
        }
        if has("bearer_jwt") {
            text = replace_all(&text, bearer_re(), &mut count);
            text = replace_all(&text, jwt_re(), &mut count);
        }
        if has("env_secrets") {
            text = replace_all(&text, provider_token_re(), &mut count);
            text = url_password_re()
                .replace_all(&text, |caps: &regex::Captures<'_>| {
                    format!("{}{}@", &caps[1], next_marker(&mut count))
                })
                .into_owned();
            text = replace_env_assignments(&text, &mut count);
        }
        if has("credit_cards") {
            text = replace_credit_cards(&text, &mut count);
        }

        Ok(RedactionResult {
            text,
            redactions: count,
        })
    }
}

fn next_marker(counter: &mut usize) -> String {
    *counter += 1;
    format!("[REDACTED_SECRET_{}]", *counter)
}

fn replace_all(input: &str, re: &Regex, counter: &mut usize) -> String {
    re.replace_all(input, |_: &regex::Captures<'_>| next_marker(counter))
        .into_owned()
}

fn replace_env_assignments(input: &str, counter: &mut usize) -> String {
    env_assign_re()
        .replace_all(input, |caps: &regex::Captures<'_>| {
            let prefix = &caps[1];
            let val = caps
                .get(2)
                .or_else(|| caps.get(3))
                .or_else(|| caps.get(4))
                .map_or("", |m| m.as_str());
            let quote = if caps.get(2).is_some() {
                "\""
            } else if caps.get(3).is_some() {
                "'"
            } else {
                ""
            };
            if val.starts_with("[REDACTED") || val.len() < 4 {
                return caps[0].to_owned();
            }
            format!("{prefix}{quote}{}{quote}", next_marker(counter))
        })
        .into_owned()
}

fn replace_credit_cards(input: &str, counter: &mut usize) -> String {
    card_candidate_re()
        .replace_all(input, |caps: &regex::Captures<'_>| {
            let m = &caps[0];
            let all_digits = m.bytes().all(|b| b.is_ascii_digit());
            // Non-card numeric identifiers that routinely pass Luhn by coincidence:
            // - X/Twitter status or DM links (`x.com/<user>/status/<id>`, `x.com/messages/<id>-<id>`)
            // - WhatsApp JIDs (`<digits>@lid`, `@s.whatsapp.net`, `@g.us`)
            // - E.164 international phone numbers (`+<13-15 digits>`, excluding Amex/Visa BIN lengths)
            // Formatted card numbers with spaces/hyphens (`all_digits == false`) are NEVER exempted.
            let range = caps.get(0).map(|g| g.range()).unwrap_or(0..0);
            let before = &input[..range.start];
            let after = &input[range.end..];
            if all_digits {
                let is_x_link = x_link_id_prefix_re().is_match(before)
                    && after.chars().next().is_none_or(|c| {
                        c.is_whitespace() || matches!(c, '/' | '?' | '#' | '-' | ')' | ']' | ',' | '.' | '"' | '\'' | '>')
                    });
                let is_wa_jid = (after.starts_with("@lid")
                    || after.starts_with("@s.whatsapp.net")
                    || after.starts_with("@g.us"))
                    && before
                        .chars()
                        .next_back()
                        .is_none_or(|c| !c.is_ascii_alphanumeric() && c != '+');
                if is_x_link || is_wa_jid {
                    return m.to_owned();
                }
            }
            let digits: Vec<u8> = m
                .bytes()
                .filter(u8::is_ascii_digit)
                .map(|b| b - b'0')
                .collect();
            if all_digits
                && before.ends_with('+')
                && before
                    .strip_suffix('+')
                    .and_then(|s| s.chars().next_back())
                    .is_none_or(|c| !c.is_ascii_alphanumeric())
                && (13..=15).contains(&digits.len())
            {
                let looks_like_amex15 = digits.len() == 15
                    && digits[0] == 3
                    && (digits[1] == 4 || digits[1] == 7);
                let looks_like_visa13 = digits.len() == 13 && digits[0] == 4;
                if !looks_like_amex15 && !looks_like_visa13 {
                    return m.to_owned();
                }
            }
            if (13..=19).contains(&digits.len()) && luhn_valid(&digits) {
                next_marker(counter)
            } else {
                m.to_owned()
            }
        })
        .into_owned()
}

fn luhn_valid(digits: &[u8]) -> bool {
    let mut sum: u32 = 0;
    for (idx, &d) in digits.iter().rev().enumerate() {
        let mut v = u32::from(d);
        if idx % 2 == 1 {
            v *= 2;
            if v > 9 {
                v -= 9;
            }
        }
        sum += v;
    }
    sum.is_multiple_of(10)
}

fn private_key_material_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----\r?\n[A-Za-z0-9+/=]{16,}")
            .expect("valid private_key_material_re")
    })
}

fn private_key_block_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?s)-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----.*?-----END [A-Z0-9 ]*PRIVATE KEY-----",
        )
        .expect("valid private_key_block_re")
    })
}

fn aws_access_key_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\b(?:AKIA|ASIA)[0-9A-Z]{16}\b").expect("valid aws_re"))
}

fn bearer_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)\bBearer\s+[A-Za-z0-9._~+/=-]{12,}").expect("valid bearer_re")
    })
}

fn jwt_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"\beyJ[A-Za-z0-9_-]{2,}\.eyJ[A-Za-z0-9_-]*\.[A-Za-z0-9_-]{6,}\b")
            .expect("valid jwt_re")
    })
}

fn provider_token_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"\b(?:sk-ant-[A-Za-z0-9_-]{16,}|sk-(?:proj-|live-|test-)?[A-Za-z0-9_-]{16,}|gh[pousr]_[A-Za-z0-9]{20,}|AIza[0-9A-Za-z_-]{35}|xox[baprs]-[0-9A-Za-z-]{10,})\b",
        )
        .expect("valid provider_token_re")
    })
}

/// The password of `scheme://user:password@host`, as in `git remote -v`.
fn url_password_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(\b[A-Za-z][A-Za-z0-9+.-]*://[^\s/:@]*:)[^\s/@\[]{4,}@").expect("valid url_password_re")
    })
}

fn env_assign_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r#"(?i)(\b[A-Z0-9_]*(?:API_KEY|SECRET|TOKEN|PASSWORD|PRIVATE_KEY)[A-Z0-9_]*\s*=\s*)(?:"([^"\r\n]{4,})"|'([^'\r\n]{4,})'|([^\s"'`]{4,}))"#,
        )
        .expect("valid env_assign_re")
    })
}

/// Text right before a post or DM ID in an X link (`x.com/<user>/status/` or `x.com/messages/`).
fn x_link_id_prefix_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?:^|[^A-Za-z0-9.-])(?:www\.|mobile\.)?(?:x|twitter)\.com/(?:[A-Za-z0-9_]{1,15}/status/|messages/(?:\d{1,20}-)?)$",
        )
        .expect("valid x_link_id_prefix_re")
    })
}

fn card_candidate_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"\b(?:\d{4}[ -]\d{4}[ -]\d{4}[ -]\d{4}|\d{4}[ -]\d{6}[ -]\d{5}|\d{13,19})\b")
            .expect("valid card_re")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_the_password_in_an_address() {
        let dlp = DlpRedactor::new(DlpConfig::default());
        let clean = |s: &str| dlp.redact(s).unwrap().text;
        let out = clean("origin https://me:abcd1234@example.com/a.git (fetch)");
        assert_eq!(out, "origin https://me:[REDACTED_SECRET_1]@example.com/a.git (fetch)");
        for plain in ["http://127.0.0.1:4747/a@b", "https://example.com/@user", "ssh://git@example.com:22/a"] {
            assert_eq!(clean(plain), plain);
        }
    }

    #[test]
    fn blocks_private_key_and_redacts_secrets() {
        let dlp = DlpRedactor::new(DlpConfig::default());
        let pem = concat!(
            "-----BEGIN ",
            "OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAA\n-----END OPENSSH PRIVATE KEY-----"
        );
        assert_eq!(dlp.redact(pem), Err(DlpError::PrivateKeyBlocked));
        // Mentioning only the header string in prose/docs is not blocked.
        assert!(
            dlp.redact(concat!("Look for -----BEGIN ", "PRIVATE KEY----- in logs"))
                .is_ok()
        );

        let aws_fixture = concat!("AKIA", "IOSFODNN7EXAMPLE");
        let sample = format!(
            "Using key {}{} and AWS {aws_fixture} with DB_PASSWORD=\"my pass 99\" and SHORT_TOKEN=ab12",
            "sk-live-", "1234567890abcdef1234"
        );
        let out = dlp.redact(&sample).unwrap();
        assert_eq!(out.redactions, 4, "{}", out.text);
        assert!(!out.text.contains("1234567890abcdef"));
        assert!(!out.text.contains(aws_fixture));
        assert!(!out.text.contains("my pass 99"));
        assert!(!out.text.contains("ab12"));
        assert!(out.text.contains("[REDACTED_SECRET_1]"));
        assert!(out.text.contains("DB_PASSWORD=\"[REDACTED_SECRET_3]\""));
    }

    #[test]
    fn keeps_post_ids_in_status_links() {
        let dlp = DlpRedactor::new(DlpConfig::default());
        // 1000000000000000009 passes Luhn; inside a status link it is a post ID.
        let text = "https://x.com/example/status/1000000000000000009 and card 1000000000000000009";
        let out = dlp.redact(text).unwrap();
        assert_eq!(out.redactions, 1, "{}", out.text);
        assert!(out.text.contains("/status/1000000000000000009 "));
        assert!(out.text.ends_with("card [REDACTED_SECRET_1]"));
        // Only real X links: any other "/status/" still gets the card check.
        let other = dlp.redact("see evil.com/a/status/1000000000000000009 or notx.com/a/status/1000000000000000009").unwrap();
        assert_eq!(other.redactions, 2, "{}", other.text);

        // X DM links, WhatsApp JIDs, and E.164 phone numbers (+13..15 digits, non-Amex/Visa13) stay intact.
        let non_cards = dlp
            .redact("https://x.com/messages/1000000000000000009-1000000000000000009 chat 100000000000002@lid tel +5500999999992")
            .unwrap();
        assert_eq!(non_cards.redactions, 0, "{}", non_cards.text);
        // Formatted cards adjacent to X links or JIDs, 16-digit +card, and 15-digit +Amex MUST still be redacted.
        let spoofed = dlp
            .redact("https://x.com/u/status/4111-1111-1111-1111 and 4111 1111 1111 1111@lid and +4111111111111111 and +378282246310005")
            .unwrap();
        assert_eq!(spoofed.redactions, 4, "{}", spoofed.text);
    }

    #[test]
    fn redacts_jwt_and_luhn_cards_only() {
        let dlp = DlpRedactor::new(DlpConfig::default());
        // Valid Luhn test card followed by expiry digits + compact JWT with `{}` payload.
        let text = "card 4111 1111 1111 1111 12/29 order 1234567890123456 jwt eyJhbGciOiJub25lIn0.eyJ9.sig12345";
        let out = dlp.redact(text).unwrap();
        assert_eq!(out.redactions, 2, "{}", out.text);
        assert!(!out.text.contains("4111"));
        assert!(out.text.contains("12/29"));
        assert!(out.text.contains("1234567890123456"));
        assert!(!out.text.contains("sig12345"));
    }
}
