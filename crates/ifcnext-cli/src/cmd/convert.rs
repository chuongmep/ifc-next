//! `ifcnext convert`: a model to tables, a schedule or 3D (the
//! `ifcnext-convert` crate does the work).

use super::{found, Ctx};
use crate::cli::{ConvertArgs, Format};
use crate::error::{op_fail, CommandResult, Fail, FailCode};
use crate::output::Out;
use ifcnext_convert::{Activities, ErrorKind, Format as To, Kind, Options, Report, Table, FORMATS};
use serde_json::json;
use std::io::{self, Write};
use std::path::Path;
use std::process::ExitCode;

/// Bytes in a megabyte (`--glb-split-mb`).
const MB_SHIFT: u32 = 20;

/// A conversion error as a CLI failure.
fn fail(e: ifcnext_convert::Error) -> Fail {
    // the hints name the library's options: say the flags instead
    let message = e.message.replace("(set overwrite to replace it)", "(drop -n / --no-clobber to replace it)").replace("Set activities to \"elements\"", "Pass --activities elements");
    let e = ifcnext_convert::Error { message, ..e };
    match e.kind {
        ErrorKind::Io | ErrorKind::Exists => Fail::new(FailCode::Io, 2, e.message),
        ErrorKind::Tool => Fail::new(FailCode::Internal, 3, e.message),
        ErrorKind::Option | ErrorKind::Model | ErrorKind::Limit => Fail::input(e.message),
    }
}

/// The flag that sets the option `key`.
fn flag(key: &str, a: &ConvertArgs) -> String {
    match key {
        "types" => "--type".into(),
        "wide" if a.narrow => "--narrow".into(),
        "properties" => "--no-properties".into(),
        "openings" => "--no-openings".into(),
        "y_up" if a.z_up => "--z-up".into(),
        "split_mb" => "--glb-split-mb".into(),
        _ => format!("--{}", key.replace('_', "-")),
    }
}

/// The options of the flags.
fn options(a: &ConvertArgs, input: &Path) -> Result<Options, Fail> {
    // the same ranges as the JSON options of the `convert` operation
    if !(3..=1024).contains(&a.segments) {
        return Err(Fail::input("--segments must be from 3 to 1024"));
    }
    if a.glb_split_mb > 4095 {
        return Err(Fail::input("--glb-split-mb must be at most 4095 (a GLB part is under 4 GiB)"));
    }
    let tables = match &a.tables {
        None => None,
        Some(t) => Some(t.iter().map(|s| Table::parse(s)).collect::<Result<Vec<_>, _>>().map_err(fail)?),
    };
    Ok(Options {
        format: a.to.as_deref().map(To::parse).transpose().map_err(fail)?,
        // `convert` has always replaced its output
        overwrite: !a.no_clobber,
        types: a.types.clone(),
        filters: a.filters.clone(),
        tables,
        wide: if a.wide { Some(true) } else if a.narrow { Some(false) } else { None },
        select: a.select.clone(),
        properties: !a.no_properties,
        source: input.file_name().map(|n| n.to_string_lossy().to_string()),
        // `--exclude ""`: leave nothing out
        exclude: a.exclude.as_ref().map(|types| types.iter().filter(|t| !t.trim().is_empty()).cloned().collect()),
        openings: !a.no_openings,
        segments: a.segments,
        y_up: if a.y_up { Some(true) } else if a.z_up { Some(false) } else { None },
        center: a.center,
        // 0 splits after every product (a test of the splitting)
        split_bytes: Some((a.glb_split_mb << MB_SHIFT).max(1)),
        embed: a.embed,
        instances: a.instances,
        // beside the model, `a.ifc` being in the folder `` of the path
        pictures: input.parent().map(|p| if p.as_os_str().is_empty() { ".".into() } else { p.to_path_buf() }),
        for_excel: a.for_excel,
        activities: if a.activities.as_deref() == Some("elements") { Activities::Elements } else { Activities::Tasks },
        duckdb: a.duckdb.clone(),
    })
}

