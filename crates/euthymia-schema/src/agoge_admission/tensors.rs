//! Header-only structural checks on the same byte stream as the artifact digest.

use std::{
    collections::HashMap,
    fmt,
    io::{BufRead, BufReader, Read},
};

use anyhow::{Context, Result, anyhow, ensure};
use safetensors::tensor::{Dtype, Metadata, TensorInfo};
use serde::{
    Deserializer,
    de::{self, MapAccess, Visitor},
};
use sha2::{Digest, Sha256};

use crate::benchmark::{PinnedFile, check_digest, open_regular};

pub(super) fn verify_weights(pin: PinnedFile<'_>, size: u64, rank: usize) -> Result<()> {
    let file = open_regular(pin.path).context("open adapter weights")?;
    ensure!(
        file.metadata()?.len() == size,
        "adapter weights size does not match its index"
    );
    ensure!(size >= 8, "truncated safetensors header prefix");
    let mut reader = BufReader::new(file);
    let mut digest = Sha256::new();
    let header = read_header(&mut reader, size, &mut digest)?;
    let payload_len = size - 8 - header.len() as u64;
    validate_header(&header, payload_len, rank)?;
    hash_payload(&mut reader, payload_len, &mut digest)?;
    check_digest("adapter weights", pin.sha256, &digest.finalize())
}

fn read_header(reader: &mut impl Read, size: u64, digest: &mut Sha256) -> Result<Vec<u8>> {
    let mut prefix = [0; 8];
    reader
        .read_exact(&mut prefix)
        .context("truncated safetensors header prefix")?;
    let header_len = u64::from_le_bytes(prefix);
    // The safetensors format caps JSON headers at 100 MB.
    ensure!(
        (1..=100_000_000).contains(&header_len) && header_len <= size - 8,
        "invalid safetensors header length"
    );
    let mut header = vec![0; header_len as usize];
    reader
        .read_exact(&mut header)
        .context("truncated safetensors header")?;
    digest.update(prefix);
    digest.update(&header);
    Ok(header)
}

fn validate_header(header: &[u8], payload_len: u64, rank: usize) -> Result<()> {
    ensure!(header.first() == Some(&b'{'), "invalid safetensors header");
    let mut json = serde_json::Deserializer::from_slice(header);
    let metadata = json
        .deserialize_map(Header)
        .and_then(|metadata| {
            json.end()?;
            Ok(metadata)
        })
        .map_err(|_| anyhow!("invalid safetensors metadata or offsets"))?;
    ensure!(
        metadata.data_len() as u64 == payload_len,
        "safetensors payload length differs from its header"
    );
    check_pairs(&metadata, rank)
}

fn hash_payload(reader: &mut impl BufRead, mut remaining: u64, digest: &mut Sha256) -> Result<()> {
    loop {
        let bytes = reader.fill_buf().context("read adapter weights")?;
        if bytes.is_empty() {
            break;
        }
        let count = bytes.len();
        remaining = remaining
            .checked_sub(count as u64)
            .context("adapter weights grew during verification")?;
        digest.update(bytes);
        reader.consume(count);
    }
    ensure!(remaining == 0, "truncated adapter weights");
    Ok(())
}

// Reject duplicated tensor keys before a JSON map can discard one definition.
// Metadata::new checks contiguous offsets and the byte length implied by each dtype and shape.
struct Header;

impl<'de> Visitor<'de> for Header {
    type Value = Metadata;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a safetensors header")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Metadata, A::Error> {
        let mut tensors = HashMap::<String, TensorInfo>::new();
        let mut metadata = None;
        while let Some(name) = map.next_key::<String>()? {
            if name == "__metadata__" {
                if metadata.replace(map.next_value()?).is_some() {
                    return Err(de::Error::custom("duplicate metadata"));
                }
            } else if tensors.insert(name, map.next_value()?).is_some() {
                return Err(de::Error::custom("duplicate tensor"));
            }
        }
        let mut tensors: Vec<_> = tensors.into_iter().collect();
        tensors.sort_unstable_by_key(|(_, tensor)| tensor.data_offsets);
        Metadata::new(metadata, tensors).map_err(de::Error::custom)
    }
}

fn check_pairs(metadata: &Metadata, rank: usize) -> Result<()> {
    let tensors = metadata.tensors();
    ensure!(!tensors.is_empty(), "adapter contains no LoRA tensors");
    for (name, tensor) in tensors {
        let (mate, rank_axis) = matrix_partner(&name)?;
        ensure!(
            tensor.shape.len() == 2
                && !tensor.shape.contains(&0)
                && tensor.shape[rank_axis] == rank,
            "invalid LoRA matrix shape or rank"
        );
        let other = metadata.info(&mate).context("unpaired LoRA matrix")?;
        ensure!(
            matches!(tensor.dtype, Dtype::F16 | Dtype::BF16 | Dtype::F32)
                && tensor.dtype == other.dtype,
            "unsupported or mismatched LoRA matrix dtype"
        );
    }
    Ok(())
}

fn matrix_partner(name: &str) -> Result<(String, usize)> {
    let (module, mate, axis) = if let Some(module) = name.strip_suffix(".lora_A.weight") {
        (module, "lora_B", 0)
    } else if let Some(module) = name.strip_suffix(".lora_B.weight") {
        (module, "lora_A", 1)
    } else {
        anyhow::bail!("unsupported tensor in linear LoRA adapter");
    };
    ensure!(!module.is_empty(), "invalid LoRA matrix shape or rank");
    Ok((format!("{module}.{mate}.weight"), axis))
}
