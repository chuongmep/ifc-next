// ifcnext for Swift over the frozen C ABI.
//
//   let m = try Model(path: "model.ifc")
//   let info = try m.info()
//   print(info.schema ?? "", info.entities, try m.count(types: ["IfcWall"]))
//   for item in try m.elements(types: ["IfcWall"], select: ["guid", "name", "storey"]) {
//       let wall = try item.get()
//       print(wall.guid ?? "", wall.name ?? "", wall.storey ?? "")
//   }
//
// Writing a file:
//
//   let w = try Writer(path: "flat.ifc", units: "mm")
//   try w.storey("Level 1", elevation: 0)
//   try w.wall(start: [0, 0], end: [6000, 0], thickness: 200, height: 3000,
//              options: WallOptions(external: true,
//                                   openings: [WallOpening(offset: 1000, width: 900, height: 2100)]))
//   try w.slab(thickness: 200, options: SlabOptions(rect: [0, 0, 6000, 4000]))
//   let summary = try w.finish()   // or try w.close(): finishes, throws if that fails
//
// or in one call: try Ifcnext.create(path: "flat.ifc", ops: [["op": "storey", "name": "L1"], ...]).
//
// Editing a file (nothing is written until save; no path = in place, atomically):
//
//   let e = try Editor(path: "flat.ifc")
//   try e.setProperty(slabID, pset: "Pset_SlabCommon", "IsExternal", true)
//   try e.delete([wallID])
//   try e.save("flat-edited.ifc")
//
// or in one call: try Ifcnext.edit(path: "flat.ifc", ops: [["op": "set_property", ...]]).
//
// Clash detection, on one model or on several files together:
//
//   let r = try m.clash(tests: [["kind": "hard"]])
//   let both = try Ifcnext.clash(models: ["arch.ifc", ["path": "mep.ifc", "name": "mep"]],
//                                tests: [["kind": "clearance", "tolerance": 0.05]])
//   for c in both.tests[0].clashes { print(c.key, c.distance) }
//
// Replies are typed structs (ModelInfo, ElementRecord, ElementResult, ...) that keep the
// decoded JSON in `raw` and still answer `reply["field"]`. Options are typed structs
// (WallOptions, SlabOptions, ...) or plain `[String: Any]` request fields. Every feature
// is a JSON op: handle.call(op, args) / handle.stream(op, args).
import CIfcnext
import Foundation

/// An error from the library, with a machine-readable `code` ("bad_request", "io", "ifc", "exists", ...).
public struct IfcError: Error, CustomStringConvertible {
    /// Machine-readable error code, e.g. "bad_request", "io", "ifc", "exists", "closed".
    public let code: String
    /// Human-readable message.
    public let message: String
    /// "code: message".
    public var description: String { "\(code): \(message)" }
}

let abiVersion: UInt32 = 1

func take(_ b: ifcnext_bytes) -> Data {
    let d = (b.ptr != nil && b.len > 0) ? Data(bytes: b.ptr!, count: b.len) : Data()
    ifcnext_free(b)
    return d
}

func check(_ status: Int32, _ json: Data) throws -> Any? {
    let doc = json.isEmpty ? nil : try JSONSerialization.jsonObject(with: json, options: [.fragmentsAllowed])
    if status < 0 {
        let e = (doc as? [String: Any])?["error"] as? [String: Any]
        throw IfcError(code: e?["code"] as? String ?? (status == -2 ? "panic" : "error"),
                       message: e?["message"] as? String ?? "status \(status)")
    }
    return doc
}

func request(_ op: String, _ args: [String: Any?]) throws -> String {
    var r: [String: Any] = ["op": op]
    for (k, v) in args { if let v = v { r[k] = v } }
    // checked first: JSONSerialization.data ends the app on such a value (an Objective-C
    // exception, which Swift cannot catch)
    guard JSONSerialization.isValidJSONObject(r) else {
        throw IfcError(code: "bad_request",
                       message: "\(op): a value cannot be written as JSON (NaN, infinity, a Date, an optional in an array)")
    }
    return String(decoding: try JSONSerialization.data(withJSONObject: r), as: UTF8.self)
}

func ensureABI() throws {
    let v = ifcnext_abi_version()
    if v != abiVersion { throw IfcError(code: "abi", message: "library ABI \(v), binding expects \(abiVersion)") }
}

/// A native pointer shared by threads (the model of .NET's SafeHandle): every call runs in
/// `use`, counted as in flight; `close()` only marks it closed, and the native release runs
/// when the last call in flight returns, so closing on one thread never frees the object
/// under a call on another. After `close()`, `use` returns nil.
final class NativeRef {
    private let lock = NSLock()
    private var ptr: OpaquePointer?
    private var busy = 0
    private var closed = false
    private let free: (OpaquePointer) -> Void

    init(_ ptr: OpaquePointer?, _ free: @escaping (OpaquePointer) -> Void) {
        self.ptr = ptr
        self.free = free
    }

    var isClosed: Bool {
        lock.lock()
        defer { lock.unlock() }
        return closed || ptr == nil
    }

    /// Runs `body` with the pointer, counted as a call in flight; nil once closed.
    func use<T>(_ body: (OpaquePointer) throws -> T) rethrows -> T? {
        lock.lock()
        guard !closed, let p = ptr else {
            lock.unlock()
            return nil
        }
        busy += 1
        lock.unlock()
        defer { done() }
        return try body(p)
    }

    private func done() {
        lock.lock()
        busy -= 1
        let p = takeIfIdle()
        lock.unlock()
        if let p = p { free(p) }
    }

    /// Marks it closed; frees it now unless a call is in flight. Idempotent.
    func close() {
        lock.lock()
        if closed {
            lock.unlock()
            return
        }
        closed = true
        let p = takeIfIdle()
        lock.unlock()
        if let p = p { free(p) }
    }

    private func takeIfIdle() -> OpaquePointer? {
        guard closed, busy == 0, let p = ptr else { return nil }
        ptr = nil
        return p
    }
}

/// Any ABI object (model, writer, editor). Its methods may be called from several threads,
/// and `close()` may run while other calls are in flight (the last of them frees it).
public class Handle {
    var ref = NativeRef(nil) { _ in }
    /// The JSON reply of the open operation (e.g. `["kind": "editor", ...]`); for a model read
    /// from bytes, the reply of its last step.
    public internal(set) var description: Any?

    init(_ op: String, _ args: [String: Any?]) throws {
        try ensureABI()
        var j = ifcnext_bytes(ptr: nil, len: 0)
        var out: OpaquePointer?
        let st = ifcnext_new(try request(op, args), &out, &j)
        description = try check(st, take(j))
        ref = NativeRef(out) { ifcnext_close($0) }
    }

    deinit { release() }

    /// Frees the native object once (when no call is in flight); later calls do nothing.
    final func release() { ref.close() }

    /// Releases the object; safe to call twice. Later operations throw "closed".
    /// `Model` and `Editor` override it as non-throwing; `Writer.close()` throws when
    /// finishing the file fails. A handle that is never closed is released by `deinit`.
    public func close() throws { release() }

    /// Whether `close()` was called.
    public var isClosed: Bool { ref.isClosed }

    /// Runs `body` with the native pointer, counted as a call in flight.
    func withLive<T>(_ body: (OpaquePointer) throws -> T) throws -> T {
        guard let r = try ref.use(body) else { throw IfcError(code: "closed", message: "handle is closed") }
        return r
    }

    /// One operation by name: (decoded JSON reply, binary side buffer). `input` is an optional binary payload.
    public func callRaw(_ op: String, _ args: [String: Any?] = [:], input: Data = Data()) throws -> (Any?, Data) {
        try withLive { try Ifcnext.callRaw($0, op, args, input) }
    }

    /// One operation by name (see docs/ABI.md); returns the decoded JSON reply.
    public func call(_ op: String, _ args: [String: Any?] = [:]) throws -> Any? { try callRaw(op, args).0 }

    /// A streaming operation by name; request errors are thrown here, eagerly.
    public func stream(_ op: String, _ args: [String: Any?] = [:]) throws -> Records {
        var j = ifcnext_bytes(ptr: nil, len: 0)
        var s: OpaquePointer?
        let req = try request(op, args)
        let st = try withLive { ifcnext_stream($0, req, nil, 0, &s, &j) }
        _ = try check(st, take(j))
        return Records(s!)
    }
}

func callRaw(_ h: OpaquePointer?, _ op: String, _ args: [String: Any?], _ input: Data) throws -> (Any?, Data) {
    var j = ifcnext_bytes(ptr: nil, len: 0), b = ifcnext_bytes(ptr: nil, len: 0)
    let req = try request(op, args)
    let st: Int32 = input.withUnsafeBytes { (p: UnsafeRawBufferPointer) in
        ifcnext_call(h, req, p.bindMemory(to: UInt8.self).baseAddress, input.count, &j, &b)
    }
    let json = take(j), bin = take(b)
    return (try check(st, json), bin)
}

/// Iterates a stream of raw JSON records. Each element is a Result so errors mid-stream surface per record.
/// `close()` may be called from another thread (iteration then ends).
public final class Records: Sequence, IteratorProtocol {
    let ref: NativeRef
    init(_ s: OpaquePointer) { ref = NativeRef(s) { ifcnext_stream_close($0) } }
    deinit { close() }

    /// The next record, a mid-stream error, or nil at the end.
    public func next() -> Result<Any, Error>? {
        var j = ifcnext_bytes(ptr: nil, len: 0), b = ifcnext_bytes(ptr: nil, len: 0)
        guard let st = ref.use({ ifcnext_next($0, &j, &b) }) else { return nil } // closed: the end
        let json = take(j)
        _ = take(b)
        if st == 1 { close(); return nil }
        do {
            return .success(try check(st, json) ?? NSNull())
        } catch {
            close()
            return .failure(error)
        }
    }

    /// Stops the stream early; safe to call twice, and from another thread.
    public func close() { ref.close() }
}

/// Iterates a stream of typed records (`ElementRecord`, `EntityRecord`). Each element is a
/// Result so errors mid-stream surface per record: `let rec = try item.get()`.
public final class TypedRecords<Record>: Sequence, IteratorProtocol {
    let records: Records
    let wrap: ([String: Any]) -> Record
    init(_ records: Records, _ wrap: @escaping ([String: Any]) -> Record) {
        self.records = records
        self.wrap = wrap
    }

    /// The next record, a mid-stream error, or nil at the end.
    public func next() -> Result<Record, Error>? {
        guard let r = records.next() else { return nil }
        let wrap = self.wrap
        return r.map { wrap($0 as? [String: Any] ?? [:]) }
    }

    /// Stops the stream early; safe to call twice.
    public func close() { records.close() }
}

/// A read-only IFC model.
public final class Model: Handle {
    /// Opens an IFC file (STEP, `.ifc`, or `.ifc.gz`). Throws `IfcError` when it cannot be read.
    public init(path: String) throws { try super.init("open", ["path": path]) }

    init(loadingSize size: Int?, name: String?) throws { try super.init("open.stream", ["size": size, "name": name]) }

    /// Opens an IFC model from pieces of the file, in order (plain or gzip): chunks of a
    /// download (`URLSession`, an S3 or Azure Blob SDK, ...), a socket, ... Only the engine keeps
    /// the bytes. `size`: bytes expected (e.g. Content-Length), so memory is reserved once.
    /// `name`: what `description`'s "path" shows (e.g. the object's URL).
    public static func open<S: Sequence>(pieces: S, size: Int? = nil, name: String? = nil) throws -> Model where S.Element == Data {
        let m = try Model(loadingSize: size, name: name)
        do {
            for piece in pieces where !piece.isEmpty { _ = try m.callRaw("append", input: piece) }
            m.description = try m.call("finish")
            return m
        } catch {
            m.close()
            throw error
        }
    }

    /// Opens an IFC model held in memory (plain or gzip), with no file on disk.
    public static func open(bytes: Data, name: String? = nil) throws -> Model {
        try open(pieces: [bytes], size: bytes.count, name: name)
    }

    /// Opens an IFC model from an `InputStream`, read 1 MB at a time (plain or gzip). The stream
    /// is opened if needed and read to its end.
    public static func open(stream: InputStream, size: Int? = nil, name: String? = nil) throws -> Model {
        if stream.streamStatus == .notOpen { stream.open() }
        var failed: Error?
        let pieces = AnySequence<Data> {
            var buf = [UInt8](repeating: 0, count: 1 << 20)
            return AnyIterator<Data> {
                let n = stream.read(&buf, maxLength: buf.count)
                if n < 0 { failed = stream.streamError ?? IfcError(code: "io", message: "reading the stream failed") }
                return n > 0 ? Data(buf[0..<n]) : nil
            }
        }
        let m = try open(pieces: pieces, size: size, name: name)
        if let e = failed {
            m.close()
            throw IfcError(code: "io", message: "reading the stream failed: \(e)")
        }
        return m
    }

    /// Releases the model; safe to call twice. Later operations throw "closed".
    public override func close() { release() }

    /// Schema, entity count, file size and the number of entities of each IFC type.
    public func info() throws -> ModelInfo { try ModelInfo(raw: call("info") as? [String: Any] ?? [:]) }

    /// Counts elements; answered from the index when there are no filters.
    /// - Parameters:
    ///   - types: IFC classes, e.g. `["IfcWall", "IfcDoor"]` (case-insensitive, subtypes not included).
    ///   - filters: Filters, all must match: `"Pset_WallCommon.IsExternal=true"`,
    ///     `"Qto_WallBaseQuantities.NetVolume>2.5"`, `"storey=Level 1"`, `"Pset_DoorCommon.FireRating?"` (exists).
    public func count(types: [String]? = nil, where filters: [String]? = nil) throws -> Int {
        let r = try call("count", ["types": types, "where": filters]) as? [String: Any]
        return (r?["count"] as? NSNumber)?.intValue ?? 0
    }

    /// Raw entity records by STEP id (`#12` is 12); a missing id gives NSNull.
    /// See `getEntity(_:)` for a typed record.
    public func get(_ ids: [Int]) throws -> [Any] { try call("get", ["ids": ids]) as? [Any] ?? [] }

    /// One entity by STEP id (`#12` is 12), or nil when there is none.
    public func getEntity(_ id: Int64) throws -> EntityRecord? {
        let r = try call("get", ["ids": [id]]) as? [Any]
        guard let o = r?.first as? [String: Any] else { return nil }
        return EntityRecord(raw: o)
    }

