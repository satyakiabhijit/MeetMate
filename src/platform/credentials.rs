use keyring::Entry;

const SERVICE_NAME: &str = "MeetMate";
const LEGACY_SERVICE_NAME: &str = "MeetingCopilot";

#[derive(Debug, Clone, Copy)]
pub enum ApiKeySlot {
    Gemini,
    Groq,
}

impl ApiKeySlot {
    fn account_name(self) -> &'static str {
        match self {
            Self::Gemini => "gemini_api_key",
            Self::Groq => "groq_api_key",
        }
    }
}

/// Load a saved API key from Windows Credential Manager (checking MeetMate then legacy service),
/// falling back to environment variables. Never logs the key value.
pub fn load_api_key(slot: ApiKeySlot, env_fallbacks: &[&str]) -> String {
    for service in [SERVICE_NAME, LEGACY_SERVICE_NAME] {
        if let Ok(entry) = Entry::new(service, slot.account_name())
            && let Ok(secret) = entry.get_password()
            && !secret.trim().is_empty()
        {
            if service == LEGACY_SERVICE_NAME {
                let _ = save_raw(SERVICE_NAME, slot.account_name(), &secret);
            }
            return secret;
        }
    }

    for var in env_fallbacks {
        if let Ok(val) = std::env::var(var)
            && !val.trim().is_empty()
        {
            return val;
        }
    }

    String::new()
}

/// Save (or delete if blank) an API key in Windows Credential Manager. Never logs the key value.
pub fn save_api_key(slot: ApiKeySlot, key: &str) -> Result<(), String> {
    save_raw(SERVICE_NAME, slot.account_name(), key)
}

fn save_raw(service: &str, account: &str, key: &str) -> Result<(), String> {
    let entry = Entry::new(service, account)
        .map_err(|e| format!("Failed opening Windows Credential Manager entry: {e}"))?;
    let trimmed = key.trim();
    if trimmed.is_empty() {
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(format!("Failed removing credential: {e}")),
        }
    } else {
        entry
            .set_password(trimmed)
            .map_err(|e| format!("Failed saving API key to Windows Credential Manager: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_credential_manager_round_trip() {
        let test_account = "meeting_copilot_unit_test_slot";
        let secret = "test-secret-do-not-use";

        save_raw(SERVICE_NAME, test_account, secret).expect("save secret");
        let entry = Entry::new(SERVICE_NAME, test_account).expect("open entry");
        let loaded = entry.get_password().expect("read secret");
        assert_eq!(loaded, secret);

        save_raw(SERVICE_NAME, test_account, "").expect("delete secret");
        assert!(matches!(entry.get_password(), Err(keyring::Error::NoEntry)));
    }
}
