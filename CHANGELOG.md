# Changelog

All notable changes to ifcnext are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/spec/v2.0.0.html) with the 0.x rules in
[docs/ABI.md](docs/ABI.md#compatibility): while the version is 0.x, breaking changes happen only
when the minor version goes up, and each one is listed here.

## [Unreleased]

## [0.10.1] - 2027-01-02

### Changed

- Material takeoff: the volume of round shapes is measured with circles of 96 sides, no longer with the 24 they are
  drawn with. Columns and pipes were up to 1.1 % too small, now 0.07 %. What is drawn and exported stays as it is.

### Fixed

- Closed solids written as `IfcFaceBasedSurfaceModel` or `IfcShellBasedSurfaceModel` with some faces the wrong way
  round, such as ceilings and walls of older Revit versions, have a volume in the takeoff. It was `unknown`.
- A wall is cut by a half space whose boundary the file has in pieces far apart (Revit 2017): with the whole plane, and
  with a warning. It was not cut, and nothing was said.
- Solids with details finer than 0.01 mm, such as long handrails, stay closed and keep all their triangles.
- `elements` on files above 2 GB takes 0.18 s again on 11 GB, not 3 s as since 0.9.0. Each call read the line of every
  object to warn of those that cannot be read; now the first one does and keeps the answer in the cache until the file
  changes.

## [0.10.0] - 2026-12-31

### Added

- Added Japanese and Simplified Chinese to the 3D viewer, revised Vietnamese controls and messages, and made embedded viewers follow the documentation language.
- `elements` takes `offset` next to `limit`, over HTTP and in every binding that streams. HTTP ignored it and gave the
  first page forever.
- `ifcnext convert model.ifc - --to csv` writes to standard output.
- `ifcnext tree -f csv` gives one row per object and `ifcnext info -f csv` rows of key and value. Both printed JSON.
- `ifcnext elements --sum FIELD` without `-g` gives the sum of all matches. `--sum` was ignored there.
- Python: numbers and arrays of numpy, and paths, may be used anywhere in a request.
- Warnings for what was silent before: the other models of an `.ifczip` that are not read, options of `convert` and
  `validate` that have no effect or are not known, a filter of `validate --eval` that matches nothing, an id in `query`
  that does not exist, keys and rules of `write --meta` that match nothing, an OBJ material file that is missing, line
  breaks in a text that `create` and `edit` write as spaces, `StandardCase` classes that need a material usage, holes
  outside their slab, and a property whose type `edit` changes.

### Changed

- Revised English, Japanese and Simplified Chinese walkthroughs and SDK reference tables. Added Japanese and Chinese authoring guides and localized the 3D viewer controls.

- Revised Vietnamese guides, reference tables and SDK walkthroughs. Added the Vietnamese documentation authoring guide, localized the footer and 3D controls, and improved table and code readability.

- Rewrote the documentation introductions and SDK example descriptions in all four languages. The quickstart now includes PowerShell and shell commands to download both sample files and explains the expected validation errors.


- HTTP: a parameter in the query string that the operation or list does not take is refused with 400 and the name that was
  meant. Before, `type=IfcWall` in place of `types` counted every element. Names that start with `_` are let through.
- `validate` with `only`: when no rule has any of the ids, the check is refused instead of passed.
- `ifcnext write` refuses an output that is one of the files it reads (model, buffer, materials, `--meta`).
- `create` refuses outlines that cross themselves or have no area, holes that leave nothing of a slab, and openings where
  a negative `extend_start` or `extend_end` cuts the wall off.
- `edit` refuses empty names, names and labels of more than 255 characters, quantities below 0, and deleting a grid on
  whose axes an element is placed.
- Opening a file that is not there or may not be read has the error code `io` in every binding, not `ifc`. A folder says
  that it is one.
- The output `-` of `ifcnext convert` is standard output, not a file of that name. `ifcnext elements --count` is refused
  next to `-g` or `--sum`.

### Fixed

- `write`: faces of an OBJ file with corners that go in were built too large (14 instead of 10 m2 for an arrow head).
  Names that are not UTF-8 and faces that go on in the next line are read.
- `create`: areas and volumes of small parts keep six digits. They were rounded to 1 cm3, 11 % off for a bar of 3 x 3 x
  100 mm and 0 for a thin wire.
- `create`: an element with `extrusions` and `meshes` has the representation type `SurfaceOrSolidModel`; `Tessellation`
  broke a rule of the schema.
- `clash`: elements that fit exactly into a notch or hole of another are no hard clash.
- `merge`: a list of allowed values that both files have is there once, and a duplicate GlobalId that is not 22 characters
  long gets a new one.
- `edit`: deleting a grid takes its axes with it, and deleting a door or window type its lining and panel sets. What was
  left broke the schema.
- `ifcnext elements --count -l N` counts all matches. A field asked for twice in `select` is one column; the JSON had the
  same key twice.
- Excel files keep numbers as numbers in a column that has text too.
- `ifcnext validate --eval`, `--check` and `--rule` take a formula that starts with a minus.
- Python: a NaN in a request says where it is.
- Web viewer: the model is framed in the part of the view that the toolbar leaves free, and a clash under 1 mm is not
  shown as 0.
- The page on exporting to IFC had a wrong `ifcnext write` command, in every language.

## [0.9.0] - 2026-12-27

### Added

- Mistakes in an IDS file that do not stop the check are told as notes (`note:` in the text, `hints` in JSON), in
  the report and by `ifcnext validate --rules file.ids` alone: an unknown or missing `ifcVersion`, a class,
  predefined type or standard property that none of its versions has, a wrong `dataType` for a standard
  property, a `partOf` no element can meet, an optional facet with nothing to check, XML that is not read
  (`minOccurs` on a facet, from before IDS 1.0), a `dataType` that is a choice of types (`IFCVALUE`). They change
  no result.
- `info` and the conversion to 3D formats warn when a unit has a prefix that no version of IFC has (`.MILI.`), and when a
  file has a second `IfcProject` with other units than the first. The JSON of `info` has the text in `warnings`.
- The docs show how to connect ChatGPT and VS Code to the MCP server, next to Claude.
- `ifcnext props` and the operation `props` name the unit of a value that has one of its own (`own_units`), when it is not the
  one of the project: they give values as the file has them, while `units` names the unit that `elements` uses. The docs
  of all languages say which of the two a value is in.
- The 426 public IDS files of buildingSMART are in `testdata/buildingsmart` and run as tests: the conformance suite
  (334 pairs of an IDS and a model), the examples and the files of the audit tool.
- `sample/use-cases`: 122 questions that people asked in forums and GitHub issues, each answered with a short Python script that
  checks its own answer. CI runs them. The README lists what ifcnext cannot do yet.
- `ifcnext validate --quality` (`"rules": "quality"` in the SDKs, over HTTP and for MCP) finds what is valid IFC and may be wrong all
  the same: stated volumes that are not those of the shapes, shapes that cannot be built, elements far away from all
  others, units that the project does not declare, types of another class, geometry that nothing uses, and the
  elements that make the model heavy.
- Material takeoff: the operation `materials` (`Model.materials()` in Python) gives the volume and weight of each material, and the
  layers, profiles and constituents of each element with their thickness, share and volume. Volumes come from the
  quantities, or from the shape of elements that state none.
- Editing: `set_material` gives elements or types a material by name, or a layer set by id, in place of the one they had
  (`Editor.set_material()` in Python, `setMaterial()` in Node, `ifcnext edit` and MCP).
- Editing: `set_map_position` says where the model is on the map (`IfcMapConversion`, in IFC2X3 the property sets of the
  site), and `remove_unused` takes out shapes, profiles, placements and styles that nothing uses, such as those of
  deleted elements.
- `info` puts points of the model on the map: `points` (`--point X,Y,Z`, `Model.to_map()` in Python, `toMap()` in Node).
- `merge` puts several files into one (`ifcnext merge a.ifc b.ifc -o all.ifc`, `ifcnext.merge()` in Python, `merge()` in Node,
  the operation `merge` elsewhere): one project, one of each site, building and storey of the same name, numbers in the units
  of the first file, and models at their places on the map.
- `info` tells where the model is on the map (`map_position`): the coordinate reference system, east, north and height of its
  origin in metres, and the angle from east to its x axis.
- `convert`, `tree`, `validate` and `clash` say in `warnings` (standard error in the CLI) what was silent before: an empty 3D
  file and why it is empty, elements that have only lines, elements in no storey or other place (`unplaced` in the JSON of
  `tree`), a side of a clash test that selects nothing, and a class, field or model that no file has.
- `convert` to GLB and glTF writes the textures of face sets (`IfcIndexedTriangleTextureMap`, `IfcIndexedPolygonalTextureMap`), also where
  openings cut them. Pictures come from the model, or from PNG and JPEG files in its folder. In Rust: `Kernel::read_textures`,
  `Shape::by_look`, `Options::pictures`.
- Keys that nothing reads are named, with the likely one, in clash tests and in the requests of `convert`, `create` and
  `edit`: `tolrance`, did you mean `tolerance`? A key that starts with `_` is a note.

### Changed

- Values with a unit of their own are given in the unit of the project in filters, groups, sums and exported tables, so
  the values of one field can be compared and added up: 5000000 mm² count as 5 m². A length of 3 ft in a metre
  project is exported as 0.9144 m. `ifcnext props` still shows the value as the file has it.
- `edit` takes the new value of a property or quantity in the unit of the project, the one queries give it in, also when it
  has a unit of its own: the number is converted to that unit, and a warning says what was written. What was read can be
  written back: 3000 in a millimetre project is written as 3 where the unit is the metre. Before, it was written as 3000 m.
- Faster `convert`, on public models with 4 threads: walls with many round or slanted openings are cut in one go (an
  institute building in 33 instead of 74 ms, a university building in 0.46 instead of 0.85 s), a small file with very
  large ids takes 7 instead of 65 ms and 13 instead of 133 MB, and files with many flat faces 6 to 11 % less time.
- Python: `elements()` and `entities()` are about 15 times faster on many elements (120,000 in 0.14 instead of 2.2 s). They ask
  for records in batches: the new field `batch` of the streams of the C ABI, which other bindings can use as well.
- Browser: `meshes()` uses all threads of the threaded module, as `streamNext()` does.
- `validate` counts a file without its last line (`END-ISO-10303-21;`) as a problem and ends with exit code 1, and
  `convert`, `validate --rules` and `validate --schema` warn about it: it may be cut off.
- In an IDS pattern `^` and `$` are ordinary characters, as XML Schema defines them. A note tells to leave them out.
- 3D views in the docs no longer catch the mouse wheel: it scrolls the page, and zooms with Ctrl (⌘ on a Mac) held.
- The home page of the docs has no 3D view any more; it stays in "Open a model in your browser".
- Rust, breaking: `RuleSet` of `ifcnext-validate` has the field `hints`; `name_warnings` of `ifcnext-ops` is now
  `model_warnings`, and `ObjectProps::new` takes the units of the model and has the field `own_units`. `ifcnext_ops::info`
  returns a `Result`, and some option and report types have new public fields.
- `clash` finds the elements near each other with a tree of their boxes instead of a sweep along x: 60,000 elements in a tower take
  0.15 s instead of 4.9 s, 20,000 along a street 0.01 s instead of 5.9 s. The clashes are the same.
- `clash` between files compares them by their place on the map when all of them have one in the same coordinate reference
  system, and warns when that moves them. `coordinates: "model"` (`--coordinates model`) compares the coordinates in the
  files, as before. The clash tool of the browser viewer still does that.
- `convert` ends with exit code 1 when every element failed and the 3D file is empty.
- `create`: the `Qto_` set of a roof, covering, footing, member or pile has the quantities the standard gives that class. The others
  are in `BaseQuantities`: the volume of a slab written as `IfcRoof` moves there from `Qto_RoofBaseQuantities`.
- `IfcSpatialZone` (fire compartments and the like) is left out of 3D formats and of the browser viewer by default, as `IfcSpace` is.
  `--include IfcSpatialZone` or `--exclude ""` shows them, see-through.

### Fixed

- `ifcnext props` and `ifcnext index` refuse to write their output over the model they read, also through a link. Before,
  the model was lost. A `--log-file` that is a model is refused too.
- `edit` changes the property that queries show. A value that takes the place of one of the element's type keeps its measure
  and unit (`IfcLengthMeasure`; before, it became a plain integer), `Mix: Depth` changes `Depth` in the complex property
  `Mix`, names are found in any case, and of two properties of one name the one that is read is changed. Before, a second
  property was added, or the change had no effect. A name that is read from a quantity, a property or an attribute is
  refused by the operation for another of them, with the one to use.
- `edit` warns when a removed property is still there because it comes from the element's type, and a value of another kind
  (an area in place of a length) no longer keeps the unit of the old one.
- The profile of an `IfcSurfaceCurveSweptAreaSolid` is turned with the normal of its reference surface when that is
  curved. Before, it came out on the wrong side of the curve.
- Sections along a curve and tapered extrusions keep a corner that lies on a straight line in the next section. Before,
  `IfcSectionedSolidHorizontal` failed there ("do not have the same points"), and the taper was left out.
- Openings that meet or overlap in a wall cut out exactly their volume. Before, a cut that ended in the plane where two
  others met could take too much or leave a part of the wall behind.
- A file with keywords in lower case (`endsec;`) can be edited, uploaded to the server and is refused as a `--log-file`, as
  others are. When only the header was in capitals, `edit` wrote the new entities into the header and the file could not
  be opened again. White space or a comment before the last `;` no longer makes `validate` call a file cut off, and
  `--log-file` with a named pipe does not wait for ever.
- `convert(x, 'kg')` in a rule goes by the definition of the project's unit in the file, not by its name: a `TON` of 907 kg was
  taken for 1000 kg, and a unit with a name of its own (`US_FT`, or `Mg` for the megagram) was an error.
- A face with several outer bounds is drawn as separate pieces. Before, it got a wrong shape and pieces were missing.
- The faces of an analysis model (`IfcStructuralSurfaceMember`, a face without a body) are drawn. Before, they were left out
  without a message.
- A cut whose cutter has a face narrower than 0.05 mm beside an edge of the element no longer tears the element. Since
  0.8.0, such elements came out with most of their volume missing (two steel beams of a public office model).
- A sweep along an `IfcCompositeCurve` follows `StartParam` and `EndParam`. Before, the whole curve was swept.
- Cuts near the end of long sections with round corners leave no spikes and no open edges behind.
- An `IfcEarthworksCut` that is taken out of an element is a hole like an opening: it is not drawn, and never a clash.
- `edit` and `create` refuse a value given as an object without `value`, or with something they do not know. Before,
  `{"valeu": 3}` removed the property, as did a table value written back as it was read, and `{"value": 3, "unit": "m"}` was
  written as 3 in the project's unit. An integer of more than 64 bits is no longer cut to the largest one.
- A cut with a body whose boundary crosses itself, as some exporters write it, no longer pulls the element out of shape. Since
  0.8.0, a curved wall with such a half space came out twice as long and inside out.
- A text with `\S\'` (the sign §) no longer hides the statements after it.
- A header entry that ends with a path in single backslashes (`'C:\S\');`) no longer makes the file unreadable, and a crafted
  string of many `\S\'` is read in no time (1.5 MB took 8 seconds).
- Values whose unit cannot be converted to the project's keep their own: 5 USD in a project with EUR stood as 5 EUR in the
  `unit` column of exported tables. `props` lists them in `own_units`, and queries, sums and exports warn when the values of
  one property are in several such units. Names of context dependent units (`pieces`) are read.
- The unit of a property is found when its first value in the file is blank. Before, the column had no unit. A text
  among numbers no longer gets their unit.
- Files with a form feed or a vertical tab between statements are read, and header keywords in lower case are understood.
- Openings that take off a strip thinner than 1 % of their own width are cut, and so are openings of an L or another shape
  whose middle lies outside the element. Before, they were taken for openings that are cut already.
- An enumerated value (`IfcPropertyEnumeratedValue`) is read in the unit of its `IfcPropertyEnumeration`, in queries, exports,
  IDS checks and the warning of `edit`. Before, 1 m counted as 1 mm in a millimetre project. A table value, whose two
  columns have a unit each, is no longer given the one of its first column.
- Unit prefixes and unit types in lower case (`.milli.`) are read. Before, such a model was a thousand times too large.
- A value whose own unit is a derived one (m³/h) is converted to the SI unit (m³/s) when the project names no unit of that
  kind, like other units: a flow of 1 m³/s and one of 3600 m³/h add up to 2, not 3601. Two `.USERDEFINED.` units are only
  converted into each other when they are made of the same kinds of units: 500 g/m³ is no longer shown as 0.5 kg/m².
- Conversion units defined through more than four others have the right size.
- A blank value no longer matches `<`, `<=`, `>` or `>=` with a number.
- IDS patterns with a class subtraction (`[a-z-[aeiou]]`) or a Unicode block (`\p{IsBasicLatin}`) work.
- Editing a property or quantity of an element with two sets of the same name changes the value that is read. Removing
  it removes it from both.
- `ifcnext clash` refuses a tolerance of `nan` or `inf`. Before, the default was used in silence.
- IDS files with many attribute facets that name no class are read about 50 times faster (0.02 s for 86 KB).
- An IDS pattern on a boolean (`true|false`) is matched against `true` and `false`. Before, the whole file was
  refused.
- IDS bounds on dates, dates with a time, times and durations (`xs:date`, `xs:dateTime`, `xs:time`,
  `xs:duration`) are checked, in the order XSD defines. Before, the whole file was refused.
  Bounds of another kind than the value (`xs:date` for an `IfcDateTime`) are refused with the kind it needs, as
  every element would fail.
- An IDS `partOf` with the relation `IFCRELCONTAINEDINSPATIALSTRUCTURE` follows containment only, as IDS 1.0
  defines it. Before, it also climbed aggregation, so furniture contained in a space passed as contained in the
  storey, and a curtain wall panel as contained in the storey of its wall. Leave the relation out to accept both.
  The sample rule files `basic.ids` and `handover.ids` leave it out: a door in a frame or a curtain wall is on the
  storey of that whole.
- IDS files with an `xs:annotation` in a restriction are read. Before, the whole file was refused.
- The text of the buttons on the home page of the docs is centred, and the lines and the terminal below them
  no longer touch what is above.
- The top bar of the docs shows the current version; `packaging/version.py` now keeps it up to date.
- Web viewer: a small number is no longer shown as 0 (0.0004 m³/s), and what is copied or exported as CSV is not rounded to
  three decimals. With several models open, each row of the data table shows the unit of its own model, a sum over models in
  millimetres and metres is `null` instead of a wrong number, and a column added while the rows are read is no longer empty.
- Holes in the faces of breps and face sets that overlap each other or cross the outline are left out. Before, they were
  filled or covered twice: a public model had 116 m² of holes filled in one slab.
- Face sets with corners that are not in their list of points, as in files that count the points from 0, have a warning that tells
  how many faces are missing or incomplete. Before, these faces were left out without a word.
- `create`: the quantities of walls and slabs count a part that openings or holes share once, and leave out what
  reaches over the edge. Those of a wall include `extend_start` and `extend_end`.
- `create`: a `seed` or `project_key` given as a number is used. Before, it had no effect and the GlobalIds were new each time.
- An object that is only referred to by a storey (`IfcRelReferencedInSpatialStructure`), as fire zones often are, is in
  `tree` and has a `storey` and `container`.
- OBJ keeps the micrometre far from the origin. Before, its numbers were rounded to 32 bits, half a metre at map coordinates.
- `material` is the material of the element's type when the element has none of its own, in records, filters, groups and
  exported tables. Before, it was empty for these elements, while rules and IDS files did find it. When a file gives an
  element several material associations, all of them now take the first.
- A record of a material shows its name. Before, `name` was the category and `guid` the name of an `IfcMaterial`. The
  properties of materials (density, strength, ...) can be read: by `props` with the id of the material, by
  `elements`, and in rules, as `[Materials].[Pset_MaterialCommon.MassDensity]`. Before, only IDS files found them.
- Pipes and round columns cut at an angle keep their whole shape. Before, a cylindrical face with slanted ends was cut
  straight through, and up to half of the volume was missing, without a warning.
- An element cut or joined by a boolean has the colour of the solid it starts from, when the boolean has none of its own.
- An extrusion along the plane of its own profile, which has no volume, has a warning. Before, it was drawn flat without a word.
- Each shell of a surface model is drawn in its own colour.
- A comment without an end is an error that names its line. Before, all that follows it was missing without a word, and
  `validate` found no problem.
- `convert`, `elements`, `materials` and `validate --rules` warn when the line of an element, relation or property set
  cannot be read, and name it. Before, it was left out without a word, and only `validate` told.
- Emoji and other characters past U+FFFF are written as `\X4\`. Other programs lost them in the form used before.
- Elements of only lines or points no longer count as failed. They are still not drawn, and `convert` still names them.
- 102 tests from the issues of web-ifc.
- 41 tests from the issues of 28 other IFC viewers and libraries, and from forums.

## [0.8.0] - 2026-12-25

### Added

- The docs show the 38 videos of the [YouTube channel](https://www.youtube.com/@ifcnext) next to the guides they explain.
- A research article about the engine in `paper/`, with its experiments, raw measurements and known defects.
- `.ifczip` files are read by every command, the server and the SDKs.
- The web viewer and `bindings/web` open `.ifczip` files, from the disk and from a URL.
- Face sets are drawn in the colours of their faces (`IfcIndexedColourMap`), also where openings cut them.
- Records have the field `classification`: the codes of an element, or those of its type. Tables written by
  `convert` have one more column after `material`.
- Materials in GLB and glTF have the name and the roughness of their `IfcSurfaceStyle`. Two styles of one
  colour are two materials.
- A warning when a 3D file is written so far from the origin (16 km) that its 32-bit numbers distort shapes.

### Changed

- `ifcnext validate FILE` gives exit code 1 for GlobalIds that are missing, not valid or used twice, and
  `validate --rules` exit code 2 for an IDS file that no model could meet: a script that ran without errors
  with 0.7.0 may stop on the same file (see "Fixed").
- Rust, breaking: `geom::Part` has the fields `finish` and `faces`; `query::NeededFields` has `classification`;
  `FieldValue` has the value `Int`; `is_gzip_file` of `ifcnext-ops` is now `is_packed_file`.
- Cutting openings and booleans cleans its result more thoroughly, which costs time: up to 13 % for a
  model of nothing but plain walls with openings, nothing measurable for the real models of the benchmarks.

### Fixed

- Products of IFC2X3 files whose shape is an `IfcProductRepresentation` (AutoCAD Architecture 2010) are drawn,
  and deleting one takes its shape along. They were left out without a warning.
- Products without a valid GlobalId (`$`, or not 22 characters) are listed, queried, validated and drawn
  like the others. When no product of their type had a valid one, they were left out without a warning.
- A cut by a half space whose plane has its origin very far away keeps its precision. It gave bodies of
  absurd size.
- Swept disks (reinforcing bars, pipes) no longer have spikes where their centre line turns back.
- Openings in walls that were cut before (by a roof, another wall) are cut out in full, with their inner
  faces, also where rounding left a crack in the wall. A body with a tiny crack can be subtracted too.
- No more sheets without a thickness where a body is cut a few hundredths of a millimetre beside a face.
- The walls of large cylinders in advanced breps no longer cave in (up to half of the volume was missing).
- `set_property` keeps the kind of a property (enumerated, list, bounded), its unit and its description, and
  takes lists and `{"lower", "upper", "set_point"}`. A value that does not fit the kind is refused.
- Table and reference values, and the attributes of the predefined sets (`IfcDoorLiningProperties`,
  `IfcWindowPanelProperties`, ...), are read as properties. An unknown `IfcLogical` reads as `"UNKNOWN"`, not null.
- An element without a colour and a material takes the colour of the material of its type.
- IDS: a classification reference also stands for the references it is a part of.
- `validate` refuses IDS files that no model could meet (an empty name, an attribute the class does not have, a
  value of the wrong type, ...) with exit code 2. It reported every element as failed.
- Schedules for Primavera P6 (`.xer`) keep the work calendars of the model: working hours, holidays, and dates
  and durations counted on them. Every task was on the standard calendar.
- `ifcnext validate FILE` reports GlobalIds that are missing, not valid or used twice, and gives exit code 1 for
  them. Only `--schema` did.
- An outline that crosses itself (a bow tie) gives a closed body of all its parts. It gave an open one.
- A product whose body is only points and curves is no longer counted as a failure.
- `IfcTrapeziumProfileDef` is centred on its bounding box, not on its bottom line.
- A face on a surface of revolution whose profile is a line that is not closed, as Revit writes it, is curved.
  It was drawn flat.
- An opening of several bodies is cut with those that are closed, and a warning counts the others. One open
  body made all of them be skipped.
- A boolean whose operand is itself a boolean with a crack from rounding is computed. The operand was skipped,
  with a warning. No more flat flaps of two triangles on cut bodies.
- Bodies in a representation context named `Plan` are drawn when the product has no other.
- `IfcOpeningStandardCase` is left out of 3D files like other openings.
- Integers above 2^53 keep all their digits in records and tables (`FieldValue::Int` in Rust).
- Strings with an alphabet of their own (`\PB\` to `\PI\` before `\S\`) give the right letters.
- `install.ps1` leaves variables such as `%USERPROFILE%` in the user PATH as they are.
- A server whose projects are in a bucket reads their records 32 at a time when it starts, not one by one.
- `clash` no longer reports two bodies with the same box and volume as duplicates when their shapes differ,
  such as two halves of a mirrored pair.
- Deleting a spatial element tells which elements are left without a place (`without_place`).
- Rules compare long integers with all their digits.

## [0.7.0] - 2026-12-25

### Added

- `ifcnext fields FILE` lists the properties and quantities the elements have, as `-s`, `-w` and `-g` name
  them, and how many have each; `-t` and `-w` choose the elements, `--search` the names.
- MCP tools `ifc_fields` (the same list, with units) and `ifc_tree` (project, buildings and storeys, with the
  elements of each counted per type). `ifc_info` also gives the name and the units of the project.
- A link to the ifcnext YouTube channel ([@ifcnext](https://www.youtube.com/@ifcnext)): a
  badge and a line in the README, and a YouTube button next to GitHub in the docs site's top bar.
- The complete schemas of IFC2X3 TC1, IFC4 ADD2 TC1 and IFC4X3 ADD2 (every entity, attribute,
  enumeration value and select), generated from the EXPRESS files of buildingSMART
  (`crates/ifcnext-write/tools/gen_schema.py`) and public in Rust as `write::schema::tables`. The
  writer, the editor, `validate` and IDS checks read them instead of lists kept by hand.
- Writing IFC4X3 files (`"schema": "IFC4X3"`), with its infrastructure elements (`IfcPavement`,
  `IfcRail`, `IfcKerb`, `IfcSignal`, ...).
- The writer knows every element class: 125 in IFC4 and 44 in IFC2X3, where it knew 30 names. Ducts,
  pipes, valves, pumps, reinforcement, assemblies, ... were written as `IfcBuildingElementProxy`.
- `attributes` on elements and types (writer, `create`, every binding): the attributes only one class
  has, by name, such as `NominalDiameter`, `SteelGrade` or `OperationType`, checked against the schema.
  With them IFC2X3 `IfcReinforcingBar`, `IfcReinforcingMesh` and `IfcTendon`, whose diameters and
  areas are mandatory, are written as themselves instead of as proxies.
- `ifcnext validate FILE --schema` checks a file against IFC2X3 TC1, IFC4 ADD2 TC1 or IFC4X3 ADD2: entities,
  attribute types, list sizes, inverse and unique constraints, and all WHERE rules with the functions
  they call (for IFC2X3 only entities, values, `GlobalId` and the sets below; the report says what was not checked). In every SDK, HTTP and MCP: `validate` with `"schema"` as the rules. Rust:
  `validate::check_schema`.
- `--schema` also compares property and quantity sets called `Pset_...` and `Qto_...` with the ones
  buildingSMART defines for the schema: set names, classes, property names, types and enumeration values.
  A difference is a warning. Rust: the definitions are in `validate::schema::psets`.
- `set_attribute` takes every attribute of every entity by name (`NumberOfRisers`, `IsMilestone`,
  `LayerThickness`, ...), not only about 30 common ones.
- `ifcnext elements` shows a table in a terminal: aligned columns that fit its width, the first 20 rows (`-l`
  for more) and how many there are; groups with `-g` too. `-f table` asks for it anywhere, also for `query`.
  Read by another program, or with `-f text`, the output is what it was.
- MCP dry runs. `ifcnext mcp` without `--allow-write` offers `ifc_create`, `ifc_edit` and `ifc_convert` as dry
  runs: the reply says what would change (the statements before and after) and nothing is written. With
  `--allow-write`, and in `POST /api/v1/create`, `edit` and `convert`, `dry_run: true` does the same.
- `ifcnext upgrade` replaces the program with the latest release, or a given one: checked against the
  release's `SHA256SUMS.txt`, and only when the new program runs. `--check` only looks.
- `ifcnext doctor --cache` lists the cache, `--clean` removes what is of no use, `--clean-all` empties it
  (`--dry-run` to look first); the report of `ifcnext doctor` has a line about it. Rust: `ifcnext::cache`.
  `IFCNEXT_INDEX=off` turns saved indexes off.
- Geometry: `IfcRectangularTrimmedSurface` on B-spline surfaces and on surfaces of revolution and
  extrusion; `IfcPcurve` on swept surfaces; `IfcSubedge`.
- A product whose only shape is a `Surface` representation (terrain, for example) is drawn. It was
  left out without a message. `IfcGeometricSet` draws its surfaces.
- The MCP server speaks protocol version 2025-11-25 too, and offers it as its newest.
- `convert --instances N` (JSON option `instances`): a GLB or glTF writes geometry that at least N
  products share (`IfcRepresentationMap`) once and places it with node transforms, instead of a
  copy per product. The RME MEP sample shrinks from 15.6 MB to 7.8 MB, a model of 20,000 rooms
  from 118 MB to 61 MB. The default (0) is unchanged.
- `convert --for-excel` (JSON option `for_excel`): a CSV or TSV to open in Excel. It starts with a byte
  order mark, so accented letters show right, and text Excel would run as a formula gets a `'` in front.
  Off by default, so files for other programs stay as they are.
- `serve --trusted-proxies` (`IFCNEXT_TRUSTED_PROXIES`, `trusted_proxies` in `ifcnext.toml`): the
  addresses or networks of reverse proxies on other machines or containers whose `X-Forwarded-For`
  names the client.

### Changed

- MCP replies stay small. `ifc_elements` gives a page: `total` is the number of all records that match,
  `offset` and `next_offset` get the next ones, and without `select` a record has its fields but not its
  properties (`"props"` in `select` adds them). `ifc_group` returns at most `limit` groups (100 by default),
  the largest first when it leaves some out, with their number in `groups`; grouping a 143 MB model by name
  gave 5.4 million characters. A reply has about 60,000 characters of records at most, and a `limit` that is
  not a positive number is an error instead of the default.
- Predefined types are checked. The writer writes a value the schema does not have as `USERDEFINED`
  with the value in `ObjectType` (`ElementType` of a type) and a warning; `set_attribute` refuses it
  and lists the values. Both wrote it as given, which made the file invalid.
- A class IFC2X3 or IFC4 does not have (`IfcChimney`, `IfcShadingDevice` in IFC2X3) keeps its name
  in `ObjectType`, with a warning. It was lost when the class became a proxy.
- Rust, breaking: `write::Schema` has a third value `Ifc4x3`; in `write::schema`, `resolve` returns
  a reference, `Def` holds `Vec`s, `Slot::Pt` and `AttrKind::Enum` name their enumeration,
  `AttrKind` has more kinds, `classes` takes the schema, and `SPATIAL` is gone (use `family`);
  `write::layout::quantity` takes the value as text from the new `quantity_value`.
- **Exports use all cores.** Excel sheets are rendered and compressed in parallel, CSV, TSV, JSON and NDJSON
  rendered in parallel, by `convert` and by `ifcnext elements`. On 20 threads: a 35 MB model with 281,000
  property values to Excel 3.3 → 0.6 s, a 582 MB one (1.2 million rows) 7.0 → 1.6 s; all its objects as
  CSV 2.0 → 0.7 s. Units of properties are looked up by the name of their set, and only for formats that
  show them. The contents are the same. Rust: `Query::run_batches`.
- `ifcnext --help` fits one screen. Every command and option has one short line in plain words, and every
  command has examples; `--help` after a command tells the rest. Common mistakes (`-t Wall`, a field that does
  not exist, a file without a command) get a tip on stderr. `describe` has `details` and
  `env` for each argument. `index` is no longer listed, as large files are indexed by themselves; it still works.
- **Queries answer from a saved table.** After the first `elements`, `count` or `group` on a file of 8 MB to
  2 GB its objects and their properties are saved as a table in the cache; the next ones read that and give
  the same results. A 117 MB Revit model, opened, asked and closed: a property filter 66 → 0.70 ms,
  grouping by storey 49 → 0.65 ms, all records 83 → 8.3 ms. The first query does not wait for the table: it is made afterwards in the
  background, or ahead of time by `ifcnext index`; `serve` and `mcp` start on it when they open a file.
- Web viewer: properties, the tree and the data table of a model opened before no longer read the whole IFC,
  but a copy without geometry (117 MB: the first click 319 → 74 ms). The cache removes older versions of
  a file and what was not used for long; **Settings** shows its size and cleans it. ifcnext-web:
  `IfcModel.light`, `IfcEngine.verify`, `cacheInfo`, `trimCache`. Models cached by earlier versions are
  converted once more.
- **Saved indexes are automatic and in a cache.** The first open of a file of 8 MB or more (CLI, SDKs,
  `serve`, `mcp`) saves its index in the user's cache folder; the next one maps it without reading it
  through. To open, look up an element and close: 117 MB 41 → 0.33 ms, 582 MB 241 → 0.32 ms, 23 MB
  17 → 0.27 ms. The first open takes longer, once (117 MB: about 20 to 30 ms).
  `ifcnext index FILE` and `OpenOptions { write_index: true, index_path: None }` save in the cache too,
  no longer next to the file; `-o` / `index_path` choose a place. An index next to the file
  (`FILE.ifcx`) is still used, checked in full; those of earlier versions are ignored.
- The cache limits itself by the free space of its disk, for indexes and the models a server unpacked
  alike: at most 10 GB (`IFCNEXT_CACHE_MAX_MB`) or a tenth of what is free, and nothing when the disk is
  nearly full. The longest unused goes first.
- Many edits of one file no longer slow each other down. On a 117 MB Revit model (CLI, start to
  saved file): 9,559 names by GlobalId 17.3 s → 0.34 s, 9,559 properties by GlobalId 43 s → 0.37 s,
  200 deletes one after the other 10.7 s → 0.23 s; on a 56 MB model 20,000 properties by GlobalId
  181 s → 0.36 s. GlobalIds and types of the edited entities are looked up instead of searched for,
  a delete reads only what refers to the element, and a writer operation after another edit no
  longer reads the file's objects again. The files written are the same.
- Opening a file without a saved index is about 1.4× faster (582 MB: 213 → 154 ms): the chunks are
  merged into the index on all cores. Grouping by storey, type name or material without sums, and
  the storey check behind it, use all cores as well (1.2 million objects: 1.3 → 0.37 s).
- GLB and glTF are written faster: shapes are packed for the file in the same parallel tasks that
  build them, and the binary buffer is no longer copied. A model of 20,000 rooms converts about
  1.5× faster on 20 threads. The files are byte for byte the same as before.
- The items of a large representation, and the parts of a large product, are built in parallel.
  A model whose geometry is mostly one large mapped face set (MyHouseRCP) converts about 1.25×
  faster. The geometry is the same.

### Fixed

- MCP: the instructions of the server and the description of `ifc_validate` were longer than the 2,048
  characters some agents read, so the end was lost to them. All are shorter now; the syntax of formulas is with
  the argument `rules`, and the important advice comes first.
- A type, field or property the model does not have is said so, with the name that was probably meant:
  `the model has no Wall. Did you mean IFCWALL?`. Such a request answered 0 or an empty column, which reads
  like a fact about the building. So is asking for `IfcWall` or `IfcBuildingElement` when the model only has
  subtypes of it, such as `IfcWallStandardCase`. In `warnings` of `count`, `group` and `convert` (every SDK, HTTP, MCP) and of
  `ifc_elements`; the command line prints it on stderr with every `--format`, where only text had it.
- MCP: an argument a tool does not have is refused, with the name that was probably meant. It was ignored, so
  `ifc_count` with `type` instead of `types` counted every element of the model. The tests of `ifc_clash` are
  checked too, down to the fields of `a`, `b` and `ignore`.
- Host exporters (Blender, Rhino, ArchiCAD, SketchUp, Revit, Tekla): an export that failed half way
  replaced the file of the last good export with a partial one. The file now stays as it was. In C#,
  `IfcNextWriter.Dispose()` only releases the writer; `Call("finish", null)` completes the file.
- Converting to a table of properties (CSV, JSON, XLSX, ...) could stop forever, now and then: a thread
  that looked for the units of the properties could end up waiting for itself.
- Elements added to an IFC4X3 file were laid out as in IFC4: `IfcCartesianPointList3D` lacked its
  `TagList`, and `IfcQuantityCount` had a real number where IFC4X3 wants a whole one.
- Web viewer: a model removed from the browser's cache (**Settings**, Clear) while the page stayed open was
  never saved again until the page was reloaded, so each time it was opened it was converted anew.
- Web viewer: on a phone a panel left hardly anything of the model to see; it now takes at most 38% of the height.
- Web viewer: with threads, in Chrome, Edge and Node.js, about one conversion in a hundred never finished. A
  thread could use memory another one had just added before the engine had told it of the new size, and died;
  the others waited for it for ever. A thread that dies for any other reason now ends the call with an error
  (`load({ failures })`) instead of a wait without end.
- Rhino exporter: block instances were missing from the IFC file. Each is one element now, named after
  the block, with all its geometry (nested and mirrored blocks too).
- Saving over a file (`ifcnext edit` in place, `save` in the SDKs, `create`, `write` and `convert` with
  overwrite) replaced a symbolic link with a file of its own, gave a private file (mode 600) the
  permissions everybody can read, and replaced a read-only file. The file a link names is replaced now, the
  permissions stay, and a read-only file is refused.
- Tekla exporter: storeys above the second grid level were too high, because the Z coordinates of a
  grid were added up. They are heights, and the origin of the grid now counts too.
- Server and MCP: of several edits of one model sent at the same time only some were in its latest version,
  though all were answered with success. They now run one after the other, each on the version before it.
  When an upload or another server on the same store adds a version meanwhile, the edit is refused
  (`409 conflict`) and can be sent again.
- Models on an S3-compatible store whose endpoint has a path (Supabase Storage:
  `https://<ref>.storage.supabase.co/storage/v1/s3`), names the default port (`:443`) or has capital
  letters: every request was refused (`403 SignatureDoesNotMatch`). The regions of AWS in China are
  asked at their own domain, `amazonaws.com.cn`.
- A file replaced by another of the same name, size and date could be read with the index saved of the one
  before, and by `ifcnext serve` as the model it had open. What the file system itself records of a file
  now tells them apart.
- Web viewer: a URL whose file changed could show the version before, from the browser's cache of it, or when it
  changed between two requests; so could bytes that differ only in the middle.
- Server on a bucket: when the store answered an error (`503 SlowDown`) for the record of a model, the
  model was missing from the list, and the next upload to its path became version 1, hidden behind the
  older file later. A busy store is now asked again, up to twice, and after that the request fails.
- Validation read a property that has its own `Unit` as if it were in the project's unit: 3 m in a
  model in millimetres was 3 mm, and failed or passed wrongly. Rules, check tables and IDS checks now
  convert it first. In rules `[Set.Property]` is then in the project's unit. Rust:
  `RecordBuilder::in_project_units`, `Units::in_project_unit`, `units::unit_symbol`.
- Java and Kotlin: an error with a long message (about 3,000 characters, such as a long filter it
  quotes) ended in a `StackOverflowError` instead of an `IfcException`.
- In IFC2X3 models, asking for an IFC4 building service class (`IfcDuctSegment`, `IfcPipeSegment`,
  `IfcAirTerminal`, ...) found nothing, since IFC2X3 writes a generic `IfcFlowSegment`,
  `IfcFlowTerminal`, ... typed by `IfcDuctSegmentType`, ... It now selects those occurrences, as the
  IDS mapping table does, in `elements` (and `ifc_count`, `ifc_group`, `ifc_elements`), `convert`,
  `clash` and `validate` rules, `is_a` and `elements()`. The shipped `mep-systems` rules skipped
  three of their four rules on IFC2X3 models; they give the same answers as on IFC4 now. Count and
  group replies warn that these records say `IFCFLOWSEGMENT` in `type`.
- Deleting an element left its `IfcShapeRepresentation` in the file, which IFC does not allow outside
  a shape. It now goes with the element when nothing else uses it, and leaves its presentation layer.
- Deleting an element left what belongs to it: projections, surface features (IFC4X3), the ports of IFC2X3
  files, and a material layer or profile set usage nothing else uses. They go with it now. What a deleted
  site, building, storey or space holds moves up to its parent; it was no longer in the project's tree.
- The `types` argument of the MCP tools and the HTTP API said subtypes are included. They are not
  (`IfcWall` does not select `IfcWallStandardCase`); the description says so now.
- XER: two activities linked start to start and finish to finish kept only the first link. P6 takes
  one link of each type between two activities; only a repeat of the same type is left out now.
- IDS checks of pressure, power, force, temperature, thermal transmittance and every other measure but
  lengths, areas, volumes, angles, masses and times compared the number of the file with the SI value
  of the IDS: 5 kW did not pass `at least 4000 W`. Every measure is now converted from the project's
  unit, as the file defines it: prefixes, conversion based units, derived units and °C. Rust:
  `units::si_scale` and `Units::si_scale`.
- .NET: in an app published as a single file, the native library was looked up in the current
  directory, so a file planted there was loaded. It is looked up next to the app now, and
  `runtimes/<rid>/native/` next to the app is found.
- Profiles whose holes overlap, touch each other or cross the outline gave open solids with a wrong
  volume. They are now cut exactly.
- Mirrored objects came out inside out in `ifcnext write` (glTF nodes with a negative scale) and in
  the Blender, SketchUp and Revit exporters. Their faces now look outward.
- Swift: a value that JSON cannot hold (a coordinate that is NaN or infinite, a `Date`) ended the app.
  It throws an `IfcError` with the code `bad_request` now.
- A full circle or ellipse had a gap at its start when a surface was swept from it, in a centre line
  profile, and as a part of a composite or surface curve. A closed centre line profile missed the
  outer corner there.
- Blender exporter: collection instances (assets) and what geometry nodes, particles or "instance on
  vertices / faces" place were missing from the IFC file. Each is an element now, at its place, with
  the custom properties of the object that places it.
- SketchUp exporter: the IFC class a component was given in SketchUp was never found, so it became an
  `IfcBuildingElementProxy`.
- `compose.yaml` with `IFCNEXT_DOMAIN` (`--profile https`) also left port 8080 open to other machines,
  without HTTPS. Its default is now `127.0.0.1:8080` when a domain is set. `IFCNEXT_PORT=8080` opens
  it again.
- An edge whose curve is longer than the edge follows only the part between its two vertices.
- Behind the Caddy of `compose.yaml` all clients were counted as one address: ten wrong passwords a
  minute from anyone kept the admin from logging in. Caddy now has a fixed address in a network of
  its own (`IFCNEXT_CADDY_IP`, `IFCNEXT_SUBNET`) that the server trusts to name the client.
- The set point of an `IfcPropertyBoundedValue` (`SetPointValue`) was left out of properties, queries,
  exports, rules and the viewer. It is now `set_point` next to `upper` and `lower`; a property without
  one reads as before.
- A face set that lists a triangle twice is a closed solid again, so openings can cut it.
- Thermal conductivity values (`IfcThermalConductivityMeasure`) had no unit in property lists, tables
  and the viewer: the project unit has another name than the measure (`THERMALCONDUCTANCEUNIT`). The
  same for `IfcSectionalAreaIntegralMeasure`.
- The volume of a mesh far from the origin lost its digits: a 10 cm cube at map coordinates
  (500 km east, 5000 km north) measured 0.073 m³ instead of 0.001 m³. This also changed the
  volumes clash detection reports. The volume is now measured from a corner of the mesh.

## [0.6.0] - 2026-12-21

### Added

- Geometry of roads and railways (IFC4.3). `IfcCurveSegment` on lines, circles, clothoids, polynomial
  curves and the polynomial, sine and cosine spirals; `IfcGradientCurve`,
  `IfcSegmentedReferenceCurve` (cant) and `IfcOffsetCurveByDistances`;
  `IfcSectionedSolidHorizontal`, `IfcSectionedSurface` (points matched by their tags),
  `IfcDirectrixDerivedReferenceSweptAreaSolid`, and sweeps that start and end at a length. An
  `IfcLinearPlacement` without a stored `CartesianPosition` is computed from its curve: it was at the
  origin.
- `IfcSectionedSpine`, `IfcOffsetCurve3D`, `IfcPcurve`, `IfcOpenCrossProfileDef` and the IFC2X3 crane
  rail profiles (`IfcCraneRailAShapeProfileDef`, `IfcCraneRailFShapeProfileDef`). Products made of
  them were reported as errors and left out.
- `GET /api/v1/openapi.json`: the HTTP API as an OpenAPI 3.1 document, made from the server's own
  table of operations, and `GET /api/v1/docs`: a page to read and try it (Swagger UI from a CDN,
  pinned by hash). Neither needs credentials. `HEAD` works on every `GET` endpoint.
- Counts and groups by storey say what they cannot see. A `count` or `group` with a `storey` or
  `container` filter (CLI `elements --count` / `-g`, HTTP `/api/v1/count`, MCP `ifc_count` /
  `ifc_group`, the C ABI and the SDKs) also returns `spatial`: `candidates` (the spaces and
  elements that pass the other filters), `unassigned` (those the model puts on no storey, for
  example a door that only fills an opening, which no storey filter can match) and
  `duplicate_storeys` (names several storeys share, and unnamed storeys). A storey filter also
  returns `host_mismatch` / `host_mismatches`: doors, windows and other elements that fill an
  opening but are on another storey than the element the opening is in, or on none while it is on
  one (a door exported on Level 2 in a Level 3 wall). It also returns
  `warnings` that say the same in words. Grouping by `storey` adds the warnings when there is
  something to say. The CLI prints them on stderr. The MCP server tells agents to report a count
  together with its unassigned remainder. See
  [Counts by storey](https://ifcnext.org/docs/querying.html#storey-coverage).
- `info`, `count` and `group` warn when a file does not end with `END-ISO-10303-21;`. A file
  cut off after a whole statement (still being copied, written or downloaded) opens without an
  error but holds only part of the model, so its counts are short.
- For viewers: `GET .../link` (`/api/v1/files/{id|path}/link`, `/api/v1/projects/{p}/models/{path}/link`)
  answers a signed URL of one version that needs no header, for 15 minutes (`expires_in`, up to a
  day), so a browser viewer can open a model of a protected server. Downloads (`.../content`) answer
  `HEAD`, `Content-Length`, `ETag`, `Last-Modified` and `Cache-Control`, `304` for `If-None-Match`, and
  `206` for a `Range`; the web viewer's cache keeps a model between links. A `convert` download has an
  `ETag` too: asked again for the same version it answers `304` without converting.
- `props` (every property and quantity set of objects, by `ids` or `types`/`where`) and `fields`
  (the fields and `Pset.Property` names there are to select and filter) over HTTP.
- Admin login for `ifcnext serve`: set `IFCNEXT_ADMIN_USER` and `IFCNEXT_ADMIN_PASSWORD` (or
  `admin_user` and `admin_password` in `ifcnext.toml`), and `POST /api/v1/auth/login` with them gives
  an access token for 12 hours, with the rights of the server's token. The admin gives members API
  keys. Ten login attempts a minute per address; a password of at least 12 characters off the
  loopback. In `compose.yaml` the token is no longer required when an admin login is set.
- `GET /api/v1/tree?model=...` (and `/api/v1/projects/{p}/models/{path}/tree`): the spatial
  structure of a model over HTTP, as `ifcnext tree` prints it: one root per project, then site,
  buildings, storeys, spaces and the elements each contains.
- Projects and API keys for `ifcnext serve`. A project (`POST /api/v1/projects`, or
  `ifcnext projects create`) groups the models whose path starts with its id, with its own routes:
  `/api/v1/projects/{p}/models[/{folder}]` lists them, `PUT|GET|DELETE /api/v1/projects/{p}/models/{path}`
  uploads, reads and deletes a model (`?version=N`), and `/api/v1/projects/{p}/models/{path}/{op}`
  runs any operation on it; `DELETE /api/v1/projects/{p}?cascade=true` deletes it with its models. An
  API key (`POST /api/v1/auth/api-keys`, or `ifcnext keys create`, sent as `X-API-Key` or
  `Authorization: Bearer`) has permissions (`read`, `write`, `admin`) over scopes (`full_access`,
  `project:hospital`, `project:hospital/Block A`), and may expire (`expires_in_days`). It is shown
  once: the store keeps its SHA-256 in `.ifcnext/keys`, so every server on the store accepts it, and
  `DELETE /api/v1/auth/api-keys/{key_id}` revokes it without a restart. Scopes are checked on every
  model a request reads or writes, by path or id, over REST and MCP; `GET /api/v1/models` and
  `GET /api/v1/projects` list only what the key may read; `GET /api/v1/auth/status` shows the caller. The
  server's token stays the admin.
- Rate limits: `--rate-limit` (`IFCNEXT_RATE_LIMIT`, `rate_limit` in `ifcnext.toml`; 1000
  requests a minute, `0` turns it off) per API key, and a key may have its own;
  `--rate-limit-anonymous` (`IFCNEXT_RATE_LIMIT_ANONYMOUS`; 100) per client address without a key
  and for wrong credentials. Replies carry `RateLimit-Limit`, `RateLimit-Remaining` and
  `RateLimit-Reset`; over the limit, `429 rate_limited` with `Retry-After`.
- One list shape for projects, models, versions and keys: `limit` (100, at most 1000), `offset`,
  `search`, `sort_by`, `order`, `fields`, answered as `{"data", "pagination": {"total", "limit",
  "offset", "returned", "has_more", "next_offset"}, "filters_applied"}`. Models also take `under`,
  `created_after` and `created_before`; records of stored files add `name`, `created_at` and
  `stored_bytes`.
- Self-hosting: `ifcnext serve --config ifcnext.toml` serves several environments (dev, staging,
  prod) from one file, each on its own port with its own store, token and storage credentials, so
  one machine runs them all and `--env prod` runs one per machine with the same file. Secrets are
  written as `{ env = "NAME" }` or `{ file = "path" }`, so the file can be committed. `--check`
  opens every store, checks the settings and exits. See `ifcnext.example.toml`.
- Uploads, `create` and `edit` keep every file under a UUIDv7 id in `.ifcnext/files` of the store
  with a record (path, version, size, sha256, time). A path written again adds a version; `model=`
  takes a path (its latest version) or an id (that version). New endpoints:
  `GET /api/v1/files/{path or id}` (records), `GET /api/v1/files/{path or id}/content` (download) and
  `DELETE /api/v1/files/{path or id}`; `If-None-Match: *` refuses a path that is taken (`412 precondition_failed`).
- Uploads and writes to S3, Google Cloud Storage (`gs://`, new, with an HMAC key) and Azure Blob
  Storage, not only to folders. Files the server stored in a bucket are read from a disk cache (`--cache-dir`,
  `--cache-max-mb`, 10 GiB), memory-mapped like local files.
- HTTPS on your own domain: `deploy/Caddyfile` and `docker compose --profile https up -d` with
  `IFCNEXT_DOMAIN`. `compose.yaml` takes a bucket (`IFCNEXT_STORE`) and its credentials from `.env`.
- Files are stored compressed: uploads, `create` and `edit` keep `<id>.ifc.gz` (an IFC file packs
  to a fifth or less of its size, and the store costs that much less). An upload may be sent plain
  or as gzip. The record adds `"encoding": "gzip"` and `stored_bytes`; `bytes` and `sha256` stay
  those of the IFC file. A file is unpacked once to the cache folder to be opened (and checked
  against its `sha256`), and `GET /api/v1/files/{path or id}/content` sends it compressed
  (`Content-Encoding: gzip`) to clients that accept it. Files stored plain by an earlier version
  are still read.
- A memory limit for the open models: `--memory-mb`, `IFCNEXT_MEMORY_MB` or `memory_mb` in
  `ifcnext.toml` (`[defaults]` for the whole server, `[env.x]` for one environment). By default 40%
  of the machine's memory or of the container's limit, so a 2 GB machine needs no settings. The
  least recently used models close to make room; `GET /health` shows `memory_mb` (what the models
  take, and the limit).
- Any S3-compatible store with an `AWS_ENDPOINT_URL` (Cloudflare R2, MinIO, Ceph, Garage, Backblaze
  B2, Wasabi, a server of your own), and `AWS_S3_ADDRESSING_STYLE=virtual` for stores that want
  `bucket.host` (Alibaba OSS, Tencent COS).
- Docs: "Storage providers" in Self-hosting, step by step for a folder, Amazon S3, Cloudflare R2,
  MinIO, Garage and Ceph on your own server, Backblaze B2, Wasabi, DigitalOcean, Hetzner, Scaleway,
  OVHcloud, Tencent COS, Alibaba OSS, Google Cloud Storage and Azure: what to create at the
  provider, and what to set. `.env.example` has a block for each, with the same steps.
- `serve` reads `IFCNEXT_ROOT`, `IFCNEXT_BIND` and `PORT` (Render, Railway, Cloud Run, Heroku), and
  checks the store at start-up: a missing bucket or wrong credentials stop it before a port opens.
- Rust: `ifcnext_write::calendar` (calendar dates in UTC from Unix time) and
  `ifcnext_core::common::csv_cell` (the quoting of a CSV field), which the other crates now share.
- Rust: `ifcnext_ops::ops::model::{MODEL_OPS, model_op}`, the table of the operations on an open model,
  which the C ABI, the HTTP API and the browser module read.
- Rust: `ifcnext_validate` has full names for its types: `Value`, `syntax::NodeKind`, `compile::{Expr, BuiltinField,
  Function}`, and for the variants of `Expr`. `V` still works, as an alias of `Value`.

### Changed

- Geometry is built faster, with the same result: on 20 threads the shapes of
  two Revit models are built 1.2 and 1.4 times as fast (Snowdon 201 ms -> 139 ms), of a model of plain
  extrusions 1.1 times as fast; on one thread 1.4, 1.5 and 1.2 times.
  Meshes are welded once instead of twice, their edges are looked up in a table sorted by vertex
  instead of a hash map, and faces and coordinates are read in one pass over their text.
- Rust: names that said too little are longer, and errors of the writer and the editor have a kind.
  **Code that uses them has to change:**
  - `ifcnext::types` is new (`is_spatial`, `is_opening`, `is_physical`); `ifcnext_clash::NOT_ELEMENTS`
    is gone, ask `!types::is_physical(type)`.
  - `write::Error` and `edit::Error` are one type with `kind` (`Refused`, `NotFound`, `Exists`,
    `Conflict`, `Io`) and `message`, as `convert::Error` has; they were a text (`e.0`, now
    `e.message`). `e.is_io()` is `e.kind == ErrorKind::Io`.
  - `query`: `Val` is `FieldValue`, `Index` is `RecordBuilder`, `Need` is `NeededFields`, `Op` is
    `FilterOp`, `host_storeys` and `HostStorey` are `storey_mismatches` and `StoreyMismatch`.
  - `math`: `Tf` is `Transform` and its `vec` is `direction`; `V3::norm` is `normalized`.
  - `geom`: `Op` is `BooleanOp`, `Settings::instancing` is `min_uses_to_share` (the browser module's
    option is still `instancing`).
  - `Mesh::vertex` is `add_vertex`; in `tess`, `area2` is `twice_signed_area`, `newell` is
    `polygon_normal`, `face` and `face_indexed` are `triangulate_face` and
    `triangulate_indexed_face`.
  - `write::args`: `str`, `string`, `num`, `need`, `req` and `req_str` are `optional_str`,
    `optional_string`, `optional_number`, `required_number`, `required` and `required_str`;
    `write::layout::rel` is `relationship`.
  - `edit`: `Editor::raw` is `type_and_args`; `raw::as_ref` and `raw::refs` are `reference_of` and
    `each_reference`.
- `ifcnext serve` runs on axum and hyper. URLs, arguments and JSON results are the same, and so are
  the limits on connections, request heads and slow clients. What a client can notice: header names
  arrive in lower case; the messages of `405` and of unknown routes are worded differently, and a
  `405` has an `Allow` header; the connection ends after a chunked request body; a request with both
  `Content-Length` and `Transfer-Encoding` is read as chunked instead of refused; a malformed
  request head is answered without a body. `GET /api/v1/auth/login` no longer counts as a login
  attempt. A refused upload of up to 8 MB still gets its answer.
- `validate` reads a `rules_file` with the caller's rights, as it opens a model: an API key reads
  rules only in its scopes, and no caller reads one from a hidden folder such as `.ifcnext`.
- The documentation lives at [ifcnext.org](https://ifcnext.org/). Links in the README, the
  package metadata (PyPI, npm), the CLI's help text and the docs pages point there now;
  `ifc-next.pages.dev` still serves the same site.
- The HTTP API of `ifcnext serve` is under `/api/v1` (`/api/v1/models`, `/api/v1/count`, ...),
  so a domain's proxy can send `/api/*` to ifcnext and the rest to a website; `/api/health` and
  `/api/mcp` answer as `/health` and `/mcp`. The `/v1/...` paths keep working.
- `ifcnext serve` limits each API key to 1000 requests a minute and each address without a key to
  100 by default (`0` turns a limit off; the server's token is not limited), and `GET /api/v1/models`
  answers at most 1000 models a page (its reply adds `pagination`: follow `next_offset`).
- Uploads, `create` and `edit` no longer replace files in the folder: the result is a new version
  under `.ifcnext/files`, and an edit no longer needs `"overwrite": true` to save over the model it
  edits. Files already in the folder are still served and edited by path (an edit of one is saved
  as version 1 of its path; the file stays). An upload must be an IFC file (`ISO-10303-21;`); its
  `Content-Type` is no longer checked.
- Behind a reverse proxy, a server on `127.0.0.1` with a token accepts the proxy's `Host` (the
  localhost `Host` check is for servers without a token). An environment of `ifcnext.toml` needs a
  token wherever it listens, or `no_auth = true`.
- A `.ifc.gz` and a model from a bucket or a web server are unpacked to the cache folder and
  memory-mapped instead of being held in memory, so they take about 16 bytes per entity, as a
  plain file does. `--max-model-mb` now limits the unpacked file.
- The default cache folder is the user's own (`%LOCALAPPDATA%\ifcnext\cache`,
  `$XDG_CACHE_HOME/ifcnext` or `~/.cache/ifcnext`) instead of a shared folder in the system's
  temporary folder, where another user could put files.
- Request bodies held at once are limited to 64 MB (more get `503 busy`), and conversions run one
  at a time.
- Models read over the network honour `NO_PROXY`, and a proxy from `HTTPS_PROXY` / `HTTP_PROXY` is asked
  to `CONNECT` for `http://` addresses too, not only for `https://` ones.
- Building from source needs Rust 1.88 or newer (it was 1.87).
- A rule key with a value of the wrong type (`"name": 5`, `"scope": ["model"]`) is an error; it was
  ignored. So are two names of one key in a rule (`check` and `formula`, `if` and `when`,
  `severity` and `level`). **A rule file that loaded before may now be refused.**
- Rules have limits on the lists, regular expressions and workbooks they use: over one, the result
  is an error. `convert()` knows `ac`, `yd2` and `yd3`.
- Clash detection takes at most 1000 tests a request. A test with more than 20 million pairs of
  elements near each other is not run: the report's `errors` say so (id 0), and `ifcnext clash`
  exits with code 2. A `kind`, `name` or `ignore` of the wrong type is an error.
- The writer and the editor refuse values they dropped or wrote wrongly before: `openings`,
  `meshes`, `extrusions`, `holes`, `psets` and `quantities` of the wrong JSON type, a typed value
  that does not fit its type (`{"type": "IfcLabel", "value": 5}`), a GlobalId set to `null`,
  property sets on entities that cannot have them, openings in a space, and a raw `{"step"}` that
  is not exactly one value.
- `ifcnext write` refuses a glTF file in which a node has more than one parent, as glTF itself
  does.
- `validate` and `clash` on files accept `max_bytes`. In the browser module, geometry options that
  are not a JSON object and a clash model without a handle are errors.

### Security

- `convert` with an `output` could write into the server's own `.ifcnext` folder: an API key with
  write access to every project could replace the stored API keys. No operation writes or opens
  models there now.
- An API key revoked while the server was reading its keys worked again for a few seconds.
- Some errors showed the server's folders (a damaged or too large `.ifc.gz`, the cache folder) or a
  bucket's own error message, and `edit` told a key whether a model outside its scopes exists.
- Files and requests made to do harm could stop the server or take all its memory: a date that
  refers to itself (XER), styles that contain themselves, B-splines of an absurd degree, sweeps and
  repeated shells past the triangle limit, and formulas that build very long texts or lists.

### Fixed

- Curved geometry with a large radius was too coarse: every circle had 24 segments, which is 43 mm
  off at a radius of 5 m, and a thin curved wall lost up to 28 % of its volume. Arcs, circles,
  ellipses, fillets and revolved solids now stay within 1 mm (`Settings::chord_tolerance` in Rust),
  up to 1024 segments per circle. `segments` is the fewest a circle gets.
- Faces of advanced breps on spheres, tori, B-spline surfaces and surfaces of revolution or extrusion
  were flat between their edges, and a solid with no other edges (a sphere, a torus) vanished. They
  now follow the surface within 1 mm. Such surfaces are also drawn as items of their own.
- Booleans of round solids: an operand that is a union of several cylinders was left out, and a chain
  of them could leave a result open after half a minute. Large operands are now cut only where they
  meet, which takes milliseconds.
- `IfcGridPlacement` is read: products placed on the axes of a grid were at the origin.
- B-spline curves are divided finely enough to stay within 1 mm, and keep their corners.
- I, L, T and U sections have the slope and the edge radii of their flanges, and a C section keeps its
  outer radius when its lip is short. The ends of a swept solid are square to its curve.
- An opening in an element made of parts (`IfcRelAggregates`) is cut out of the parts too.
- One operand of a boolean that could not be built (a cutter of zero depth, say) no longer loses the
  whole product: it is left out with a warning.
- A product whose whole body cannot be built is reported as an error. It was dropped in silence.
- Checking whether a wall already has an opening cut out of it, as Revit exports do, no longer tests
  every edge of the wall against every face of the opening.
- The synthetic benchmark model (`cargo run --example gen`) was not valid STEP: its slabs had an
  inline `IFCDIRECTION`. `bench/COMPARISON.md` blamed IFClite for the slabs it did not mesh.
- Requests that asked at once for a model not open yet each opened their own copy: eight requests
  for a 150 MB `.ifc.gz` took 1.8 GB. They now share one.
- An unknown id in `model=` read the store's whole listing every time (many LIST calls in a
  bucket); it is read again at most every 0.5 s (local) or 5 s (bucket).
- A slow upload to a bucket held up every other upload; the bytes are now sent before the version
  is taken.
- Two uploads with `If-None-Match: *` at once could both be stored; and a file whose record could
  not be written left its bytes behind.
- A store of more than 100,000 files hid its newest files; a stalled upload to a bucket waited for
  ever (writes now time out); an upload larger than a bucket takes was received in full before it
  was refused.
- Two requests fetching one file from a bucket at once could fail on Windows; the clean-up at
  start-up deleted uploads other servers sharing the cache were receiving.
- A panic in one environment of `serve --config` left the others running with no error; the
  server now stops. A model opened again after its file changed closed another model.
- `compose.yaml` did not pass `AWS_SESSION_TOKEN` and `AZURE_STORAGE_BLOB_ENDPOINT` from `.env` to
  the server. `--memory-mb` takes `auto` (or an empty `IFCNEXT_MEMORY_MB`) for the default.
- Editing changed bytes nobody asked to change: text that is not UTF-8 (Latin-1) in an edited
  entity was replaced, and comments were lost. Every other byte now stays, and a comment no longer
  shifts the attributes after it.
- The editor sets properties and quantities of a type object in its `HasPropertySets`, writes a
  fraction into an integer property as a real instead of rounding it, creates nothing when a
  quantity is removed from a set that is not there, and keeps the placement and shape that an
  IFC4X3 `IfcLinearElement` uses when another element is deleted.
- The writer gives an unnamed storey a name not in use. A full disk during `create` is reported as
  `io`, a refused `delete_element` as `bad_request`.
- A SQLite file larger than 1 GiB was malformed.
- XER: tasks of an IFC2X3 model are under their work schedule; a finish without a time is 17:00,
  not 00:00; storeys with the same name in two buildings are no longer merged; large schedules with
  repeated codes convert faster.
- STEP ids above 2^53 are exact in the `id` column of tables (JSON and NDJSON still round them).
- A clash test that names no types, and XER activities made from elements, agree on what an element
  is: bridges, roads, railways, tunnels, marine facilities and their parts, ports and voiding
  features are not (clash took them as elements; XER took `IfcFacilityPartCommon` and
  `IfcVoidingFeature`). Name a type to check it all the same.
- `edit` with several operations answers `not_found` for an object that is not there (it was
  `bad_request`), an attribute index past the end is `bad_request` (it was `not_found`), and a file
  that cannot be created or written is `io` in the writer too.
- Clash detection left out two rooms of one storey that overlap (as parts of one assembly), missed
  clearance clashes next to a mesh that is not closed, took two empty values of `ignore.same` as
  equal, and mixed up selections past 32,768 tests.
- Cutting a small solid far from the origin could run for ever; thin layers at the edge of an
  opening are cut; placement chains longer than 64 are followed to the top; a B-spline trimmed by a
  parameter and a point uses its knots; a mapped representation met first deep inside another no
  longer comes out empty elsewhere (a product with maps nested more than 16 deep now reports an
  error).
- A solid that could not be subtracted, and a tapered solid whose end profile cannot be used, now
  give a warning.
- GLB files stay valid when a coordinate is beyond the range of a 32-bit number.
- One entity with a broken GlobalId hid every entity of its type from queries and geometry.
- Filters, selected fields and units find property sets with dots in their names
  (`Acme.Common.IsExternal`), `props` lists the property sets of type objects, and an infinite
  value no longer equals every number.
- Files without line breaks open faster, and a saved index that lists an entity twice is made
  again.
- Rules: `round_up()` of a whole number no longer gives the next one; a result too large for a
  number is an error (it equalled every number); `equals`, `not equals` and `in list` with a value
  such as `30 min` also match a label with that text; `is_date()` accepts `-05:00` time zones and
  refuses other text after the time; the text `#12` in a list stays text; a key with non-ASCII
  letters or a very long mix of `or` and `xor` gives an error instead of stopping the program.
- IDS: a measure in a project unit that cannot be converted is an error instead of being compared
  as SI; acres, days, square yards and cubic yards are converted. Files with long enumerations
  load.
- `rules_file` over HTTP and MCP takes every format of rules, including `.xlsx`.
- `serve`: a store that could not be read for a moment made the server replace its signing secret,
  which ended every login (it now stops with an error at start-up); conversions that wait no longer
  hold up other requests; the server's own files no longer count towards the 100,000 objects of a
  bucket, a cut list has a `note`, and a project whose list is cut is not deleted as empty; a
  second server on the same cache folder no longer deletes a model being unpacked; a disk error on
  Linux is no longer reported as "file is in use"; the rate limiter holds with more than 10,000
  callers.
- `ifcnext mcp` answers a line that is not UTF-8 with a parse error instead of ending.

## [0.5.0] - 2026-12-14

### Added

- Short install commands on the project domain: `curl -fsSL https://ifcnext.org/install.sh | sh`
  and `irm https://ifcnext.org/install.ps1 | iex` (the site redirects them to the scripts in the
  repository). The long `raw.githubusercontent.com` URLs keep working.
- `sample/ifc-graph`: a Python sample that reads a model's relationships with the SDK into a
  networkx graph and writes one offline HTML page with plotly: a floor plan graph per storey
  (walls joined by IfcRelConnectsPathElements, doors and windows on their host wall, gaps in red),
  a storey › class › type sunburst, a storey → class → material sankey and a relationship health
  summary. The graph also exports to GraphML and JSON.
- `ifcnext-validate`, a new crate for rule-based data checks. A rule is a formula over an
  element's attributes (`[Name]`, `[Tag]`, `[OverallWidth]`), properties (`[Pset_WallCommon.FireRating]`,
  `[Identity Data].[Mark]`, or just `[Mark]`) and relations (`[Type]`, `[Host]`, `[Openings]`,
  `[Fillings]`, `[Storey]`, `[Space]`, `[System]`, `[Ports]`, `[ConnectedTo]`, `[Materials]`,
  `[Classification]`, `[Parent]`, `[Parts]`, ... and their fields: `[Host].[Name]`), with
  arithmetic, text, regular expressions (`=~`, `matches`, `capture`, `regex_replace`, ...), list
  functions with a test on each item, unit conversion, `rank` on ordered scales, and aggregates over
  the rule's elements (`count_of`, `is_unique`, `sum_of`, `avg_of`, ...). Missing values follow
  three-valued logic and are reported as *missing*, not passed. Rules have a severity, an `if`, a
  message with `{formula}` parts, and run as one parallel pass over the model (a Revit export of
  376 000 entities: eight rules over 13 700 elements in about 0.2 s). Every mistake in a rule set
  is reported at once with its line, column and a caret; spreadsheet-style names (`IF`, `AND`,
  `Regex()`, `IsNullOrEmpty`, `CountOf`, `IsUnique`) work as written. Sample rule sets for Revit
  export hygiene, MEP systems, fire doors and ISO 19650 basics are in
  `crates/ifcnext-validate/rules/`. Also in the `ifcnext` crate as `ifcnext::validate` (feature
  `validate`, on by default).