    /// Elements (products with a GlobalId) as a lazy sequence; nothing is held in memory.
    /// Each item is a Result: `let rec = try item.get()`. Request errors are thrown here, eagerly.
    /// - Parameters:
    ///   - types: IFC classes, e.g. `["IfcWall"]`; all elements when nil.
    ///   - filters: Filters, as for `count(types:where:)`.
    ///   - select: Fields to return: `id`, `guid`, `type`, `name`, `storey`, `container`, `props`,
    ///     or one property as `"Pset.Name"` (read it with `ElementRecord.value(_:)`).
    ///   - limit: Stop after this many records.
    public func elements(types: [String]? = nil, where filters: [String]? = nil,
                         select: [String]? = nil, limit: Int? = nil) throws -> TypedRecords<ElementRecord> {
        let s = try stream("elements", ["types": types, "where": filters, "select": select, "limit": limit])
        return TypedRecords(s) { ElementRecord(raw: $0) }
    }

    /// Every entity of one IFC type (or all), as a lazy sequence of raw STEP records.
    /// - Parameter type: An IFC type such as `"IfcCartesianPoint"`; every entity when nil.
    public func entities(type: String? = nil) throws -> TypedRecords<EntityRecord> {
        let s = try stream("entities", ["type": type])
        return TypedRecords(s) { EntityRecord(raw: $0) }
    }

    /// Counts (and sums) elements grouped by fields, like SQL `GROUP BY`.
    /// - Parameters:
    ///   - by: Grouping fields: `storey`, `type`, `name`, or a property `"Pset.Name"`.
    ///   - types: IFC classes to include.
    ///   - filters: Filters, as for `count(types:where:)`.
    ///   - sum: Numeric properties to add up per group, e.g. `"Qto_WallBaseQuantities.NetVolume"`.
    public func group(by: [String], types: [String]? = nil, where filters: [String]? = nil,
                      sum: [String]? = nil) throws -> GroupResult {
        let r = try call("group", ["by": by, "types": types, "where": filters, "sum": sum])
        return GroupResult(raw: r as? [String: Any] ?? [:])
    }

    /// The spatial structure: project, site, building, storeys, spaces and the elements in them.
    /// One root per IfcProject; each object appears once.
    public func tree() throws -> [TreeNode] {
        let r = try call("tree", [:])
        return jArray(r).map { TreeNode(raw: $0 as? [String: Any] ?? [:]) }
    }

    /// The project's units, and the unit of each property field that has one (the unit named
    /// on the property, else the project's unit of the value's kind).
    /// - Parameter fields: `"Pset.Property"` names, as for `elements(select:)`.
    public func units(_ fields: [String] = []) throws -> UnitsResult {
        let r = try call("units", ["fields": fields])
        return UnitsResult(raw: r as? [String: Any] ?? [:])
    }

    /// Runs clash tests on this model alone (`clash(models:tests:)` checks several files together).
    /// - Parameters:
    ///   - tests: The tests, e.g. `[["kind": "hard"], ["kind": "clearance", "tolerance": 0.05]]`;
    ///     each is `["kind": "hard"|"clearance"|"duplicate", "tolerance"?, "a"?, "b"?, "ignore"?, "limit"?, "name"?]`.
    ///   - name: The model's name in the report; nil: the file name without `.ifc`.
    public func clash(tests: [[String: Any]], name: String? = nil) throws -> ClashReport {
        let r = try call("clash", ["tests": tests, "name": name])
        return ClashReport(raw: r as? [String: Any] ?? [:])
    }

    /// Converts this model to another format, written to `output` (its extension gives the format
    /// unless `options` has "format"): tables (.csv .tsv .json .ndjson .xlsx .sqlite .parquet .duckdb),
    /// a Primavera P6 schedule (.xer) or 3D (.obj .stl .glb .gltf .usda). The file appears only when complete.
    /// - Parameters:
    ///   - output: The file to write.
    ///   - options: The JSON fields of docs/ABI.md, "convert" (types, where, tables, wide, select,
    ///     overwrite, activities, y_up, center, ...).
    /// - Throws: `IfcError` "exists" when the file exists and overwrite is off; "bad_request" for a bad
    ///   option or a model the format cannot hold (XER without tasks, ...).
    public func convert(_ output: String, options: [String: Any] = [:]) throws -> ConvertReport {
        var args = convertArgs(options)
        args["output"] = output
        return try ConvertReport(raw: call("convert", args) as? [String: Any] ?? [:])
    }

    /// Converts this model to bytes in memory (every format but obj and duckdb; a GLB is never split
    /// and a glTF embeds its buffer). Returns the bytes and their report.
    public func convertBytes(_ format: String, options: [String: Any] = [:]) throws -> (data: Data, report: ConvertReport) {
        var args = convertArgs(options)
        args.removeValue(forKey: "output")
        args["format"] = format
        let (js, bin) = try callRaw("convert", args)
        return (bin, ConvertReport(raw: js as? [String: Any] ?? [:]))
    }

    /// Checks this model's data against rules. A rule is a formula over an element's attributes,
    /// properties and relations, with regular expressions; a missing value is null, and a check
    /// that reads null counts as "missing", not as passed.
    /// - Parameters:
    ///   - rules: A list of rules (strings `"TYPES: FORMULA"` or dictionaries with types, where, if,
    ///     check, message, severity, id, name), a rule set `["name": ..., "rules": [...]]`, or text
    ///     (JSON, an IDS file, a CSV check table, or one formula per line).
    ///   - options: The JSON fields of docs/ABI.md, "validate" (max_failures, values, ids, only,
    ///     severity, format "json", "csv" or "text": then the report has only `ok` and `text`).
    /// - Throws: `IfcError` "bad_request" for a rule that does not compile.
    public func validate(_ rules: Any, options: [String: Any] = [:]) throws -> ValidationReport {
        var args = convertArgs(options)
        args["rules"] = rules
        return try ValidationReport(raw: call("validate", args) as? [String: Any] ?? [:])
    }

    /// The value of a formula on each element (or once, for a model formula); try a formula
    /// before writing a rule. One value per element: id, type, name, and value or error.
    /// - Throws: `IfcError` "bad_request" for a formula that does not compile.
    public func evaluate(_ formula: String, types: [String]? = nil, where filters: [String]? = nil, limit: Int? = nil) throws -> [FormulaValue] {
        let r = try call("evaluate", ["formula": formula, "types": types, "where": filters, "limit": limit]) as? [String: Any] ?? [:]
        return jArray(r["values"]).map { FormulaValue(raw: $0 as? [String: Any] ?? [:]) }
    }
}

/// A stateless operation by name, e.g. `try call("version")`; returns the decoded JSON reply.
public func call(_ op: String, _ args: [String: Any?] = [:]) throws -> Any? {
    try ensureABI()
    return try callRaw(nil, op, args, Data()).0
}

/// ABI and library version, and every operation this library offers.
public func version() throws -> VersionInfo {
    try VersionInfo(raw: call("version") as? [String: Any] ?? [:])
}

/// Changes where the library's log records go, for the whole process; with no argument it
/// only reports. An argument left nil keeps its value; `stopLogFile()` stops writing to a file.
/// The environment variables `IFCNEXT_LOG` and `IFCNEXT_LOG_FILE` set the same at start-up.
/// - Parameters:
///   - level: "off", "error", "warn", "info", "debug" or "trace".
///   - file: A file to append the records to.
///   - stderr: Print the records on stderr.
/// - Returns: Where log records go now.
/// - Throws: `IfcError` "bad_request" for a bad level; "io" when the file cannot be opened (nothing changes).
public func setLog(level: String? = nil, file: String? = nil, stderr: Bool? = nil) throws -> LogConfig {
    try LogConfig(raw: call("log", ["level": level, "file": file, "stderr": stderr]) as? [String: Any] ?? [:])
}

/// Stops writing log records to a file (the level and stderr output are unchanged).
/// - Returns: Where log records go now.
public func stopLogFile() throws -> LogConfig {
    try LogConfig(raw: call("log", ["file": NSNull()]) as? [String: Any] ?? [:])
}

/// The log records after sequence number `since`, oldest first (the last 500 are kept).
/// To follow the log, pass the `seq` of the last record seen (or `LogConfig.seq`).
/// - Parameter since: A record's sequence number; 0 returns every record kept.
public func logRecords(since: Int64 = 0) throws -> [LogRecord] {
    let r = try call("log", ["since": since]) as? [String: Any] ?? [:]
    return jArray(r["records"]).compactMap { ($0 as? [String: Any]).map { LogRecord(raw: $0) } }
}

/// The diagnostics report: version, platform, build, log configuration, names of the
/// environment variables set, the last log records and the last error. Attach it to bug
/// reports: it contains no model contents or secrets.
/// - Parameter recent: How many of the last log records to include (nil: 200; at most 500).
public func diagnostics(recent: Int? = nil) throws -> DiagnosticsReport {
    try DiagnosticsReport(raw: call("diagnostics", ["recent": recent]) as? [String: Any] ?? [:])
}

func replyID(_ r: [String: Any], _ key: String) throws -> Int64 {
    guard let n = r[key] as? NSNumber else {
        throw IfcError(code: "bad_reply", message: "\(key) is not a number")
    }
    return n.int64Value
}

/// The building operations shared by `Writer` and `Editor` (storey, wall, slab, ...). Lengths
/// are in the file's units; heights (base, elevation, sill, z of beam/box) are relative to the
/// storey; an operation goes to the last storey added unless its options name another.
/// Options are typed structs (`WallOptions`, `SlabOptions`, ...) passed as `options:`, or
/// `fields:` dictionaries of request fields (name, material, type, color, psets, quantities,
/// storey, key, ...; see docs/ABI.md), merged on top of the fixed arguments.
public class Building: Handle {
    /// Any writer operation by name with its request fields; returns the decoded JSON reply.
    public func call(_ op: String, fields: [String: Any]) throws -> [String: Any] {
        try send(op, [:], fields)
    }

    func send(_ op: String, _ fixed: [String: Any?], _ fields: [String: Any]) throws -> [String: Any] {
        var a = fixed
        for (k, v) in fields { a.updateValue(v, forKey: k) }
        return try call(op, a) as? [String: Any] ?? [:]
    }

    /// A storey (IfcBuildingStorey); the same name returns the existing one.
    /// - Parameters:
    ///   - name: Storey name, e.g. "Level 1".
    ///   - elevation: Elevation of its floor.
    ///   - fields: Extra fields: long_name, guid, key, psets.
    /// - Returns: The storey id.
    @discardableResult
    public func storey(_ name: String, elevation: Double = 0, fields: [String: Any] = [:]) throws -> Int64 {
        try replyID(send("storey", ["name": name, "elevation": elevation], fields), "id")
    }

    /// A material; the same name returns the existing one.
    /// - Parameters:
    ///   - name: Material name, e.g. "Concrete".
    ///   - color: A name, "#rrggbb" or [r, g, b].
    ///   - fields: Extra fields: category.
    /// - Returns: The material id.
    @discardableResult
    public func material(_ name: String, color: Any? = nil, fields: [String: Any] = [:]) throws -> Int64 {
        try replyID(send("material", ["name": name, "color": color], fields), "id")
    }

    /// An element type (`IfcWallType`, `IfcDoorType`, ...) that elements can reference by id or name.
    /// - Parameters:
    ///   - ifcClass: "IfcWall" or "IfcWallType".
    ///   - name: Type name.
    ///   - fields: Extra fields: predefined_type, element_type, tag, material, psets, guid, key.
    /// - Returns: The type id.
    @discardableResult
    public func type(_ ifcClass: String, name: String? = nil, fields: [String: Any] = [:]) throws -> Int64 {
        try replyID(send("type", ["class": ifcClass, "name": name], fields), "id")
    }

    /// A triangle mesh that elements can use as geometry (`ElementFields.items`).
    /// - Parameters:
    ///   - positions: Flat x,y,z coordinates.
    ///   - indices: 0-based triangle indices, three per triangle.
    ///   - color: A name, "#rrggbb" or [r, g, b].
    /// - Returns: The geometry item id.
    @discardableResult
    public func mesh(positions: [Double], indices: [Int], color: Any? = nil) throws -> Int64 {
        try replyID(send("mesh", ["positions": positions, "indices": indices, "color": color], [:]), "item")
    }

    /// An extruded profile that elements can use as geometry.
    /// - Parameters:
    ///   - profile: `["type": "rectangle", "x": 1, "y": 2]`, `["type": "circle", "radius": 0.2]`
    ///     or `["type": "polygon", "points": [[0, 0], ...]]`.
    ///   - depth: Extrusion length.
    ///   - fields: Extra fields: position, direction, color.
    /// - Returns: The geometry item id.
    @discardableResult
    public func extrusion(profile: [String: Any], depth: Double, fields: [String: Any] = [:]) throws -> Int64 {
        try replyID(send("extrusion", ["profile": profile, "depth": depth], fields), "item")
    }

    /// Any element in world coordinates (items, extrusions, meshes, placement, openings, ...).
    /// - Parameters:
    ///   - ifcClass: IFC class, e.g. "IfcWall", "IfcFurniture"; unknown classes become
    ///     IfcBuildingElementProxy with a warning.
    ///   - fields: Request fields (see `ElementFields` for the names).
    @discardableResult
    public func element(_ ifcClass: String, fields: [String: Any] = [:]) throws -> ElementResult {
        try ElementResult(raw: send("element", ["class": ifcClass], fields))
    }

    /// Any element in world coordinates, with typed options.
    /// - Parameters:
    ///   - ifcClass: IFC class, e.g. "IfcWall", "IfcFurniture".
    ///   - options: Name, storey, material, items, extrusions, psets, ...
    @discardableResult
    public func element(_ ifcClass: String, options: ElementFields) throws -> ElementResult {
        try element(ifcClass, fields: options.fields)
    }

    /// Cuts an opening into `host`; `fields["fill"]` is an element id or an element request
    /// (a door or window created and placed in the opening).
    /// - Returns: The opening's id and its fill, if any.
    @discardableResult
    public func opening(host: Int64, fields: [String: Any] = [:]) throws -> OpeningRef {
        try OpeningRef(raw: send("opening", ["host": host], fields))
    }

    /// A property set or element quantity on an element, storey name, "project", "site" or "building".
    /// - Parameters:
    ///   - element: Element id, or a name as above.
    ///   - name: Set name, e.g. "Pset_WallCommon".
    ///   - properties: Name -> value (string, bool, number, or `["type": "IfcLengthMeasure", "value": 2.5]`).
    ///   - quantities: Name -> value for an element quantity (Qto_*).
    /// - Returns: The set id, or nil when nothing was written.
    @discardableResult
    public func pset(element: Any, name: String, properties: [String: Any]? = nil,
                     quantities: [String: Any]? = nil) throws -> Int64? {
        let r = try send("pset", ["element": element, "name": name,
                                  "properties": properties, "quantities": quantities], [:])
        return (r["id"] as? NSNumber)?.int64Value
    }

