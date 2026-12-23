//! A process group that ends with the value that holds it.

/// Kills the group when dropped: on Linux dropping a `ProcessGroup` leaves the processes
/// running, and this also covers a future being dropped before the run is over.
pub(super) struct KillOnDrop(pub hub_platform::ProcessGroup);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        self.0.kill();
    }
}
