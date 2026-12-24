// ifcnext for Kotlin/JVM: idiomatic sugar over the Java FFM binding (bindings/java).
//
//   IfcModel.open("model.ifc").use { m ->
//       println(m.count(types = listOf("IfcWall")))
//       m.elements(types = listOf("IfcWall")).forEach { println("${it.id} ${it.name}") }  // Sequence<ElementRecord>
//   }
//
//   val summary = writer("flat.ifc", units = "mm") {                     // IfcWriter, closed at the end
//       storey("Level 1")
//       wall(listOf(0, 0), listOf(6000, 0), thickness = 200, height = 3000, options = WallOptions(external = true))
//       slab(thickness = 200, rect = listOf(0, 0, 6000, 4000))
//   }                                       // summary.elements, ...; or IfcWriter.create(path, listOf(mapOf("op" to "storey", ...)))
//
//   editor("flat.ifc") {                                                  // IfcEditor, closed at the end
//       setProperty(slabId, "Pset_SlabCommon", "IsExternal", true)
//       delete(wallId)
//       save("flat-edited.ifc")                 // no path: in place; or IfcEditor.edit(path, ops)
//   }
//
// Close models, writers, editors and sequences with `use` (as above). A sequence left early
// (`take`, `first`, ...) keeps its native stream open until closed: `m.elements().use { it.take(5).toList() }`
// or `m.useElements { ... }`. Anything you forget is freed by a java.lang.ref.Cleaner at some later
// GC. IfcWriter.close() (and the end of `use` / [writer]) throws when finishing the file fails.
//
// Needs JDK 22+ at runtime and --enable-native-access=ALL-UNNAMED. Replies are typed (the Java
// reply classes, with Kotlin properties below); each keeps its JSON text: json() / toString(),
// and reply["field"] for any field.
package dev.ifcnext.kotlin

import dev.ifcnext.Ifcnext

/** An operation failed; [IfcException.code] is the ABI error code (bad_request, io, ifc, ...). */
typealias IfcException = Ifcnext.IfcException

/** A typed reply; the JSON stays available: `json()`, `toString()`, `reply["field"]`, `asMap()`. */
typealias JsonView = Ifcnext.JsonView

/** Reply of [IfcModel.info]. */
typealias ModelInfo = Ifcnext.ModelInfo

/** A raw STEP entity: id, type and attribute values (references are strings like "#12"). */
typealias EntityRecord = Ifcnext.EntityRecord

/** One element from [IfcModel.elements]. Fields that were not selected (or have no value) are null. */
typealias ElementRecord = Ifcnext.ElementRecord

/** Reply of [IfcModel.group]. */
typealias GroupResult = Ifcnext.GroupResult

/** One group of [GroupResult]. */
typealias GroupRow = Ifcnext.GroupRow

/** One node of [IfcModel.tree]: a project, site, building, storey, space or element. */
typealias TreeNode = Ifcnext.TreeNode

/** Reply of [IfcModel.units]: the project's units and those of the asked property fields. */
typealias UnitsResult = Ifcnext.UnitsResult

/** Reply of [IfcModel.clash] (one model, or several files with the static `IfcModel.clash`). */
typealias ClashReport = Ifcnext.ClashReport

/** One test of a [ClashReport]. */
typealias ClashTestResult = Ifcnext.ClashTestResult

/** One clash of a [ClashTestResult]. */
typealias Clash = Ifcnext.Clash

/** An element of a [Clash]. */
typealias ClashItem = Ifcnext.ClashItem

/** An element that could not be meshed for a [ClashReport]. */
typealias ClashError = Ifcnext.ClashError

/** Reply of [IfcModel.convert], [IfcModel.convertBytes] and the static `IfcModel.convert`. */
typealias ConvertReport = Ifcnext.ConvertReport

/** A table of a [ConvertReport] (a sheet in Excel, a record type in XER). */
typealias ConvertTable = Ifcnext.ConvertTable

/** What a 3D conversion wrote ([ConvertReport.geometry]). */
typealias ConvertGeometry = Ifcnext.ConvertGeometry

/** A format of `IfcModel.convertFormats()`. */
typealias ConvertFormat = Ifcnext.ConvertFormat

/** The bytes of [IfcModel.convertBytes] and their report. */
typealias ConvertedBytes = Ifcnext.ConvertedBytes

/** Reply of [IfcModel.validate] and the static `IfcModel.validate`. */
typealias ValidationReport = Ifcnext.ValidationReport

/** The result of one rule of a [ValidationReport]. */
typealias ValidationRule = Ifcnext.ValidationRule

/** An element that did not pass a [ValidationRule]. */
typealias ValidationFailure = Ifcnext.ValidationFailure

/** One value of [IfcModel.evaluate]. */
typealias FormulaValue = Ifcnext.FormulaValue

/** Reply of `IfcModel.checkFormula`. */
typealias FormulaCheck = Ifcnext.FormulaCheck

/** Why a formula of `IfcModel.checkFormula` does not compile. */
typealias FormulaProblem = Ifcnext.FormulaProblem

/** An element (door, window, ...) that was written: its id and GlobalId. */
typealias ElementRef = Ifcnext.ElementRef

/** An opening that was written: its id and its door or window ([fill]). */
typealias OpeningRef = Ifcnext.OpeningRef

/** Reply of the element operations (element, wall, slab, space, column, beam, box). */
typealias ElementResult = Ifcnext.ElementResult

/** Counts of what a writer wrote, and its warnings. */
typealias WriteSummary = Ifcnext.WriteSummary

/** Reply of [IfcWriter.create]. */
typealias CreateResult = Ifcnext.CreateResult

/** Reply of [IfcEditor.setAttribute]. */
typealias AttributeResult = Ifcnext.AttributeResult

/** Reply of [IfcEditor.setProperty] and [IfcEditor.setQuantity]. */
typealias PropertySetResult = Ifcnext.PropertySetResult

/** Reply of [IfcEditor.delete]. */
typealias DeleteResult = Ifcnext.DeleteResult

/** Reply of [IfcEditor.status]. */
typealias EditorStatus = Ifcnext.EditorStatus

/** Reply of [IfcEditor.save]. */
typealias SaveResult = Ifcnext.SaveResult

/** Reply of [IfcEditor.edit]. */
typealias EditResult = Ifcnext.EditResult

/** Reply of [IfcModel.version]. */
typealias VersionInfo = Ifcnext.VersionInfo

/** One record of the library's log ([IfcModel.logRecords], [IfcModel.diagnostics]). */
typealias LogRecord = Ifcnext.LogRecord

/** Reply of [IfcModel.setLog]: where log records go. */
typealias LogConfig = Ifcnext.LogConfig

/** The log configuration in a [DiagnosticsReport]. */
typealias LogSettings = Ifcnext.LogSettings

/** The platform the library was built for. */
typealias TargetInfo = Ifcnext.TargetInfo

/** Reply of [IfcModel.diagnostics]: the report to attach to a bug report (no model contents or secrets). */
typealias DiagnosticsReport = Ifcnext.DiagnosticsReport

// ------------------------------------------------------------------ typed reply properties

/** "IFC2X3", "IFC4", "IFC4X3", ... */
val ModelInfo.schema: String? get() = schema()
/** Number of entities (STEP instances). */
val ModelInfo.entities: Long get() = entities()
/** File size in bytes. */
val ModelInfo.bytes: Long get() = bytes()
/** Duplicate entity ids found in the file (0 for a valid file). */
val ModelInfo.duplicates: Long get() = duplicates()
/** Entity count per IFC type, upper-case (e.g. "IFCWALL"). */
val ModelInfo.types: Map<String, Long> get() = types()