    /// A straight wall from `start` to `end`, with doors and windows, base quantities and Pset_WallCommon.
    /// - Parameters:
    ///   - start: Plan point [x, y].
    ///   - end: Plan point [x, y].
    ///   - thickness: Wall thickness.
    ///   - height: Wall height.
    ///   - fields: Request fields (see `WallOptions` for the names);
    ///     `fields["openings"] = [[offset, width, height, sill?, kind?, name?, fill?]]`.
    @discardableResult
    public func wall(start: [Double], end: [Double], thickness: Double, height: Double,
                     fields: [String: Any] = [:]) throws -> ElementResult {
        try ElementResult(raw: send("wall", ["start": start, "end": end, "thickness": thickness, "height": height], fields))
    }

    /// A straight wall from `start` to `end`, with typed options (openings, external, ...).
    /// - Parameters:
    ///   - start: Plan point [x, y].
    ///   - end: Plan point [x, y].
    ///   - thickness: Wall thickness.
    ///   - height: Wall height.
    ///   - options: Base, external, openings and element fields.
    @discardableResult
    public func wall(start: [Double], end: [Double], thickness: Double, height: Double,
                     options: WallOptions) throws -> ElementResult {
        try wall(start: start, end: end, thickness: thickness, height: height, fields: options.fields)
    }

    /// A slab (or IfcRoof, IfcCovering, ...) from a rectangle or outline; its top is at `elevation`.
    /// - Parameters:
    ///   - thickness: Slab thickness.
    ///   - fields: `fields["rect"] = [x0, y0, x1, y1]` or `fields["outline"] = [[x, y], ...]`;
    ///     elevation, holes, `fields["class"] = "IfcRoof"`, ...
    @discardableResult
    public func slab(thickness: Double, fields: [String: Any] = [:]) throws -> ElementResult {
        try ElementResult(raw: send("slab", ["thickness": thickness], fields))
    }

    /// A slab with typed options (rect or outline, elevation, holes, class).
    /// - Parameters:
    ///   - thickness: Slab thickness.
    ///   - options: Rect or outline, elevation, holes, ifcClass and element fields.
    @discardableResult
    public func slab(thickness: Double, options: SlabOptions) throws -> ElementResult {
        try slab(thickness: thickness, fields: options.fields)
    }

    /// A space (room, IfcSpace) from a rectangle or outline.
    /// - Parameters:
    ///   - height: Space height.
    ///   - fields: rect or outline, name (room number), long_name, base.
    @discardableResult
    public func space(height: Double, fields: [String: Any] = [:]) throws -> ElementResult {
        try ElementResult(raw: send("space", ["height": height], fields))
    }

    /// A space with typed options.
    /// - Parameters:
    ///   - height: Space height.
    ///   - options: Rect or outline, base, name (room number), longName (room name), ...
    @discardableResult
    public func space(height: Double, options: SpaceOptions) throws -> ElementResult {
        try space(height: height, fields: options.fields)
    }

    /// A column at a plan point: rectangular (width, depth) or round (diameter).
    /// - Parameters:
    ///   - at: Plan point [x, y].
    ///   - height: Column height.
    ///   - fields: width / depth, or diameter; rotation in degrees; base.
    @discardableResult
    public func column(at: [Double], height: Double, fields: [String: Any] = [:]) throws -> ElementResult {
        try ElementResult(raw: send("column", ["at": at, "height": height], fields))
    }

    /// A column with typed options.
    /// - Parameters:
    ///   - at: Plan point [x, y].
    ///   - height: Column height.
    ///   - options: Width and depth, or diameter; rotation; base; element fields.
    @discardableResult
    public func column(at: [Double], height: Double, options: ColumnOptions) throws -> ElementResult {
        try column(at: at, height: height, fields: options.fields)
    }

    /// A beam between two 3D points (z relative to the storey).
    /// - Parameters:
    ///   - start: [x, y, z].
    ///   - end: [x, y, z].
    ///   - width: Section width.
    ///   - height: Section height.
    ///   - fields: justify (center, top, bottom) and element fields.
    @discardableResult
    public func beam(start: [Double], end: [Double], width: Double, height: Double,
                     fields: [String: Any] = [:]) throws -> ElementResult {
        try ElementResult(raw: send("beam", ["start": start, "end": end, "width": width, "height": height], fields))
    }

    /// A beam with typed options.
    /// - Parameters:
    ///   - start: [x, y, z].
    ///   - end: [x, y, z].
    ///   - width: Section width.
    ///   - height: Section height.
    ///   - options: Justify and element fields.
    @discardableResult
    public func beam(start: [Double], end: [Double], width: Double, height: Double,
                     options: BeamOptions) throws -> ElementResult {
        try beam(start: start, end: end, width: width, height: height, fields: options.fields)
    }

    /// A box-shaped element (furniture, equipment, ...) from its min and max corners.
    /// - Parameters:
    ///   - ifcClass: IFC class, e.g. "IfcFurniture", "IfcSanitaryTerminal".
    ///   - min: [x, y, z].
    ///   - max: [x, y, z].
    ///   - fields: Element fields.
    @discardableResult
    public func box(_ ifcClass: String, min: [Double], max: [Double], fields: [String: Any] = [:]) throws -> ElementResult {
        try ElementResult(raw: send("box", ["class": ifcClass, "min": min, "max": max], fields))
    }

    /// A box-shaped element with typed element fields.
    /// - Parameters:
    ///   - ifcClass: IFC class, e.g. "IfcFurniture".
    ///   - min: [x, y, z].
    ///   - max: [x, y, z].
    ///   - options: Element fields.
    @discardableResult
    public func box(_ ifcClass: String, min: [Double], max: [Double], options: ElementFields) throws -> ElementResult {
        try box(ifcClass, min: min, max: max, fields: options.fields)
    }
}

/// Creates an IFC file (`{"op":"writer.new"}`). Every method writes at once;
/// `finish()` (or `close()`) completes the file. Lengths are in `units`.
public final class Writer: Building {
    /// The summary once the file is finished.
    public private(set) var summary: WriteSummary? = nil

    /// Starts a new IFC file.
    /// - Parameters:
    ///   - path: Output `.ifc` path.
    ///   - schema: "IFC4" (default), "IFC2X3" or "IFC4X3".
    ///   - units: Length unit of every coordinate: m, cm, mm, ft, in.
    ///   - options: Writer request fields (project, author, seed, ...; see `WriterOptions`).
    public init(path: String, schema: String = "IFC4", units: String = "m", options: [String: Any] = [:]) throws {
        var args: [String: Any?] = ["schema": schema, "units": units]
        for (k, v) in options { args.updateValue(v, forKey: k) }
        args.updateValue(path, forKey: "path")
        try super.init("writer.new", args)
    }

    /// Starts a new IFC file with typed options.
    /// - Parameters:
    ///   - path: Output `.ifc` path.
    ///   - schema: "IFC4" (default), "IFC2X3" or "IFC4X3".
    ///   - units: Length unit of every coordinate: m, cm, mm, ft, in.
    ///   - options: Project, site, building, author, seed, ...
    public convenience init(path: String, schema: String = "IFC4", units: String = "m", options: WriterOptions) throws {
        try self.init(path: path, schema: schema, units: units, options: options.fields)
    }

    /// Completes the file; returns the summary (counts and warnings). Later calls return the same summary.
    @discardableResult
    public func finish() throws -> WriteSummary {
        if let s = summary { return s }
        let s = try WriteSummary(raw: send("finish", [:], [:]))
        summary = s
        return s
    }

    /// Finishes the file if needed and releases the writer (always); safe to call twice.
    /// Throws `IfcError` when finishing the file fails. A writer that is only released by
    /// `deinit` is never finished and writes no file: call `finish()` or `close()`.
    public override func close() throws {
        guard !isClosed else { return }
        defer { release() }
        if summary == nil { try finish() }
    }
}

/// Edits an existing IFC file (`{"op":"editor.open"}`): change attributes,
/// properties and quantities, delete elements, add new ones with the building
/// operations (storey-local coordinates, in the file's units). Nothing is
/// written until `save()`. Elements are ids (Int64) or GlobalIds (String); nil
/// clears an attribute or removes a property.
public final class Editor: Building {
    /// Opens an IFC file for editing (nothing is loaded into memory).
    public init(path: String) throws {
        try super.init("editor.open", ["path": path])
    }

    /// Releases the editor, discarding unsaved edits; safe to call twice.
    public override func close() { release() }

    /// Sets one attribute of an entity.
    /// - Parameters:
    ///   - id: Entity id.
    ///   - attribute: Name, Description, ObjectType, Tag, LongName, PredefinedType, ... or a 0-based index.
    ///   - value: New value; nil clears it.
    @discardableResult
    public func setAttribute(_ id: Int64, _ attribute: String, _ value: Any?) throws -> AttributeResult {
        try setAttributes(id, [attribute: value ?? NSNull()])
    }

    /// Sets several attributes of an entity at once (name -> value; NSNull clears).
    @discardableResult
    public func setAttributes(_ id: Int64, _ attributes: [String: Any]) throws -> AttributeResult {
        try AttributeResult(raw: send("set_attribute", ["id": id, "attributes": attributes], [:]))
    }

    /// Changes or adds one property of `element` in `pset` (the set is created when missing); nil removes it.
    /// - Parameters:
    ///   - element: Element id (Int64) or GlobalId (String).
    ///   - pset: Property set name, e.g. "Pset_WallCommon".
    ///   - name: Property name, e.g. "FireRating".
    ///   - value: String, bool, number, or `["type": "IfcLabel", "value": "x"]`.
    @discardableResult
    public func setProperty(_ element: Any, pset: String, _ name: String, _ value: Any?) throws -> PropertySetResult {
        try setProperties(element, pset: pset, [name: value ?? NSNull()])
    }

    /// Changes or adds several properties of one set.
    @discardableResult
    public func setProperties(_ element: Any, pset: String, _ properties: [String: Any]) throws -> PropertySetResult {
        try PropertySetResult(raw: send("set_property", ["element": element, "pset": pset, "properties": properties], [:]),
                              setKey: "pset")
    }

    /// Changes or adds one quantity (the element quantity set is created when missing).
    /// - Parameters:
    ///   - element: Element id (Int64) or GlobalId (String).
    ///   - qto: Quantity set name, e.g. "Qto_WallBaseQuantities".
    ///   - name: Quantity name, e.g. "NetVolume".
    ///   - value: The value.
    ///   - kind: length, area, volume, count, weight, time; nil infers it from the name.
    @discardableResult
    public func setQuantity(_ element: Any, qto: String, _ name: String, _ value: Double, kind: String? = nil) throws -> PropertySetResult {
        try PropertySetResult(raw: send("set_quantity", ["element": element, "qto": qto, "name": name, "value": value, "kind": kind], [:]),
                              setKey: "qto")
    }

    /// Changes or adds several quantities of one set; `quantities`: [name: number or ["type": .., "value": ..]].
    @discardableResult
    public func setQuantities(_ element: Any, qto: String, _ quantities: [String: Any]) throws -> PropertySetResult {
        try PropertySetResult(raw: send("set_quantity", ["element": element, "qto": qto, "quantities": quantities], [:]),
                              setKey: "qto")
    }

    /// Deletes elements (ids or GlobalIds) with their openings, fillings and parts, and cleans up
    /// the relationships and property sets that pointed at them.
    @discardableResult
    public func delete(_ ids: [Any]) throws -> DeleteResult {
        try DeleteResult(raw: send("delete_element", ["ids": ids], [:]))
    }

    /// Raw entity records as edited; a deleted or missing id gives NSNull.
    public func get(_ ids: [Int64]) throws -> [Any] { try call("get", ["ids": ids]) as? [Any] ?? [] }

    /// One entity as edited, or nil when it does not exist or was deleted.
    public func getEntity(_ id: Int64) throws -> EntityRecord? {
        guard let o = try get([id]).first as? [String: Any] else { return nil }
        return EntityRecord(raw: o)
    }

    /// What has changed so far (added, changed, deleted entities).
    public func status() throws -> EditorStatus { try EditorStatus(raw: send("status", [:], [:])) }

    /// Writes the edits to `path` (nil: the opened file, atomically).
    /// - Parameters:
    ///   - path: Output path; nil replaces the opened file.
    ///   - overwrite: Allow replacing an existing `path`.
    @discardableResult
    public func save(_ path: String? = nil, overwrite: Bool = false) throws -> SaveResult {
        try SaveResult(raw: send("save", ["path": path, "overwrite": overwrite ? true : nil], [:]))
    }
}

/// Write a whole IFC file in one call: writer options plus a list of operations
/// (`["op": "wall", ...]`). The file appears only when every operation succeeded.
/// - Parameters:
///   - path: Output `.ifc` path.
///   - ops: The operations, in order (see docs/ABI.md, Writer).
///   - options: Writer request fields (units, schema, overwrite, project, ...).
@discardableResult
public func create(path: String, ops: [[String: Any]], options: [String: Any] = [:]) throws -> CreateResult {
    var args: [String: Any?] = [:]
    for (k, v) in options { args.updateValue(v, forKey: k) }
    args.updateValue(path, forKey: "path")
    args.updateValue(ops, forKey: "ops")
    return try CreateResult(raw: call("create", args) as? [String: Any] ?? [:])
}

/// Write a whole IFC file in one call, with typed writer options (`extra` for units, schema, overwrite).
@discardableResult
public func create(path: String, ops: [[String: Any]], options: WriterOptions) throws -> CreateResult {
    try create(path: path, ops: ops, options: options.fields)
}

/// Edit an IFC file in one call: the operations (`["op": "set_property", ...]`
/// or any building operation) run in order and are saved to `output` (nil: in
/// place, atomically) only when every one succeeded.
/// - Parameters:
///   - path: The file to edit.
///   - ops: The operations, in order (see docs/ABI.md, Editor).
///   - output: Output path; nil replaces `path`.
///   - overwrite: Allow replacing an existing `output`.
@discardableResult
public func edit(path: String, ops: [[String: Any]], output: String? = nil, overwrite: Bool = false) throws -> EditResult {
    let r = try call("edit", ["path": path, "ops": ops, "output": output, "overwrite": overwrite ? true : nil])
    return EditResult(raw: r as? [String: Any] ?? [:])
}

/// Open IFC files and run clash tests on them together (`Model.clash(tests:name:)` checks one
/// open model). Two models with the same name are a "bad_request": give names when the same
/// file is passed twice.
/// - Parameters:
///   - models: Paths, or `["path": ..., "name": ...]` dictionaries.
///   - tests: The tests, e.g. `[["kind": "clearance", "tolerance": 0.05, "a": ["models": ["arch"]]]]`.
public func clash(models: [Any], tests: [[String: Any]]) throws -> ClashReport {
    try ClashReport(raw: call("clash", ["models": models, "tests": tests]) as? [String: Any] ?? [:])
}