- IDS import: a buildingSMART IDS 1.0 file (`.ids`) is a rule set wherever rules are read
  (`--rules model.ids`, the SDKs, HTTP, MCP). Every facet (entity with predefined type, attribute,
  property, classification, material, partOf), value restrictions (enumeration, pattern, bounds,
  lengths), facet cardinalities and specification cardinalities (`minOccurs`, `maxOccurs="0"`),
  with IDS's SI units (model values are converted) and numeric tolerance;
  what it cannot express is reported, never dropped. A failure says which requirement failed and
  what the element has ("attribute OverallWidth must be >= 0.813 m (is 0.7239 m)"). Formulas gain `[PredefinedType]` (from the
  type object when the element leaves it undefined) and `attr('Name')`, an attribute by name.
  Each facet is checked by `ids_facet()`, a formula function that follows the IDS 1.0 rules
  (exact classes, IFC2X3 class mapping, type and material property sets, classification
  systems, indirect partOf, `dataType`, `minOccurs` defaulting to 1): all 333 cases of
  buildingSMART's IDS test suite give the expected result. A class name in lower case or
  misspelt, a pattern that is not a regular expression or a bound that is not a number is
  reported with a hint before the model is read.
- Rules as checks with names, without formulas: a table (CSV, TSV or `;`-separated, as Excel
  saves it) with one condition per row (`WHERE Class equals IfcDoor`, `CHECK OverallWidth at
  least 813 mm`), or the same conditions as JSON objects in `check` and `if`. Predicates: exists,
  equals, at least, at most, between, in list, contains, starts with, matches, like, equals
  property, unique, formula and their negations; values in any unit; properties of related
  elements (`@host.`, `@storey.`, `@materials.`). A failure says what was asked and what the
  element has ("OverallWidth must be at least 813 mm (is 723.9 mm)"). `# name: ...` names a
  table's rule set.
