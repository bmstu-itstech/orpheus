//! cxx-qt bridges. These are the only modules where `unsafe_code` is allowed: the generated
//! FFI glue needs `unsafe extern "C++"` blocks (cxx/cxx-qt requirement, reviewed in ADR 0006).

#[allow(unsafe_code)]
pub mod backend;
#[allow(unsafe_code)]
pub mod fsbrowse;
#[allow(unsafe_code)]
pub mod midi;
#[allow(unsafe_code)]
pub mod native;
#[allow(unsafe_code)]
pub mod screen_transform;
#[allow(unsafe_code)]
pub mod timeline;
