//! Droplet fluid amount conversion with exact refusal.
//!
//! Sunrise fluid amounts are millibuckets (a bucket is 1000, see
//! [`super::fluid_capability`]). Fabric-tradition fluid APIs measure in
//! droplets, where one bucket is [`DROPLETS_PER_BUCKET`]. These helpers
//! convert between the two without ever rounding: a result that is not
//! exact, would overflow, or starts from a negative amount is refused
//! with `None`, so no conversion silently creates or destroys fluid.

/// Droplets in one bucket of fluid.
///
/// One bucket is 1000 millibuckets and 81,000 droplets, so one
/// millibucket is exactly 81 droplets.
pub const DROPLETS_PER_BUCKET: i64 = 81_000;

/// Droplets in one millibucket of fluid.
///
/// One bucket is 1000 millibuckets and 81,000 droplets, so one
/// millibucket is exactly 81 droplets.
pub const DROPLETS_PER_MILLIBUCKET: i64 = 81;

/// Converts millibuckets to droplets exactly.
///
/// Uses [`DROPLETS_PER_MILLIBUCKET`] (81 droplets per millibucket, 81,000
/// per bucket). The result is exact multiplication with no rounding.
///
/// Refuses with `None` when:
/// - `millibuckets` is negative (fluid amounts are non-negative, matching
///   the existing `u32` millibucket amounts), including `i64::MIN`;
/// - the multiplied amount would overflow `i64` (checked multiplication,
///   never wrapping or saturating).
///
/// Zero converts to zero.
///
/// ```
/// use mod_api::{droplets_from_millibuckets, millibuckets_from_droplets};
///
/// assert_eq!(droplets_from_millibuckets(250), Some(20_250));
/// assert_eq!(millibuckets_from_droplets(20_250), Some(250));
/// assert_eq!(millibuckets_from_droplets(80), None);
/// ```
#[must_use]
pub fn droplets_from_millibuckets(millibuckets: i64) -> Option<i64> {
    if millibuckets < 0 {
        return None;
    }
    millibuckets.checked_mul(DROPLETS_PER_MILLIBUCKET)
}

/// Converts droplets to millibuckets exactly.
///
/// Uses [`DROPLETS_PER_MILLIBUCKET`] (81 droplets per millibucket, 81,000
/// per bucket). The result is exact division with no rounding: only a
/// droplet amount divisible by 81 converts.
///
/// Refuses with `None` when:
/// - `droplets` is negative (fluid amounts are non-negative, matching the
///   existing `u32` millibucket amounts), including `i64::MIN`;
/// - `droplets` does not divide exactly by 81 (80 and 82 droplets both
///   refuse).
///
/// Zero converts to zero.
///
/// ```
/// use mod_api::{droplets_from_millibuckets, millibuckets_from_droplets};
///
/// assert_eq!(droplets_from_millibuckets(250), Some(20_250));
/// assert_eq!(millibuckets_from_droplets(20_250), Some(250));
/// assert_eq!(millibuckets_from_droplets(80), None);
/// ```
#[must_use]
pub fn millibuckets_from_droplets(droplets: i64) -> Option<i64> {
    if droplets < 0 {
        return None;
    }
    if droplets % DROPLETS_PER_MILLIBUCKET != 0 {
        return None;
    }
    Some(droplets / DROPLETS_PER_MILLIBUCKET)
}

/// Converts droplets to whole buckets exactly.
///
/// Uses [`DROPLETS_PER_BUCKET`] (81,000 droplets per bucket, which is 1000
/// millibuckets). The result is exact division with no rounding: only a
/// droplet amount divisible by 81,000 converts.
///
/// Refuses with `None` when:
/// - `droplets` is negative (fluid amounts are non-negative, matching the
///   existing `u32` millibucket amounts), including `i64::MIN`;
/// - `droplets` does not divide exactly by 81,000 (one droplet below a
///   bucket refuses).
///
/// Zero converts to zero.
///
/// ```
/// use mod_api::{buckets_from_droplets, droplets_from_millibuckets};
///
/// assert_eq!(droplets_from_millibuckets(1000), Some(81_000));
/// assert_eq!(buckets_from_droplets(81_000), Some(1));
/// assert_eq!(buckets_from_droplets(80_999), None);
/// ```
#[must_use]
pub fn buckets_from_droplets(droplets: i64) -> Option<i64> {
    if droplets < 0 {
        return None;
    }
    if droplets % DROPLETS_PER_BUCKET != 0 {
        return None;
    }
    Some(droplets / DROPLETS_PER_BUCKET)
}

