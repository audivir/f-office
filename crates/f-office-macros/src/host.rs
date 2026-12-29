//! The host of a macro, and the objects that the engine holds of it.

use std::collections::HashSet;

use crate::policy::Effect;
use crate::value::{HostError, HostHandle, HostValue, InvokeKind, NamedArgument};

/// The object model that a macro sees.
pub trait Host {
    /// The root object `name`, such as `ActiveDocument`. VBA's names ignore case.
    ///
    /// # Errors
    ///
    /// When the host has no such root.
    fn get_root(&mut self, name: &str) -> Result<HostHandle, HostError>;

    /// What a use of `member` of `receiver` reaches, which the session's policy judges before
    /// [`Self::invoke`]. A host names here each use that it knows to stay in the document; the
    /// default is the widest.
    fn effect(&self, receiver: HostHandle, member: &str, kind: InvokeKind) -> Effect {
        let _ = (receiver, member, kind);
        Effect::Outside
    }

    /// Uses `member` of `receiver`.
    ///
    /// # Errors
    ///
    /// When the host does not do it.
    fn invoke(
        &mut self,
        receiver: HostHandle,
        member: &str,
        kind: InvokeKind,
        arguments: &[HostValue],
    ) -> Result<HostValue, HostError>;

    /// Uses `member` of `receiver` with arguments that the macro gives by name.
    ///
    /// # Errors
    ///
    /// When the host does not do it. The default takes no named argument.
    fn invoke_named(
        &mut self,
        receiver: HostHandle,
        member: &str,
        kind: InvokeKind,
        arguments: &[HostValue],
        named: &[NamedArgument],
    ) -> Result<HostValue, HostError> {
        let _ = (receiver, kind, arguments, named);
        Err(HostError::InvalidArguments(format!(
            "{member} takes no named argument"
        )))
    }

    /// The engine holds `handle` no longer. The session calls it once for each handle that it
    /// gave to the engine, whatever number of times the host returned that handle meanwhile.
    fn release_handle(&mut self, handle: HostHandle);
}

/// The objects of the host that the engine holds. The engine keeps one entry for each handle and
/// frees it once, so this is a set and no count.
#[derive(Debug, Default)]
pub(crate) struct LiveHandles(HashSet<HostHandle>);

impl LiveHandles {
    /// Whether the engine holds `handle`.
    pub(crate) fn holds(&self, handle: HostHandle) -> bool {
        self.0.contains(&handle)
    }

    /// Notes that the engine takes `handles`.
    pub(crate) fn take(&mut self, handles: &[HostHandle]) {
        self.0.extend(handles);
    }

    /// Gives `handles` back to `host`, each that the engine held.
    pub(crate) fn release<H: Host + ?Sized>(&mut self, handles: &[HostHandle], host: &mut H) {
        for handle in handles {
            if self.0.remove(handle) {
                host.release_handle(*handle);
            }
        }
    }

    /// Gives to `host` each of `handles` that the engine never took, such as those of a reply
    /// that the session refused.
    pub(crate) fn refuse<H: Host + ?Sized>(&self, handles: &[HostHandle], host: &mut H) {
        let mut refused = HashSet::new();
        for handle in handles {
            if !self.holds(*handle) && refused.insert(*handle) {
                host.release_handle(*handle);
            }
        }
    }

    /// Gives every handle back to `host`, in the order of their numbers.
    pub(crate) fn drain<H: Host + ?Sized>(&mut self, host: &mut H) {
        let mut handles: Vec<HostHandle> = self.0.drain().collect();
        handles.sort_unstable();
        for handle in handles {
            host.release_handle(handle);
        }
    }
}
