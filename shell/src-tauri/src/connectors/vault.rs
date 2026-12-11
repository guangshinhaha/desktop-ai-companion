//! Where a connected account's secret lives (decision 0017 section 5): one keychain item per account, its
//! account attribute the opaque connection id. Nothing else holds a token. Errors carry a kind, never a value,
//! and `Secret` cannot print one.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Mutex;

/// What the keychain item holds, as JSON in the item's secret data.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret {
    pub refresh_token: String,
    pub client_id: String,
    pub client_secret: String,
    pub scopes: String,
}

/// No `{:?}` can print a token.
impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(..)")
    }
}

impl Secret {
    #[cfg(not(feature = "no-keychain"))]
    fn to_bytes(&self) -> Vec<u8> {
        serde_json::json!({
            "refresh_token": self.refresh_token, "client_id": self.client_id,
            "client_secret": self.client_secret, "scopes": self.scopes,
        })
        .to_string()
        .into_bytes()
    }

    #[cfg(not(feature = "no-keychain"))]
    fn from_bytes(bytes: &[u8]) -> Option<Secret> {
        let v: serde_json::Value = serde_json::from_slice(bytes).ok()?;
        let text = |k: &str| v.get(k).and_then(|x| x.as_str()).map(str::to_string);
        Some(Secret { refresh_token: text("refresh_token")?, client_id: text("client_id")?, client_secret: text("client_secret")?, scopes: text("scopes")? })
    }
}

/// A short reason, never a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VaultError {
    AlreadyStored,
    Unreadable,
    Failed,
}

impl fmt::Display for VaultError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            VaultError::AlreadyStored => "vault error: already stored",
            VaultError::Unreadable => "vault error: unreadable item",
            VaultError::Failed => "vault error: failed",
        })
    }
}
impl std::error::Error for VaultError {}

pub trait TokenVault {
    /// Add-only: never overwrites an item.
    fn add(&self, id: &str, secret: &Secret) -> Result<(), VaultError>;
    fn get(&self, id: &str) -> Result<Option<Secret>, VaultError>;
    /// Deleting what is not there is not an error.
    fn delete(&self, id: &str) -> Result<(), VaultError>;
    /// Every id the vault holds.
    fn ids(&self) -> Result<Vec<String>, VaultError>;
}

/// For tests, and for the fake provider's made-up tokens: memory only.
#[derive(Default)]
pub struct MemoryVault {
    items: Mutex<BTreeMap<String, Secret>>,
}

impl MemoryVault {
    pub fn new() -> MemoryVault {
        MemoryVault::default()
    }
}

impl TokenVault for MemoryVault {
    fn add(&self, id: &str, secret: &Secret) -> Result<(), VaultError> {
        let mut items = self.items.lock().map_err(|_| VaultError::Failed)?;
        if items.contains_key(id) {
            return Err(VaultError::AlreadyStored);
        }
        items.insert(id.to_string(), secret.clone());
        Ok(())
    }
    fn get(&self, id: &str) -> Result<Option<Secret>, VaultError> {
        Ok(self.items.lock().map_err(|_| VaultError::Failed)?.get(id).cloned())
    }
    fn delete(&self, id: &str) -> Result<(), VaultError> {
        self.items.lock().map_err(|_| VaultError::Failed)?.remove(id);
        Ok(())
    }
    fn ids(&self) -> Result<Vec<String>, VaultError> {
        Ok(self.items.lock().map_err(|_| VaultError::Failed)?.keys().cloned().collect())
    }
}

/// The macOS keychain. Not compiled into a `no-keychain` build (decision 0017 section 5.5).
#[cfg(not(feature = "no-keychain"))]
pub struct KeychainVault {
    service: String,
}

#[cfg(not(feature = "no-keychain"))]
impl KeychainVault {
    /// A service name of the caller's choosing: tests use a throwaway one.
    pub fn with_service(service: &str) -> KeychainVault {
        KeychainVault { service: service.to_string() }
    }

    /// The prototype's Google tokens. A service name of its own, apart from the store key and the model key.
    pub fn google() -> KeychainVault {
        KeychainVault::with_service(GOOGLE_SERVICE)
    }
}

/// The keychain service for Google tokens in the prototype build.
#[cfg(not(feature = "no-keychain"))]
pub const GOOGLE_SERVICE: &str = "sg.gov.grl.companion.prototype.google";

/// errSecItemNotFound
#[cfg(not(feature = "no-keychain"))]
const NOT_FOUND: i32 = -25300;
/// errSecDuplicateItem
#[cfg(not(feature = "no-keychain"))]
const DUPLICATE: i32 = -25299;

#[cfg(not(feature = "no-keychain"))]
impl TokenVault for KeychainVault {
    fn add(&self, id: &str, secret: &Secret) -> Result<(), VaultError> {
        use core_foundation::data::CFData;
        use security_framework::item::{ItemAddOptions, ItemAddValue, ItemClass};
        let bytes = secret.to_bytes();
        let added = ItemAddOptions::new(ItemAddValue::Data { class: ItemClass::generic_password(), data: CFData::from_buffer(&bytes) })
            .set_service(&self.service)
            .set_account_name(id)
            .add();
        match added {
            Ok(()) => Ok(()),
            Err(e) if e.code() == DUPLICATE => Err(VaultError::AlreadyStored),
            Err(_) => Err(VaultError::Failed),
        }
    }

    fn get(&self, id: &str) -> Result<Option<Secret>, VaultError> {
        match security_framework::passwords::get_generic_password(&self.service, id) {
            Ok(bytes) => Secret::from_bytes(&bytes).map(Some).ok_or(VaultError::Unreadable),
            Err(e) if e.code() == NOT_FOUND => Ok(None),
            Err(_) => Err(VaultError::Failed),
        }
    }

    fn delete(&self, id: &str) -> Result<(), VaultError> {
        match security_framework::passwords::delete_generic_password(&self.service, id) {
            Ok(()) => Ok(()),
            Err(e) if e.code() == NOT_FOUND => Ok(()),
            Err(_) => Err(VaultError::Failed),
        }
    }

    fn ids(&self) -> Result<Vec<String>, VaultError> {
        use security_framework::item::{ItemClass, ItemSearchOptions, Limit};
        let found = ItemSearchOptions::new().class(ItemClass::generic_password()).service(&self.service).load_attributes(true).limit(Limit::All).search();
        match found {
            Ok(results) => Ok(results.iter().filter_map(|r| r.simplify_dict()).filter_map(|d| d.get("acct").cloned()).collect()),
            Err(e) if e.code() == NOT_FOUND => Ok(vec![]),
            Err(_) => Err(VaultError::Failed),
        }
    }
}
