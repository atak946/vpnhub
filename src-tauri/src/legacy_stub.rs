//! Windows/Linux: eski macOS root helper'ı yok; temizlenecek bir şey de yok.

pub fn installed() -> bool {
    false
}

pub fn remove() -> Result<(), String> {
    Ok(())
}