#[cfg(test)]
mod tests {
    use super::{
        DROPLETS_PER_BUCKET, DROPLETS_PER_MILLIBUCKET, buckets_from_droplets,
        droplets_from_millibuckets, millibuckets_from_droplets,
    };

    #[test]
    fn zero_converts_in_every_direction() {
        assert_eq!(droplets_from_millibuckets(0), Some(0));
        assert_eq!(millibuckets_from_droplets(0), Some(0));
        assert_eq!(buckets_from_droplets(0), Some(0));
    }

    #[test]
    fn millibuckets_and_droplets_round_trip() {
        assert_eq!(droplets_from_millibuckets(1), Some(81));
        assert_eq!(millibuckets_from_droplets(81), Some(1));
        assert_eq!(droplets_from_millibuckets(250), Some(20_250));
        assert_eq!(millibuckets_from_droplets(20_250), Some(250));
    }

    #[test]
    fn one_bucket_converts_exactly() {
        assert_eq!(droplets_from_millibuckets(1000), Some(81_000));
        assert_eq!(millibuckets_from_droplets(81_000), Some(1000));
        assert_eq!(buckets_from_droplets(81_000), Some(1));
        assert_eq!(buckets_from_droplets(162_000), Some(2));
    }

    #[test]
    fn inexact_divisions_refuse() {
        assert_eq!(millibuckets_from_droplets(80), None);
        assert_eq!(millibuckets_from_droplets(82), None);
        assert_eq!(buckets_from_droplets(80_999), None);
        assert_eq!(millibuckets_from_droplets(81_001), None);
        assert_eq!(buckets_from_droplets(81_001), None);
    }

    #[test]
    fn overflow_refuses() {
        assert_eq!(droplets_from_millibuckets(i64::MAX), None);
        let largest = i64::MAX / DROPLETS_PER_MILLIBUCKET;
        let droplets = droplets_from_millibuckets(largest);
        assert_eq!(droplets, Some(largest * DROPLETS_PER_MILLIBUCKET));
        assert_eq!(millibuckets_from_droplets(droplets.unwrap()), Some(largest));
        assert_eq!(droplets_from_millibuckets(largest + 1), None);
    }

    #[test]
    fn negatives_refuse_in_every_direction() {
        for amount in [-1, -81, i64::MIN] {
            assert_eq!(droplets_from_millibuckets(amount), None);
            assert_eq!(millibuckets_from_droplets(amount), None);
            assert_eq!(buckets_from_droplets(amount), None);
        }
    }

    #[test]
    fn round_trips_across_the_range() {
        let amounts = [
            0,
            1,
            250,
            1000,
            1_000_000,
            i64::MAX / DROPLETS_PER_MILLIBUCKET,
        ];
        for millibuckets in amounts {
            let droplets = droplets_from_millibuckets(millibuckets).unwrap();
            assert_eq!(millibuckets_from_droplets(droplets), Some(millibuckets));
            if millibuckets % 1000 == 0 {
                assert_eq!(buckets_from_droplets(droplets), Some(millibuckets / 1000));
            }
        }
    }

    #[test]
    fn constants_agree() {
        assert_eq!(DROPLETS_PER_BUCKET, 81_000);
        assert_eq!(DROPLETS_PER_MILLIBUCKET, 81);
        assert_eq!(DROPLETS_PER_BUCKET, 1000 * DROPLETS_PER_MILLIBUCKET);
    }
}