- Rule tables in Excel workbooks (`.xlsx`), read directly: every sheet whose first row names the
  columns is a rule table. CSV files in UTF-8, UTF-16 or Windows-1252, as Excel saves them.
- Rule files are checked before anything runs, and every mistake is reported at once with its
  place and how to fix it: `rule M-01, row 4, Predicate: unknown predicate "at leest" (did you
  mean "at least"?)`, the sheet in a workbook, the condition in JSON, a caret under a formula
  written in a cell, "did you mean" for predicates, columns, units, relations, logic, severity
  and class names. Empty, binary and old `.xls` files say so.
- CLI: `ifcnext validate --rules FILE` without a model checks rule files and lists their rules
  (exit code 2 on a mistake). Reports add notes for a class the model has none of, or a field
  close to one it has (`note: the model has no IFCDOR (did you mean "IFCDOOR"?)`).
- Formulas: `and`, `or`, `xor` and `&` chains of any length (thousands of operands, as a long
  IDS specification gives); `[Container]` is the spatial element that contains the element, or
  contains the whole it is part of (a curtain wall panel, a port), as in IFC and IDS.
- `examples/validate`: an IDS file, a check table (as CSV, as an Excel workbook and as JSON
  conditions, with `mistakes.csv` to show the error messages) and a Revit health rule set, run from the Python SDK
  (`validate.py`) or the CLI (`validate-cli.ps1`, `validate-cli.sh`), with an HTML, JSON and CSV
  report; tried on the Snowdon Towers sample (117 MB) in under 0.1 s.
