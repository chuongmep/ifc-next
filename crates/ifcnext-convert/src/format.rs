//! The output formats and what each one is.

use crate::{Error, Result};
use std::path::Path;

/// An output format.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Format {
    /// Comma-separated values (RFC 4180), UTF-8, one table.
    Csv,
    /// Tab-separated values, UTF-8, one table.
    Tsv,
    /// One JSON array, one table.
    Json,
    /// One JSON object per line, one table.
    Ndjson,
    /// Excel workbook (Office Open XML), one sheet per table.
    Xlsx,
    /// SQLite 3 database, one table per table.
    Sqlite,
    /// Apache Parquet, one table.
    Parquet,
    /// DuckDB database, one table per table. Made by the `duckdb` program
    /// from Parquet files (its file format is not documented).
    Duckdb,
    /// Primavera P6 XER: the work schedule (projects, WBS, activities, relationships).
    Xer,
    /// Wavefront OBJ with an MTL material library next to it.
    Obj,
    /// Binary STL.
    Stl,
    /// glTF 2.0 binary.
    Glb,
    /// glTF 2.0 JSON, with its buffer in a `.bin` next to it or embedded.
    Gltf,
    /// Universal Scene Description, text (`.usda`; `.usd` holding text).
    Usda,
}

/// What a format holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Tables of objects, properties, the spatial tree and the model.
    Data,
    /// A work schedule.
    Schedule,
    /// Triangle meshes.
    Geometry,
}

/// A format's name, file extensions and abilities.
#[derive(Clone, Copy, Debug)]
pub struct FormatInfo {
    /// The format.
    pub format: Format,
    /// Its name (`csv`, `sqlite`, ...), as [`Format::parse`] takes it.
    pub name: &'static str,
    /// File extensions, the usual one first.
    pub extensions: &'static [&'static str],
    /// What it holds.
    pub kind: Kind,
    /// Several tables in one file (Excel, SQLite, DuckDB).
    pub multi_table: bool,
    /// Can be produced in memory ([`crate::convert_bytes`]).
    pub bytes: bool,
    /// One line for people.
    pub description: &'static str,
}

/// Every format, in the order the docs list them.
pub const FORMATS: &[FormatInfo] = &[
    FormatInfo { format: Format::Csv, name: "csv", extensions: &["csv"], kind: Kind::Data, multi_table: false, bytes: true, description: "Comma-separated values, one table" },
    FormatInfo { format: Format::Tsv, name: "tsv", extensions: &["tsv", "tab"], kind: Kind::Data, multi_table: false, bytes: true, description: "Tab-separated values, one table" },
    FormatInfo { format: Format::Json, name: "json", extensions: &["json"], kind: Kind::Data, multi_table: false, bytes: true, description: "A JSON array of records, one table" },
    FormatInfo { format: Format::Ndjson, name: "ndjson", extensions: &["ndjson", "jsonl"], kind: Kind::Data, multi_table: false, bytes: true, description: "One JSON record per line, one table" },
    FormatInfo { format: Format::Xlsx, name: "xlsx", extensions: &["xlsx"], kind: Kind::Data, multi_table: true, bytes: true, description: "Excel workbook, one sheet per table" },
    FormatInfo { format: Format::Sqlite, name: "sqlite", extensions: &["sqlite", "sqlite3", "db"], kind: Kind::Data, multi_table: true, bytes: true, description: "SQLite 3 database" },
    FormatInfo { format: Format::Parquet, name: "parquet", extensions: &["parquet"], kind: Kind::Data, multi_table: false, bytes: true, description: "Apache Parquet, one table" },
    FormatInfo { format: Format::Duckdb, name: "duckdb", extensions: &["duckdb", "ddb"], kind: Kind::Data, multi_table: true, bytes: false, description: "DuckDB database (needs the duckdb program)" },
    FormatInfo { format: Format::Xer, name: "xer", extensions: &["xer"], kind: Kind::Schedule, multi_table: false, bytes: true, description: "Primavera P6 schedule" },
    FormatInfo { format: Format::Obj, name: "obj", extensions: &["obj"], kind: Kind::Geometry, multi_table: false, bytes: false, description: "Wavefront OBJ + MTL" },
    FormatInfo { format: Format::Stl, name: "stl", extensions: &["stl"], kind: Kind::Geometry, multi_table: false, bytes: true, description: "Binary STL" },
    FormatInfo { format: Format::Glb, name: "glb", extensions: &["glb"], kind: Kind::Geometry, multi_table: false, bytes: true, description: "glTF 2.0 binary" },
    FormatInfo { format: Format::Gltf, name: "gltf", extensions: &["gltf"], kind: Kind::Geometry, multi_table: false, bytes: true, description: "glTF 2.0 JSON + .bin" },
    FormatInfo { format: Format::Usda, name: "usd", extensions: &["usda", "usd"], kind: Kind::Geometry, multi_table: false, bytes: true, description: "Universal Scene Description (text)" },
];

impl Format {
    /// What this format is.
    pub fn info(self) -> &'static FormatInfo {
        FORMATS.iter().find(|i| i.format == self).expect("every format is listed")
    }

    /// The format's name (`csv`, `sqlite`, ...).
    pub fn name(self) -> &'static str {
        self.info().name
    }

    /// What it holds.
    pub fn kind(self) -> Kind {
        self.info().kind
    }

    /// The format named `s`: a name or an extension, case-insensitive, with
    /// or without a dot (`sqlite`, `.db`, `USDA`, `excel`).
    pub fn parse(s: &str) -> Result<Format> {
        let k = s.trim().trim_start_matches('.').to_ascii_lowercase();
        let alias = match k.as_str() {
            "excel" => Some(Format::Xlsx),
            "sqlite3" => Some(Format::Sqlite),
            "gltf2" => Some(Format::Gltf),
            "jsonl" => Some(Format::Ndjson),
            _ => None,
        };
        alias
            .or_else(|| FORMATS.iter().find(|i| i.name == k || i.extensions.contains(&k.as_str())).map(|i| i.format))
            .ok_or_else(|| Error::option(format!("unknown format {s:?} ({})", names())))
    }

    /// The format of a file, from its extension.
    pub fn from_path(p: &Path) -> Result<Format> {
        let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
        if ext.is_empty() {
            return Err(Error::option(format!("{}: no file extension to tell the format from; name one ({})", p.display(), names())));
        }
        Format::parse(ext).map_err(|_| Error::option(format!("unsupported output format '.{ext}' ({})", names())))
    }
}

fn names() -> String {
    FORMATS.iter().map(|i| i.name).collect::<Vec<_>>().join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_parse_by_name_and_extension() {
        assert_eq!(Format::parse("SQLite").unwrap(), Format::Sqlite);
        assert_eq!(Format::parse(".db").unwrap(), Format::Sqlite);
        assert_eq!(Format::parse("excel").unwrap(), Format::Xlsx);
        assert_eq!(Format::parse("usd").unwrap(), Format::Usda);
        assert_eq!(Format::parse("usda").unwrap(), Format::Usda);
        assert_eq!(Format::from_path(Path::new("a/b.JSONL")).unwrap(), Format::Ndjson);
        assert!(Format::parse("dwg").unwrap_err().message.contains("sqlite"));
        assert!(Format::from_path(Path::new("noext")).is_err());
        for i in FORMATS {
            assert_eq!(Format::parse(i.name).unwrap(), i.format);
            for e in i.extensions {
                assert_eq!(Format::parse(e).unwrap(), i.format, "{e}");
            }
        }
    }
}
