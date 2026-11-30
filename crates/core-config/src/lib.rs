//! Configuration: load and validate the TOML files that describe a vault and a device, and the
//! theme tokens the UI paints with.
//!
//! Vault settings live in the vault's `.app/` folder and travel with it; window size, recent
//! vaults and credentials stay on the device.

#[cfg(test)]
mod tests {
    /// Nothing is implemented yet; the test keeps `cargo test --workspace` covering this crate.
    #[test]
    fn crate_compiles() {}
}