- CLI: `ifcnext validate FILE --rules RULES.json` / `--rule "IfcDoor: exists([Tag])"` checks the
  data against rules (text, JSON, CSV or NDJSON; exit 1 when a rule of severity error fails),
  `--eval FORMULA` prints a formula's value per element, and `--check FORMULA` compiles one without
  a model. Without these options `validate` checks the syntax as before.
- C ABI and every SDK: the model operations `validate` and `evaluate` and the static operations
  `validate` and `validate_check` (`Model.validate`, `Model.evaluate`, `validate`, `checkFormula`
  in each language).
- HTTP API: `POST /v1/validate` (rules inline, or `rules_file` under the served folder),
  `/v1/evaluate` and `/v1/validate_check`. MCP: the tools `ifc_validate`, `ifc_evaluate` and
  `ifc_validate_check`.
- Web package and browser module: `IfcModel.validate`, `IfcModel.evaluate`, `Ifcnext.checkFormula`,
  and `validate` / `evaluate` on the worker client.

### Changed

- A type object (`IfcDoorType`, ...) now carries its own property sets in `elements` records and
  filters, as its occurrences already did.

## [0.4.0] - 2026-12-13

### Added

- Web viewer: several models in one view. `viewer.add(source)` opens another model beside those
  open, placed by its own coordinates, so the models of one project line up. Picking, rectangle
  selection, hiding, isolating, the section tools, the structure tree (a root per model), the data
  table (a "Model" column), the properties and clash detection work across them. `viewer.data`
  queries every model at once; `removeModel`, `setModelVisible`, `fitModel`, `modelOf` and
  `localId` manage them. A new **Models** panel (`ifc.models`) adds, shows, hides and closes
  models; the console has `ifc.models()`; `ifcnext-embed.js` takes a list
  (`data-ifcnext='["a.ifc", "b.ifc"]'` or `src: [...]`); the example opens several files at once.
