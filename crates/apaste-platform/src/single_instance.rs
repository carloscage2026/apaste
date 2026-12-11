use single_instance::SingleInstance;

/// Process-wide single-instance guard (`dev.apaste.app`).
pub struct InstanceGuard {
    _inner: SingleInstance,
}

/// The lock name. Debug builds can use another one (`APASTE_INSTANCE_NAME`) so that a test copy
/// can run beside an installed aPaste. Release builds always use the real name.
fn instance_name() -> String {
    #[cfg(debug_assertions)]
    if let Ok(name) = std::env::var("APASTE_INSTANCE_NAME")
        && !name.trim().is_empty()
    {
        return name;
    }
    "dev.apaste.app".to_owned()
}

impl InstanceGuard {
    /// Attempt to acquire the single-instance lock. Returns `None` if another instance is active.
    pub fn try_acquire() -> Option<Self> {
        let instance = SingleInstance::new(&instance_name()).ok()?;
        if instance.is_single() {
            Some(Self { _inner: instance })
        } else {
            None
        }
    }
}
