use std::fmt;
use std::sync::atomic::{Ordering, compiler_fence};

/// Sensitive string that redacts formatting output and wipes its buffer on drop.
#[derive(Clone, PartialEq, Eq)]
pub struct SecretString {
    inner: Vec<u8>,
}

impl SecretString {
    pub fn new(value: impl Into<String>) -> Self {
        Self {
            inner: value.into().into_bytes(),
        }
    }

    /// Expose the secret text only at the point of use (pipe encoding, chpasswd).
    pub fn expose(&self) -> &str {
        std::str::from_utf8(&self.inner).unwrap_or("")
    }

    pub fn is_empty(&self) -> bool {
        self.inner.is_empty()
    }

    pub fn len(&self) -> usize {
        self.inner.len()
    }
}

impl fmt::Debug for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

impl fmt::Display for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

impl Drop for SecretString {
    fn drop(&mut self) {
        for byte in &mut self.inner {
            // SAFETY: `byte` is a valid aligned mutable reference to an element of `self.inner`.
            unsafe {
                std::ptr::write_volatile(byte, 0);
            }
        }
        compiler_fence(Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::SecretString;

    #[test]
    fn secret_never_leaks_via_debug_or_display() {
        let secret = SecretString::new("s3cr3t-pass!");
        assert_eq!(format!("{secret:?}"), "[REDACTED]");
        assert_eq!(format!("{secret}"), "[REDACTED]");
        assert_eq!(secret.expose(), "s3cr3t-pass!");
        assert_eq!(secret.len(), 12);
    }
}