- `ifcnext-convert`, a new crate that converts models to tables, schedules and 3D, in pure Rust
  with no C library: CSV, TSV, JSON, NDJSON, Excel (`.xlsx`), SQLite, Parquet and DuckDB (through
  the `duckdb` program); Primavera P6 XER from the model's `IfcTask` work schedule (or one activity
  per element); OBJ, STL, glTF, GLB and USD (`.usda`). Every table format holds the same tables
  (`elements`, `properties`, `tree`, `model`) with typed values. Files appear only when complete, a
  large Excel table continues on further sheets, a GLB is split below 4 GiB, and the files of one
  output (OBJ and MTL, glTF and BIN) are replaced together or not at all. XER activities keep their
  time of day on an 8-hour, 5-day calendar, and codes, loops and repeated links P6 would refuse are
  cleaned with a warning. Also in the
  `ifcnext` crate as `ifcnext::convert` (feature `convert`, on by default).
- `ifcnext convert` writes every format above, chosen by the output's extension or `--to`, with
  `--formats` to list them. New options: `-t`/`--type` (`--include` still works), `-w`/`--where`,
  `--tables`, `--wide`/`--narrow`, `-s`/`--select`, `--no-properties`, `--activities`, `--duckdb`,
  `--embed` and `-n`/`--no-clobber` (keep an existing output).