/// Converts the IFC file `path` to `output` without keeping it open (see `Model.convert(_:options:)`).
public func convert(path: String, output: String, options: [String: Any] = [:]) throws -> ConvertReport {
    var args = convertArgs(options)
    args["path"] = path
    args["output"] = output
    return try ConvertReport(raw: call("convert", args) as? [String: Any] ?? [:])
}

/// The options of a conversion as request fields.
/// An optional stored in the dictionary (`"y_up": flag` with `flag: Bool?`) is unwrapped,
/// and nil leaves the option out: JSONSerialization cannot write an Optional.
func convertArgs(_ options: [String: Any]) -> [String: Any?] {
    var args: [String: Any?] = [:]
    for (k, v) in options {
        let m = Mirror(reflecting: v)
        if m.displayStyle == .optional {
            if let inner = m.children.first?.value { args[k] = .some(inner) }
        } else {
            args[k] = .some(v)
        }
    }
    return args
}

/// The formats `convert(path:output:options:)` writes.
public func convertFormats() throws -> [ConvertFormat] {
    let r = try call("convert", ["formats": true]) as? [String: Any] ?? [:]
    return jArray(r["formats"]).map { ConvertFormat(raw: $0 as? [String: Any] ?? [:]) }
}

/// Checks the IFC file `path` against rules without keeping it open (see `Model.validate(_:options:)`).
public func validate(path: String, rules: Any, options: [String: Any] = [:]) throws -> ValidationReport {
    var args = convertArgs(options)
    args["path"] = path
    args["rules"] = rules
    return try ValidationReport(raw: call("validate", args) as? [String: Any] ?? [:])
}

/// Compiles a validation formula without a model: `ok` with the `fields` it reads, or not `ok`
/// with the `problem`; with no formula, `functions` lists every function name.
public func checkFormula(_ formula: String? = nil) throws -> FormulaCheck {
    try FormulaCheck(raw: call("validate_check", ["formula": formula]) as? [String: Any] ?? [:])
}

// ------------------------------------------------------------------ JSON helpers

func jsonText(_ o: [String: Any]) -> String {
    guard JSONSerialization.isValidJSONObject(o), let d = try? JSONSerialization.data(withJSONObject: o) else {
        return "\(o)"
    }
    return String(decoding: d, as: UTF8.self)
}

func jInt64(_ v: Any?) -> Int64? {
    guard let v = v, !(v is NSNull) else { return nil }
    if let n = v as? NSNumber { return n.int64Value }
    if let i = v as? Int { return Int64(i) }
    if let i = v as? Int64 { return i }
    if let d = v as? Double { return Int64(d) }
    return nil
}

func jInt(_ v: Any?) -> Int { Int(jInt64(v) ?? 0) }

func jDouble(_ v: Any?) -> Double? {
    guard let v = v, !(v is NSNull) else { return nil }
    if let n = v as? NSNumber { return n.doubleValue }
    if let d = v as? Double { return d }
    if let i = v as? Int { return Double(i) }
    return nil
}

func jBool(_ v: Any?) -> Bool {
    guard let v = v, !(v is NSNull) else { return false }
    if let b = v as? Bool { return b }
    if let n = v as? NSNumber { return n.boolValue }
    return false
}

func jString(_ v: Any?) -> String? {
    guard let v = v, !(v is NSNull) else { return nil }
    return v as? String
}

func jArray(_ v: Any?) -> [Any] { v as? [Any] ?? [] }

func jStrings(_ v: Any?) -> [String] { jArray(v).map { $0 as? String ?? "\($0)" } }

func jCounts(_ v: Any?) -> [String: Int] {
    var d: [String: Int] = [:]
    for (k, x) in v as? [String: Any] ?? [:] { d[k] = jInt(x) }
    return d
}

/// Puts a request field when it is not nil; typed options nested in it become dictionaries.
func put(_ d: inout [String: Any], _ key: String, _ value: Any?) {
    guard let value = value else { return }
    if let o = value as? RequestOptions { d[key] = o.fields } else { d[key] = value }
}

// ------------------------------------------------------------------ typed replies

/// A reply with typed properties. The decoded JSON stays available as `raw` and through
/// `reply["field"]`, so code written against `[String: Any]` keeps working;
/// `description` is the reply as JSON text.
public protocol JSONReply: CustomStringConvertible {
    /// The reply as decoded JSON (Foundation values: String, NSNumber, NSNull, [Any], [String: Any]).
    var raw: [String: Any] { get }
}

public extension JSONReply {
    /// A field of the reply by JSON name, or nil when it is missing.
    subscript(key: String) -> Any? { raw[key] }

    /// The reply as JSON text.
    var description: String { jsonText(raw) }
}

/// Reply of `Model.info()`.
public struct ModelInfo: JSONReply {
    /// The reply as decoded JSON.
    public let raw: [String: Any]
    /// Wraps a decoded `info` reply.
    public init(raw: [String: Any]) { self.raw = raw }
    /// "IFC2X3", "IFC4", "IFC4X3", ...
    public var schema: String? { jString(raw["schema"]) }
    /// Number of entities (STEP instances).
    public var entities: Int { jInt(raw["entities"]) }
    /// File size in bytes.
    public var bytes: Int { jInt(raw["bytes"]) }
    /// Duplicate entity ids found in the file (0 for a valid file).
    public var duplicates: Int { jInt(raw["duplicates"]) }
    /// Entity count per IFC type, upper-case (e.g. "IFCWALL").
    public var types: [String: Int] { jCounts(raw["types"]) }
}

/// A raw STEP entity: id, type and attribute values (references are strings like "#12").
public struct EntityRecord: JSONReply {
    /// The record as decoded JSON.
    public let raw: [String: Any]
    /// Wraps a decoded entity record.
    public init(raw: [String: Any]) { self.raw = raw }
    /// STEP id (`#12` is 12).
    public var id: Int64 { jInt64(raw["id"]) ?? 0 }
    /// IFC type, upper-case (e.g. "IFCWALL").
    public var type: String? { jString(raw["type"]) }
    /// Attribute values in schema order (decoded JSON); references are strings like "#12".
    public var args: [Any] { jArray(raw["args"]) }
}

/// One element from `Model.elements(types:where:select:limit:)`. Fields that were not
/// selected, or have no value, are nil.
public struct ElementRecord: JSONReply {
    /// The record as decoded JSON.
    public let raw: [String: Any]
    /// Wraps a decoded element record.
    public init(raw: [String: Any]) { self.raw = raw }
    /// STEP id.
    public var id: Int64? { jInt64(raw["id"]) }
    /// IFC GlobalId (22 characters).
    public var guid: String? { jString(raw["guid"]) }
    /// IFC type, upper-case (e.g. "IFCWALL").
    public var type: String? { jString(raw["type"]) }
    /// The element's Name.
    public var name: String? { jString(raw["name"]) }
    /// The storey the element is on.
    public var storey: String? { jString(raw["storey"]) }
    /// The spatial element that directly contains it (storey, space, ...).
    public var container: String? { jString(raw["container"]) }

    /// Property sets and quantity sets: set name -> property name -> value (empty when `props` was not selected).
    public var props: [String: [String: Any]] {
        var sets: [String: [String: Any]] = [:]
        for (k, v) in raw["props"] as? [String: Any] ?? [:] { sets[k] = v as? [String: Any] ?? [:] }
        return sets
    }

    /// One property from `props`, e.g. `property(pset: "Pset_WallCommon", name: "IsExternal")`; nil when absent.
    public func property(pset: String, name: String) -> Any? {
        guard let sets = raw["props"] as? [String: Any], let set = sets[pset] as? [String: Any] else { return nil }
        return set[name]
    }

    /// Any returned field by name, e.g. a selected `"Pset_WallCommon.IsExternal"`; nil when absent.
    public func value(_ field: String) -> Any? { raw[field] }
}

/// One node of `Model.tree()`: a project, site, building, storey, space or element.
public struct TreeNode: JSONReply {
    /// The node as decoded JSON.
    public let raw: [String: Any]
    /// Wraps a decoded tree node.
    public init(raw: [String: Any]) { self.raw = raw }
    /// STEP id (`#12` is 12).
    public var id: Int64 { jInt64(raw["id"]) ?? 0 }
    /// IFC type, upper-case (e.g. "IFCBUILDINGSTOREY").
    public var type: String { raw["type"] as? String ?? "" }
    /// The Name attribute ("" when unset).
    public var name: String { raw["name"] as? String ?? "" }
    /// IFC GlobalId ("" when absent).
    public var guid: String { raw["guid"] as? String ?? "" }
    /// What the node aggregates, nests or contains, sorted by id (empty for a leaf).
    public var children: [TreeNode] { jArray(raw["children"]).map { TreeNode(raw: $0 as? [String: Any] ?? [:]) } }
}

/// The reply of `Model.units(_:)`.
public struct UnitsResult: JSONReply {
    /// The reply as decoded JSON.
    public let raw: [String: Any]
    /// Wraps a decoded `units` reply.
    public init(raw: [String: Any]) { self.raw = raw }
    /// Unit type to symbol, e.g. "LENGTHUNIT": "mm".
    public var project: [String: String] { raw["project"] as? [String: String] ?? [:] }
    /// Each asked field that has a unit, to its symbol.
    public var fields: [String: String] { raw["fields"] as? [String: String] ?? [:] }
}

/// Reply of `Model.group(by:types:where:sum:)`.
public struct GroupResult: JSONReply {
    /// The reply as decoded JSON.
    public let raw: [String: Any]
    /// Wraps a decoded `group` reply.
    public init(raw: [String: Any]) { self.raw = raw }
    /// The grouping fields.
    public var by: [String] { jStrings(raw["by"]) }
    /// The summed properties, in the order of `GroupRow.sums` (empty when none).
    public var sum: [String] { jStrings(raw["sum"]) }
    /// One row per group.
    public var rows: [GroupRow] { jArray(raw["rows"]).map { GroupRow(raw: $0 as? [String: Any] ?? [:]) } }
}

/// One group of a `GroupResult`.
public struct GroupRow: JSONReply {
    /// The row as decoded JSON.
    public let raw: [String: Any]
    /// Wraps a decoded group row.
    public init(raw: [String: Any]) { self.raw = raw }
    /// The group's values of the `GroupResult.by` fields ("" when an element has none).
    public var keys: [String?] {
        jArray(raw["keys"]).map { x -> String? in
            if x is NSNull { return nil }
            return x as? String ?? "\(x)"
        }
    }
    /// Number of elements in the group.
    public var count: Int { jInt(raw["count"]) }
    /// Sums of the `GroupResult.sum` properties (empty when none).
    public var sums: [Double] { jArray(raw["sums"]).map { jDouble($0) ?? 0 } }
}

/// Reply of `Model.convert(_:options:)`, `Model.convertBytes(_:options:)` and `convert(path:output:options:)`.
public struct ConvertReport: JSONReply {
    /// The reply as decoded JSON.
    public let raw: [String: Any]
    /// Wraps a decoded `convert` reply.
    public init(raw: [String: Any]) { self.raw = raw }
    /// The format written (csv, xlsx, sqlite, parquet, glb, ...).
    public var format: String { jString(raw["format"]) ?? "" }
    /// The files written, main file first (empty for `Model.convertBytes`).
    public var files: [String] { jStrings(raw["files"]) }
    /// Bytes written, all files together.
    public var bytes: Int { jInt(raw["bytes"]) }
    /// Data and schedule formats: each table written.
    public var tables: [ConvertTable] { jArray(raw["tables"]).map { ConvertTable(raw: $0 as? [String: Any] ?? [:]) } }
    /// What a 3D format wrote; nil for the others.
    public var geometry: ConvertGeometry? { (raw["geometry"] as? [String: Any]).map { ConvertGeometry(raw: $0) } }
    /// Things worth knowing that did not stop the conversion.
    public var warnings: [String] { jStrings(raw["warnings"]) }
    /// Wall-clock seconds.
    public var seconds: Double { jDouble(raw["seconds"]) ?? 0 }
}

/// A table of a `ConvertReport` (a sheet in Excel, a record type in XER).
public struct ConvertTable: JSONReply {
    /// The table as decoded JSON.
    public let raw: [String: Any]
    /// Wraps a decoded table.
    public init(raw: [String: Any]) { self.raw = raw }
    /// elements, properties, tree, model (Excel continuation sheets: "elements 2").
    public var name: String { jString(raw["name"]) ?? "" }
    /// Rows written (header not counted).
    public var rows: Int { jInt(raw["rows"]) }
    /// Columns.
    public var columns: Int { jInt(raw["columns"]) }
}

/// What a 3D conversion wrote.
public struct ConvertGeometry: JSONReply {
    /// The object as decoded JSON.
    public let raw: [String: Any]
    /// Wraps a decoded geometry report.
    public init(raw: [String: Any]) { self.raw = raw }
    /// Products written.
    public var products: Int { jInt(raw["products"]) }
    /// Triangles written.
    public var triangles: Int { jInt(raw["triangles"]) }
    /// Products whose geometry failed (`raw["errors"]`: id, error).
    public var failed: Int { jInt(raw["failed"]) }
    /// Geometry warnings (parts skipped, fallbacks used).
    public var warnings: Int { jInt(raw["warnings"]) }
}

/// A format of `convertFormats()`.
public struct ConvertFormat: JSONReply {
    /// The format as decoded JSON.
    public let raw: [String: Any]
    /// Wraps a decoded format.
    public init(raw: [String: Any]) { self.raw = raw }
    /// Its name, as the "format" option takes it.
    public var name: String { jString(raw["name"]) ?? "" }
    /// File extensions, without the dot.
    public var extensions: [String] { jStrings(raw["extensions"]) }
    /// "data", "schedule" or "geometry".
    public var kind: String { jString(raw["kind"]) ?? "" }
    /// Whether one file holds several tables.
    public var multiTable: Bool { jBool(raw["multi_table"]) }
    /// Whether `Model.convertBytes` can make it.
    public var inMemory: Bool { jBool(raw["bytes"]) }
    /// What it is, for people.
    public var summary: String { jString(raw["description"]) ?? "" }
}

/// Reply of `Model.clash(tests:name:)` and `clash(models:tests:)`.
public struct ClashReport: JSONReply {
    /// The reply as decoded JSON.
    public let raw: [String: Any]
    /// Wraps a decoded `clash` reply.
    public init(raw: [String: Any]) { self.raw = raw }
    /// Unit of distances and coordinates ("m").
    public var units: String { jString(raw["units"]) ?? "" }
    /// The model names, in order.
    public var models: [String] { jStrings(raw["models"]) }
    /// Number of elements meshed.
    public var elements: Int { jInt(raw["elements"]) }
    /// Number of triangles meshed.
    public var triangles: Int { jInt(raw["triangles"]) }
    /// Time spent meshing, in milliseconds.
    public var meshMs: Double { jDouble(raw["mesh_ms"]) ?? 0 }
    /// Elements whose geometry could not be meshed.
    public var errors: [ClashError] { jArray(raw["errors"]).map { ClashError(raw: $0 as? [String: Any] ?? [:]) } }
    /// One result per test, in request order.
    public var tests: [ClashTestResult] { jArray(raw["tests"]).map { ClashTestResult(raw: $0 as? [String: Any] ?? [:]) } }
}

