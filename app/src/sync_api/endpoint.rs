use super::*;

// Each self-hosted recovery key carries a canonical HTTPS authority. Only the
// legacy prefix can target our public service. Never infer a fallback address.
const CLOUD: &str = "veyshell.tech";

#[derive(PartialEq, Eq)]
pub(super) struct Endpoint {
    pub(super) host: String,
    pub(super) port: u16,
}

impl Endpoint {
    pub(super) fn cloud() -> Self {
        Self {
            host: CLOUD.into(),
            port: 443,
        }
    }

    pub(super) fn parse(value: &str) -> Option<Self> {
        let (host, port) = match value.split_once(':') {
            Some((host, digits))
                if !digits.starts_with('0') && digits.bytes().all(|b| b.is_ascii_digit()) =>
            {
                (host, digits.parse::<u16>().ok()?)
            }
            Some(_) => return None,
            None => (value, 443),
        };
        if host.len() > 120
            || !host.is_ascii()
            || host.eq_ignore_ascii_case(CLOUD)
            || !host
                .rsplit_once('.')?
                .1
                .bytes()
                .any(|b| b.is_ascii_alphabetic())
            || !host.split('.').all(|label| {
                (1..=63).contains(&label.len())
                    && !label.starts_with('-')
                    && !label.ends_with('-')
                    && label
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            })
        {
            return None;
        }
        Some(Self {
            host: host.to_ascii_lowercase(),
            port,
        })
    }

    pub(super) fn authority(&self) -> String {
        if self.port == 443 {
            self.host.clone()
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }

    pub(super) fn hosted(&self) -> bool {
        self.host != CLOUD
    }

    pub(super) fn salt(&self) -> String {
        if self.hosted() {
            format!("{DOMAIN}|https://{}", self.authority())
        } else {
            DOMAIN.into()
        }
    }
}

pub(super) fn split_key(key: &str) -> Option<(Endpoint, &str)> {
    if let Some(secret) = key.strip_prefix("vs1.") {
        return Some((Endpoint::cloud(), secret));
    }
    let (authority, secret) = key.strip_prefix("vsh1.")?.rsplit_once('.')?;
    let endpoint = Endpoint::parse(authority)?;
    (authority == endpoint.authority()).then_some((endpoint, secret))
}

// The creation token is never serialized or included in the recovery code.
pub(crate) struct Setup {
    pub(super) endpoint: Endpoint,
    pub(super) token: Zeroizing<String>,
}

impl Setup {
    pub(crate) fn parse(text: &str) -> Result<Self, String> {
        let bad = || tr!("Проверьте адрес и токен создания хранилища.").to_owned();
        let value = text.trim();
        let (authority, token) = value
            .strip_prefix("https://")
            .unwrap_or(value)
            .split_once('#')
            .ok_or_else(bad)?;
        let endpoint = Endpoint::parse(authority).ok_or_else(bad)?;
        let mut bytes = Zeroizing::new([0u8; 32]);
        if token.len() != 43 || B64::decode(token, &mut bytes[..]).is_err() {
            return Err(bad());
        }
        Ok(Self {
            endpoint,
            token: Zeroizing::new(token.to_owned()),
        })
    }

    pub(crate) fn authority(&self) -> String {
        self.endpoint.authority()
    }
}
