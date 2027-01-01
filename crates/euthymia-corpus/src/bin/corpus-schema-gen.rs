use anyhow::Result;
use euthymia_corpus::schema::{schemas_dir, write_schemas};

fn main() -> Result<()> {
    let dir = schemas_dir();
    write_schemas(&dir)?;
    println!("wrote corpus schemas to {}", dir.display());
    Ok(())
}
