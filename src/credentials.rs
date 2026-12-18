//! Versioned, per-profile secrets. Never written to profile configuration files.
use crate::connection::Profile;

pub const KEY: &str = "tin://credentials/default/v1";
pub const ACCOUNT: &str = "tin-default-profile";

pub fn key(profile_id: &str) -> String {
    if profile_id == "default" {
        KEY.to_string()
    } else {
        format!("tin://credentials/profile/{profile_id}/v1")
    }
}

// Length prefixes avoid collisions between adjacent fields, including colons,
// Unicode and empty domains. Routing information doesn't identify an account.
pub fn identity(profile: &Profile) -> String {
    [
        &profile.server,
        &profile.username,
        &profile.gateway,
        &profile.gateway_username,
        &profile.gateway_domain,
    ]
    .into_iter()
    .map(|field| format!("{}:{field}", field.len()))
    .collect()
}

pub(crate) fn binding_changed(loaded: Option<&str>, profile: &Profile) -> bool {
    loaded.is_some_and(|saved| saved != identity(profile))
}

pub struct SavedPasswords {
    pub identity: String,
    pub password: String,
    pub gateway_password: String,
    pub same_password: bool,
}

impl SavedPasswords {
    // Only an accepted read grants permission to manage the existing item.
    // Ignore late results if the user has already edited this form.
    pub fn from_read<E>(
        result: Result<Option<(String, Vec<u8>)>, E>,
        expected_identity: &str,
        untouched: bool,
    ) -> Result<Option<Self>, String> {
        let Some((account, bytes)) = result.map_err(|_| {
            "Could not read the Linux keyring. Unlock it and reopen the profile, or enter a session password."
        })? else {
            return Ok(None);
        };
        if !untouched {
            return Ok(None);
        }
        if account != ACCOUNT {
            return Err("Unexpected keyring account. Saved passwords were left unchanged.".into());
        }
        let saved = Self::decode(&bytes)?;
        if saved.identity != expected_identity {
            return Err("Saved passwords belong to different connection details. Enter new passwords and select Remember to replace them.".into());
        }
        Ok(Some(saved))
    }

    pub fn encode(&self) -> Result<Vec<u8>, String> {
        self.validate()?;
        Ok(format!(
            "tin-passwords-v1\n{}\n{}\n{}\n{}",
            self.identity,
            if self.same_password {
                "same"
            } else {
                "separate"
            },
            self.password,
            if self.same_password {
                ""
            } else {
                &self.gateway_password
            }
        )
        .into_bytes())
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        let invalid = || "Saved keyring credentials have an invalid format".to_string();
        let text = std::str::from_utf8(bytes).map_err(|_| invalid())?;
        let mut parts = text.split('\n');
        if parts.next() != Some("tin-passwords-v1") {
            return Err(invalid());
        }
        let identity = parts.next().ok_or_else(invalid)?.to_string();
        let same_password = match parts.next() {
            Some("same") => true,
            Some("separate") => false,
            _ => return Err(invalid()),
        };
        let password = parts.next().ok_or_else(invalid)?.to_string();
        let gateway_password = parts.next().ok_or_else(invalid)?.to_string();
        if parts.next().is_some() || (same_password && !gateway_password.is_empty()) {
            return Err(invalid());
        }
        let result = Self {
            identity,
            password,
            gateway_password,
            same_password,
        };
        result.validate()?;
        Ok(result)
    }

    fn validate(&self) -> Result<(), String> {
        if self.identity.is_empty() || self.identity.contains(['\r', '\n', '\0']) {
            return Err("Saved credential identity is invalid".into());
        }
        if self.password.is_empty() || (!self.same_password && self.gateway_password.is_empty()) {
            return Err("Enter a password before saving it to the keyring".into());
        }
        if self.password.contains(['\r', '\n', '\0'])
            || self.gateway_password.contains(['\r', '\n', '\0'])
        {
            return Err("Passwords must not contain CR, LF, or NUL".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_keys_preserve_legacy_default_and_separate_secrets() {
        assert_eq!(key("default"), KEY);
        assert_eq!(key("work"), "tin://credentials/profile/work/v1");
        assert_ne!(key("work"), key("home"));
        assert_ne!(key("work"), key("default"));
    }

    #[test]
    fn secret_round_trip() {
        for same_password in [true, false] {
            let original = SavedPasswords {
                identity: "account-你好".into(),
                password: " pässword: 你好 ".into(),
                gateway_password: if same_password {
                    String::new()
                } else {
                    "separate 🔑".into()
                },
                same_password,
            };
            let decoded = SavedPasswords::decode(&original.encode().unwrap()).unwrap();
            assert_eq!(decoded.identity, original.identity);
            assert_eq!(decoded.password, original.password);
            assert_eq!(decoded.gateway_password, original.gateway_password);
            assert_eq!(decoded.same_password, same_password);
        }
    }

    #[test]
    fn rejects_malformed_secrets_without_echoing_them() {
        for bytes in [
            b"secret".as_slice(),
            b"tin-passwords-v1\naccount\nsame\nsecret\nextra",
            b"tin-passwords-v1\naccount\nseparate\nsecret\n",
            b"tin-passwords-v1\naccount\nsame\nsecret\n\n",
            b"\xff",
        ] {
            let error = SavedPasswords::decode(bytes).err().unwrap();
            assert!(!error.contains("secret"));
        }
        for password in ["", "a\nb", "a\rb", "a\0b"] {
            let value = SavedPasswords {
                identity: "account".into(),
                password: password.into(),
                gateway_password: String::new(),
                same_password: true,
            };
            assert!(value.encode().is_err());
        }
        let remote_comma = SavedPasswords {
            identity: "account".into(),
            password: "comma,password".into(),
            gateway_password: "gateway".into(),
            same_password: false,
        };
        assert!(remote_comma.encode().is_ok());
    }

    #[test]
    fn direct_password_with_comma_round_trips() {
        // The keyring record stores secrets without imposing gateway option
        // syntax. Connection validation checks that syntax when a gateway is used.
        let direct = SavedPasswords {
            identity: identity(&Profile {
                server: "direct-host".into(),
                username: "user".into(),
                ..Default::default()
            }),
            password: "remote,password".into(),
            gateway_password: String::new(),
            same_password: true,
        };
        let restored = SavedPasswords::decode(&direct.encode().unwrap()).unwrap();
        assert_eq!(restored.password, direct.password);
        assert_eq!(restored.identity, direct.identity);
        assert!(restored.same_password);
    }

    #[test]
    fn identity_matches_only_the_account() {
        let profile = Profile {
            server: "server".into(),
            username: "user".into(),
            gateway: "gateway".into(),
            gateway_username: "gw-user".into(),
            gateway_domain: "domain".into(),
            ..Default::default()
        };
        for index in 0..5 {
            let mut changed = profile.clone();
            [
                &mut changed.server,
                &mut changed.username,
                &mut changed.gateway,
                &mut changed.gateway_username,
                &mut changed.gateway_domain,
            ][index]
                .push('x');
            assert_ne!(identity(&profile), identity(&changed));
        }
        let mut changed = profile.clone();
        changed.load_balance_info.clear();
        assert_eq!(identity(&profile), identity(&changed));
        let a = Profile {
            server: "a:b".into(),
            username: "c".into(),
            ..Default::default()
        };
        let b = Profile {
            server: "a".into(),
            username: "b:c".into(),
            ..Default::default()
        };
        assert_ne!(identity(&a), identity(&b));
    }
}