/// The result of one test of a `ClashReport`.
public struct ClashTestResult: JSONReply {
    /// The result as decoded JSON.
    public let raw: [String: Any]
    /// Wraps a decoded test result.
    public init(raw: [String: Any]) { self.raw = raw }
    /// The test as it was run (the request, normalized).
    public var test: [String: Any] { raw["test"] as? [String: Any] ?? [:] }
    /// Number of clashes found.
    public var count: Int { jInt(raw["count"]) }
    /// Number of clashes in `clashes` (capped by the test's `limit`).
    public var listed: Int { jInt(raw["listed"]) }
    /// Number of element pairs whose boxes overlap.
    public var candidates: Int { jInt(raw["candidates"]) }
    /// Number of element pairs checked exactly.
    public var checked: Int { jInt(raw["checked"]) }
    /// Time the test took, in milliseconds.
    public var ms: Double { jDouble(raw["ms"]) ?? 0 }
    /// The clashes listed.
    public var clashes: [Clash] { jArray(raw["clashes"]).map { Clash(raw: $0 as? [String: Any] ?? [:]) } }
}

/// One clash of a `ClashTestResult`: two elements that clash.
public struct Clash: JSONReply {
    /// The clash as decoded JSON.
    public let raw: [String: Any]
    /// Wraps a decoded clash.
    public init(raw: [String: Any]) { self.raw = raw }
    /// Identifies the pair across runs: "guidA|guidB".
    public var key: String { jString(raw["key"]) ?? "" }
    /// The first element.
    public var a: ClashItem { ClashItem(raw: raw["a"] as? [String: Any] ?? [:]) }
    /// The second element.
    public var b: ClashItem { ClashItem(raw: raw["b"] as? [String: Any] ?? [:]) }
    /// Distance in metres: negative = overlap depth, positive = gap (clearance).
    public var distance: Double { jDouble(raw["distance"]) ?? 0 }
    /// A point of the clash, `[x, y, z]`.
    public var point: [Double] { jArray(raw["point"]).map { jDouble($0) ?? 0 } }
    /// The clash region, `[[minX, minY, minZ], [maxX, maxY, maxZ]]`.
    public var box: [[Double]] { jArray(raw["box"]).map { corner in jArray(corner).map { jDouble($0) ?? 0 } } }
}

/// One element of a `Clash`.
public struct ClashItem: JSONReply {
    /// The element as decoded JSON.
    public let raw: [String: Any]
    /// Wraps a decoded clash element.
    public init(raw: [String: Any]) { self.raw = raw }
    /// The model name.
    public var model: String { jString(raw["model"]) ?? "" }
    /// STEP id.
    public var id: Int64 { jInt64(raw["id"]) ?? 0 }
    /// IFC GlobalId.
    public var guid: String { jString(raw["guid"]) ?? "" }
    /// IFC type, upper-case (e.g. "IFCWALL").
    public var type: String { jString(raw["type"]) ?? "" }
    /// The element's Name ("" when none).
    public var name: String { jString(raw["name"]) ?? "" }
    /// The storey the element is on ("" when none).
    public var storey: String { jString(raw["storey"]) ?? "" }
}

/// An element of a `ClashReport` whose geometry could not be meshed.
public struct ClashError: JSONReply {
    /// The error as decoded JSON.
    public let raw: [String: Any]
    /// Wraps a decoded clash error.
    public init(raw: [String: Any]) { self.raw = raw }
    /// The model name.
    public var model: String { jString(raw["model"]) ?? "" }
    /// STEP id.
    public var id: Int64 { jInt64(raw["id"]) ?? 0 }
    /// What went wrong.
    public var error: String { jString(raw["error"]) ?? "" }
}

/// Reply of `Model.validate(_:options:)` and `validate(path:rules:options:)`.
public struct ValidationReport: JSONReply {
    /// The reply as decoded JSON.
    public let raw: [String: Any]
    /// Wraps a decoded `validate` reply.
    public init(raw: [String: Any]) { self.raw = raw }
    /// The rule set's name.
    public var name: String { jString(raw["name"]) ?? "" }
    /// The model's schema (IFC2X3, IFC4, ...).
    public var schema: String { jString(raw["schema"]) ?? "" }
    /// No rule of severity "error" failed (missing values and errors count as failures).
    public var ok: Bool { jBool(raw["ok"]) }
    /// Elements looked at.
    public var elements: Int { jInt(raw["elements"]) }
    /// Wall time in milliseconds.
    public var ms: Double { jDouble(raw["ms"]) ?? 0 }
    /// Counts per severity and in all (rules, rules_passed, rules_failed, issues, ...).
    public var summary: [String: Any] { raw["summary"] as? [String: Any] ?? [:] }
    /// One result per rule, in rule set order.
    public var rules: [ValidationRule] { jArray(raw["rules"]).map { ValidationRule(raw: $0 as? [String: Any] ?? [:]) } }
    /// With format "csv" or "text": the report as text, else nil.
    public var text: String? { jString(raw["text"]) }
}

/// The result of one rule of a `ValidationReport`.
public struct ValidationRule: JSONReply {
    /// The result as decoded JSON.
    public let raw: [String: Any]
    /// Wraps a decoded rule result.
    public init(raw: [String: Any]) { self.raw = raw }
    /// The rule's id.
    public var id: String { jString(raw["id"]) ?? "" }
    /// The rule's name.
    public var name: String { jString(raw["name"]) ?? "" }
    /// "error", "warning" or "info".
    public var severity: String { jString(raw["severity"]) ?? "" }
    /// "passed", "failed", "error", "empty" or "not_applicable".
    public var status: String { jString(raw["status"]) ?? "" }
    /// Elements of the rule's types.
    public var scope: Int { jInt(raw["scope"]) }
    /// Elements where its "if" holds.
    public var applicable: Int { jInt(raw["applicable"]) }
    /// Elements that passed.
    public var passed: Int { jInt(raw["passed"]) }
    /// Elements that failed.
    public var failed: Int { jInt(raw["failed"]) }
    /// Elements whose check read a missing value.
    public var missing: Int { jInt(raw["missing"]) }
    /// Elements whose check could not be evaluated.
    public var errors: Int { jInt(raw["errors"]) }
    /// The failures listed (at most max_failures; all are counted).
    public var failures: [ValidationFailure] { jArray(raw["failures"]).map { ValidationFailure(raw: $0 as? [String: Any] ?? [:]) } }
    /// Whether more failures were found than listed.
    public var truncated: Bool { jBool(raw["truncated"]) }
    /// Fields the check read that no element in scope has.
    public var fieldsWithoutValue: [String] { jStrings(raw["fields_without_value"]) }
}

/// An element that did not pass a `ValidationRule`.
public struct ValidationFailure: JSONReply {
    /// The failure as decoded JSON.
    public let raw: [String: Any]
    /// Wraps a decoded failure.
    public init(raw: [String: Any]) { self.raw = raw }
    /// STEP id (0 for a model rule).
    public var id: Int64 { jInt64(raw["id"]) ?? 0 }
    /// IFC GlobalId, or nil.
    public var guid: String? { jString(raw["guid"]) }
    /// IFC type, upper-case (e.g. "IFCWALL"), or nil.
    public var type: String? { jString(raw["type"]) }
    /// The element's Name, or nil.
    public var name: String? { jString(raw["name"]) }
    /// "fail", "missing" or "error".
    public var result: String { jString(raw["result"]) ?? "" }
    /// The rule's message for this element.
    public var message: String { jString(raw["message"]) ?? "" }
    /// The values the check read, by field (empty when none, or when values are off).
    public var values: [String: Any] { raw["values"] as? [String: Any] ?? [:] }
}

/// One value of `Model.evaluate(_:types:where:limit:)`.
public struct FormulaValue: JSONReply {
    /// The value as decoded JSON.
    public let raw: [String: Any]
    /// Wraps a decoded value.
    public init(raw: [String: Any]) { self.raw = raw }
    /// STEP id (0 for a model formula).
    public var id: Int64 { jInt64(raw["id"]) ?? 0 }
    /// IFC type, upper-case, or nil.
    public var type: String? { jString(raw["type"]) }
    /// The element's Name, or nil.
    public var name: String? { jString(raw["name"]) }
    /// The value as decoded JSON (String, NSNumber, NSNull, [Any], [String: Any]), or nil when it failed.
    public var value: Any? { raw["value"] }
    /// Why the formula could not be evaluated on this element, or nil.
    public var error: String? { jString(raw["error"]) }
}

/// Reply of `checkFormula(_:)`.
public struct FormulaCheck: JSONReply {
    /// The reply as decoded JSON.
    public let raw: [String: Any]
    /// Wraps a decoded `validate_check` reply.
    public init(raw: [String: Any]) { self.raw = raw }
    /// Whether the formula compiles.
    public var ok: Bool { jBool(raw["ok"]) }
    /// The fields the formula reads.
    public var fields: [String] { jStrings(raw["fields"]) }
    /// Where the formula does not compile, or nil.
    public var problem: FormulaProblem? { (raw["problem"] as? [String: Any]).map { FormulaProblem(raw: $0) } }
    /// With no formula: every function name.
    public var functions: [String] { jStrings(raw["functions"]) }
}

/// Why a formula of `checkFormula(_:)` does not compile.
public struct FormulaProblem: JSONReply {
    /// The problem as decoded JSON.
    public let raw: [String: Any]
    /// Wraps a decoded problem.
    public init(raw: [String: Any]) { self.raw = raw }
    /// What is wrong.
    public var message: String { jString(raw["message"]) ?? "" }
    /// Line, from 1.
    public var line: Int { jInt(raw["line"]) }
    /// Column, from 1.
    public var column: Int { jInt(raw["column"]) }
    /// The line with a caret under the mistake.
    public var snippet: String { jString(raw["snippet"]) ?? "" }
}

/// An element (or door, window) that was written: its id and GlobalId.
public struct ElementRef: JSONReply {
    /// The reply as decoded JSON.
    public let raw: [String: Any]
    /// Wraps a decoded `{id, guid}` reply.
    public init(raw: [String: Any]) { self.raw = raw }
    /// STEP id.
    public var id: Int64 { jInt64(raw["id"]) ?? 0 }
    /// IFC GlobalId, when the reply has one.
    public var guid: String? { jString(raw["guid"]) }
}

/// An opening that was written (a wall opening, or the reply of `Building.opening(host:fields:)`).
public struct OpeningRef: JSONReply {
    /// The reply as decoded JSON.
    public let raw: [String: Any]
    /// Wraps a decoded `{id, fill?}` reply.
    public init(raw: [String: Any]) { self.raw = raw }
    /// STEP id of the IfcOpeningElement.
    public var id: Int64 { jInt64(raw["id"]) ?? 0 }
    /// The door or window placed in the opening, if any.
    public var fill: ElementRef? { (raw["fill"] as? [String: Any]).map { ElementRef(raw: $0) } }
}

/// Reply of the element operations (element, wall, slab, space, column, beam, box).
public struct ElementResult: JSONReply {
    /// The reply as decoded JSON.
    public let raw: [String: Any]
    /// Wraps a decoded `{id, guid, openings?}` reply.
    public init(raw: [String: Any]) { self.raw = raw }
    /// STEP id.
    public var id: Int64 { jInt64(raw["id"]) ?? 0 }
    /// IFC GlobalId.
    public var guid: String? { jString(raw["guid"]) }
    /// The wall's openings, in request order, each with its door or window in `OpeningRef.fill` (empty otherwise).
    public var openings: [OpeningRef] { jArray(raw["openings"]).map { OpeningRef(raw: $0 as? [String: Any] ?? [:]) } }
}

/// Counts of what a writer wrote, and its warnings (reply of `Writer.finish()`).
public struct WriteSummary: JSONReply {
    /// The reply as decoded JSON.
    public let raw: [String: Any]
    /// Wraps a decoded `finish` reply.
    public init(raw: [String: Any]) { self.raw = raw }
    /// All entities written.
    public var entities: Int { jInt(raw["entities"]) }
    /// Building elements (walls, doors, slabs, ...).
    public var elements: Int { jInt(raw["elements"]) }
    /// Spaces.
    public var spaces: Int { jInt(raw["spaces"]) }
    /// Storeys.
    public var storeys: Int { jInt(raw["storeys"]) }
    /// Element types.
    public var types: Int { jInt(raw["types"]) }
    /// Materials.
    public var materials: Int { jInt(raw["materials"]) }
    /// Geometry items (meshes, extrusions).
    public var items: Int { jInt(raw["items"]) }
    /// Triangles in meshes.
    public var triangles: Int { jInt(raw["triangles"]) }
    /// Property and quantity sets.
    public var psets: Int { jInt(raw["psets"]) }
    /// Openings.
    public var openings: Int { jInt(raw["openings"]) }
    /// Things that were written differently from the request (e.g. an unknown class).
    public var warnings: [String] { jStrings(raw["warnings"]) }
}

/// Reply of `create(path:ops:options:)`.
public struct CreateResult: JSONReply {
    /// The reply as decoded JSON.
    public let raw: [String: Any]
    /// Wraps a decoded `create` reply.
    public init(raw: [String: Any]) { self.raw = raw }
    /// The file written.
    public var path: String? { jString(raw["path"]) }
    /// What was written.
    public var summary: WriteSummary { WriteSummary(raw: raw["summary"] as? [String: Any] ?? [:]) }
    /// The reply of each operation, in order (decoded JSON; wrap one with e.g. `ElementResult(raw:)`).
    public var results: [Any] { jArray(raw["results"]) }
}

/// Reply of `Editor.setAttribute(_:_:_:)` and `Editor.setAttributes(_:_:)`.
public struct AttributeResult: JSONReply {
    /// The reply as decoded JSON.
    public let raw: [String: Any]
    /// Wraps a decoded `set_attribute` reply.
    public init(raw: [String: Any]) { self.raw = raw }
    /// The entity changed.
    public var id: Int64 { jInt64(raw["id"]) ?? 0 }
    /// Attribute name -> its 0-based index in the entity.
    public var set: [String: Int] { jCounts(raw["set"]) }
}

