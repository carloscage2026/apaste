use single_instance::SingleInstance;

/// Process-wide single-instance guard (`dev.apaste.app`).
pub struct InstanceGuard {
    _inner: SingleInstance,
}

impl InstanceGuard {
    /// Attempt to acquire the single-instance lock. Returns `None` if another instance is active.
    pub fn try_acquire() -> Option<Self> {
        let instance = SingleInstance::new("dev.apaste.app").ok()?;
        if instance.is_single() {
            Some(Self { _inner: instance })
        } else {
            None
        }
    }
}