pub fn run(cx: &Ctx, a: ConvertArgs) -> CommandResult {
    if a.formats {
        return formats(cx.fmt);
    }
    let (Some(input), Some(output)) = (a.input.as_deref(), a.output.as_deref()) else {
        return Err(Fail::input("convert needs INPUT and OUTPUT"));
    };
    // option errors (an unknown format, a bad filter) before a large model is read
    let o = options(&a, input)?;
    let to_stdout = output.as_os_str() == "-";
    if to_stdout && o.format.is_none() {
        return Err(Fail::input("the output - is standard output: say the format with --to, e.g. --to csv (a file of that name is ./-)"));
    }
    if to_stdout && cx.fmt != Format::Text {
        return Err(Fail::input("the output - is standard output, where -f prints the report: write the output to a file, or drop -f"));
    }
    if o.format.is_none() {
        To::from_path(output).map_err(fail)?;
    }
    super::not_the_input(input, output)?;
    let (m, parse) = cx.load(input)?;
    let mut r = if to_stdout {
        let (bytes, mut r) = ifcnext_convert::convert_bytes(&m, &o).map_err(fail)?;
        let mut out = io::stdout().lock();
        out.write_all(&bytes).and_then(|()| out.flush())?;
        r.files = vec!["standard output".into()];
        r
    } else {
        ifcnext_convert::convert_file(&m, output, &o).map_err(fail)?
    };
    r.warnings.extend(o.without_effect(r.format).into_iter().map(|(key, used_by)| format!("{} has no effect on {}: it is for {used_by}", flag(key, &a), r.format.name())));
    let asked = json!({"types": a.types, "where": a.filters, "select": a.select, "exclude": o.exclude});
    r.warnings.extend(ifcnext_ops::ops::convert::model_warnings(&m, &asked, &r).map_err(op_fail)?);
    summary(cx.fmt, &r, parse)?;
    // a file without anything in it, since every element failed, is no success
    let nothing = r.geometry.as_ref().is_some_and(|g| g.products == 0 && !g.failed.is_empty());
    Ok(found(usize::from(!nothing)))
}

/// The formats, as a table or (machine formats) JSON.
fn formats(fmt: Format) -> CommandResult {
    let mut out = Out::new(fmt);
    if fmt == Format::Text {
        for f in FORMATS {
            let kind = match f.kind {
                Kind::Data => "data",
                Kind::Schedule => "schedule",
                Kind::Geometry => "geometry",
            };
            writeln!(out.w, "{:<8} {:<9} {:<20} {}", f.name, kind, f.extensions.iter().map(|e| format!(".{e}")).collect::<Vec<_>>().join(" "), f.description)?;
        }
    } else {
        out.doc(&ifcnext_convert::json::formats_json())?;
    }
    out.w.flush()?;
    Ok(ExitCode::SUCCESS)
}

/// Product errors, warnings and a summary on stderr; in machine formats also
/// the report as JSON on stdout.
fn summary(fmt: Format, r: &Report, parse: f64) -> io::Result<()> {
    if let Some(g) = &r.geometry {
        for (id, e) in &g.failed {
            eprintln!("error #{id}: {e}");
        }
    }
    for w in &r.warnings {
        eprintln!("warning: {w}");
    }
    for t in &r.tables {
        eprintln!("{}: {} rows, {} columns", t.name, t.rows, t.columns);
    }
    if let Some(g) = &r.geometry {
        eprintln!("{} products, {} triangles, {} failed, {} warnings", g.products, g.triangles, g.failed.len(), g.warnings);
    }
    let files: Vec<String> = r.files.iter().map(|p| p.display().to_string()).collect();
    eprintln!("{} bytes in {} | parse {parse:.3}s, convert {:.3}s", r.bytes, files.join(", "), r.seconds);
    if fmt != Format::Text {
        let mut doc = r.to_json();
        doc["parse_seconds"] = json!(parse);
        let mut out = Out::new(fmt);
        out.doc(&doc)?;
        out.w.flush()?;
    }
    Ok(())
}
