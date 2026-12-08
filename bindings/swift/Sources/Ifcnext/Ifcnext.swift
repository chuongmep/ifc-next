// ifcnext for Swift over the frozen C ABI.
//
//   let m = try Model(path: "model.ifc")
//   print(try m.info()["schema"]!, try m.count(types: ["IfcWall"]))
//   for rec in try m.elements(types: ["IfcWall"]) { print(try rec.get()) }
//
// Writing a file:
//
//   let w = try Writer(path: "flat.ifc", units: "mm")
//   _ = try w.storey("Level 1", elevation: 0)
//   _ = try w.wall(start: [0, 0], end: [6000, 0], thickness: 200, height: 3000,
//                  fields: ["openings": [["offset": 1000, "width": 900, "height": 2100]]])
//   _ = try w.slab(thickness: 200, fields: ["rect": [0, 0, 6000, 4000]])
//   let summary = try w.finish()   // close() also finishes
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
// Records are Foundation JSON values ([String: Any]); every feature is a JSON op:
// handle.call(op, args) / handle.stream(op, args).
import CIfcnext
import Foundation

public struct IfcError: Error, CustomStringConvertible {
    public let code: String
    public let message: String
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
    return String(decoding: try JSONSerialization.data(withJSONObject: r), as: UTF8.self)
}

func ensureABI() throws {
    let v = ifcnext_abi_version()
    if v != abiVersion { throw IfcError(code: "abi", message: "library ABI \(v), binding expects \(abiVersion)") }
}

/// Any ABI object (model, writer, ...).
public class Handle {
    var h: OpaquePointer?
    public let description: Any?

    init(_ op: String, _ args: [String: Any?]) throws {
        try ensureABI()
        var j = ifcnext_bytes(ptr: nil, len: 0)
        var out: OpaquePointer?
        let st = ifcnext_new(try request(op, args), &out, &j)
        description = try check(st, take(j))
        h = out
    }

    deinit { close() }

    public func close() {
        if let h = h { ifcnext_close(h) }
        h = nil
    }

    func live() throws -> OpaquePointer {
        guard let h = h else { throw IfcError(code: "closed", message: "handle is closed") }
        return h
    }

    /// One operation: (json, binary side buffer).
    public func callRaw(_ op: String, _ args: [String: Any?] = [:], input: Data = Data()) throws -> (Any?, Data) {
        try Ifcnext.callRaw(live(), op, args, input)
    }

    public func call(_ op: String, _ args: [String: Any?] = [:]) throws -> Any? { try callRaw(op, args).0 }