/** STEP id (`#12` is 12). */
val EntityRecord.id: Long get() = id()
/** IFC type, upper-case (e.g. "IFCWALL"). */
val EntityRecord.type: String? get() = type()
/** Attribute values in schema order; references are strings like "#12". */
val EntityRecord.args: List<Any?> get() = args()

/** STEP id, or null when not selected. */
val ElementRecord.id: Long? get() = id()
/** IFC GlobalId (22 characters), or null. */
val ElementRecord.guid: String? get() = guid()
/** IFC type, upper-case (e.g. "IFCWALL"), or null. */
val ElementRecord.type: String? get() = type()
/** The element's Name, or null. */
val ElementRecord.name: String? get() = name()
/** The storey the element is on, or null. */
val ElementRecord.storey: String? get() = storey()
/** The spatial element that directly contains it (storey, space, ...), or null. */
val ElementRecord.container: String? get() = container()
/** Property sets and quantity sets: set name → property name → value (empty when `props` was not selected). */
val ElementRecord.props: Map<String, Map<String, Any?>> get() = props()

/** The grouping fields. */
val GroupResult.by: List<String> get() = by()
/** The summed properties, in the order of [GroupRow.sums] (empty when none). */
val GroupResult.sum: List<String> get() = sum()
/** One row per group. */
val GroupResult.rows: List<GroupRow> get() = rows()

/** STEP id (`#12` is 12). */
val TreeNode.id: Long get() = id()
/** IFC type, upper-case (e.g. "IFCBUILDINGSTOREY"). */
val TreeNode.type: String get() = type()
/** The Name attribute ("" when unset). */
val TreeNode.name: String get() = name()
/** IFC GlobalId ("" when absent). */
val TreeNode.guid: String get() = guid()
/** What the node aggregates, nests or contains, sorted by id (empty for a leaf). */
val TreeNode.children: List<TreeNode> get() = children()

/** Unit type to symbol, e.g. "LENGTHUNIT" to "mm". */
val UnitsResult.project: Map<String, String> get() = project()
/** Each asked field that has a unit, to its symbol. */
val UnitsResult.fields: Map<String, String> get() = fields()

/** The group's values of the [GroupResult.by] fields ("" when an element has none). */
val GroupRow.keys: List<String?> get() = keys()
/** Number of elements in the group. */
val GroupRow.count: Long get() = count()
/** Sums of the [GroupResult.sum] properties (empty when none). */
val GroupRow.sums: List<Double> get() = sums()

/** Length unit of distances, points and boxes ("m"). */
val ClashReport.units: String? get() = units()
/** The models' names, as used in [ClashItem.model]. */
val ClashReport.models: List<String> get() = models()
/** Elements meshed. */
val ClashReport.elements: Long get() = elements()
/** Triangles meshed. */
val ClashReport.triangles: Long get() = triangles()
/** Time spent meshing, in milliseconds. */
val ClashReport.meshMs: Double get() = meshMs()
/** Elements that could not be meshed (left out of the tests). */
val ClashReport.errors: List<ClashError> get() = errors()
/** One result per test, in request order. */
val ClashReport.tests: List<ClashTestResult> get() = tests()

/** The format written (csv, xlsx, sqlite, parquet, glb, ...). */
val ConvertReport.format: String? get() = format()
/** The files written, main file first (empty for [IfcModel.convertBytes]). */
val ConvertReport.files: List<String> get() = files()
/** Bytes written, all files together. */
val ConvertReport.bytes: Long get() = bytes()
/** Data and schedule formats: each table written. */
val ConvertReport.tables: List<ConvertTable> get() = tables()
/** What a 3D format wrote; null for the others. */
val ConvertReport.geometry: ConvertGeometry? get() = geometry()
/** Things worth knowing that did not stop the conversion. */
val ConvertReport.warnings: List<String> get() = warnings()
/** Wall-clock seconds. */
val ConvertReport.seconds: Double get() = seconds()
/** elements, properties, tree, model (Excel continuation sheets: "elements 2"). */
val ConvertTable.name: String? get() = name()
/** Rows written (header not counted). */
val ConvertTable.rows: Long get() = rows()
/** Columns. */
val ConvertTable.columns: Long get() = columns()
/** Products written. */
val ConvertGeometry.products: Long get() = products()
/** Triangles written. */
val ConvertGeometry.triangles: Long get() = triangles()
/** Products whose geometry failed. */
val ConvertGeometry.failed: Long get() = failed()
/** Its name, as the "format" option takes it. */
val ConvertFormat.name: String? get() = name()
/** File extensions, without the dot. */
val ConvertFormat.extensions: List<String> get() = extensions()
/** "data", "schedule" or "geometry". */
val ConvertFormat.kind: String? get() = kind()
/** Whether [IfcModel.convertBytes] can make it. */
val ConvertFormat.inMemory: Boolean get() = inMemory()

/** The test as run (normalized, with defaults filled in), as plain values. */
val ClashTestResult.test: Map<String, Any?> get() = test()
/** All clashes found. */
val ClashTestResult.count: Long get() = count()
/** How many are listed in [ClashTestResult.clashes] (capped by the test's limit). */
val ClashTestResult.listed: Long get() = listed()
/** Element pairs whose boxes overlapped. */
val ClashTestResult.candidates: Long get() = candidates()
/** Element pairs checked exactly. */
val ClashTestResult.checked: Long get() = checked()
/** Time spent, in milliseconds. */
val ClashTestResult.ms: Double get() = ms()
/** The clashes listed. */
val ClashTestResult.clashes: List<Clash> get() = clashes()

/** Stable key, "guidA|guidB". */
val Clash.key: String? get() = key()
/** The first element. */
val Clash.a: ClashItem get() = a()
/** The second element. */
val Clash.b: ClashItem get() = b()
/** In metres: negative is the overlap depth, positive the gap (clearance). */
val Clash.distance: Double get() = distance()
/** A point of the clash, [x, y, z]. */
val Clash.point: List<Double> get() = point().toList()
/** Box around the clash: [min, max], each [x, y, z]. */
val Clash.box: List<List<Double>> get() = box().map { it.toList() }

/** The model's name (see [ClashReport.models]). */
val ClashItem.model: String? get() = model()
/** STEP id. */
val ClashItem.id: Long get() = id()
/** IFC GlobalId, or null. */
val ClashItem.guid: String? get() = guid()
/** IFC type, upper-case (e.g. "IFCWALL"), or null. */
val ClashItem.type: String? get() = type()
/** The element's Name, or null. */
val ClashItem.name: String? get() = name()
/** The storey the element is on, or null. */
val ClashItem.storey: String? get() = storey()

/** The model's name. */
val ClashError.model: String? get() = model()
/** STEP id. */
val ClashError.id: Long get() = id()
/** What went wrong, or null. */
val ClashError.error: String? get() = error()

/** The rule set's name. */
val ValidationReport.name: String? get() = name()
/** The model's schema (IFC2X3, IFC4, ...). */
val ValidationReport.schema: String? get() = schema()
/** No rule of severity "error" failed (missing values and errors count as failures). */
val ValidationReport.ok: Boolean get() = ok()
/** Elements looked at. */
val ValidationReport.elements: Long get() = elements()
/** Wall time in milliseconds. */
val ValidationReport.ms: Double get() = ms()
/** Counts per severity and in all (rules, rules_passed, rules_failed, issues, ...), as plain values. */
val ValidationReport.summary: Map<String, Any?> get() = summary()
/** One result per rule, in rule set order. */
val ValidationReport.rules: List<ValidationRule> get() = rules()
/** With format "csv" or "text": the report as text, else null. */
val ValidationReport.text: String? get() = text()

