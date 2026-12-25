//! Client per-position block tint data (`ClientRenderClientHost::set_block_tint_data`) and refusal errors.

/// Why `set_block_tint_data` changed nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
#[derive(sunrise_mod_api_macros::Wire)]
pub enum BlockTintDataError {
    /// No resident column at the position, or outside level height.
    NotLoaded,
    /// Host cannot borrow a live client world here (for example a restricted callback host).
    Unavailable,
}

impl crate::NoBackend for BlockTintDataError {
    fn no_backend() -> Self {
        Self::Unavailable
    }
}

#[cfg(test)]
mod tests {
    use super::BlockTintDataError;
    use crate::ClientHost;

    struct BareClientHost;
    crate::impl_host_areas!(BareClientHost);
    crate::impl_client_host_areas!(BareClientHost);
    impl crate::Host for BareClientHost {}
    impl crate::ClientHost for BareClientHost {}

    #[test]
    fn partial_client_host_refuses_set_block_tint_data_with_unavailable() {
        let mut bare = BareClientHost;
        let host: &mut dyn ClientHost = &mut bare;
        assert_eq!(
            host.set_block_tint_data([0, 64, 0], &[0x12_3456]),
            Err(BlockTintDataError::Unavailable)
        );
    }
}