- The `convert` operation in the C ABI (to a file, or to bytes in the binary reply; the static
  `convert` opens a file, and `{"formats": true}` lists the formats), and `convert` with a bytes
  variant and the static `convert` / `convertFormats` in every SDK (Python, JavaScript/TypeScript,
  C#, Java, Kotlin, Go, Swift, Ruby, PHP, C++, Rust).
- HTTP: `GET|POST /v1/convert` returns the converted model as a download; with `--allow-write`,
  `POST /v1/convert` with `output` writes it into the served folder. MCP: the `ifc_convert` tool
  (with `--allow-write`).
- Web: `IfcModel.convert(format, options)` in `@chuongmep/ifcnext-web` converts in the browser
  (`{data, report}`), `Ifcnext.convertFormats()`, and `exportModel` in the worker client.
- Docs: a "Convert: tables, schedules, 3D" page; the CLI, HTTP, MCP, C ABI, Geometry and SDK pages
  cover `convert`.

### Changed

- `ifcnext convert` prints its summary on two lines (the counts, then
  `BYTES bytes in FILES | parse S, convert S`), and with `-f json` the report is the `convert`
  operation's: `format`, `files`, `bytes`, `tables`, `geometry` (`products`, `triangles`, `failed`,
  `warnings`, `errors`), `warnings`, `seconds` (a number) and `parse_seconds`. Before, the
  geometry counts were top-level fields and `seconds` was an object of phases.