    /// A streaming operation; request errors are thrown here, eagerly.
    public func stream(_ op: String, _ args: [String: Any?] = [:]) throws -> Records {
        var j = ifcnext_bytes(ptr: nil, len: 0)
        var s: OpaquePointer?
        let st = ifcnext_stream(try live(), try request(op, args), nil, 0, &s, &j)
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

/// Iterates a stream. Each element is a Result so errors mid-stream surface per record.
public final class Records: Sequence, IteratorProtocol {
    var s: OpaquePointer?
    init(_ s: OpaquePointer) { self.s = s }
    deinit { close() }

    public func next() -> Result<Any, Error>? {
        guard let s = s else { return nil }
        var j = ifcnext_bytes(ptr: nil, len: 0), b = ifcnext_bytes(ptr: nil, len: 0)
        let st = ifcnext_next(s, &j, &b)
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

    public func close() {
        if let s = s { ifcnext_stream_close(s) }
        s = nil
    }
}

/// A read-only IFC model.
public final class Model: Handle {
    public init(path: String) throws { try super.init("open", ["path": path]) }

    public func info() throws -> [String: Any] { try call("info") as? [String: Any] ?? [:] }

    public func count(types: [String]? = nil, where filters: [String]? = nil) throws -> Int {
        let r = try call("count", ["types": types, "where": filters]) as? [String: Any]
        return (r?["count"] as? NSNumber)?.intValue ?? 0
    }

    public func get(_ ids: [Int]) throws -> [Any] { try call("get", ["ids": ids]) as? [Any] ?? [] }

    public func elements(types: [String]? = nil, where filters: [String]? = nil,
                         select: [String]? = nil, limit: Int? = nil) throws -> Records {
        try stream("elements", ["types": types, "where": filters, "select": select, "limit": limit])
    }
}

/// A stateless operation, e.g. `try call("version")`.
public func call(_ op: String, _ args: [String: Any?] = [:]) throws -> Any? {
    try ensureABI()
    return try callRaw(nil, op, args, Data()).0
}

func replyID(_ r: [String: Any], _ key: String) throws -> Int64 {
    guard let n = r[key] as? NSNumber else {
        throw IfcError(code: "bad_reply", message: "\(key) is not a number")
    }
    return n.int64Value
}

/// The building operations shared by Writer and Editor. Lengths are in the
/// file's units; heights (base, elevation, sill, z of beam/box) are relative to
/// the storey. `fields` holds extra request fields (name, material, type, color,
/// psets, quantities, storey, key, ...; see docs/ABI.md), merged on top of the
/// fixed arguments.
public class Building: Handle {
    /// Any writer operation; returns the decoded JSON reply.
    public func call(_ op: String, fields: [String: Any]) throws -> [String: Any] {
        try send(op, [:], fields)
    }

    func send(_ op: String, _ fixed: [String: Any?], _ fields: [String: Any]) throws -> [String: Any] {
        var a = fixed
        for (k, v) in fields { a.updateValue(v, forKey: k) }
        return try call(op, a) as? [String: Any] ?? [:]
    }

    public func storey(_ name: String, elevation: Double = 0, fields: [String: Any] = [:]) throws -> Int64 {
        try replyID(send("storey", ["name": name, "elevation": elevation], fields), "id")
    }

    /// `color`: a name, "#rrggbb" or [r, g, b].
    public func material(_ name: String, color: Any? = nil, fields: [String: Any] = [:]) throws -> Int64 {
        try replyID(send("material", ["name": name, "color": color], fields), "id")
    }

    public func type(_ ifcClass: String, name: String? = nil, fields: [String: Any] = [:]) throws -> Int64 {
        try replyID(send("type", ["class": ifcClass, "name": name], fields), "id")
    }

    /// Flat x,y,z positions and 0-based triangle indices; returns the geometry item.
    public func mesh(positions: [Double], indices: [Int], color: Any? = nil) throws -> Int64 {
        try replyID(send("mesh", ["positions": positions, "indices": indices, "color": color], [:]), "item")
    }

    /// `fields`: position, direction, color. Returns the geometry item.
    public func extrusion(profile: [String: Any], depth: Double, fields: [String: Any] = [:]) throws -> Int64 {
        try replyID(send("extrusion", ["profile": profile, "depth": depth], fields), "item")
    }

    /// Any element in world coordinates (items, extrusions, meshes, placement, openings, ...): {id, guid}.
    public func element(_ ifcClass: String, fields: [String: Any] = [:]) throws -> [String: Any] {
        try send("element", ["class": ifcClass], fields)
    }

    /// Cut an opening into `host`; `fields["fill"]` is an element id or an element request.
    public func opening(host: Int64, fields: [String: Any] = [:]) throws -> [String: Any] {
        try send("opening", ["host": host], fields)
    }

    /// Returns the property set id, nil when nothing was written.
    public func pset(element: Any, name: String, properties: [String: Any]? = nil,
                     quantities: [String: Any]? = nil) throws -> Int64? {
        let r = try send("pset", ["element": element, "name": name,
                                  "properties": properties, "quantities": quantities], [:])
        return (r["id"] as? NSNumber)?.int64Value
    }

    /// A straight wall; `fields["openings"] = [[offset, width, height, sill?, kind?, name?, fill?]]`.
    public func wall(start: [Double], end: [Double], thickness: Double, height: Double,
                     fields: [String: Any] = [:]) throws -> [String: Any] {
        try send("wall", ["start": start, "end": end, "thickness": thickness, "height": height], fields)
    }

    /// `fields["rect"] = [x0, y0, x1, y1]` or `fields["outline"] = [[x, y], ...]`; `fields["class"] = "IfcRoof"`, ...
    public func slab(thickness: Double, fields: [String: Any] = [:]) throws -> [String: Any] {
        try send("slab", ["thickness": thickness], fields)
    }

    public func space(height: Double, fields: [String: Any] = [:]) throws -> [String: Any] {
        try send("space", ["height": height], fields)
    }

    /// `fields`: width/depth (rectangle) or diameter, rotation in degrees.
    public func column(at: [Double], height: Double, fields: [String: Any] = [:]) throws -> [String: Any] {
        try send("column", ["at": at, "height": height], fields)
    }

    public func beam(start: [Double], end: [Double], width: Double, height: Double,
                     fields: [String: Any] = [:]) throws -> [String: Any] {
        try send("beam", ["start": start, "end": end, "width": width, "height": height], fields)
    }

    /// A box-shaped element (furniture, equipment, ...) from its min and max corners.
    public func box(_ ifcClass: String, min: [Double], max: [Double], fields: [String: Any] = [:]) throws -> [String: Any] {
        try send("box", ["class": ifcClass, "min": min, "max": max], fields)
    }
}

/// Creates an IFC file (`{"op":"writer.new"}`). Every method writes at once;
/// `finish()` (or `close()`) completes the file. Lengths are in `units`.
public final class Writer: Building {
    /// The summary once the file is finished.
    public private(set) var summary: [String: Any]? = nil

    public init(path: String, schema: String = "IFC4", units: String = "m", options: [String: Any] = [:]) throws {
        var args: [String: Any?] = ["schema": schema, "units": units]
        for (k, v) in options { args.updateValue(v, forKey: k) }
        args.updateValue(path, forKey: "path")
        try super.init("writer.new", args)
    }

    /// Complete the file; returns the summary (counts and warnings). Later calls return the same summary.
    @discardableResult
    public func finish() throws -> [String: Any] {
        if let s = summary { return s }
        let s = try send("finish", [:], [:])
        summary = s
        return s
    }

    /// Finishes the file if needed and releases the writer; safe to call twice.
    public override func close() {
        if h != nil && summary == nil { _ = try? finish() }
        super.close()
    }
}

/// Edits an existing IFC file (`{"op":"editor.open"}`): change attributes,
/// properties and quantities, delete elements, add new ones with the building
/// operations (storey-local coordinates, in the file's units). Nothing is
/// written until `save()`. Elements are ids (Int64) or GlobalIds (String); nil
/// clears an attribute or removes a property.
public final class Editor: Building {
    public init(path: String) throws {
        try super.init("editor.open", ["path": path])
    }

    /// One attribute (Name, Description, ObjectType, Tag, PredefinedType, ... or an index).
    @discardableResult
    public func setAttribute(_ id: Int64, _ attribute: String, _ value: Any?) throws -> [String: Any] {
        try setAttributes(id, [attribute: value ?? NSNull()])
    }

    @discardableResult
    public func setAttributes(_ id: Int64, _ attributes: [String: Any]) throws -> [String: Any] {
        try send("set_attribute", ["id": id, "attributes": attributes], [:])
    }

    /// One property of `element` in `pset` (the set is created when missing).
    @discardableResult
    public func setProperty(_ element: Any, pset: String, _ name: String, _ value: Any?) throws -> [String: Any] {
        try setProperties(element, pset: pset, [name: value ?? NSNull()])
    }

    @discardableResult
    public func setProperties(_ element: Any, pset: String, _ properties: [String: Any]) throws -> [String: Any] {
        try send("set_property", ["element": element, "pset": pset, "properties": properties], [:])
    }

    /// One quantity; `kind` (length, area, volume, count, weight, time) nil infers it from the name.
    @discardableResult
    public func setQuantity(_ element: Any, qto: String, _ name: String, _ value: Double, kind: String? = nil) throws -> [String: Any] {
        try send("set_quantity", ["element": element, "qto": qto, "name": name, "value": value, "kind": kind], [:])
    }

    /// `quantities`: [name: number or ["type": .., "value": ..]].
    @discardableResult
    public func setQuantities(_ element: Any, qto: String, _ quantities: [String: Any]) throws -> [String: Any] {
        try send("set_quantity", ["element": element, "qto": qto, "quantities": quantities], [:])
    }

    /// Deletes elements with what only they use; returns {deleted: [ids], relationships, property_sets, updated}.
    @discardableResult
    public func delete(_ ids: [Any]) throws -> [String: Any] {
        try send("delete_element", ["ids": ids], [:])
    }

    /// The current (edited) records; deleted ids are NSNull.
    public func get(_ ids: [Int64]) throws -> [Any] { try call("get", ["ids": ids]) as? [Any] ?? [] }

    /// {path, schema, entities, changed, added, deleted, next_id}.
    public func status() throws -> [String: Any] { try send("status", [:], [:]) }

    /// Writes the edits to `path` (nil: the opened file, atomically); an existing path needs `overwrite`.
    @discardableResult
    public func save(_ path: String? = nil, overwrite: Bool = false) throws -> [String: Any] {
        try send("save", ["path": path, "overwrite": overwrite ? true : nil], [:])
    }
}

/// Write a whole IFC file in one call: writer options plus a list of operations
/// (`["op": "wall", ...]`). Returns {summary, results, path}; the file appears
/// only when every operation succeeded.
public func create(path: String, ops: [[String: Any]], options: [String: Any] = [:]) throws -> [String: Any] {
    var args: [String: Any?] = [:]
    for (k, v) in options { args.updateValue(v, forKey: k) }
    args.updateValue(path, forKey: "path")
    args.updateValue(ops, forKey: "ops")
    return try call("create", args) as? [String: Any] ?? [:]
}

/// Edit an IFC file in one call: the operations (`["op": "set_property", ...]`
/// or any building operation) run in order and are saved to `output` (nil: in
/// place) only when every one succeeded. Returns {path, saved, results}.
public func edit(path: String, ops: [[String: Any]], output: String? = nil, overwrite: Bool = false) throws -> [String: Any] {
    try call("edit", ["path": path, "ops": ops, "output": output, "overwrite": overwrite ? true : nil]) as? [String: Any] ?? [:]
}