/// Reply of `Editor.setProperty`, `setProperties`, `setQuantity` and `setQuantities`.
public struct PropertySetResult: JSONReply {
    /// The reply as decoded JSON.
    public let raw: [String: Any]
    /// JSON key of the set id: "pset" (properties) or "qto" (quantities).
    public let setKey: String
    /// Wraps a decoded `set_property` ("pset") or `set_quantity` ("qto") reply.
    public init(raw: [String: Any], setKey: String = "pset") {
        self.raw = raw
        self.setKey = setKey
    }
    /// The element.
    public var element: Int64 { jInt64(raw["element"]) ?? 0 }
    /// The property set (or element quantity) that holds the value.
    public var setId: Int64 { jInt64(raw[setKey]) ?? 0 }
    /// True when the set was created by this call.
    public var created: Bool { jBool(raw["created"]) }
}

/// Reply of `Editor.delete(_:)`.
public struct DeleteResult: JSONReply {
    /// The reply as decoded JSON.
    public let raw: [String: Any]
    /// Wraps a decoded `delete_element` reply.
    public init(raw: [String: Any]) { self.raw = raw }
    /// Elements deleted, including openings, fillings and parts.
    public var deleted: [Int64] { jArray(raw["deleted"]).map { jInt64($0) ?? 0 } }
    /// Relationships removed because they became empty.
    public var relationships: Int { jInt(raw["relationships"]) }
    /// Property sets removed with the elements.
    public var propertySets: Int { jInt(raw["property_sets"]) }
    /// Relationships updated to drop the deleted elements.
    public var updated: Int { jInt(raw["updated"]) }
}

/// Reply of `Editor.status()`.
public struct EditorStatus: JSONReply {
    /// The reply as decoded JSON.
    public let raw: [String: Any]
    /// Wraps a decoded `status` reply.
    public init(raw: [String: Any]) { self.raw = raw }
    /// The opened file.
    public var path: String? { jString(raw["path"]) }
    /// "IFC2X3", "IFC4", ...
    public var schema: String? { jString(raw["schema"]) }
    /// Entities in the edited model.
    public var entities: Int { jInt(raw["entities"]) }
    /// Entities added.
    public var added: Int { jInt(raw["added"]) }
    /// Entities changed.
    public var changed: Int { jInt(raw["changed"]) }
    /// Entities deleted.
    public var deleted: Int { jInt(raw["deleted"]) }
    /// The id the next new entity gets.
    public var nextId: Int64 { jInt64(raw["next_id"]) ?? 0 }
    /// Warnings so far (empty when none).
    public var warnings: [String] { jStrings(raw["warnings"]) }
}

/// Reply of `Editor.save(_:overwrite:)`, and `EditResult.saved`.
public struct SaveResult: JSONReply {
    /// The reply as decoded JSON.
    public let raw: [String: Any]
    /// Wraps a decoded `save` reply.
    public init(raw: [String: Any]) { self.raw = raw }
    /// The file written (nil in `EditResult.saved`; see `EditResult.path`).
    public var path: String? { jString(raw["path"]) }
    /// Size of the file written.
    public var bytes: Int { jInt(raw["bytes"]) }
    /// Entities in the file.
    public var entities: Int { jInt(raw["entities"]) }
    /// Entities added.
    public var added: Int { jInt(raw["added"]) }
    /// Entities changed.
    public var changed: Int { jInt(raw["changed"]) }
    /// Entities deleted.
    public var deleted: Int { jInt(raw["deleted"]) }
    /// Warnings (empty when the reply has none).
    public var warnings: [String] { jStrings(raw["warnings"]) }
}

/// Reply of `edit(path:ops:output:overwrite:)`.
public struct EditResult: JSONReply {
    /// The reply as decoded JSON.
    public let raw: [String: Any]
    /// Wraps a decoded `edit` reply.
    public init(raw: [String: Any]) { self.raw = raw }
    /// The file written.
    public var path: String? { jString(raw["path"]) }
    /// The reply of each operation, in order (decoded JSON).
    public var results: [Any] { jArray(raw["results"]) }
    /// What was saved (counts and warnings; its `path` is nil, see `path`); nil when the reply has none.
    public var saved: SaveResult? { (raw["saved"] as? [String: Any]).map { SaveResult(raw: $0) } }
}

/// Reply of `version()`.
public struct VersionInfo: JSONReply {
    /// The reply as decoded JSON.
    public let raw: [String: Any]
    /// Wraps a decoded `version` reply.
    public init(raw: [String: Any]) { self.raw = raw }
    /// C ABI version (1).
    public var abi: Int { jInt(raw["abi"]) }
    /// Library version, e.g. "0.1.0".
    public var version: String? { jString(raw["version"]) }
    /// Objects that can be opened: "open", "writer.new", "editor.open".
    public var objects: [String] { jStrings(raw["objects"]) }
    /// Operations on a `Model`.
    public var modelOps: [String] { jStrings(raw["model_ops"]) }
    /// Operations on a `Writer`.
    public var writerOps: [String] { jStrings(raw["writer_ops"]) }
    /// Operations on an `Editor`.
    public var editorOps: [String] { jStrings(raw["editor_ops"]) }
    /// Stateless operations (`version`, `create`, `edit`, `merge`, `clash`, `convert`, `log`, `diagnostics`).
    public var staticOps: [String] { jStrings(raw["static_ops"]) }
}

/// One record of the library's log (`logRecords(since:)`, `diagnostics(recent:)`).
public struct LogRecord: JSONReply {
    /// The record as decoded JSON.
    public let raw: [String: Any]
    /// Wraps a decoded log record.
    public init(raw: [String: Any]) { self.raw = raw }
    /// Sequence number: 1 for the first record of the process, then +1.
    public var seq: Int64 { jInt64(raw["seq"]) ?? 0 }
    /// UTC time, e.g. "2026-12-11T09:30:00.123Z" (nil: no clock).
    public var time: String? { jString(raw["time"]) }
    /// "error", "warn", "info", "debug" or "trace".
    public var level: String? { jString(raw["level"]) }
    /// The module that logged it ("ifcnext::op", "ifcnext::model", ...).
    public var target: String? { jString(raw["target"]) }
    /// The operation running when it was logged, e.g. "open".
    public var op: String? { jString(raw["op"]) }
    /// The message (never file contents, credentials or URL query strings).
    public var message: String? { jString(raw["message"]) }
}

/// Reply of `setLog(level:file:stderr:)` and `stopLogFile()`: where log records go.
public struct LogConfig: JSONReply {
    /// The reply as decoded JSON.
    public let raw: [String: Any]
    /// Wraps a decoded `log` reply.
    public init(raw: [String: Any]) { self.raw = raw }
    /// The level: "off", "error", "warn", "info", "debug" or "trace".
    public var level: String? { jString(raw["level"]) }
    /// The file records are appended to (nil: none).
    public var file: String? { jString(raw["file"]) }
    /// Whether records are printed on stderr.
    public var stderr: Bool { jBool(raw["stderr"]) }
    /// Records kept in memory (the last 500).
    public var capacity: Int { jInt(raw["capacity"]) }
    /// Sequence number of the last record (0: none yet); pass it to `logRecords(since:)` to follow the log.
    public var seq: Int64 { jInt64(raw["seq"]) ?? 0 }
}

/// The log configuration in a `DiagnosticsReport`.
public struct LogSettings: JSONReply {
    /// The value as decoded JSON.
    public let raw: [String: Any]
    /// Wraps the decoded `log` object of a report.
    public init(raw: [String: Any]) { self.raw = raw }
    /// The level: "off", "error", "warn", "info", "debug" or "trace".
    public var level: String? { jString(raw["level"]) }
    /// The file records are appended to (nil: none).
    public var file: String? { jString(raw["file"]) }
    /// Whether records are printed on stderr.
    public var stderr: Bool { jBool(raw["stderr"]) }
    /// Whether the library's own logger is installed (false: the host application's logger was first).
    public var installed: Bool { jBool(raw["installed"]) }
}

/// The platform the library was built for.
public struct TargetInfo: JSONReply {
    /// The value as decoded JSON.
    public let raw: [String: Any]
    /// Wraps the decoded `target` object of a report.
    public init(raw: [String: Any]) { self.raw = raw }
    /// "windows", "linux", "macos", ...
    public var os: String? { jString(raw["os"]) }
    /// "x86_64", "aarch64", ...
    public var arch: String? { jString(raw["arch"]) }
    /// "windows" or "unix".
    public var family: String? { jString(raw["family"]) }
    /// 64 or 32.
    public var pointerWidth: Int { jInt(raw["pointer_width"]) }
}

/// Reply of `diagnostics(recent:)`: the report to attach to a bug report (it contains no
/// model contents or secrets).
public struct DiagnosticsReport: JSONReply {
    /// The reply as decoded JSON.
    public let raw: [String: Any]
    /// Wraps a decoded `diagnostics` reply.
    public init(raw: [String: Any]) { self.raw = raw }
    /// Library version, e.g. "0.1.0".
    public var version: String? { jString(raw["version"]) }
    /// C ABI version (1).
    public var abi: Int { jInt(raw["abi"]) }
    /// The front end the library runs in ("c-abi" for this binding).
    public var host: String? { jString(raw["host"]) }
    /// The platform the library was built for.
    public var target: TargetInfo { TargetInfo(raw: raw["target"] as? [String: Any] ?? [:]) }
    /// "debug" or "release".
    public var build: String? { jString(raw["build"]) }
    /// Worker threads.
    public var threads: Int { jInt(raw["threads"]) }
    /// The log configuration.
    public var log: LogSettings { LogSettings(raw: raw["log"] as? [String: Any] ?? [:]) }
    /// Names (never values) of the set IFCNEXT_*, AWS_* and AZURE_* environment variables.
    public var env: [String] { jStrings(raw["env"]) }
    /// The last log records, oldest first.
    public var recent: [LogRecord] { jArray(raw["recent"]).compactMap { ($0 as? [String: Any]).map { LogRecord(raw: $0) } } }
    /// The last error logged, or nil.
    public var lastError: LogRecord? { (raw["last_error"] as? [String: Any]).map { LogRecord(raw: $0) } }
}

// ------------------------------------------------------------------ typed requests

/// Typed request options. Properties are sent by their JSON (snake_case) names and nil ones
/// are left out; `extra` adds any other request field by its JSON name.
public protocol RequestOptions {
    /// The request fields as a dictionary, as the `fields:` overloads take them.
    var fields: [String: Any] { get }
}

/// Options of `Writer.init(path:schema:units:options:)` and `create(path:ops:options:)`.
/// Every field is optional: nil fields are left out of the request.
public struct WriterOptions: RequestOptions {
    /// IfcProject name.
    public var project: String?
    /// IfcSite name.
    public var site: String?
    /// IfcBuilding name.
    public var building: String?
    /// Author in the file header and owner history.
    public var author: String?
    /// Organization in the file header and owner history.
    public var organization: String?
    /// Application name in the owner history.
    public var application: String?
    /// Application version.
    public var applicationVersion: String?
    /// File timestamp (Unix seconds); now when nil.
    public var timestamp: Int64?
    /// Seed for reproducible GlobalIds.
    public var seed: Int64?
    /// Stable key that gives the project the same GlobalId on every export.
    public var projectKey: String?
    /// More request fields by JSON name (for options without a property here); merged last, so they win.
    public var extra: [String: Any]

    /// Creates the options; every argument is optional.
    public init(project: String? = nil,
                site: String? = nil,
                building: String? = nil,
                author: String? = nil,
                organization: String? = nil,
                application: String? = nil,
                applicationVersion: String? = nil,
                timestamp: Int64? = nil,
                seed: Int64? = nil,
                projectKey: String? = nil,
                extra: [String: Any] = [:]) {
        self.project = project
        self.site = site
        self.building = building
        self.author = author
        self.organization = organization
        self.application = application
        self.applicationVersion = applicationVersion
        self.timestamp = timestamp
        self.seed = seed
        self.projectKey = projectKey
        self.extra = extra
    }

    /// The request fields (JSON names, nil fields left out, `extra` merged last).
    public var fields: [String: Any] {
        var d: [String: Any] = [:]
        put(&d, "project", project)
        put(&d, "site", site)
        put(&d, "building", building)
        put(&d, "author", author)
        put(&d, "organization", organization)
        put(&d, "application", application)
        put(&d, "application_version", applicationVersion)
        put(&d, "timestamp", timestamp)
        put(&d, "seed", seed)
        put(&d, "project_key", projectKey)
        for (k, v) in extra { d[k] = v }
        return d
    }
}

/// Fields every element accepts (`Building.element(_:options:)`, `Building.box(_:min:max:options:)` and the other building operations).
/// Every field is optional: nil fields are left out of the request.
public struct ElementFields: RequestOptions {
    /// Name (for a space: its number).
    public var name: String?
    /// Description.
    public var description: String?
    /// ObjectType.
    public var objectType: String?
    /// Tag (e.g. a host id or mark).
    public var tag: String?
    /// PredefinedType, e.g. "FLOOR", "SOLIDWALL".
    public var predefinedType: String?
    /// LongName (spaces).
    public var longName: String?
    /// GlobalId to use (22-char IFC form or a UUID).
    public var guid: String?
    /// Stable host id (e.g. a Revit UniqueId) that gives the same GlobalId on every export.
    public var key: String?
    /// Storey name (String) or id (Int64); the last storey added when nil.
    public var storey: Any?
    /// Material name (String) or id (Int64).
    public var material: Any?
    /// Element type name (String) or id (Int64, from `Building.type(_:name:fields:)`).
    public var type: Any?
    /// Colour: a name, "#RRGGBB", "#RRGGBBAA" or [r, g, b].
    public var color: Any?
    /// Placement: `["origin": [x, y, z], "x_axis": ..., "z_axis": ...]` or a 16-number matrix.
    public var placement: Any?
    /// Geometry items from `Building.mesh(positions:indices:color:)` / `Building.extrusion(profile:depth:fields:)`.
    public var items: [Int64]?
    /// Inline extrusions: `["profile": ..., "depth": ..., "position"?, "direction"?, "color"?]`.
    public var extrusions: [[String: Any]]?
    /// OverallHeight (doors, windows).
    public var overallHeight: Double?
    /// OverallWidth (doors, windows).
    public var overallWidth: Double?
    /// Attributes only this class has, by name, e.g. `["NominalDiameter": 0.016]`.
    public var attributes: [String: Any]?
    /// Property sets: set name -> property name -> value, e.g. `["Pset_WallCommon": ["FireRating": "REI60"]]`.
    public var psets: [String: [String: Any]]?
    /// Quantity sets: set name -> quantity name -> value (kind from the name, or `["type": "volume", "value": 2.4]`).
    public var quantities: [String: [String: Any]]?
    /// More request fields by JSON name (for options without a property here); merged last, so they win.
    public var extra: [String: Any]