- The browser module's WASI shim (`bindings/web/wasi.js`) answers the file calls the threaded
  module links with errors, since the browser has no file system.

## [0.3.0] - 2026-12-13

### Added

- `tree()` in every SDK (Python, JavaScript/TypeScript, C#, Java, Kotlin, Go, Swift, Ruby, PHP,
  C++) and `Model::tree()` in Rust: the spatial structure (project, site, building, storeys,
  spaces and the elements in them) as typed nodes with id, type, name, guid and children.
- Docs: syntax highlighting in every code block; a "Spatial tree" section on each SDK page.
- Docs: a "Use ifcnext" group with Parse (new), Query, Geometry and Write, each with the command
  line and code, and how values come with and without units; "Data analysis in Python" (new):
  pandas, Polars, DuckDB, Excel, charts, quality checks and take-offs.
- Docs in Vietnamese, Chinese and Japanese (`/vi/`, `/zh/`, `/ja/`): every page translated, a
  language menu in the top bar, a search index per language. `site/tools/i18n.mjs` prepares new
  pages and checks that translations keep the English code, ids and links; `check.mjs` lists the
  translations that are older than their English page.
- `@chuongmep/ifcnext-web` on npm: the WebAssembly engine and the web viewer, published by the
  release with the other packages. It also runs from a CDN (jsDelivr), workers included.
- `ifcnext-embed.js` in `@chuongmep/ifcnext-web`: the viewer from one classic `<script>` tag,
  like jQuery, with no import map and no `type="module"`. `IfcNext.create("#app", { src })`, or
  `<div data-ifcnext="model.ifc">` opened on its own. Short URL:
  `https://cdn.jsdelivr.net/npm/@chuongmep/ifcnext-web@0.3` (the other files are pinned to the
  same release).
- Console commands in the web viewer (`window.ifc`, option `console: true`, on with
  `ifcnext-embed.js`): `ifc.find("IfcWall", "storey=Level 1")`, `count`, `group`, `tree`, `select`,
  `isolate`, `hide`, `show`, `zoom`, `props`, `units`, `help()`; answers printed as tables and
  returned. `consoleCommands(viewer)` gives the same without a global.
- `examples/web-embed`: the viewer on a page with one script tag, a page driven by the console
  commands, and how to deploy it.

### Changed

- The web viewer example and guide use the published package (`@chuongmep/ifcnext-web/viewer`)
  instead of a path into the repository; `serve.mjs` serves the repository's build when there is one.

- SDK pages start with installing and using the SDK; the test report and the table of internals
  are gone.

### Security

- **`ifcnext serve` has its own HTTP server** (tiny_http is gone): one request with a huge
  `Content-Length` no longer kills the process (before the token is checked), request lines and
  headers are limited (8 KiB each, 100 headers, 30 s to send them), sockets time out, and at most
  `--max-connections` (new, default 512) connections are served at once; more get a `503` from a
  thread of their own, so a slow client cannot stall the others. Conflicting framings
  (`Content-Length` with `Transfer-Encoding`) are refused.
- **Breaking:** on a non-loopback `--bind`, `serve` refuses a token shorter than 16 characters or
  a placeholder (`change-me`, `secret`, …). `deploy/ifcnext.service` reads it from a required
  `EnvironmentFile=/etc/ifcnext/env` instead of shipping `change-me`.
- **Breaking:** `ifcnext mcp` only reads unless `--allow-write` is given, like `serve`
  (`--read-only` is still accepted).
- A hostile IFC file can no longer hang a query: material lists, complex properties and derived
  units that refer to themselves are read once (they took seconds to forever); exponents of
  derived units out of range are refused instead of overflowing.
- C ABI: a handle or stream closed while another thread is in a call on it is freed when the
  last call ends; a stale handle is an error (`bad_handle`) instead of undefined behaviour; a
  stream can be read from several threads. Every SDK marks a closed object and refuses calls on it.
- glTF import: buffer URIs outside the file's folder and accessors larger than their buffer are
  refused (exit 2) instead of read or allocated.

### Fixed

