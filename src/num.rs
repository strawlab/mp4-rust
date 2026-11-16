//! Integer conversions.
//!
//! `usize` is 32 or 64 bits wide on the targets this crate supports, so
//! [`usize_to_u64`] and [`to_usize`] cannot lose information. Every other
//! narrowing conversion goes through [`narrow`], which returns an error
//! instead of truncating.

use crate::{Error, Result};

const _: () = assert!(usize::BITS >= 32 && usize::BITS <= 64);

/// `n` as a `u64`. Lossless, as `usize` is at most 64 bits wide.
#[expect(
    clippy::as_conversions,
    reason = "lossless: usize is at most 64 bits wide (asserted above)"
)]
pub(crate) const fn usize_to_u64(n: usize) -> u64 {
    n as u64
}

/// `n` as a `usize`. Lossless, as `usize` is at least 32 bits wide.
pub(crate) fn to_usize(n: impl Into<u32>) -> usize {
    #[expect(
        clippy::as_conversions,
        reason = "lossless: usize is at least 32 bits wide (asserted above)"
    )]
    let n = n.into() as usize;
    n
}

/// `value` as a `T`, or `Error::InvalidData(what)` if it does not fit.
pub(crate) fn narrow<T: TryFrom<U>, U>(value: U, what: &'static str) -> Result<T> {
    T::try_from(value).map_err(|_| Error::InvalidData(what))
}
