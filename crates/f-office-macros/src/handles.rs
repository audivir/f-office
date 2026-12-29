//! The objects of a host by their handles.

use crate::value::{HostError, HostHandle};

/// One number of the table, and the object that has it now.
#[derive(Clone, Debug)]
struct Slot<T> {
    /// The use of the number that is current, or the next one when no object has it.
    generation: u32,
    object: Option<T>,
}

/// The objects that a host gave to the engine, each with a handle of its own (**Handle table**).
/// A handle names its session, its object's number and the use of that number, so that a handle
/// of another session, of a removed object or of no object at all finds nothing.
#[derive(Clone, Debug)]
pub struct HandleTable<T> {
    session_id: u64,
    slots: Vec<Slot<T>>,
    /// The numbers that no object has, which the next objects take.
    free: Vec<u32>,
}

impl<T> HandleTable<T> {
    /// An empty table for the session `session_id`.
    #[must_use]
    pub const fn new(session_id: u64) -> Self {
        Self {
            session_id,
            slots: Vec::new(),
            free: Vec::new(),
        }
    }

    /// The session of the table's handles.
    #[must_use]
    pub const fn session_id(&self) -> u64 {
        self.session_id
    }

    /// The number of objects in the table.
    #[must_use]
    pub fn len(&self) -> usize {
        self.slots.iter().filter(|s| s.object.is_some()).count()
    }

    /// Whether the table holds no object.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Puts `object` into the table and gives its handle, which no other object has or had. When
    /// every number is in use, after four thousand million objects, the handle finds nothing.
    pub fn insert(&mut self, object: T) -> HostHandle {
        if let Some(object_id) = self.free.pop()
            && let Some(slot) = self.slot_mut(object_id)
        {
            slot.object = Some(object);
            let generation = slot.generation;
            return self.handle(object_id, generation);
        }
        let last = u32::try_from(self.slots.len()).ok();
        let Some(object_id) = last.and_then(|last| last.checked_add(1)) else {
            return self.handle(0, 0);
        };
        self.slots.push(Slot {
            generation: 1,
            object: Some(object),
        });
        self.handle(object_id, 1)
    }

    /// The object of `handle`.
    ///
    /// # Errors
    ///
    /// Returns [`HostError::StaleHandle`] when the table has no object of this handle.
    pub fn get(&self, handle: HostHandle) -> Result<&T, HostError> {
        index(handle.object_id)
            .and_then(|index| self.slots.get(index))
            .filter(|slot| {
                handle.session_id == self.session_id && handle.generation == slot.generation
            })
            .and_then(|slot| slot.object.as_ref())
            .ok_or(HostError::StaleHandle)
    }

    /// Takes the object of `handle` out of the table; none when the table has no such object.
    /// The handle finds nothing from then on, also after another object takes its number.
    pub fn remove(&mut self, handle: HostHandle) -> Option<T> {
        self.get(handle).ok()?;
        let slot = self.slot_mut(handle.object_id)?;
        let object = slot.object.take();
        // A number whose uses are all spent stays out of use.
        if let Some(next) = slot.generation.checked_add(1) {
            slot.generation = next;
            self.free.push(handle.object_id);
        }
        object
    }

    fn slot_mut(&mut self, object_id: u32) -> Option<&mut Slot<T>> {
        self.slots.get_mut(index(object_id)?)
    }

    const fn handle(&self, object_id: u32, generation: u32) -> HostHandle {
        HostHandle {
            session_id: self.session_id,
            object_id,
            generation,
        }
    }
}

/// Where the object of the number `object_id` lies: the numbers count from 1.
fn index(object_id: u32) -> Option<usize> {
    usize::try_from(object_id.checked_sub(1)?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table() -> HandleTable<&'static str> {
        HandleTable::new(7)
    }

    #[test]
    fn a_handle_finds_its_own_object_only() {
        let mut table = table();
        let first = table.insert("first");
        let second = table.insert("second");
        assert_ne!(first, second);
        assert_eq!(table.get(first), Ok(&"first"));
        assert_eq!(table.get(second), Ok(&"second"));
        let forged = [
            HostHandle {
                session_id: 8,
                ..first
            },
            HostHandle {
                generation: 2,
                ..first
            },
            HostHandle {
                object_id: 0,
                ..first
            },
            HostHandle {
                object_id: 3,
                ..first
            },
        ];
        for handle in forged {
            assert_eq!(table.get(handle), Err(HostError::StaleHandle));
            assert_eq!(table.remove(handle), None);
        }
        assert_eq!(table.len(), 2);
    }

    #[test]
    fn a_removed_handle_stays_stale_after_another_object_takes_its_number() {
        let mut table = table();
        let old = table.insert("old");
        assert_eq!(table.remove(old), Some("old"));
        assert_eq!(table.remove(old), None);
        assert!(table.is_empty());
        let new = table.insert("new");
        assert_eq!(new.object_id, old.object_id);
        assert_ne!(new, old);
        assert_eq!(table.get(old), Err(HostError::StaleHandle));
        assert_eq!(table.get(new), Ok(&"new"));
    }

    #[test]
    fn a_number_without_a_use_left_is_not_given_again() {
        let mut table = table();
        let mut handle = table.insert("last");
        table.slots[0].generation = u32::MAX;
        handle.generation = u32::MAX;
        assert_eq!(table.remove(handle), Some("last"));
        assert_eq!(table.insert("next").object_id, 2);
        assert_eq!(table.get(handle), Err(HostError::StaleHandle));
    }
}
