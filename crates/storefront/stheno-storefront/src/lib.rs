//! Tenant-scoped server-rendered storefront routes.

pub mod schema;

#[cfg(feature = "renderer")]
pub mod assets;
#[cfg(feature = "renderer")]
pub mod cache;
#[cfg(feature = "renderer")]
pub mod filters;
#[cfg(feature = "renderer")]
pub mod loaders;
#[cfg(feature = "renderer")]
pub mod render;
#[cfg(feature = "renderer")]
mod router;
#[cfg(feature = "renderer")]
pub mod themes;
#[cfg(feature = "renderer")]
pub mod tokens;

#[cfg(feature = "renderer")]
pub use router::{storefront_router, StorefrontContext};