/** The rule's id. */
val ValidationRule.id: String? get() = id()
/** The rule's name. */
val ValidationRule.name: String? get() = name()
/** "error", "warning" or "info". */
val ValidationRule.severity: String? get() = severity()
/** "passed", "failed", "error", "empty" or "not_applicable". */
val ValidationRule.status: String? get() = status()
/** Elements of the rule's types. */
val ValidationRule.scope: Long get() = scope()
/** Elements where its "if" holds. */
val ValidationRule.applicable: Long get() = applicable()
/** Elements that passed. */
val ValidationRule.passed: Long get() = passed()
/** Elements that failed. */
val ValidationRule.failed: Long get() = failed()
/** Elements whose check read a missing value. */
val ValidationRule.missing: Long get() = missing()
/** Elements whose check could not be evaluated. */
val ValidationRule.errors: Long get() = errors()
/** The failures listed (at most max_failures; all are counted). */
val ValidationRule.failures: List<ValidationFailure> get() = failures()
/** Whether more failures were found than listed. */
val ValidationRule.truncated: Boolean get() = truncated()
/** Fields the check read that no element in scope has. */
val ValidationRule.fieldsWithoutValue: List<String> get() = fieldsWithoutValue()

/** STEP id (0 for a model rule). */
val ValidationFailure.id: Long get() = id()
/** IFC GlobalId, or null. */
val ValidationFailure.guid: String? get() = guid()
/** IFC type, upper-case (e.g. "IFCWALL"), or null. */
val ValidationFailure.type: String? get() = type()
/** The element's Name, or null. */
val ValidationFailure.name: String? get() = name()
/** "fail", "missing" or "error". */
val ValidationFailure.result: String? get() = result()
/** The rule's message for this element. */
val ValidationFailure.message: String? get() = message()
/** The values the check read, by field (empty when none, or when values are off). */
val ValidationFailure.values: Map<String, Any?> get() = values()

/** STEP id (0 for a model formula). */
val FormulaValue.id: Long get() = id()
/** IFC type, upper-case, or null. */
val FormulaValue.type: String? get() = type()
/** The element's Name, or null. */
val FormulaValue.name: String? get() = name()
/** The value as a plain value (null, Boolean, Long, Double, String, List, Map). */
val FormulaValue.value: Any? get() = value()
/** Why the formula could not be evaluated on this element, or null. */
val FormulaValue.error: String? get() = error()

/** Whether the formula compiles. */
val FormulaCheck.ok: Boolean get() = ok()
/** The fields the formula reads. */
val FormulaCheck.fields: List<String> get() = fields()
/** Where the formula does not compile, or null. */
val FormulaCheck.problem: FormulaProblem? get() = problem()
/** With no formula: every function name. */
val FormulaCheck.functions: List<String> get() = functions()

/** What is wrong. */
val FormulaProblem.message: String? get() = message()
/** Line, from 1. */
val FormulaProblem.line: Long get() = line()
/** Column, from 1. */
val FormulaProblem.column: Long get() = column()
/** The line with a caret under the mistake. */
val FormulaProblem.snippet: String? get() = snippet()

/** STEP id. */
val ElementRef.id: Long get() = id()
/** IFC GlobalId, or null when the reply has none. */
val ElementRef.guid: String? get() = guid()

/** STEP id of the IfcOpeningElement. */
val OpeningRef.id: Long get() = id()
/** The door or window placed in the opening, or null for a bare hole. */
val OpeningRef.fill: ElementRef? get() = fill()

/** The wall's openings, in request order, each with its door or window in [OpeningRef.fill]. */
val ElementResult.openings: List<OpeningRef> get() = openings()

/** All entities written. */
val WriteSummary.entities: Long get() = entities()
/** Building elements (walls, doors, slabs, ...). */
val WriteSummary.elements: Long get() = elements()
/** Spaces. */
val WriteSummary.spaces: Long get() = spaces()
/** Storeys. */
val WriteSummary.storeys: Long get() = storeys()
/** Element types. */
val WriteSummary.types: Long get() = types()
/** Materials. */
val WriteSummary.materials: Long get() = materials()
/** Geometry items (meshes, extrusions). */
val WriteSummary.items: Long get() = items()
/** Triangles in meshes. */
val WriteSummary.triangles: Long get() = triangles()
/** Property and quantity sets. */
val WriteSummary.psets: Long get() = psets()
/** Openings. */
val WriteSummary.openings: Long get() = openings()
/** Things that were written differently from the request (e.g. an unknown class). */
val WriteSummary.warnings: List<String> get() = warnings()

/** The file written. */
val CreateResult.path: String? get() = path()
/** What was written. */
val CreateResult.summary: WriteSummary get() = summary()
/** The reply of each operation, in order. */
val CreateResult.results: List<Any?> get() = results()

/** The entity changed. */
val AttributeResult.id: Long get() = id()
/** Attribute name → its 0-based index in the entity. */
val AttributeResult.set: Map<String, Long> get() = this.set()

/** The element. */
val PropertySetResult.element: Long get() = element()
/** The property set (or element quantity) that holds the value (JSON "pset" or "qto"). */
val PropertySetResult.setId: Long get() = setId()
/** True when the set was created by this call. */
val PropertySetResult.created: Boolean get() = created()

/** Elements deleted, including openings, fillings and parts. */
val DeleteResult.deleted: List<Long> get() = deleted()
/** Relationships removed because they became empty. */
val DeleteResult.relationships: Long get() = relationships()
/** Property sets removed with the elements. */
val DeleteResult.propertySets: Long get() = propertySets()
/** Relationships updated to drop the deleted elements. */
val DeleteResult.updated: Long get() = updated()

/** The opened file. */
val EditorStatus.path: String? get() = path()
/** "IFC2X3", "IFC4", ... */
val EditorStatus.schema: String? get() = schema()
/** Entities in the edited model. */
val EditorStatus.entities: Long get() = entities()
/** Entities added. */
val EditorStatus.added: Long get() = added()
/** Entities changed. */
val EditorStatus.changed: Long get() = changed()
/** Entities deleted. */
val EditorStatus.deleted: Long get() = deleted()
/** The id the next new entity gets. */
val EditorStatus.nextId: Long get() = nextId()
/** Warnings so far. */
val EditorStatus.warnings: List<String> get() = warnings()

/** The file written (null in [EditResult.saved]: see [EditResult.path]). */
val SaveResult.path: String? get() = path()
/** Size of the file written. */
val SaveResult.bytes: Long get() = bytes()
/** Entities in the file. */
val SaveResult.entities: Long get() = entities()
/** Entities added. */
val SaveResult.added: Long get() = added()
/** Entities changed. */
val SaveResult.changed: Long get() = changed()
/** Entities deleted. */
val SaveResult.deleted: Long get() = deleted()
/** Warnings (empty when the reply has none). */
val SaveResult.warnings: List<String> get() = warnings()

/** The file written. */
val EditResult.path: String? get() = path()
/** The reply of each operation, in order. */
val EditResult.results: List<Any?> get() = results()
/** What was saved. */
val EditResult.saved: SaveResult get() = saved()

