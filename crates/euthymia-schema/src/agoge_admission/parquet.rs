//! Compare both release representations after JSONL admission has succeeded.

use std::{collections::HashSet, path::Path};

use anyhow::{Context, Result, anyhow, bail, ensure};
use parquet::{
    basic::ConvertedType,
    file::{
        metadata::ParquetMetaData,
        reader::{FileReader, SerializedFileReader},
    },
    record::{Field, Row},
};
use serde::{Deserialize, Deserializer};
use serde_json::{Map, Value};

use super::{HandoffInputs, Manifest, Partition, VERSION, agoge_blank_line, json_object, pinned};
use crate::benchmark::{PinnedFile, scan_pinned_rows, snapshot_pinned_artifact};

const PARQUET_VERSION: &str = "euthymia.agoge-admission.v2";
const SNAPSHOT_LIMIT_ENV: &str = "EUTHYMIA_PARQUET_MAX_BYTES";
const DEFAULT_SNAPSHOT_BYTES: u64 = 1 << 30;

fn snapshot_parquet(pin: PinnedFile<'_>) -> Result<std::fs::File> {
    let limit = match std::env::var(SNAPSHOT_LIMIT_ENV) {
        Ok(raw) => raw
            .parse::<u64>()
            .with_context(|| format!("{SNAPSHOT_LIMIT_ENV} must be a byte count"))?,
        Err(std::env::VarError::NotPresent) => DEFAULT_SNAPSHOT_BYTES,
        Err(_) => bail!("{SNAPSHOT_LIMIT_ENV} must be a byte count"),
    };
    snapshot_pinned_artifact("Parquet partition", pin, limit)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Artifact {
    file: String,
    sha256: String,
}

impl Artifact {
    pub(super) fn when_present<'de, D: Deserializer<'de>>(
        input: D,
    ) -> Result<Option<Self>, D::Error> {
        Self::deserialize(input).map(Some)
    }
}

impl<R> Manifest<R> {
    pub(super) fn check_format(&self) -> Result<()> {
        let required = match self.schema_version.as_str() {
            VERSION => false,
            PARQUET_VERSION => true,
            _ => bail!("unsupported handoff schema version"),
        };
        ensure!(
            self.train.parquet.is_some() == required
                && self.validation.parquet.is_some() == required,
            "v2 requires both Parquet partitions and v1 accepts JSONL only"
        );
        Ok(())
    }

    pub(super) fn verify_parquet(&self, inputs: &HandoffInputs<'_>) -> Result<()> {
        for (label, partition, jsonl) in [
            ("train", &self.train, inputs.train),
            ("validation", &self.validation, inputs.validation),
        ] {
            if let Some(artifact) = &partition.parquet {
                let filename = format!("{label}.parquet");
                ensure!(
                    artifact.file == filename,
                    "unexpected {label} Parquet filename"
                );
                let path = inputs.manifest.path.with_file_name(filename);
                compare_partition(
                    pinned(&path, &artifact.sha256),
                    jsonl,
                    partition,
                    &self.objective,
                )
                .with_context(|| format!("{label} Parquet parity"))?;
            }
        }
        Ok(())
    }
}

fn compare_partition(
    parquet: PinnedFile<'_>,
    jsonl: &Path,
    partition: &Partition,
    objective: &str,
) -> Result<()> {
    let snapshot = snapshot_parquet(parquet)?;
    let reader =
        SerializedFileReader::new(snapshot).map_err(|_| anyhow!("invalid Parquet file"))?;
    check_schema(reader.metadata(), partition.rows)?;
    let mut rows = reader
        .get_row_iter(None)
        .map_err(|_| anyhow!("invalid Parquet rows"))?;
    let count = scan_pinned_rows(
        "JSONL",
        pinned(jsonl, &partition.sha256),
        agoge_blank_line,
        |line| compare_row(rows.next(), line, objective),
    )?;
    ensure!(
        count == partition.rows && rows.next().is_none(),
        "Parquet and JSONL row counts differ"
    );
    Ok(())
}

fn check_schema(metadata: &ParquetMetaData, count: usize) -> Result<()> {
    let file = metadata.file_metadata();
    ensure!(
        usize::try_from(file.num_rows()).ok() == Some(count),
        "Parquet row count differs from manifest"
    );
    let schema = file.schema_descr();
    ensure!(
        schema
            .root_schema()
            .get_fields()
            .iter()
            .all(|field| field.is_primitive()),
        "Parquet projection must be flat"
    );
    let mut names = HashSet::new();
    for column in schema.columns() {
        ensure!(
            column.max_rep_level() == 0
                && column.converted_type() == ConvertedType::UTF8
                && names.insert(column.name()),
            "duplicate, repeated or non-string Parquet column"
        );
    }
    for group in metadata.row_groups() {
        ensure!(group.num_rows() >= 0, "invalid Parquet row group count");
        for column in group.columns() {
            ensure!(
                column.file_path().is_none(),
                "external Parquet column chunks are unsupported"
            );
            // Each flat column has one value (including nulls) per logical row.
            ensure!(
                column.num_values() == group.num_rows(),
                "Parquet column count differs from row group"
            );
        }
    }
    Ok(())
}

fn compare_row(
    row: Option<parquet::errors::Result<Row>>,
    line: &str,
    objective: &str,
) -> Result<()> {
    // The admission check validated the reference fields for this objective.
    // Only the optional IDs may be absent in JSONL and null in a column (or vice versa).
    let row = row
        .context("missing Parquet row")?
        .map_err(|_| anyhow!("invalid Parquet row"))?;
    let mut expected: Map<String, Value> = json_object(line.as_bytes())?;
    for (name, field) in row.into_columns() {
        ensure!(
            field_matches(field, expected.remove(&name), optional_id(&name, objective)),
            "Parquet projection differs from JSONL"
        );
    }
    ensure!(
        expected
            .iter()
            .all(|(name, value)| value.is_null() && optional_id(name, objective)),
        "Parquet projection omits a JSONL value"
    );
    Ok(())
}

fn optional_id(name: &str, objective: &str) -> bool {
    name == "group_id" || (objective == "dpo" && name == "sft_scenario_id")
}

fn field_matches(field: Field, reference: Option<Value>, optional: bool) -> bool {
    match (field, reference) {
        (Field::Str(actual), Some(Value::String(expected))) => actual == expected,
        (Field::Null, None | Some(Value::Null)) => optional,
        _ => false,
    }
}
