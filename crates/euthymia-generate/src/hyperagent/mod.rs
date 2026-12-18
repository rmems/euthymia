//! Native Hyperagent artifact ingestion. This is an offline import
//! boundary only: no scraping, browser automation, undocumented API use, or
//! live generation. Invalid or unauthorized artifacts fail before any write.

mod ingest;
mod record;
mod types;
mod validate;

pub use ingest::{ImportEvidence, ingest, load_rights_for_ingest, mark_batch_imported};
pub use types::{
    HyperagentIngestInput, HyperagentIngestPaths, HyperagentIngestResult, MANIFEST_SCHEMA,
    PROVIDER_EVIDENCE_SCHEMA, RECORD_SCHEMA,
};
