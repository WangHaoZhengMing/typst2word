//! Self-contained Typst 0.15 compiler backend, `World` implementation, and
//! semantic + layout query engine for `typst2word`.

#[cfg(feature = "standalone")]
pub mod archive;
pub mod compile;
pub mod semantic;
#[cfg(feature = "standalone")]
pub mod world;

#[cfg(feature = "standalone")]
pub use archive::{unpack_package_tar_gz, unpack_tar_bytes};
pub use compile::{
    CUSTOM_ROUTINES, CompiledTypstDocument, GRID_SLICE_LABEL, GridSliceGeometry, GridTableGeometry,
    is_cetz_span,
};
pub use semantic::{
    PAGE_STYLES_LABEL, RealizedNodeRecord, RealizedSemanticStore, RealizedStyleSnapshot,
    SCOPE_STYLES_LABEL,
};
#[cfg(feature = "standalone")]
pub use world::{CustomFontRegistry, GlobalTypstResources, TypstWorld, project_file_id};

/// A host supplies the same file, package and font lookups used for preview.
/// Its library must be configured with the Word realization and grid rules.
pub trait ExportWorld: typst::World {
    fn is_system_font_family(&self, family: &str) -> bool;
}

#[cfg(feature = "standalone")]
impl ExportWorld for TypstWorld {
    fn is_system_font_family(&self, family: &str) -> bool {
        TypstWorld::is_system_font_family(self, family)
    }
}

/// Preserve the host's inputs, features and styles. Both callback tables
/// must be replaced: Typst constructs the native rules at library creation.
pub fn export_library(base: &typst::Library) -> typst::Library {
    let mut library = base.clone();
    library.routines = &CUSTOM_ROUTINES;
    library.rules = (CUSTOM_ROUTINES.rules)();
    library
}

pub fn compile_world(world: &dyn ExportWorld) -> Result<CompiledTypstDocument, String> {
    CompiledTypstDocument::compile(world)
}
