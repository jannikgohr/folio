//! Markdown files on disk.

use std::fmt;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;

use folio_model::Block;

use crate::block::export::ExportError;
use crate::inline::syntax::Syntax;

#[derive(Debug)]
pub enum SaveError {
    /// The blocks hold something Markdown cannot. Nothing was written.
    Export(ExportError),
    Io(io::Error),
}

impl fmt::Display for SaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SaveError::Export(error) => write!(f, "not saved: {error}"),
            SaveError::Io(error) => write!(f, "not saved: {error}"),
        }
    }
}

impl std::error::Error for SaveError {}

/// Read a Markdown file.
pub fn load(path: &Path) -> io::Result<Vec<Block>> {
    Syntax::standard_ref().load(path)
}

/// Write blocks to a Markdown file.
///
/// The file is only replaced once its new content has been read back and
/// found to hold the same blocks. On any error the file on disk is the one
/// from before.
pub fn save(path: &Path, blocks: &[Block]) -> Result<(), SaveError> {
    Syntax::standard_ref().save(path, blocks)
}

impl Syntax {
    /// Read a Markdown file with this inline syntax.
    pub fn load(&self, path: &Path) -> io::Result<Vec<Block>> {
        Ok(self.import(&fs::read_to_string(path)?))
    }

    /// Write blocks to a Markdown file with this inline syntax, see
    /// [`save`].
    pub fn save(&self, path: &Path, blocks: &[Block]) -> Result<(), SaveError> {
        write(path, &self.export_checked(blocks).map_err(SaveError::Export)?)
    }
}

fn write(path: &Path, markdown: &str) -> Result<(), SaveError> {
    // Write next to the target and rename, so a crash leaves either the old
    // file or the new one.
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(".folio-tmp");
    let temp = path.with_file_name(name);
    let written = File::create(&temp)
        .and_then(|mut file| {
            file.write_all(markdown.as_bytes())?;
            file.sync_all()
        })
        .and_then(|()| fs::rename(&temp, path));
    written.map_err(|error| {
        let _ = fs::remove_file(&temp);
        SaveError::Io(error)
    })
}