/** C ABI version (1). */
val VersionInfo.abi: Int get() = abi()
/** Library version, e.g. "0.1.0". */
val VersionInfo.version: String? get() = version()
/** Objects that can be opened: open, open.stream, writer.new, editor.open. */
val VersionInfo.objects: List<String> get() = objects()
/** Operations on a model ([IfcModel]). */
val VersionInfo.modelOps: List<String> get() = modelOps()
/** Operations on a writer ([IfcWriter]). */
val VersionInfo.writerOps: List<String> get() = writerOps()
/** Operations on an editor ([IfcEditor]). */
val VersionInfo.editorOps: List<String> get() = editorOps()
/** Stateless operations: version, create, edit, log, diagnostics. */
val VersionInfo.staticOps: List<String> get() = staticOps()

/** Sequence number: 1 for the first record of the process, then +1. */
val LogRecord.seq: Long get() = seq()
/** UTC time, e.g. "2026-12-11T09:30:00.123Z" (null: no clock). */
val LogRecord.time: String? get() = time()
/** "error", "warn", "info", "debug" or "trace". */
val LogRecord.level: String? get() = level()
/** The module that logged it ("ifcnext::op", "ifcnext::model", ...). */
val LogRecord.target: String? get() = target()
/** The operation running when it was logged, e.g. "open", or null. */
val LogRecord.op: String? get() = op()
/** The message (never file contents, credentials or URL query strings). */
val LogRecord.message: String? get() = message()

/** The level: off, error, warn, info, debug or trace. */
val LogConfig.level: String? get() = level()
/** The file records are appended to, or null. */
val LogConfig.file: String? get() = file()
/** Whether records are printed on stderr. */
val LogConfig.stderr: Boolean get() = stderr()
/** Records kept in memory (the last 500). */
val LogConfig.capacity: Long get() = capacity()
/** Sequence number of the last record (0: none yet); pass it to [IfcModel.logRecords] to follow the log. */
val LogConfig.seq: Long get() = seq()

/** The level: off, error, warn, info, debug or trace. */
val LogSettings.level: String? get() = level()
/** The file records are appended to, or null. */
val LogSettings.file: String? get() = file()
/** Whether records are printed on stderr. */
val LogSettings.stderr: Boolean get() = stderr()
/** Whether the library's own logger is installed (false: the host application's logger was first). */
val LogSettings.installed: Boolean get() = installed()

/** "windows", "linux", "macos", ... */
val TargetInfo.os: String? get() = os()
/** "x86_64", "aarch64", ... */
val TargetInfo.arch: String? get() = arch()
/** "windows" or "unix". */
val TargetInfo.family: String? get() = family()
/** 64 or 32. */
val TargetInfo.pointerWidth: Int get() = pointerWidth()

/** Library version, e.g. "0.1.0". */
val DiagnosticsReport.version: String? get() = version()
/** C ABI version (1). */
val DiagnosticsReport.abi: Int get() = abi()
/** The front end the library runs in ("c-abi" for this binding). */
val DiagnosticsReport.host: String? get() = host()
/** The platform the library was built for. */
val DiagnosticsReport.target: TargetInfo get() = target()
/** "debug" or "release". */
val DiagnosticsReport.build: String? get() = build()
/** Worker threads. */
val DiagnosticsReport.threads: Int get() = threads()
/** The log configuration. */
val DiagnosticsReport.log: LogSettings get() = log()
/** Names (never values) of the set IFCNEXT_*, AWS_* and AZURE_* environment variables. */
val DiagnosticsReport.env: List<String> get() = env()
/** The last log records, oldest first. */
val DiagnosticsReport.recent: List<LogRecord> get() = recent()
/** The last error logged, or null. */
val DiagnosticsReport.lastError: LogRecord? get() = lastError()

// ------------------------------------------------------------------ model

/**
 * A lazy sequence over a native stream ([IfcModel.elements], [IfcModel.entities], [IfcModel.stream]).
 * Iterate it once. The native stream is closed when the sequence is exhausted (or a record fails),
 * when you [close] it, or, if you forget, when it is garbage-collected (a `java.lang.ref.Cleaner`
 * frees it at some later GC). Operations that stop early (`take`, `first`, `find`, `any`, ...) do
 * not exhaust it, so close it with `use`:
 *
 *     m.elements(types = listOf("IfcWall")).use { walls -> walls.take(5).toList() }
 *     m.useElements(types = listOf("IfcWall")) { it.first() }       // the same
 */
class StreamSequence<T> internal constructor(private val source: Iterator<T>, private val closer: AutoCloseable) :
    Sequence<T>, AutoCloseable {
    internal constructor(cursor: Ifcnext.Cursor<T>) : this(cursor, cursor)

    /** The records (the same one-shot iterator every time). */
    override fun iterator(): Iterator<T> = source

    /** Stops the stream early and frees it. Idempotent. */
    override fun close() = closer.close()
}

/**
 * A read-only IFC model (the Java [Ifcnext.Model]); open it with [IfcModel.open] and close it with
 * `use`: `IfcModel.open(path).use { m -> ... }`. Closing twice is fine; a model that is never
 * closed is freed by a Cleaner when garbage-collected.
 */
class IfcModel private constructor(private val m: Ifcnext.Model) : AutoCloseable by m {
    /** The JSON reply of the open request. */
    val description: String get() = m.description

    /** Schema, entity count, file size and the number of entities of each IFC type. */
    fun info(): ModelInfo = m.info()

    /**
     * Counts elements; answered from the index when there are no filters.
     * @param types IFC classes, e.g. `listOf("IfcWall", "IfcDoor")` (case-insensitive, subtypes not included).
     * @param where filters, all must match: `"Pset_WallCommon.IsExternal=true"`,
     *   `"Qto_WallBaseQuantities.NetVolume>2.5"`, `"storey=Level 1"`, `"Pset_DoorCommon.FireRating?"` (exists).
     */
    fun count(types: List<String>? = null, where: List<String>? = null): Long = m.count(types, where)

    /** Raw entity records by STEP id (`#12` is 12) as a JSON array; a missing id gives a JSON null. See [getEntity]. */
    fun get(vararg ids: Long): String = m.get(*ids)

    /** One entity by STEP id (`#12` is 12), or null when there is none. */
    fun getEntity(id: Long): EntityRecord? = m.getEntity(id)

    /**
     * Elements (products with a GlobalId) as a lazy sequence; the native stream is closed when it is exhausted.
     * Errors in the request are thrown here, eagerly.
     * @param types IFC classes, e.g. `listOf("IfcWall")`; all elements when null.
     * @param where filters, as for [count].
     * @param select fields to return: id, guid, type, name, storey, container, props, or one property as
     *   `"Pset.Name"` (read it with [ElementRecord.value]).
     * @param limit stop after this many records.
     */
    fun elements(
        types: List<String>? = null,
        where: List<String>? = null,
        select: List<String>? = null,
        limit: Int? = null,
    ): StreamSequence<ElementRecord> =
        StreamSequence(if (limit == null) m.elements(types, where, select) else m.elements(types, where, select, limit))

    /**
     * Every entity of one IFC type (or all), as a lazy sequence of raw records (see [StreamSequence]
     * for closing it when you stop early).
     * @param type an IFC type such as "IfcCartesianPoint"; every entity when null.
     */
    fun entities(type: String? = null): StreamSequence<EntityRecord> = StreamSequence(m.entities(type))

    /**
     * [elements] for a [block] that may stop early (`take`, `first`, `find`, ...): the native stream
     * is closed when the block returns or throws. `m.useElements(types = listOf("IfcWall")) { it.take(5).toList() }`
     */
    inline fun <R> useElements(
        types: List<String>? = null,
        where: List<String>? = null,
        select: List<String>? = null,
        limit: Int? = null,
        block: (Sequence<ElementRecord>) -> R,
    ): R = elements(types, where, select, limit).use(block)

