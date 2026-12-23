//! A value that concurrent requests change without locks.

use std::sync::Arc;

use azure_double_state::{Precondition, Store};

const KEY: &str = "value";

/// One value that changes by compare and swap: each change starts from the current value, and it
/// is stored only when no other change stored a newer value first. Otherwise it runs again.
#[derive(Debug)]
pub(crate) struct Shared<T> {
    store: Store<T>,
}

impl<T: Clone> Shared<T> {
    pub(crate) fn new(value: T) -> Self {
        let store = Store::new();
        let _ = store.put(KEY, value, Precondition::Absent);
        Self { store }
    }

    /// The current value.
    pub(crate) fn read(&self) -> Arc<T> {
        self.store.get(KEY).expect("the value is stored").value
    }

    /// Applies `change` to the value, and stores nothing when it refuses.
    pub(crate) fn try_update<R, E>(&self, change: impl Fn(&mut T) -> Result<R, E>) -> Result<R, E> {
        loop {
            let current = self.store.get(KEY).expect("the value is stored");
            let mut next = (*current.value).clone();
            let out = change(&mut next)?;
            if self
                .store
                .put(KEY, next, Precondition::Matches(current.version))
                .is_ok()
            {
                return Ok(out);
            }
        }
    }
}
