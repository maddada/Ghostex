pub mod authorized_keys;
pub mod computer_link_keys;
pub mod computer_pairing;
pub mod computer_ssh_key;
pub mod connect_back;
mod devices_shape;
pub mod easy_connect_addresses;
pub mod http;
pub mod identity;
#[cfg(target_os = "macos")]
pub(crate) mod macos_administrator;
pub(crate) mod mesh_phones;
pub mod pair_device;
pub mod paired_devices;
pub mod pairing_code;
pub mod phone_apps;
pub mod probe_cache;
pub mod repository;
pub mod server_link_back;
pub mod server_link_dialer;
pub mod server_links;
pub mod ssh_enable;
pub mod ssh_install;
pub mod ssh_login_trace;
pub mod ssh_status;
pub mod tailnet_owner;
pub mod tailscale;
pub mod windows_account;
#[cfg(windows)]
mod windows_authorized_keys;
// Compiled everywhere so its PowerShell glue is type-checked on every build; only Windows runs it.
mod windows_elevation;
mod windows_phone_ssh;

// `http` exposes only the crate-internal endpoint handler, so its re-export
// matches that visibility rather than widening it to `pub`.
pub use authorized_keys::*;
pub use easy_connect_addresses::*;
pub(crate) use http::*;
pub use identity::*;
pub use pair_device::*;
pub use paired_devices::*;
pub use pairing_code::*;
pub use probe_cache::*;
pub use repository::*;
pub use ssh_enable::*;
pub use ssh_status::*;
pub use tailscale::*;
