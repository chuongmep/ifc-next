// ifcnext for Swift over the frozen C ABI.
//
//   let m = try Model(path: "model.ifc")
//   print(try m.info()["schema"]!, try m.count(types: ["IfcWall"]))
//   for rec in try m.elements(types: ["IfcWall"]) { print(try rec.get()) }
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
