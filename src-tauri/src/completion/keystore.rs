//! API keys en el almacén nativo del SO (Keychain, Credential Manager, Secret Service).
//! Nunca se devuelven al frontend: solo se pregunta si existen.

use super::Provider;
use crate::error::{AppError, AppResult};

const SERVICE: &str = "CaesarCode";

fn entry(p: Provider) -> AppResult<keyring::Entry> {
    keyring::Entry::new(SERVICE, &format!("ai-completion/{}", p.key_name()))
        .map_err(|e| AppError::Other(format!("almacén de claves: {e}")))
}

pub fn set(p: Provider, key: &str) -> AppResult<()> {
    entry(p)?.set_password(key).map_err(|e| AppError::Other(format!("no se pudo guardar la clave: {e}")))
}

pub fn get(p: Provider) -> AppResult<Option<String>> {
    match entry(p)?.get_password() {
        Ok(k) if !k.trim().is_empty() => Ok(Some(k)),
        Ok(_) | Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(AppError::Other(format!("no se pudo leer la clave: {e}"))),
    }
}

pub fn clear(p: Provider) -> AppResult<()> {
    match entry(p)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(AppError::Other(format!("no se pudo borrar la clave: {e}"))),
    }
}
