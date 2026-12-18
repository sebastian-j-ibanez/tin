//! Nonsecret gateway preferences and FreeRDP's composite /gateway argument.
use crate::connection::{Profile, address_with_port};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Transport {
    #[default]
    Rpc,
    Http,
    Auto,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Route {
    /// Use the gateway whenever a hostname is configured.
    #[default]
    Always,
    DirectFirst,
    /// An imported file requested client defaults that tin cannot infer.
    Review,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GatewayOptions {
    pub transport: Transport,
    pub route: Route,
}

// WinPR splits on unescaped commas and recognizes both styles of quote.
// FreeRDP then removes one level of backslash escaping from each field.
fn escape(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for ch in value.chars() {
        if matches!(ch, '\\' | ',' | '\'' | '"') {
            encoded.push('\\');
        }
        encoded.push(ch);
    }
    encoded
}

// The gateway parser splits at the last colon. Unlike /v:, it retains
// brackets and treats the last IPv6 group as a port if no port is given.
fn endpoint(address: &str) -> Result<String, String> {
    let normalized = address_with_port(address, "")?;
    if let Some((ip, suffix)) = normalized.strip_prefix('[').and_then(|s| s.split_once(']')) {
        let port = suffix.strip_prefix(':').unwrap_or("443");
        return Ok(format!("{ip}:{port}"));
    }
    Ok(normalized)
}

// Resolve the two inputs before building the option. A later d: component
// would otherwise silently override a different domain embedded in u:.
pub(crate) fn account<'a>(
    username: &'a str,
    domain: &'a str,
) -> Result<(&'a str, &'a str), String> {
    let (user, domain) = if let Some((prefix, user)) = username.split_once('\\') {
        if prefix.trim().is_empty() || user.contains('\\') {
            return Err("Enter the gateway account as DOMAIN\\username or username.".into());
        }
        if !domain.is_empty() && !domain.eq_ignore_ascii_case(prefix) {
            return Err("The gateway username and Domain field specify different domains.".into());
        }
        (user, prefix)
    } else {
        (username, domain)
    };
    if user.trim().is_empty() {
        return Err("Gateway username is required".into());
    }
    if !domain.is_empty()
        && (domain.trim().is_empty() || domain.contains(['\\', '@']) || user.contains('@'))
    {
        return Err(
            "Use a gateway username and domain, or a UPN without a separate domain.".into(),
        );
    }
    // Even escaped quotes before a separator can disable RDG in WinPR.
    if [user, domain].iter().any(|s| s.ends_with(['\'', '"'])) {
        return Err("Gateway username and domain cannot end in a quotation mark.".into());
    }
    Ok((user, domain))
}

impl Profile {
    pub fn validate_gateway(&self) -> Result<(), String> {
        self.validate_gateway_draft()?;
        if !self.gateway.is_empty() && self.gateway_username.trim().is_empty() {
            return Err("Gateway username is required".into());
        }
        Ok(())
    }

    // Allow incomplete profiles, but never silently resolve ambiguous routes
    // or conflicting account names on an explicit save.
    pub fn validate_gateway_draft(&self) -> Result<(), String> {
        if self.gateway_options.route == Route::Review {
            return Err("Choose a connection route in Network before connecting.".into());
        }
        if self.gateway.is_empty() {
            if self.gateway_options.route == Route::DirectFirst {
                return Err(
                    "Enter a fallback gateway or choose a direct connection in Network.".into(),
                );
            }
            return Ok(());
        }
        endpoint(&self.gateway)?;
        if !self.gateway_username.is_empty() {
            account(&self.gateway_username, &self.gateway_domain)?;
        }
        Ok(())
    }

    // Called after validating the profile and all stdin lines. Keep the
    // password last so a trailing quote never precedes a field separator.
    pub fn gateway_option(&self, password: &str) -> Result<String, String> {
        let host = endpoint(&self.gateway)?;
        let transport = match self.gateway_options.transport {
            Transport::Rpc => "rpc",
            Transport::Http => "http",
            Transport::Auto => "auto",
        };
        // FreeRDP calls *mandatory gateway* "direct". The host resets the
        // usage method, so the method must follow g: in the argument.
        let usage = match self.gateway_options.route {
            Route::Always => "direct",
            Route::DirectFirst => "detect",
            Route::Review => return Err("Choose a connection route in Network.".into()),
        };
        let (user, domain) = account(&self.gateway_username, &self.gateway_domain)?;
        let user = escape(user);
        let domain = if domain.is_empty() {
            String::new()
        } else {
            format!(",d:{}", escape(domain))
        };
        Ok(format!(
            "/gateway:g:{host},u:{user}{domain},type:{transport},usage-method:{usage},p:{}",
            escape(password)
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_gateway_domain_without_silent_overrides() {
        assert_eq!(account(r"ORG\alex", "org"), Ok(("alex", "ORG")));
        assert_eq!(account(r"ORG\alex", ""), Ok(("alex", "ORG")));
        assert_eq!(account("alex", "ORG"), Ok(("alex", "ORG")));
        assert_eq!(
            account("alex@example.org", ""),
            Ok(("alex@example.org", ""))
        );
        for (user, domain) in [
            (r"ACME\alex", "OTHER"),
            (r"ACME\", ""),
            (r"\alex", ""),
            (r"ORG\a\b", ""),
            ("alex@example.org", "ORG"),
            ("alex", " "),
        ] {
            assert!(account(user, domain).is_err());
        }
    }

    #[test]
    fn gateway_literals_use_unbracketed_address_and_explicit_port() {
        assert_eq!(endpoint("[2001:db8::1234]").unwrap(), "2001:db8::1234:443");
        assert_eq!(endpoint("2001:db8::abcd").unwrap(), "2001:db8::abcd:443");
        assert_eq!(endpoint("[::1]:8443").unwrap(), "::1:8443");
        assert_eq!(endpoint("gw:444").unwrap(), "gw:444");
    }
}