    /** [entities] for a [block] that may stop early: the native stream is closed when the block returns or throws. */
    inline fun <R> useEntities(type: String? = null, block: (Sequence<EntityRecord>) -> R): R = entities(type).use(block)

    /**
     * Counts (and sums) elements grouped by fields, like SQL `GROUP BY`.
     * @param by grouping fields: storey, type, name, or a property "Pset.Name".
     * @param types IFC classes to include.
     * @param where filters, as for [count].
     * @param sum numeric properties to add up per group, e.g. "Qto_WallBaseQuantities.NetVolume".
     */
    fun group(
        by: List<String>,
        types: List<String>? = null,
        where: List<String>? = null,
        sum: List<String>? = null,
    ): GroupResult = m.group(by, types, where, sum)

    /** The spatial structure: project, site, building, storeys, spaces and the elements in them; one root per IfcProject. */
    fun tree(): List<TreeNode> = m.tree()

    /**
     * The project's units, and the unit of each property field that has one (the unit named on
     * the property, else the project's unit of the value's kind).
     *
     * @param fields "Pset.Property" names, as for [elements] `select`.
     */
    fun units(fields: List<String>? = null): UnitsResult = m.units(fields)

    /**
     * Clash detection inside this model: hard clashes, clearance and duplicates (the static
     * `IfcModel.clash(models, tests)` checks several files together).
     * @param tests the tests, e.g. `listOf(mapOf("kind" to "hard"))`: name, kind (hard, clearance, duplicate),
     *   tolerance (m), a/b selections (models, types, where), ignore (same, related, same_model) and limit.
     * @param name the model's name in the report; null: the file name without .ifc.
     */
    fun clash(tests: List<Map<String, Any?>>, name: String? = null): ClashReport = m.clash(tests, name)

    /**
     * Converts this model to another format, written to [output] (its extension gives the format
     * unless [options] has "format"): tables (.csv .tsv .json .ndjson .xlsx .sqlite .parquet .duckdb),
     * a Primavera P6 schedule (.xer) or 3D (.obj .stl .glb .gltf .usda). The file appears only when complete.
     * @param options the JSON fields of docs/ABI.md, "convert" (types, where, tables, wide, select,
     *   overwrite, activities, y_up, center, ...).
     */
    fun convert(output: String, options: Map<String, Any?> = emptyMap()): ConvertReport = m.convert(output, options)

    /** Converts this model to bytes in memory (every format but obj and duckdb). */
    fun convertBytes(format: String, options: Map<String, Any?> = emptyMap()): ConvertedBytes = m.convertBytes(format, options)

    /**
     * Checks this model's data against rules. A rule is a formula over an element's attributes,
     * properties and relations, with regular expressions; a missing value is null, and a check that
     * reads null counts as "missing", not as passed.
     * @param rules a list of rules (strings "TYPES: FORMULA" or maps with types, where, if, check, message,
     *   severity, id, name), a rule set map ("name", "rules"), or text (JSON, an IDS file, a CSV check table, or one formula per line).
     * @param options the JSON fields of docs/ABI.md, "validate" (max_failures, values, ids, only, severity,
     *   format "json", "csv" or "text": then the report has only [ValidationReport.ok] and [ValidationReport.text]).
     * @throws IfcException code "bad_request" for a rule that does not compile.
     */
    fun validate(rules: Any, options: Map<String, Any?> = emptyMap()): ValidationReport = m.validate(rules, options)

    /**
     * The value of a formula on each element (or once, for a model formula); try a formula before
     * writing a rule. One value per element: id, type, name, and value or error.
     */
    fun evaluate(formula: String, types: List<String>? = null, where: List<String>? = null, limit: Int? = null): List<FormulaValue> =
        m.evaluate(formula, types, where, limit)

    /** Generic escape hatch: any operation by JSON request; returns the JSON reply text. */
    fun call(request: String): String = m.call(request)

    /** Any streaming operation by JSON request; a lazy sequence of JSON records (text). Close it (`use`) if you stop early. */
    fun stream(request: String): StreamSequence<String> = m.stream(request).let { StreamSequence<String>(it, it) }

    companion object {
        /** Opens an IFC file (STEP, .ifc, or .ifc.gz); throws [IfcException] when it cannot be read. */
        fun open(path: String) = IfcModel(Ifcnext.open(path))

        /**
         * Opens an IFC model held in memory (plain or gzip), with no file on disk.
         * [name] is what [description]'s "path" shows (e.g. the object's URL).
         */
        fun openBytes(data: ByteArray, name: String? = null) = IfcModel(Ifcnext.openBytes(data, name))

        /**
         * Opens an IFC model from a stream, read 1 MB at a time (plain or gzip): a file, an HTTP
         * body, an S3 object stream, an Azure `BlobClient.openInputStream()`, ... Only one piece is
         * held in JVM memory at a time; the stream is read to its end, not closed. [size]: bytes
         * expected (e.g. Content-Length), so memory is reserved once; -1 if unknown.
         */
        fun openStream(input: java.io.InputStream, size: Long = -1, name: String? = null) = IfcModel(Ifcnext.openStream(input, size, name))

        /** The ABI and library versions and every operation. */
        fun version(): VersionInfo = Ifcnext.version()

        /**
         * Clash detection across files: opens [models] and runs [tests] on them together.
         * @param models paths, or maps `mapOf("path" to p, "name" to "a")` (give names when the same file is passed twice).
         * @param tests the tests, as for the instance [clash].
         */
        fun clash(models: List<Any>, tests: List<Map<String, Any?>>): ClashReport = Ifcnext.clash(models, tests)

        /** Converts the IFC file [path] to [output] without keeping it open (see the instance [convert]). */
        fun convert(path: String, output: String, options: Map<String, Any?> = emptyMap()): ConvertReport = Ifcnext.convert(path, output, options)

        /** The formats [convert] writes. */
        fun convertFormats(): List<ConvertFormat> = Ifcnext.convertFormats()

        /** Checks the IFC file [path] against [rules] without keeping it open (see the instance [validate]). */
        fun validate(path: String, rules: Any, options: Map<String, Any?> = emptyMap()): ValidationReport = Ifcnext.validate(path, rules, options)

        /**
         * Compiles a validation formula without a model: ok with the fields it reads, or not ok with
         * the problem; with no formula, [FormulaCheck.functions] lists every function name.
         */
        fun checkFormula(formula: String? = null): FormulaCheck = Ifcnext.checkFormula(formula)

        /**
         * Changes where the library's log records go, for the whole process; with no argument it
         * only reports. An argument left null keeps its value; [stopLogFile] stops writing to a file.
         * The environment variables IFCNEXT_LOG and IFCNEXT_LOG_FILE set the same at start-up.
         * @param level off, error, warn, info, debug or trace.
         * @param file a file to append the records to.
         * @param stderr print the records on stderr.
         * @throws IfcException bad_request for a bad level; io when the file cannot be opened (nothing changes).
         */
        fun setLog(level: String? = null, file: String? = null, stderr: Boolean? = null): LogConfig = Ifcnext.setLog(level, file, stderr)

        /** Stops writing log records to a file (the level and stderr output are unchanged). */
        fun stopLogFile(): LogConfig = Ifcnext.stopLogFile()

        /**
         * The log records after sequence number [since] (0: every record kept, the last 500), oldest
         * first. To follow the log, pass the [LogRecord.seq] of the last record seen (or [LogConfig.seq]).
         */
        fun logRecords(since: Long = 0): List<LogRecord> = Ifcnext.logRecords(since)

        /**
         * The diagnostics report: version, platform, build, log configuration, names of the
         * environment variables set, the last [recent] log records (null: 200, at most 500) and the
         * last error. Attach it to bug reports: it contains no model contents or secrets.
         */
        fun diagnostics(recent: Int? = null): DiagnosticsReport =
            if (recent == null) Ifcnext.diagnostics() else Ifcnext.diagnostics(recent)
    }
}

