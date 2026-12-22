//! Last known network and volume state, shared by the background poller (`indicators`), the
//! commands of the status popovers and the Dock's UI thread (which only ever reads it).

use crate::types::{NetworkStatus, VolumeStatus};
use parking_lot::Mutex;

/// A value plus the number of times it was written. A slow poll that started before a newer
/// write must not bring the old value back.
#[derive(Debug, Default, Clone, Copy)]
struct Versioned<T> {
    value: Option<T>,
    version: u64,
}

impl<T> Versioned<T> {
    fn set(&mut self, value: T) {
        self.value = Some(value);
        self.version += 1;
    }

    fn set_if_unchanged(&mut self, since: u64, value: T) {
        if self.version == since {
            self.set(value);
        }
    }
}

#[derive(Debug, Default)]
pub struct IndicatorSnapshot {
    network: Mutex<Versioned<NetworkStatus>>,
    /// Inner `None`: read, but there is no output device.
    volume: Mutex<Versioned<Option<VolumeStatus>>>,
}

impl IndicatorSnapshot {
    /// Both indicators were read at least once.
    pub fn is_ready(&self) -> bool {
        self.network.lock().value.is_some() && self.volume.lock().value.is_some()
    }

    pub fn network(&self) -> NetworkStatus {
        self.network.lock().value.unwrap_or_default()
    }

    pub fn volume(&self) -> Option<VolumeStatus> {
        self.volume.lock().value.flatten()
    }

    pub fn set_network(&self, network: NetworkStatus) {
        self.network.lock().set(network);
    }

    pub fn set_volume(&self, volume: Option<VolumeStatus>) {
        self.volume.lock().set(volume);
    }

    /// Stores what `read` returns, unless a command wrote a newer value while it ran.
    pub fn poll_network(&self, read: impl FnOnce() -> NetworkStatus) {
        let since = self.network.lock().version;
        let network = read();
        self.network.lock().set_if_unchanged(since, network);
    }

    /// See [`Self::poll_network`].
    pub fn poll_volume(&self, read: impl FnOnce() -> Option<VolumeStatus>) {
        let since = self.volume.lock().version;
        let volume = read();
        self.volume.lock().set_if_unchanged(since, volume);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vol(percent: u8, muted: bool) -> Option<VolumeStatus> {
        Some(VolumeStatus { percent, muted })
    }

    #[test]
    fn snapshot_is_ready_only_after_both_indicators_were_read() {
        let snap = IndicatorSnapshot::default();
        assert!(!snap.is_ready());
        snap.poll_volume(|| None); // no output device is an answer too
        assert!(!snap.is_ready());
        snap.poll_network(|| NetworkStatus::Ethernet);
        assert!(snap.is_ready());
        assert_eq!((snap.network(), snap.volume()), (NetworkStatus::Ethernet, None));
    }

    #[test]
    fn slow_poll_never_overwrites_a_newer_command() {
        let snap = IndicatorSnapshot::default();
        snap.poll_volume(|| vol(20, true));
        // The poll reads the old device, the user switches the output, the poll finishes.
        snap.poll_volume(|| {
            snap.set_volume(vol(90, false));
            vol(20, true)
        });
        assert_eq!(snap.volume(), vol(90, false));
        snap.poll_network(|| {
            snap.set_network(NetworkStatus::Disconnected);
            NetworkStatus::Wifi { signal_percent: 80 }
        });
        assert_eq!(snap.network(), NetworkStatus::Disconnected);
        // Later polls work as usual.
        snap.poll_volume(|| vol(30, false));
        assert_eq!(snap.volume(), vol(30, false));
    }
}