    /// Creates the options; every argument is optional.
    public init(name: String? = nil,
                description: String? = nil,
                objectType: String? = nil,
                tag: String? = nil,
                predefinedType: String? = nil,
                longName: String? = nil,
                guid: String? = nil,
                key: String? = nil,
                storey: Any? = nil,
                material: Any? = nil,
                type: Any? = nil,
                color: Any? = nil,
                placement: Any? = nil,
                items: [Int64]? = nil,
                extrusions: [[String: Any]]? = nil,
                overallHeight: Double? = nil,
                overallWidth: Double? = nil,
                attributes: [String: Any]? = nil,
                psets: [String: [String: Any]]? = nil,
                quantities: [String: [String: Any]]? = nil,
                extra: [String: Any] = [:]) {
        self.name = name
        self.description = description
        self.objectType = objectType
        self.tag = tag
        self.predefinedType = predefinedType
        self.longName = longName
        self.guid = guid
        self.key = key
        self.storey = storey
        self.material = material
        self.type = type
        self.color = color
        self.placement = placement
        self.items = items
        self.extrusions = extrusions
        self.overallHeight = overallHeight
        self.overallWidth = overallWidth
        self.attributes = attributes
        self.psets = psets
        self.quantities = quantities
        self.extra = extra
    }

    /// The request fields (JSON names, nil fields left out, `extra` merged last).
    public var fields: [String: Any] {
        var d: [String: Any] = [:]
        put(&d, "name", name)
        put(&d, "description", description)
        put(&d, "object_type", objectType)
        put(&d, "tag", tag)
        put(&d, "predefined_type", predefinedType)
        put(&d, "long_name", longName)
        put(&d, "guid", guid)
        put(&d, "key", key)
        put(&d, "storey", storey)
        put(&d, "material", material)
        put(&d, "type", type)
        put(&d, "color", color)
        put(&d, "placement", placement)
        put(&d, "items", items)
        put(&d, "extrusions", extrusions)
        put(&d, "overall_height", overallHeight)
        put(&d, "overall_width", overallWidth)
        put(&d, "attributes", attributes)
        put(&d, "psets", psets)
        put(&d, "quantities", quantities)
        for (k, v) in extra { d[k] = v }
        return d
    }
}

/// A door, window or bare opening in a wall (`WallOptions.openings`).
/// Every field is optional: nil fields are left out of the request.
public struct WallOpening: RequestOptions {
    /// Distance along the wall from its start to the near edge of the opening.
    public var offset: Double?
    /// Opening width.
    public var width: Double?
    /// Opening height.
    public var height: Double?
    /// Sill height above the wall base: 0 (default) makes a door, more makes a window.
    public var sill: Double?
    /// "door", "window" or "opening" (a bare hole); overrides the choice from `sill`.
    public var kind: String?
    /// Name of the opening's door or window.
    public var name: String?
    /// `false` for a bare hole, or element fields (`[String: Any]` or `ElementFields`) for the door / window (name, type, psets).
    public var fill: Any?
    /// More request fields by JSON name (for options without a property here); merged last, so they win.
    public var extra: [String: Any]

    /// Creates the options; every argument is optional.
    public init(offset: Double? = nil,
                width: Double? = nil,
                height: Double? = nil,
                sill: Double? = nil,
                kind: String? = nil,
                name: String? = nil,
                fill: Any? = nil,
                extra: [String: Any] = [:]) {
        self.offset = offset
        self.width = width
        self.height = height
        self.sill = sill
        self.kind = kind
        self.name = name
        self.fill = fill
        self.extra = extra
    }

    /// The request fields (JSON names, nil fields left out, `extra` merged last).
    public var fields: [String: Any] {
        var d: [String: Any] = [:]
        put(&d, "offset", offset)
        put(&d, "width", width)
        put(&d, "height", height)
        put(&d, "sill", sill)
        put(&d, "kind", kind)
        put(&d, "name", name)
        put(&d, "fill", fill)
        for (k, v) in extra { d[k] = v }
        return d
    }
}

/// Options of `Building.wall(start:end:thickness:height:options:)`, plus every `ElementFields` field.
/// Every field is optional: nil fields are left out of the request.
public struct WallOptions: RequestOptions {
    /// Base height above the storey.
    public var base: Double?
    /// Pset_WallCommon.IsExternal.
    public var external: Bool?
    /// Pset_WallCommon.LoadBearing.
    public var loadBearing: Bool?
    /// Extend the wall beyond its start point (e.g. half a thickness to close a corner).
    public var extendStart: Double?
    /// Extend the wall beyond its end point.
    public var extendEnd: Double?
    /// Doors and windows: `[WallOpening(offset: 1000, width: 900, height: 2100)]`.
    public var openings: [WallOpening]?
    /// Name (for a space: its number).
    public var name: String?
    /// Description.
    public var description: String?
    /// ObjectType.
    public var objectType: String?
    /// Tag (e.g. a host id or mark).
    public var tag: String?
    /// PredefinedType, e.g. "FLOOR", "SOLIDWALL".
    public var predefinedType: String?
    /// LongName (spaces).
    public var longName: String?
    /// GlobalId to use (22-char IFC form or a UUID).
    public var guid: String?
    /// Stable host id (e.g. a Revit UniqueId) that gives the same GlobalId on every export.
    public var key: String?
    /// Storey name (String) or id (Int64); the last storey added when nil.
    public var storey: Any?
    /// Material name (String) or id (Int64).
    public var material: Any?
    /// Element type name (String) or id (Int64, from `Building.type(_:name:fields:)`).
    public var type: Any?
    /// Colour: a name, "#RRGGBB", "#RRGGBBAA" or [r, g, b].
    public var color: Any?
    /// Placement: `["origin": [x, y, z], "x_axis": ..., "z_axis": ...]` or a 16-number matrix.
    public var placement: Any?
    /// Geometry items from `Building.mesh(positions:indices:color:)` / `Building.extrusion(profile:depth:fields:)`.
    public var items: [Int64]?
    /// Inline extrusions: `["profile": ..., "depth": ..., "position"?, "direction"?, "color"?]`.
    public var extrusions: [[String: Any]]?
    /// OverallHeight (doors, windows).
    public var overallHeight: Double?
    /// OverallWidth (doors, windows).
    public var overallWidth: Double?
    /// Attributes only this class has, by name, e.g. `["NominalDiameter": 0.016]`.
    public var attributes: [String: Any]?
    /// Property sets: set name -> property name -> value, e.g. `["Pset_WallCommon": ["FireRating": "REI60"]]`.
    public var psets: [String: [String: Any]]?
    /// Quantity sets: set name -> quantity name -> value (kind from the name, or `["type": "volume", "value": 2.4]`).
    public var quantities: [String: [String: Any]]?
    /// More request fields by JSON name (for options without a property here); merged last, so they win.
    public var extra: [String: Any]

    /// Creates the options; every argument is optional.
    public init(base: Double? = nil,
                external: Bool? = nil,
                loadBearing: Bool? = nil,
                extendStart: Double? = nil,
                extendEnd: Double? = nil,
                openings: [WallOpening]? = nil,
                name: String? = nil,
                description: String? = nil,
                objectType: String? = nil,
                tag: String? = nil,
                predefinedType: String? = nil,
                longName: String? = nil,
                guid: String? = nil,
                key: String? = nil,
                storey: Any? = nil,
                material: Any? = nil,
                type: Any? = nil,
                color: Any? = nil,
                placement: Any? = nil,
                items: [Int64]? = nil,
                extrusions: [[String: Any]]? = nil,
                overallHeight: Double? = nil,
                overallWidth: Double? = nil,
                attributes: [String: Any]? = nil,
                psets: [String: [String: Any]]? = nil,
                quantities: [String: [String: Any]]? = nil,
                extra: [String: Any] = [:]) {
        self.base = base
        self.external = external
        self.loadBearing = loadBearing
        self.extendStart = extendStart
        self.extendEnd = extendEnd
        self.openings = openings
        self.name = name
        self.description = description
        self.objectType = objectType
        self.tag = tag
        self.predefinedType = predefinedType
        self.longName = longName
        self.guid = guid
        self.key = key
        self.storey = storey
        self.material = material
        self.type = type
        self.color = color
        self.placement = placement
        self.items = items
        self.extrusions = extrusions
        self.overallHeight = overallHeight
        self.overallWidth = overallWidth
        self.attributes = attributes
        self.psets = psets
        self.quantities = quantities
        self.extra = extra
    }

    /// The request fields (JSON names, nil fields left out, `extra` merged last).
    public var fields: [String: Any] {
        var d: [String: Any] = [:]
        put(&d, "base", base)
        put(&d, "external", external)
        put(&d, "load_bearing", loadBearing)
        put(&d, "extend_start", extendStart)
        put(&d, "extend_end", extendEnd)
        put(&d, "openings", openings?.map { $0.fields })
        put(&d, "name", name)
        put(&d, "description", description)
        put(&d, "object_type", objectType)
        put(&d, "tag", tag)
        put(&d, "predefined_type", predefinedType)
        put(&d, "long_name", longName)
        put(&d, "guid", guid)
        put(&d, "key", key)
        put(&d, "storey", storey)
        put(&d, "material", material)
        put(&d, "type", type)
        put(&d, "color", color)
        put(&d, "placement", placement)
        put(&d, "items", items)
        put(&d, "extrusions", extrusions)
        put(&d, "overall_height", overallHeight)
        put(&d, "overall_width", overallWidth)
        put(&d, "attributes", attributes)
        put(&d, "psets", psets)
        put(&d, "quantities", quantities)
        for (k, v) in extra { d[k] = v }
        return d
    }
}

/// Options of `Building.slab(thickness:options:)`, plus every `ElementFields` field.
/// Every field is optional: nil fields are left out of the request.
public struct SlabOptions: RequestOptions {
    /// Rectangle [x0, y0, x1, y1].
    public var rect: [Double]?
    /// Outline [[x, y], ...] (instead of `rect`).
    public var outline: [[Double]]?
    /// Height of the top face above the storey (default 0).
    public var elevation: Double?
    /// Holes, each an outline [[x, y], ...].
    public var holes: [[[Double]]]?
    /// IFC class (JSON "class"): "IfcSlab" (default), "IfcRoof", "IfcCovering", ...
    public var ifcClass: String?
    /// Name (for a space: its number).
    public var name: String?
    /// Description.
    public var description: String?
    /// ObjectType.
    public var objectType: String?
    /// Tag (e.g. a host id or mark).
    public var tag: String?
    /// PredefinedType, e.g. "FLOOR", "SOLIDWALL".
    public var predefinedType: String?
    /// LongName (spaces).
    public var longName: String?
    /// GlobalId to use (22-char IFC form or a UUID).
    public var guid: String?
    /// Stable host id (e.g. a Revit UniqueId) that gives the same GlobalId on every export.
    public var key: String?
    /// Storey name (String) or id (Int64); the last storey added when nil.
    public var storey: Any?
    /// Material name (String) or id (Int64).
    public var material: Any?
    /// Element type name (String) or id (Int64, from `Building.type(_:name:fields:)`).
    public var type: Any?
    /// Colour: a name, "#RRGGBB", "#RRGGBBAA" or [r, g, b].
    public var color: Any?
    /// Placement: `["origin": [x, y, z], "x_axis": ..., "z_axis": ...]` or a 16-number matrix.
    public var placement: Any?
    /// Geometry items from `Building.mesh(positions:indices:color:)` / `Building.extrusion(profile:depth:fields:)`.
    public var items: [Int64]?
    /// Inline extrusions: `["profile": ..., "depth": ..., "position"?, "direction"?, "color"?]`.
    public var extrusions: [[String: Any]]?
    /// OverallHeight (doors, windows).
    public var overallHeight: Double?
    /// OverallWidth (doors, windows).
    public var overallWidth: Double?
    /// Attributes only this class has, by name, e.g. `["NominalDiameter": 0.016]`.
    public var attributes: [String: Any]?
    /// Property sets: set name -> property name -> value, e.g. `["Pset_WallCommon": ["FireRating": "REI60"]]`.
    public var psets: [String: [String: Any]]?
    /// Quantity sets: set name -> quantity name -> value (kind from the name, or `["type": "volume", "value": 2.4]`).
    public var quantities: [String: [String: Any]]?
    /// More request fields by JSON name (for options without a property here); merged last, so they win.
    public var extra: [String: Any]

    /// Creates the options; every argument is optional.
    public init(rect: [Double]? = nil,
                outline: [[Double]]? = nil,
                elevation: Double? = nil,
                holes: [[[Double]]]? = nil,
                ifcClass: String? = nil,
                name: String? = nil,
                description: String? = nil,
                objectType: String? = nil,
                tag: String? = nil,
                predefinedType: String? = nil,
                longName: String? = nil,
                guid: String? = nil,
                key: String? = nil,
                storey: Any? = nil,
                material: Any? = nil,
                type: Any? = nil,
                color: Any? = nil,
                placement: Any? = nil,
                items: [Int64]? = nil,
                extrusions: [[String: Any]]? = nil,
                overallHeight: Double? = nil,
                overallWidth: Double? = nil,
                attributes: [String: Any]? = nil,
                psets: [String: [String: Any]]? = nil,
                quantities: [String: [String: Any]]? = nil,
                extra: [String: Any] = [:]) {
        self.rect = rect
        self.outline = outline
        self.elevation = elevation
        self.holes = holes
        self.ifcClass = ifcClass
        self.name = name
        self.description = description
        self.objectType = objectType
        self.tag = tag
        self.predefinedType = predefinedType
        self.longName = longName
        self.guid = guid
        self.key = key
        self.storey = storey
        self.material = material
        self.type = type
        self.color = color
        self.placement = placement
        self.items = items
        self.extrusions = extrusions
        self.overallHeight = overallHeight
        self.overallWidth = overallWidth
        self.attributes = attributes
        self.psets = psets
        self.quantities = quantities
        self.extra = extra
    }

    /// The request fields (JSON names, nil fields left out, `extra` merged last).
    public var fields: [String: Any] {
        var d: [String: Any] = [:]
        put(&d, "rect", rect)
        put(&d, "outline", outline)
        put(&d, "elevation", elevation)
        put(&d, "holes", holes)
        put(&d, "class", ifcClass)
        put(&d, "name", name)
        put(&d, "description", description)
        put(&d, "object_type", objectType)
        put(&d, "tag", tag)
        put(&d, "predefined_type", predefinedType)
        put(&d, "long_name", longName)
        put(&d, "guid", guid)
        put(&d, "key", key)
        put(&d, "storey", storey)
        put(&d, "material", material)
        put(&d, "type", type)
        put(&d, "color", color)
        put(&d, "placement", placement)
        put(&d, "items", items)
        put(&d, "extrusions", extrusions)
        put(&d, "overall_height", overallHeight)
        put(&d, "overall_width", overallWidth)
        put(&d, "attributes", attributes)
        put(&d, "psets", psets)
        put(&d, "quantities", quantities)
        for (k, v) in extra { d[k] = v }
        return d
    }
}