// ------------------------------------------------------------------ typed request options

private fun List<Number>.doubles(): DoubleArray = DoubleArray(size) { this[it].toDouble() }
private fun List<Number>?.doublesOrNull(): DoubleArray? = this?.doubles()

private fun MutableMap<String, Any?>.opt(key: String, value: Any?) {
    if (value != null) put(key, plain(value))
}

/** Options (and lists of them) as plain maps, for the Java JSON encoder. */
private fun plain(value: Any?): Any? = when (value) {
    is RequestFields -> value.toMap()
    is List<*> -> value.map { plain(it) }
    else -> value
}

/**
 * Base of the typed request options. Properties are sent in snake_case and null ones are left
 * out; [extra] adds any other request field by its JSON name (it wins over the properties).
 */
abstract class RequestFields {
    /** More request fields by JSON name (for options without a property here). */
    val extra: MutableMap<String, Any?> = linkedMapOf()

    /** The request fields as a map: the properties in snake_case (null ones left out), then [extra]. */
    fun toMap(): Map<String, Any?> {
        val m = linkedMapOf<String, Any?>()
        putFields(m)
        for ((k, v) in extra) m[k] = plain(v)
        return m
    }

    /** Adds this object's non-null properties to [m]. */
    protected abstract fun putFields(m: MutableMap<String, Any?>)
}

/** Options of [IfcWriter] and [IfcWriter.create]. */
class WriterOptions(
    /** IfcProject name. */
    var project: String? = null,
    /** IfcSite name. */
    var site: String? = null,
    /** IfcBuilding name. */
    var building: String? = null,
    /** Author in the file header and owner history. */
    var author: String? = null,
    /** Organization in the file header and owner history. */
    var organization: String? = null,
    /** Application name in the owner history. */
    var application: String? = null,
    /** Application version. */
    var applicationVersion: String? = null,
    /** File timestamp (Unix seconds); now when null. */
    var timestamp: Long? = null,
    /** Seed for reproducible GlobalIds. */
    var seed: Long? = null,
    /** Stable key that gives the project the same GlobalId on every export. */
    var projectKey: String? = null,
) : RequestFields() {
    override fun putFields(m: MutableMap<String, Any?>) {
        m.opt("project", project)
        m.opt("site", site)
        m.opt("building", building)
        m.opt("author", author)
        m.opt("organization", organization)
        m.opt("application", application)
        m.opt("application_version", applicationVersion)
        m.opt("timestamp", timestamp)
        m.opt("seed", seed)
        m.opt("project_key", projectKey)
    }
}

/**
 * Fields every element accepts ([IfcBuilding.element], [IfcBuilding.box] and, through the
 * subclasses, the other building operations). Subclasses take their own fields as constructor
 * arguments; set these with `apply`, e.g. `WallOptions(external = true).apply { name = "W1" }`.
 */
open class ElementFields(
    /** Name (for a space: its number). */
    var name: String? = null,
    /** Description. */
    var description: String? = null,
    /** ObjectType. */
    var objectType: String? = null,
    /** Tag (e.g. a host id or mark). */
    var tag: String? = null,
    /** PredefinedType, e.g. "FLOOR", "SOLIDWALL". */
    var predefinedType: String? = null,
    /** LongName (spaces: the room name). */
    var longName: String? = null,
    /** GlobalId to use (22-char IFC form or a UUID). */
    var guid: String? = null,
    /** Stable host id (e.g. a Revit UniqueId) that gives the same GlobalId on every export. */
    var key: String? = null,
    /** Storey name (String) or id (Long); the last storey added when null. */
    var storey: Any? = null,
    /** Material name (String) or id (Long). */
    var material: Any? = null,
    /** Element type name (String) or id (Long, from [IfcBuilding.type]). */
    var type: Any? = null,
    /** Colour: "#RRGGBB" or "#RRGGBBAA". */
    var color: Any? = null,
    /** Placement: `mapOf("origin" to listOf(x, y, z), "x_axis" to ..., "z_axis" to ...)` or a 16-number matrix. */
    var placement: Any? = null,
    /** Geometry items from [IfcBuilding.mesh] / [IfcBuilding.extrusion]. */
    var items: List<Long>? = null,
    /** Inline extrusions: maps of profile, depth, position?, direction?, color?. */
    var extrusions: List<Map<String, Any?>>? = null,
    /** OverallHeight (doors, windows). */
    var overallHeight: Number? = null,
    /** OverallWidth (doors, windows). */
    var overallWidth: Number? = null,
    /** Property sets: set name → property name → value, e.g. `mapOf("Pset_WallCommon" to mapOf("FireRating" to "REI60"))`. */
    var psets: Map<String, Map<String, Any?>>? = null,
    /** Quantity sets: set name → quantity name → value (type from the name, or `mapOf("type" to "volume", "value" to 2.4)`). */
    var quantities: Map<String, Map<String, Any?>>? = null,
    /** Attributes only this class has, by name, e.g. `mapOf("NominalDiameter" to 0.016)`. */
    var attributes: Map<String, Any?>? = null,
) : RequestFields() {
    override fun putFields(m: MutableMap<String, Any?>) {
        m.opt("name", name)
        m.opt("description", description)
        m.opt("object_type", objectType)
        m.opt("tag", tag)
        m.opt("predefined_type", predefinedType)
        m.opt("long_name", longName)
        m.opt("guid", guid)
        m.opt("key", key)
        m.opt("storey", storey)
        m.opt("material", material)
        m.opt("type", type)
        m.opt("color", color)
        m.opt("placement", placement)
        m.opt("items", items)
        m.opt("extrusions", extrusions)
        m.opt("overall_height", overallHeight)
        m.opt("overall_width", overallWidth)
        m.opt("psets", psets)
        m.opt("quantities", quantities)
        m.opt("attributes", attributes)
    }
}

/** A door, window or bare opening in a wall ([WallOptions.openings]). */
class WallOpening(
    /** Distance along the wall from its start to the near edge of the opening. */
    var offset: Number,
    /** Opening width. */
    var width: Number,
    /** Opening height. */
    var height: Number,
    /** Sill height above the wall base: 0 (default) makes a door, more makes a window. */
    var sill: Number? = null,
    /** "door", "window" or "opening" (a bare hole); overrides the choice from [sill]. */
    var kind: String? = null,
    /** Name of the opening's door or window. */
    var name: String? = null,
    /** `false` for a bare hole, or element fields ([ElementFields] or a map) for the door / window. */
    var fill: Any? = null,
) : RequestFields() {
    override fun putFields(m: MutableMap<String, Any?>) {
        m.opt("offset", offset)
        m.opt("width", width)
        m.opt("height", height)
        m.opt("sill", sill)
        m.opt("kind", kind)
        m.opt("name", name)
        m.opt("fill", fill)
    }
}

/** Options of [IfcBuilding.wall]; the common element fields are inherited from [ElementFields]. */
class WallOptions(
    /** Base height above the storey. */
    var base: Number? = null,
    /** Pset_WallCommon.IsExternal. */
    var external: Boolean? = null,
    /** Pset_WallCommon.LoadBearing. */
    var loadBearing: Boolean? = null,
    /** Extend the wall beyond its start point (e.g. half a thickness to close a corner). */
    var extendStart: Number? = null,
    /** Extend the wall beyond its end point. */
    var extendEnd: Number? = null,
    /** Doors and windows: `listOf(WallOpening(offset = 1000, width = 900, height = 2100))`. */
    var openings: List<WallOpening>? = null,
) : ElementFields() {
    override fun putFields(m: MutableMap<String, Any?>) {
        super.putFields(m)
        m.opt("base", base)
        m.opt("external", external)
        m.opt("load_bearing", loadBearing)
        m.opt("extend_start", extendStart)
        m.opt("extend_end", extendEnd)
        m.opt("openings", openings)
    }
}