- `@chuongmep/ifcnext-web`: `exports` now has `./viewer/*` (the guide's `import { Panel } from
  ".../viewer/ui/panel.js"` failed with `ERR_PACKAGE_PATH_NOT_EXPORTED` in Node and bundlers),
  the `.wasm` files and `package.json`. `bindings/web/build.ps1` works in Windows PowerShell 5.1
  (cargo's progress on stderr stopped it).
- Geometry: an `IfcCartesianTransformationOperator` without Axis2 keeps a mirror (it was turned
  into a rotation), and the 2D operator follows IfcBaseAxis; parameter trims on `IfcPolyline` and
  `IfcIndexedPolyCurve` count segments (not tessellated points); a trimmed polyline against its
  sense starts at Trim1; a representation map that maps itself is an error, not 65,535 copies.
- Writer: an `element` (or `wall`, `opening`, …) with an unknown storey, type, material or item
  id, or a bad placement, is refused before anything is written, so the session goes on;
  `Writer::create` keeps the old file until `finish`.
- Edit: a property set shared with a type object is copied before it changes, and is not deleted
  while the type lists it; `set_attribute` at index 0 checks the GlobalId.
- Clash: clearance with `tolerance: 0` reports real overlaps; a selection naming `IfcSpace`
  finds spaces.
- Queries: `tag` comes from the entity type (no more task status as a tag); `name=a*c` matches
  names containing `*`; built-in field names match in any case (`Name=W1`); a material used by
  two layers is listed once.
- STEP: large integral reals are written with a decimal point, non-finite ones as `$`; a record
  with text after its arguments (a missing `;`) is an error instead of silently swallowing the
  next one.
- `edit` refuses files that are not `.ifc` (a `.ifc.gz` is served read-only).
- A model loaded from a stream whose `finish` failed says so, instead of "still loading".
- SDKs: `units()` in every SDK (it was in Python only); C++ numbers no longer depend on the
  locale; .NET and Ruby read deep `tree()` results; Python accepts `bytes` paths; the C header
  lists the `tree`, `units`, `clash`, `open.stream` and `append` operations.
- Web: `viewer.load(arrayBuffer)` works without the cache; opening a second model while the
  first is looked up stops the first one's converter; queries before a model is open reject
  instead of throwing; CSV/TSV exports guard against formulas (`=`, `+`, `-`, `@`); GPU resources,
  the context menu timer and the table's ResizeObserver are released; a malformed URL no longer
  crashes the dev servers; `?file=` names with `%` load.
- Docs tools: `i18n.mjs stamp` needs the pages named; `check.mjs` checks stale translations too.
- `install.sh` runs nothing when the download is cut short.
- Docs: number cells in tables (benchmarks, geometry, large models) no longer render as circles;
  the logo shows the current version; backslashes in the PHP, C and C++ examples of the SDK
  pages (`Ifcnext\setLog`, `"\n"`) are shown as written.

## [0.2.2] - 2026-12-13

### Added

- **Command line downloads**: every release attaches `ifcnext-cli-<version>-<platform>.zip`
  (Windows) / `.tar.gz` (Linux, macOS) for x64 and ARM64, one self-contained executable each.
  `install.sh` and `install.ps1` install the latest one, checked against `SHA256SUMS.txt`:
  `curl -fsSL https://raw.githubusercontent.com/chuongmep/ifc-next/main/install.sh | sh` or
  `irm https://raw.githubusercontent.com/chuongmep/ifc-next/main/install.ps1 | iex`.

### Changed

- **Docs install from the registries**: the README, Installation, Quickstart and every SDK page
  install the published packages; building from the repository moved to a page for contributors,
  [Build from source](https://ifcnext.org/docs/build-from-source).

## [0.2.1] - 2026-12-12

### Changed

- **npm package renamed to `@chuongmep/ifcnext`** (`npm install @chuongmep/ifcnext`,
  `bun add @chuongmep/ifcnext`, `require("@chuongmep/ifcnext")`): npm refuses the name
  `ifcnext` as too close to `i18next`, so 0.2.0 never reached npm. Nothing else changes.

## [0.2.0] - 2026-12-12

On crates.io (all seven crates), PyPI, NuGet and RubyGems, with every package attached to the
GitHub release. Not on npm (see 0.2.1). Rust code written for 0.1 builds unchanged: everything
that was in the `ifcnext` crate is still at its root.

### Changed

- **One Rust crate for everything.** `ifcnext` now re-exports the core at its root and adds
  `ifcnext::write`, `ifcnext::edit` and `ifcnext::clash` (features, on by default;
  `default-features = false` keeps only the reader). The core moved to the `ifcnext-core` crate
  (`crates/ifcnext-core`). Every part is published to crates.io, dependencies first:
  `ifcnext-core`, `ifcnext-write`, `ifcnext-edit`, `ifcnext-clash`, `ifcnext`, `ifcnext-ops` and
  `ifcnext-cli` (`cargo install ifcnext-cli` installs the `ifcnext` command).
- **Faster geometry.** Point lists, indexed faces, face bounds and poly loops are read straight
  from the file text, polygonal face sets share the point list's vertices, and a mapped
  representation placed without scaling is cleaned up once for every product that places it.

### Added

- The `units` operation (every SDK, HTTP `/v1/units`; Python `Model.units()`): the project's
  units, and the unit of each `Pset.Property` field, so values can be shown with their unit
  (`Qto_WallBaseQuantities.Length = 4000 mm`). Rust: `units::Units::of` and `meta::field_units`.
- The pages on PyPI and crates.io show how to read properties without and with units, filter,
  group and write; their examples run in the tests (`examples/properties.rs` for Rust).
- npm is published with `bun publish` (token) or npm trusted publishing (no secret, with
  provenance); NuGet with trusted publishing (`NuGet/login`) or an API key.
- `ifcnext serve --bind 127.0.0.1:0` picks a free port; the start-up line names the address
  actually bound.
- Python: `ifcnext.__version__`; the wheel lists its documentation, source, issues and changelog
  links, the supported Python versions (3.9 to 3.14, the oldest and newest tested in CI) and
  `Typing :: Typed`.
- Every crate links to docs.rs and carries the license texts. Releases publish to crates.io with a
  token or with trusted publishing (`packaging/publish_crates.py`, safe to run again).

### Fixed

- CLI tests no longer pick a port and hand it to the server: another test could take it in
  between, or a TCP self-connect could pass for a started server (flaky `http_create_needs_allow_write`).
- `ifcnext-ops`: the log file test counts only its own lines, so other tests logging at the same
  time no longer fail it.

## [0.1.0] - 2026-12-12

The first public release: on crates.io (`ifcnext`) and PyPI (`ifcnext`), with every package
attached to the GitHub release.

### Added

- **Core library** (`ifcnext` crate): a memory-mapped, schema-agnostic reader for IFC2X3, IFC4
  and IFC4X3 STEP files with a parallel index, a saved `.ifcx` index for instant re-opens, and
  files larger than RAM.
- **Queries**: element records with filters, selected fields, grouping and sums; the spatial
  tree, property sets and quantities.
- **Geometry**: an own kernel for extrusions, sweeps, breps, tessellations, booleans, openings and
  mapped items, run in parallel, with export to GLB, OBJ and STL.
- **Writing** (`ifcnext-write`): a streaming IFC4 / IFC2X3 writer, and building operations (walls
  with doors and windows, slabs, spaces, columns, beams, property sets) in one JSON language.
- **Editing** (`ifcnext-edit`): change attributes, properties and quantities, delete and add
  elements in existing files of any size, saving only the changes on top of the original.
- **C ABI** of 8 stable functions carrying every feature as a JSON operation, and SDKs on top of
  it for Rust, C, C++, Python, Node.js / Bun / TypeScript, .NET, Java, Kotlin, Go, Swift, Ruby
  and PHP.
- **Browser**: a WebAssembly module and a complete web viewer (streamed geometry in a worker,
  tiles, budgets and an OPFS cache).
- **Command line** (`ifcnext`): `info`, `validate`, `elements`, `tree`, `props`, `convert`,
  `index`, `create`, `edit` and more, with a JSON error contract.
- **Servers**: `ifcnext serve` (HTTP API under `/v1` and MCP at `/mcp` on one port, token auth,
  read-only by default) and `ifcnext mcp` (MCP over stdio), plus a `Dockerfile` and
  `compose.yaml`.
- Open models from bytes and from streams in every SDK, for example straight from S3, Azure Blob
  Storage or HTTP, without a temporary file.
- Models are indexed while their bytes arrive, in the SDK streams and in the browser.
- The browser streams gzip-compressed models while they download, recognising them by their
  bytes.
- The CLI and `ifcnext serve` read models from `https://`, `s3://` and `az://` locations.
- Project files: `SECURITY.md`, `CONTRIBUTING.md`, `CODE_OF_CONDUCT.md`, this changelog, issue and
  pull request templates, and the license texts `COPYING` and `COPYING.LESSER`.
- `max_bytes` on the `open` and `open.stream` operations, and `maxBytes` on `open`, `openBlob`
  and `openStream` in the browser: the largest model to accept (for gzip, once unpacked); over it,
  `too_large`.
- `ifcnext serve` and `ifcnext mcp`: `--max-model-mb` (`IFCNEXT_MAX_MODEL_MB`, default 4096), the
  largest model held in memory (a `.ifc.gz` once unpacked, or a model from `s3://`, `az://`,
  `https://`).
- Every package ships `COPYING`, `COPYING.LESSER` and `THIRD-PARTY-LICENSES.txt` (the licenses
  of the Rust crates in the binaries, made by `packaging/third_party.py` and checked by CI); the
  Docker image has them in `/usr/share/licenses/ifcnext/`.
- **Logging and diagnostics.** Nothing is printed by default. `IFCNEXT_LOG` and
  `IFCNEXT_LOG_FILE` turn the log on in every program; the CLI has `-v` / `-vv` / `-vvv`,
  `--log-level` and `--log-file`, and `serve -v` logs one line per request. A 500-record log is
  kept in memory. New static operations `log` (change the log, follow it) and `diagnostics` (a
  report for bug reports; within ABI version 1; not over HTTP or MCP), `ifcnext doctor [FILE]
  [--geometry] [--json]`, and in the browser `load(src, { log, onLog })`, `setLog`, `followLog`,
  `diagnostics` and `version`. The log never contains model contents, environment values,
  tokens or URL queries.
- The Go module carries its C header and the license texts, and each release tags it as
  `bindings/go/vX.Y.Z`, so `go get github.com/chuongmep/ifc-next/bindings/go@vX.Y.Z` works.

### Security

- Geometry: shared boolean operands, curves and profiles are built once, and expansion is capped:
  at most 2^24 triangles per product, mapped representation and solid (over it the product
  fails), at most 2^22 curve and profile points per representation item (over it the item is
  dropped with a warning), at most 1000 warnings per product. A small file could make a conversion
  run for minutes or out of memory.
- `ifcnext serve`: uploads are limited to 1024 MB by default (`--max-upload-mb`, `0` = no limit);
  before, there was no limit.
- `ifcnext serve` / `mcp`: a `.ifc.gz` of a few MB could unpack to many GB in memory; models held
  in memory are now capped by `--max-model-mb`.
- `ifcnext serve` / `mcp`: model paths with an empty, `.` or `..` part are refused with
  `forbidden`, and `\` is read as `/` on every platform, so `..\..\x.ifc` can no longer leave a
  remote root. `./x.ifc`, accepted before, is now refused.
- S3 and Azure requests follow no redirect, so signature headers never reach another host; a
  redirect is an error. Error messages and logs no longer contain URL queries, SAS tokens,
  session tokens or presigned signatures.
- `ifcnext serve` prints a warning when `--bind` is not a loopback address: the built-in server
  limits neither header size nor request time, so put a reverse proxy in front of it.
- WebAssembly: after a trap the instance refuses every later call (`IfcError` `panic`) instead of
  running on half-changed state; an allocation that cannot be satisfied throws `too_large`.

### Fixed

- A stream (`elements`) that fails part-way, including by a panic in its worker, ends with an
  error record, never with a plain end, so a plain end always means a complete result.
- `open.stream`: a `size` that cannot be reserved is no longer fatal; the bytes are kept as they
  arrive.
- Go test: `open.stream` is checked in the `version` reply's operation list.
- `compose.yaml` and `.env.example`: the upload limit defaults to 1024 MB, like the CLI.