/// Options of `Building.space(height:options:)`, plus every `ElementFields` field: `name` is the room number, `longName` the room name.
/// Every field is optional: nil fields are left out of the request.
public struct SpaceOptions: RequestOptions {
    /// Rectangle [x0, y0, x1, y1].
    public var rect: [Double]?
    /// Outline [[x, y], ...] (instead of `rect`).
    public var outline: [[Double]]?
    /// Base height above the storey.
    public var base: Double?
    /// Name (for a space: its number).
    public var name: String?
    /// Description.
    public var description: String?
    /// ObjectType.
    public var objectType: String?
    /// Tag (e.g. a host id or mark).
    public var tag: String?
    /// PredefinedType, e.g. "FLOOR", "SOLIDWALL".
    public var predefinedType: String?
    /// LongName (spaces).
    public var longName: String?
    /// GlobalId to use (22-char IFC form or a UUID).
    public var guid: String?
    /// Stable host id (e.g. a Revit UniqueId) that gives the same GlobalId on every export.
    public var key: String?
    /// Storey name (String) or id (Int64); the last storey added when nil.
    public var storey: Any?
    /// Material name (String) or id (Int64).
    public var material: Any?
    /// Element type name (String) or id (Int64, from `Building.type(_:name:fields:)`).
    public var type: Any?
    /// Colour: a name, "#RRGGBB", "#RRGGBBAA" or [r, g, b].
    public var color: Any?
    /// Placement: `["origin": [x, y, z], "x_axis": ..., "z_axis": ...]` or a 16-number matrix.
    public var placement: Any?
    /// Geometry items from `Building.mesh(positions:indices:color:)` / `Building.extrusion(profile:depth:fields:)`.
    public var items: [Int64]?
    /// Inline extrusions: `["profile": ..., "depth": ..., "position"?, "direction"?, "color"?]`.
    public var extrusions: [[String: Any]]?
    /// OverallHeight (doors, windows).
    public var overallHeight: Double?
    /// OverallWidth (doors, windows).
    public var overallWidth: Double?
    /// Attributes only this class has, by name, e.g. `["NominalDiameter": 0.016]`.
    public var attributes: [String: Any]?
    /// Property sets: set name -> property name -> value, e.g. `["Pset_WallCommon": ["FireRating": "REI60"]]`.
    public var psets: [String: [String: Any]]?
    /// Quantity sets: set name -> quantity name -> value (kind from the name, or `["type": "volume", "value": 2.4]`).
    public var quantities: [String: [String: Any]]?
    /// More request fields by JSON name (for options without a property here); merged last, so they win.
    public var extra: [String: Any]

    /// Creates the options; every argument is optional.
    public init(rect: [Double]? = nil,
                outline: [[Double]]? = nil,
                base: Double? = nil,
                name: String? = nil,
                description: String? = nil,
                objectType: String? = nil,
                tag: String? = nil,
                predefinedType: String? = nil,
                longName: String? = nil,
                guid: String? = nil,
                key: String? = nil,
                storey: Any? = nil,
                material: Any? = nil,
                type: Any? = nil,
                color: Any? = nil,
                placement: Any? = nil,
                items: [Int64]? = nil,
                extrusions: [[String: Any]]? = nil,
                overallHeight: Double? = nil,
                overallWidth: Double? = nil,
                attributes: [String: Any]? = nil,
                psets: [String: [String: Any]]? = nil,
                quantities: [String: [String: Any]]? = nil,
                extra: [String: Any] = [:]) {
        self.rect = rect
        self.outline = outline
        self.base = base
        self.name = name
        self.description = description
        self.objectType = objectType
        self.tag = tag
        self.predefinedType = predefinedType
        self.longName = longName
        self.guid = guid
        self.key = key
        self.storey = storey
        self.material = material
        self.type = type
        self.color = color
        self.placement = placement
        self.items = items
        self.extrusions = extrusions
        self.overallHeight = overallHeight
        self.overallWidth = overallWidth
        self.attributes = attributes
        self.psets = psets
        self.quantities = quantities
        self.extra = extra
    }

    /// The request fields (JSON names, nil fields left out, `extra` merged last).
    public var fields: [String: Any] {
        var d: [String: Any] = [:]
        put(&d, "rect", rect)
        put(&d, "outline", outline)
        put(&d, "base", base)
        put(&d, "name", name)
        put(&d, "description", description)
        put(&d, "object_type", objectType)
        put(&d, "tag", tag)
        put(&d, "predefined_type", predefinedType)
        put(&d, "long_name", longName)
        put(&d, "guid", guid)
        put(&d, "key", key)
        put(&d, "storey", storey)
        put(&d, "material", material)
        put(&d, "type", type)
        put(&d, "color", color)
        put(&d, "placement", placement)
        put(&d, "items", items)
        put(&d, "extrusions", extrusions)
        put(&d, "overall_height", overallHeight)
        put(&d, "overall_width", overallWidth)
        put(&d, "attributes", attributes)
        put(&d, "psets", psets)
        put(&d, "quantities", quantities)
        for (k, v) in extra { d[k] = v }
        return d
    }
}

/// Options of `Building.column(at:height:options:)`: width and depth, or diameter; plus every `ElementFields` field.
/// Every field is optional: nil fields are left out of the request.
public struct ColumnOptions: RequestOptions {
    /// Section width (rectangular column).
    public var width: Double?
    /// Section depth (rectangular column).
    public var depth: Double?
    /// Diameter (round column).
    public var diameter: Double?
    /// Rotation in degrees.
    public var rotation: Double?
    /// Base height above the storey.
    public var base: Double?
    /// Name (for a space: its number).
    public var name: String?
    /// Description.
    public var description: String?
    /// ObjectType.
    public var objectType: String?
    /// Tag (e.g. a host id or mark).
    public var tag: String?
    /// PredefinedType, e.g. "FLOOR", "SOLIDWALL".
    public var predefinedType: String?
    /// LongName (spaces).
    public var longName: String?
    /// GlobalId to use (22-char IFC form or a UUID).
    public var guid: String?
    /// Stable host id (e.g. a Revit UniqueId) that gives the same GlobalId on every export.
    public var key: String?
    /// Storey name (String) or id (Int64); the last storey added when nil.
    public var storey: Any?
    /// Material name (String) or id (Int64).
    public var material: Any?
    /// Element type name (String) or id (Int64, from `Building.type(_:name:fields:)`).
    public var type: Any?
    /// Colour: a name, "#RRGGBB", "#RRGGBBAA" or [r, g, b].
    public var color: Any?
    /// Placement: `["origin": [x, y, z], "x_axis": ..., "z_axis": ...]` or a 16-number matrix.
    public var placement: Any?
    /// Geometry items from `Building.mesh(positions:indices:color:)` / `Building.extrusion(profile:depth:fields:)`.
    public var items: [Int64]?
    /// Inline extrusions: `["profile": ..., "depth": ..., "position"?, "direction"?, "color"?]`.
    public var extrusions: [[String: Any]]?
    /// OverallHeight (doors, windows).
    public var overallHeight: Double?
    /// OverallWidth (doors, windows).
    public var overallWidth: Double?
    /// Attributes only this class has, by name, e.g. `["NominalDiameter": 0.016]`.
    public var attributes: [String: Any]?
    /// Property sets: set name -> property name -> value, e.g. `["Pset_WallCommon": ["FireRating": "REI60"]]`.
    public var psets: [String: [String: Any]]?
    /// Quantity sets: set name -> quantity name -> value (kind from the name, or `["type": "volume", "value": 2.4]`).
    public var quantities: [String: [String: Any]]?
    /// More request fields by JSON name (for options without a property here); merged last, so they win.
    public var extra: [String: Any]

    /// Creates the options; every argument is optional.
    public init(width: Double? = nil,
                depth: Double? = nil,
                diameter: Double? = nil,
                rotation: Double? = nil,
                base: Double? = nil,
                name: String? = nil,
                description: String? = nil,
                objectType: String? = nil,
                tag: String? = nil,
                predefinedType: String? = nil,
                longName: String? = nil,
                guid: String? = nil,
                key: String? = nil,
                storey: Any? = nil,
                material: Any? = nil,
                type: Any? = nil,
                color: Any? = nil,
                placement: Any? = nil,
                items: [Int64]? = nil,
                extrusions: [[String: Any]]? = nil,
                overallHeight: Double? = nil,
                overallWidth: Double? = nil,
                attributes: [String: Any]? = nil,
                psets: [String: [String: Any]]? = nil,
                quantities: [String: [String: Any]]? = nil,
                extra: [String: Any] = [:]) {
        self.width = width
        self.depth = depth
        self.diameter = diameter
        self.rotation = rotation
        self.base = base
        self.name = name
        self.description = description
        self.objectType = objectType
        self.tag = tag
        self.predefinedType = predefinedType
        self.longName = longName
        self.guid = guid
        self.key = key
        self.storey = storey
        self.material = material
        self.type = type
        self.color = color
        self.placement = placement
        self.items = items
        self.extrusions = extrusions
        self.overallHeight = overallHeight
        self.overallWidth = overallWidth
        self.attributes = attributes
        self.psets = psets
        self.quantities = quantities
        self.extra = extra
    }

    /// The request fields (JSON names, nil fields left out, `extra` merged last).
    public var fields: [String: Any] {
        var d: [String: Any] = [:]
        put(&d, "width", width)
        put(&d, "depth", depth)
        put(&d, "diameter", diameter)
        put(&d, "rotation", rotation)
        put(&d, "base", base)
        put(&d, "name", name)
        put(&d, "description", description)
        put(&d, "object_type", objectType)
        put(&d, "tag", tag)
        put(&d, "predefined_type", predefinedType)
        put(&d, "long_name", longName)
        put(&d, "guid", guid)
        put(&d, "key", key)
        put(&d, "storey", storey)
        put(&d, "material", material)
        put(&d, "type", type)
        put(&d, "color", color)
        put(&d, "placement", placement)
        put(&d, "items", items)
        put(&d, "extrusions", extrusions)
        put(&d, "overall_height", overallHeight)
        put(&d, "overall_width", overallWidth)
        put(&d, "attributes", attributes)
        put(&d, "psets", psets)
        put(&d, "quantities", quantities)
        for (k, v) in extra { d[k] = v }
        return d
    }
}

/// Options of `Building.beam(start:end:width:height:options:)`, plus every `ElementFields` field.
/// Every field is optional: nil fields are left out of the request.
public struct BeamOptions: RequestOptions {
    /// Where the axis runs in the section: "center" (default), "top" or "bottom".
    public var justify: String?
    /// Name (for a space: its number).
    public var name: String?
    /// Description.
    public var description: String?
    /// ObjectType.
    public var objectType: String?
    /// Tag (e.g. a host id or mark).
    public var tag: String?
    /// PredefinedType, e.g. "FLOOR", "SOLIDWALL".
    public var predefinedType: String?
    /// LongName (spaces).
    public var longName: String?
    /// GlobalId to use (22-char IFC form or a UUID).
    public var guid: String?
    /// Stable host id (e.g. a Revit UniqueId) that gives the same GlobalId on every export.
    public var key: String?
    /// Storey name (String) or id (Int64); the last storey added when nil.
    public var storey: Any?
    /// Material name (String) or id (Int64).
    public var material: Any?
    /// Element type name (String) or id (Int64, from `Building.type(_:name:fields:)`).
    public var type: Any?
    /// Colour: a name, "#RRGGBB", "#RRGGBBAA" or [r, g, b].
    public var color: Any?
    /// Placement: `["origin": [x, y, z], "x_axis": ..., "z_axis": ...]` or a 16-number matrix.
    public var placement: Any?
    /// Geometry items from `Building.mesh(positions:indices:color:)` / `Building.extrusion(profile:depth:fields:)`.
    public var items: [Int64]?
    /// Inline extrusions: `["profile": ..., "depth": ..., "position"?, "direction"?, "color"?]`.
    public var extrusions: [[String: Any]]?
    /// OverallHeight (doors, windows).
    public var overallHeight: Double?
    /// OverallWidth (doors, windows).
    public var overallWidth: Double?
    /// Attributes only this class has, by name, e.g. `["NominalDiameter": 0.016]`.
    public var attributes: [String: Any]?
    /// Property sets: set name -> property name -> value, e.g. `["Pset_WallCommon": ["FireRating": "REI60"]]`.
    public var psets: [String: [String: Any]]?
    /// Quantity sets: set name -> quantity name -> value (kind from the name, or `["type": "volume", "value": 2.4]`).
    public var quantities: [String: [String: Any]]?
    /// More request fields by JSON name (for options without a property here); merged last, so they win.
    public var extra: [String: Any]

    /// Creates the options; every argument is optional.
    public init(justify: String? = nil,
                name: String? = nil,
                description: String? = nil,
                objectType: String? = nil,
                tag: String? = nil,
                predefinedType: String? = nil,
                longName: String? = nil,
                guid: String? = nil,
                key: String? = nil,
                storey: Any? = nil,
                material: Any? = nil,
                type: Any? = nil,
                color: Any? = nil,
                placement: Any? = nil,
                items: [Int64]? = nil,
                extrusions: [[String: Any]]? = nil,
                overallHeight: Double? = nil,
                overallWidth: Double? = nil,
                attributes: [String: Any]? = nil,
                psets: [String: [String: Any]]? = nil,
                quantities: [String: [String: Any]]? = nil,
                extra: [String: Any] = [:]) {
        self.justify = justify
        self.name = name
        self.description = description
        self.objectType = objectType
        self.tag = tag
        self.predefinedType = predefinedType
        self.longName = longName
        self.guid = guid
        self.key = key
        self.storey = storey
        self.material = material
        self.type = type
        self.color = color
        self.placement = placement
        self.items = items
        self.extrusions = extrusions
        self.overallHeight = overallHeight
        self.overallWidth = overallWidth
        self.attributes = attributes
        self.psets = psets
        self.quantities = quantities
        self.extra = extra
    }

    /// The request fields (JSON names, nil fields left out, `extra` merged last).
    public var fields: [String: Any] {
        var d: [String: Any] = [:]
        put(&d, "justify", justify)
        put(&d, "name", name)
        put(&d, "description", description)
        put(&d, "object_type", objectType)
        put(&d, "tag", tag)
        put(&d, "predefined_type", predefinedType)
        put(&d, "long_name", longName)
        put(&d, "guid", guid)
        put(&d, "key", key)
        put(&d, "storey", storey)
        put(&d, "material", material)
        put(&d, "type", type)
        put(&d, "color", color)
        put(&d, "placement", placement)
        put(&d, "items", items)
        put(&d, "extrusions", extrusions)
        put(&d, "overall_height", overallHeight)
        put(&d, "overall_width", overallWidth)
        put(&d, "attributes", attributes)
        put(&d, "psets", psets)
        put(&d, "quantities", quantities)
        for (k, v) in extra { d[k] = v }
        return d
    }
}