/** Options of [IfcBuilding.slab]; the common element fields are inherited from [ElementFields]. */
class SlabOptions(
    /** Rectangle [x0, y0, x1, y1]. */
    var rect: List<Number>? = null,
    /** Outline [[x, y], ...] (instead of [rect]). */
    var outline: List<List<Number>>? = null,
    /** Height of the top face above the storey (default 0). */
    var elevation: Number? = null,
    /** Holes, each an outline [[x, y], ...]. */
    var holes: List<List<List<Number>>>? = null,
    /** IFC class: "IfcSlab" (default), "IfcRoof", "IfcCovering", ... (JSON "class"). */
    var ifcClass: String? = null,
) : ElementFields() {
    override fun putFields(m: MutableMap<String, Any?>) {
        super.putFields(m)
        m.opt("rect", rect)
        m.opt("outline", outline)
        m.opt("elevation", elevation)
        m.opt("holes", holes)
        m.opt("class", ifcClass)
    }
}

/** Options of [IfcBuilding.space]: [ElementFields.name] is the room number, [ElementFields.longName] the room name. */
class SpaceOptions(
    /** Rectangle [x0, y0, x1, y1]. */
    var rect: List<Number>? = null,
    /** Outline [[x, y], ...] (instead of [rect]). */
    var outline: List<List<Number>>? = null,
    /** Base height above the storey. */
    var base: Number? = null,
) : ElementFields() {
    override fun putFields(m: MutableMap<String, Any?>) {
        super.putFields(m)
        m.opt("rect", rect)
        m.opt("outline", outline)
        m.opt("base", base)
    }
}

/** Options of [IfcBuilding.column]: [width] and [depth], or [diameter]. */
class ColumnOptions(
    /** Section width (rectangular column). */
    var width: Number? = null,
    /** Section depth (rectangular column). */
    var depth: Number? = null,
    /** Diameter (round column). */
    var diameter: Number? = null,
    /** Rotation in degrees. */
    var rotation: Number? = null,
    /** Base height above the storey. */
    var base: Number? = null,
) : ElementFields() {
    override fun putFields(m: MutableMap<String, Any?>) {
        super.putFields(m)
        m.opt("width", width)
        m.opt("depth", depth)
        m.opt("diameter", diameter)
        m.opt("rotation", rotation)
        m.opt("base", base)
    }
}

/** Options of [IfcBuilding.beam]. */
class BeamOptions(
    /** Where the axis runs in the section: "center" (default), "top" or "bottom". */
    var justify: String? = null,
) : ElementFields() {
    override fun putFields(m: MutableMap<String, Any?>) {
        super.putFields(m)
        m.opt("justify", justify)
    }
}

// ------------------------------------------------------------------ building

/**
 * The building operations shared by [IfcWriter] and [IfcEditor] (the Java [Ifcnext.Building]).
 * Lengths are in the file's units; heights (base, elevation, sill, z of beam/box) are relative to
 * the storey; an operation goes to the last storey added unless its fields name another. `fields`
 * are extra request fields (name, material, type, color, psets, storey, ...; see docs/ABI.md
 * "Writer"), null values dropped; the `options` overloads take the typed [ElementFields] classes.
 */
abstract class IfcBuilding(protected val b: Ifcnext.Building) : AutoCloseable {
    /** The JSON reply of the open request. */
    val description: String get() = b.description

    /** Any writer operation by name; returns the JSON reply. */
    fun call(op: String, fields: Map<String, Any?> = emptyMap()): String = b.call(op, fields)

    /** A building storey at [elevation]; later operations go to it. Returns its id. */
    fun storey(name: String, elevation: Number = 0, fields: Map<String, Any?> = emptyMap()): Long =
        b.storey(name, elevation.toDouble(), fields)

    /** A material; [color]: listOf(r, g, b[, a]) in 0..1. Returns its id. */
    fun material(name: String, color: List<Number>? = null, fields: Map<String, Any?> = emptyMap()): Long =
        b.material(name, color, fields)

    /** An element type, e.g. `type("IfcWallType", "WT-200")`. Returns its id. */
    fun type(ifcClass: String, name: String? = null, fields: Map<String, Any?> = emptyMap()): Long =
        b.type(ifcClass, name, fields)

    /** A triangle mesh (flat x,y,z list, 0-based triangle indices); returns the geometry item. */
    fun mesh(positions: List<Number>, indices: List<Int>, color: List<Number>? = null): Long =
        b.mesh(positions.doubles(), indices.toIntArray(), color)

    /** An extruded profile; [fields]: position, direction, color. Returns the geometry item. */
    fun extrusion(profile: Map<String, Any?>, depth: Number, fields: Map<String, Any?> = emptyMap()): Long =
        b.extrusion(profile, depth.toDouble(), fields)

    /** Any element in world coordinates (items, extrusions, meshes, placement, openings, ...). */
    fun element(ifcClass: String, fields: Map<String, Any?> = emptyMap()): ElementResult = b.element(ifcClass, fields)

    /** Any element in world coordinates, with typed fields. */
    fun element(ifcClass: String, options: ElementFields): ElementResult = element(ifcClass, options.toMap())

    /** Cuts an opening into [host] (geometry as for [element]); field "fill": an element id or request. */
    fun opening(host: Long, fields: Map<String, Any?> = emptyMap()): OpeningRef = b.opening(host, fields)

    /** A property set ([properties]) or quantity set ([quantities]) on [element]; returns its id. */
    fun pset(
        element: Long,
        name: String,
        properties: Map<String, Any?>? = null,
        quantities: Map<String, Any?>? = null,
    ): Long = b.pset(element, name, properties, quantities)

    /** A straight wall; field "openings" = listOf(mapOf("offset" to .., "width" to .., "height" to .., "sill" to ..)). */
    fun wall(
        start: List<Number>,
        end: List<Number>,
        thickness: Number,
        height: Number,
        fields: Map<String, Any?> = emptyMap(),
    ): ElementResult = b.wall(start.doubles(), end.doubles(), thickness.toDouble(), height.toDouble(), fields)

    /** A straight wall with typed options (openings, external, ...). */
    fun wall(start: List<Number>, end: List<Number>, thickness: Number, height: Number, options: WallOptions): ElementResult =
        wall(start, end, thickness, height, options.toMap())

    /** A slab from [rect] = [x0, y0, x1, y1] (or field "outline"); field "class" for IfcRoof, ... */
    fun slab(thickness: Number, rect: List<Number>? = null, fields: Map<String, Any?> = emptyMap()): ElementResult =
        b.slab(thickness.toDouble(), rect.doublesOrNull(), fields)

    /** A slab with typed options (rect or outline, elevation, holes, class, ...). */
    fun slab(thickness: Number, options: SlabOptions): ElementResult = slab(thickness, null, options.toMap())

    /** A space from [rect] = [x0, y0, x1, y1] (or field "outline"). */
    fun space(height: Number, rect: List<Number>? = null, fields: Map<String, Any?> = emptyMap()): ElementResult =
        b.space(height.toDouble(), rect.doublesOrNull(), fields)

