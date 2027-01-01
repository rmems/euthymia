//! Euthymia CPT psychology-corpus manifest, validator, and immutable handoff.
//!
//! This crate implements the offline infrastructure for RM-2803. It never
//! ingests source works from the network, never calls a teacher or paid
//! service, and never creates SFT or preference rows. The manifest is explicit
//! about rights, evidence, review, lineage, split, tokenizer revision, and
//! actual loss-bearing tokens. Missing evidence yields excluded documents and
//! zero eligible tokens, never an inferred planning quota.

pub mod handoff;
pub mod normalize;
pub mod overlap;
pub mod schema;
pub mod types;
pub mod validate;

pub use handoff::{
    HandoffVerification, build_artifacts, emit_handoff, payload_is_cpt_document_only,
    render_handoff, verify_handoff,
};
pub use types::*;
pub use validate::{
    AnalyzedDocument, LoadedManifest, ValidatedManifest, ValidationOutcome, load_manifest,
    validate_for_handoff, validate_loaded, validate_manifest, validation_report_bytes,
};
