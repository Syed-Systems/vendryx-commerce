//! Tenant-scoped server-rendered storefront routes.

pub mod schema;

#[cfg(feature = "renderer")]
pub mod assets;
#[cfg(feature = "renderer")]
pub mod cache;
#[cfg(feature = "renderer")]
pub mod cart;
#[cfg(feature = "renderer")]
pub mod filters;
#[cfg(feature = "renderer")]
pub mod loaders;
#[cfg(feature = "renderer")]
pub mod region;
#[cfg(feature = "renderer")]
pub mod render;
#[cfg(feature = "renderer")]
mod router;
#[cfg(feature = "renderer")]
pub mod seo;
#[cfg(feature = "renderer")]
pub mod session;
#[cfg(feature = "renderer")]
pub mod store_api;
#[cfg(feature = "renderer")]
pub mod themes;
#[cfg(feature = "renderer")]
pub mod tokens;

#[cfg(feature = "renderer")]
pub use router::{
    preview_theme, storefront_router, storefront_router_with_registry, StorefrontContext,
};
#[cfg(feature = "renderer")]
pub use store_api::{StoreApi, StoreApiResponse};