    /** A space with typed options (rect or outline, base, name = number, longName = room name). */
    fun space(height: Number, options: SpaceOptions): ElementResult = space(height, null, options.toMap())

    /** A column at [at] = [x, y]; fields "width"/"depth" (rectangle) or "diameter"; "rotation" in degrees. */
    fun column(at: List<Number>, height: Number, fields: Map<String, Any?> = emptyMap()): ElementResult =
        b.column(at.doubles(), height.toDouble(), fields)

    /** A column with typed options. */
    fun column(at: List<Number>, height: Number, options: ColumnOptions): ElementResult =
        column(at, height, options.toMap())

    /** A beam between two [x, y, z] points; field "justify". */
    fun beam(
        start: List<Number>,
        end: List<Number>,
        width: Number,
        height: Number,
        fields: Map<String, Any?> = emptyMap(),
    ): ElementResult = b.beam(start.doubles(), end.doubles(), width.toDouble(), height.toDouble(), fields)

    /** A beam with typed options. */
    fun beam(start: List<Number>, end: List<Number>, width: Number, height: Number, options: BeamOptions): ElementResult =
        beam(start, end, width, height, options.toMap())

    /** A box-shaped element (furniture, equipment, ...) from its [min] and [max] corners. */
    fun box(ifcClass: String, min: List<Number>, max: List<Number>, fields: Map<String, Any?> = emptyMap()): ElementResult =
        b.box(ifcClass, min.doubles(), max.doubles(), fields)

    /** A box-shaped element with typed fields. */
    fun box(ifcClass: String, min: List<Number>, max: List<Number>, options: ElementFields): ElementResult =
        box(ifcClass, min, max, options.toMap())

    /**
     * Frees the handle (a writer finishes its file first and throws [IfcException] if that fails;
     * the handle is freed anyway). Idempotent. Prefer `use { }`; a handle that is never closed is
     * freed by a Cleaner when garbage-collected (a writer's errors are then lost).
     */
    override fun close() = b.close()
}

/**
 * Creates an IFC file (the Java [Ifcnext.Writer]). Every method writes at once; [finish] (or
 * [close], e.g. the end of `use` / [writer]) completes the file. Lengths are in `units`.
 */
class IfcWriter(
    path: String,
    schema: String = "IFC4",
    units: String = "m",
    options: Map<String, Any?> = emptyMap(),
) : IfcBuilding(Ifcnext.Writer(path, schema, units, options)) {
    /** Creates the file with typed [options] (project, site, author, ...). */
    constructor(path: String, options: WriterOptions, schema: String = "IFC4", units: String = "m") :
        this(path, schema, units, options.toMap())

    /** The Java writer. */
    val w: Ifcnext.Writer get() = b as Ifcnext.Writer

    /** Completes the file; returns what was written. Cached. */
    fun finish(): WriteSummary = w.finish()

    /** Frees the writer without finishing it: no file appears at the path (unless [finish] succeeded). */
    fun abort() = w.abort()

    companion object {
        /**
         * Write a whole file in one call: [ops] like mapOf("op" to "wall", ...), [options] the
         * writer options. The file appears only if every operation succeeded, else throws
         * [IfcException] ("bad_request", "ops[i] (op): ...").
         */
        fun create(path: String, ops: List<Map<String, Any?>>, options: Map<String, Any?> = emptyMap()): CreateResult =
            Ifcnext.create(path, ops, options)

        /** Write a whole file in one call, with typed writer [options]. */
        fun create(path: String, ops: List<Map<String, Any?>>, options: WriterOptions): CreateResult =
            Ifcnext.create(path, ops, options.toMap())
    }
}

/**
 * Write an IFC file: `writer("flat.ifc", units = "mm") { storey("Level 1"); wall(...) }`; returns the summary.
 * When [block] throws, the writer is freed without finishing (no partial file appears) and the
 * exception propagates.
 */
fun writer(
    path: String,
    schema: String = "IFC4",
    units: String = "m",
    options: Map<String, Any?> = emptyMap(),
    block: IfcWriter.() -> Unit,
): WriteSummary {
    val w = IfcWriter(path, schema, units, options)
    try {
        w.block()
    } catch (t: Throwable) {
        w.abort()
        throw t
    }
    return w.use { it.finish() }
}

/**
 * Edits an existing IFC file (the Java [Ifcnext.Editor]): change attributes, properties and
 * quantities, delete elements, add new ones with the building operations (storey-local
 * coordinates, in the file's units). Nothing is written until [save]. Elements are ids (Long) or
 * GlobalIds (String); a null value clears an attribute or removes a property.
 */
class IfcEditor(path: String) : IfcBuilding(Ifcnext.Editor(path)) {
    /** The Java editor. */
    val e: Ifcnext.Editor get() = b as Ifcnext.Editor

    /** One attribute (Name, Description, ObjectType, Tag, PredefinedType, ... or an index); null clears it. */
    fun setAttribute(id: Long, attribute: String, value: Any?): AttributeResult = e.setAttribute(id, attribute, value)

    /** Several attributes at once. */
    fun setAttributes(id: Long, attributes: Map<String, Any?>): AttributeResult = e.setAttributes(id, attributes)

    /** One property of [element] in [pset] (the set is created when missing); null removes it. */
    fun setProperty(element: Any, pset: String, name: String, value: Any?): PropertySetResult =
        e.setProperty(element, pset, name, value)

    /** Several properties of one set. */
    fun setProperties(element: Any, pset: String, properties: Map<String, Any?>): PropertySetResult =
        e.setProperties(element, pset, properties)

    /** One quantity; [kind]: length, area, volume, count, weight, time; null infers it from the name. */
    fun setQuantity(element: Any, qto: String, name: String, value: Number, kind: String? = null): PropertySetResult =
        e.setQuantity(element, qto, name, value.toDouble(), kind)

    /** Several quantities: name → number or mapOf("type" to .., "value" to ..). */
    fun setQuantities(element: Any, qto: String, quantities: Map<String, Any?>): PropertySetResult =
        e.setQuantities(element, qto, quantities)

    /** Deletes elements (ids or GlobalIds) with what only they use (openings, fillings, placements, ...). */
    fun delete(vararg ids: Any): DeleteResult = e.delete(*ids)

    /** The current (edited) records as a JSON array; deleted ids are null. See [getEntity]. */
    fun get(vararg ids: Long): String = e.get(*ids)

    /** One entity as currently edited, or null when it does not exist (or was deleted). */
    fun getEntity(id: Long): EntityRecord? = e.getEntity(id)

    /** The editor's state: the file, entity counts, what changed, the next id. */
    fun status(): EditorStatus = e.status()

    /** Writes the edits to [path] (null: in place, atomically); an existing path needs [overwrite]. */
    fun save(path: String? = null, overwrite: Boolean = false): SaveResult = e.save(path, overwrite)

    companion object {
        /**
         * Edit a file in one call: [ops] run in order and are saved to [output] (null: in place)
         * only if all succeed, else throws [IfcException] ("ops[i] (op): ...").
         */
        fun edit(path: String, ops: List<Map<String, Any?>>, output: String? = null, overwrite: Boolean = false): EditResult =
            Ifcnext.edit(path, ops, output, overwrite)
    }
}

/** Edit an IFC file: `editor("flat.ifc") { setProperty(...); save() }`; returns the block's result. */
fun <T> editor(path: String, block: IfcEditor.() -> T): T = IfcEditor(path).use { it.block() }

/** The first integer field [key] of a JSON text, e.g. jsonLong(summary.json(), "elements"). */
fun jsonLong(json: String, key: String): Long = Ifcnext.jsonLong(json, key)
