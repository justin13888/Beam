//! How much of the operator's upload speed file delivery may use (issue #691).

/// A limit in kilobits (1000 bits) per second, as connections are sold.
///
/// No lower than [`UploadRate::MIN_KBPS`]: a stream is sent in 64 KiB pieces,
/// so a slower limit would hold one piece longer than a second, and no video
/// plays at it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct UploadRate(u32);

/// A limit outside [`UploadRate::MIN_KBPS`] to [`UploadRate::MAX_KBPS`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error(
    "must be from {min} to {max} kilobits per second, got {kbps}",
    min = UploadRate::MIN_KBPS,
    max = UploadRate::MAX_KBPS
)]
pub struct UploadRateOutOfRange {
    pub kbps: u32,
}

impl UploadRate {
    pub const MIN_KBPS: u32 = 500;
    /// 100 Gbit/s: beyond any connection a single server feeds.
    pub const MAX_KBPS: u32 = 100_000_000;

    /// # Errors
    ///
    /// [`UploadRateOutOfRange`].
    pub fn from_kbps(kbps: u32) -> Result<Self, UploadRateOutOfRange> {
        if (Self::MIN_KBPS..=Self::MAX_KBPS).contains(&kbps) {
            Ok(Self(kbps))
        } else {
            Err(UploadRateOutOfRange { kbps })
        }
    }

    pub fn kbps(self) -> u32 {
        self.0
    }

    pub fn bytes_per_second(self) -> f64 {
        f64::from(self.0) * 1000.0 / 8.0
    }
}

/// The limits in force. `None` is no limit, and is the default for both.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UploadLimits {
    /// Every remote stream and download together.
    pub server: Option<UploadRate>,
    /// Each user's remote streams and downloads together.
    pub per_user: Option<UploadRate>,
}

impl UploadLimits {
    pub fn is_unlimited(self) -> bool {
        self == Self::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rate_is_refused_outside_its_bounds() {
        for (kbps, is_accepted) in [
            (0, false),
            (499, false),
            (500, true),
            (100_000_000, true),
            (100_000_001, false),
        ] {
            assert_eq!(UploadRate::from_kbps(kbps).is_ok(), is_accepted, "{kbps}");
        }
    }

    #[test]
    fn a_kilobit_is_125_bytes() {
        let rate = UploadRate::from_kbps(8_000).unwrap();
        assert_eq!(rate.bytes_per_second(), 1_000_000.0);
    }
}
