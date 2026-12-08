# ifcnext for Ruby via Fiddle (stdlib): no gem, no compile step.
#
#   require_relative "ifcnext"
#   Ifcnext.open("model.ifc") do |m|
#     p m.info["schema"], m.count(types: ["IfcWall"])
#     m.elements(types: ["IfcWall"], select: %w[id name]).each { |rec| p rec }
#   end
#
#   Ifcnext::Writer.open("new.ifc", units: "mm") do |w|   # create IFC files
#     w.storey("Level 1", 0)
#     w.wall([0, 0], [5000, 0], thickness: 200, height: 3000)
#   end
#
#   Ifcnext::Editor.open("new.ifc") do |e|                 # edit IFC files
#     e.set_property(id, "Pset_WallCommon", "IsExternal", true)
#     e.save("edited.ifc")                                  # no path: in place
#   end
#
# Library: IFCNEXT_LIB, or ifcnext.dll / libifcnext.so / libifcnext.dylib on the loader
# path. Every feature is a JSON op: handle.call(op, **args) / handle.stream(op, **args).
require "fiddle"
require "rbconfig"
require "json"

module Ifcnext
  ABI_VERSION = 1
  OK = 0
  END_ = 1
  PANIC = -2

  # An operation failed; +code+ is the ABI error code (bad_request, io, ifc, ...).
  class Error < StandardError
    attr_reader :code, :detail

    def initialize(code, detail)
      super("#{code}: #{detail}")
      @code = code
      @detail = detail
    end
  end

  module Native
    P = Fiddle::TYPE_VOIDP
    I = Fiddle::TYPE_INT
    Z = Fiddle::TYPE_SIZE_T
    V = Fiddle::TYPE_VOID

    def self.lib_name
      case RbConfig::CONFIG["host_os"]
      when /mswin|mingw|cygwin/ then "ifcnext.dll"
      when /darwin/ then "libifcnext.dylib"
      else "libifcnext.so"
      end
    end

    # IFCNEXT_LIB, else the library packed in the gem (native/<os>-<arch>/), else the loader path
    def self.lib_path
      return ENV["IFCNEXT_LIB"] unless ENV.fetch("IFCNEXT_LIB", "").empty?

      os = case RbConfig::CONFIG["host_os"]
           when /mswin|mingw|cygwin/ then "win"
           when /darwin/ then "osx"
           else "linux"
           end
      arch = RbConfig::CONFIG["host_cpu"] =~ /arm64|aarch64/ ? "arm64" : "x64"
      [File.join(__dir__, "native", "#{os}-#{arch}", lib_name), File.join(__dir__, lib_name)].find { |p| File.file?(p) } || lib_name
    end

    LIB = Fiddle.dlopen(lib_path)
    WIN = RbConfig::CONFIG["host_os"] =~ /mswin|mingw|cygwin/

    def self.fn(name, args, ret) = Fiddle::Function.new(LIB[name], args, ret)

    ABI = fn("ifcnext_abi_version", [], I)
    NEW = fn("ifcnext_new", [P, P, P], I)
    CALL = fn("ifcnext_call", [P, P, P, Z, P, P], I)
    STREAM = fn("ifcnext_stream", [P, P, P, Z, P, P], I)
    NEXT = fn("ifcnext_next", [P, P, P], I)
    STREAM_CLOSE = fn("ifcnext_stream_close", [P], V)
    CLOSE = fn("ifcnext_close", [P], V)
    # ifcnext_free takes a 16-byte struct by value, which Fiddle cannot express.
    # Win64 passes such a struct as a pointer to a copy; the SysV x86-64 and AArch64
    # C ABIs pass it in two integer registers, i.e. exactly like (ptr, len).
    FREE = WIN ? fn("ifcnext_free", [P], V) : fn("ifcnext_free", [P, Z], V)

    raise "ifcnext ABI #{ABI.call} loaded, binding expects #{ABI_VERSION}" unless ABI.call == ABI_VERSION

    def self.slot = Fiddle::Pointer.malloc(16, Fiddle::RUBY_FREE).tap { |s| s[0, 16] = "\0" * 16 }
    def self.ptr_slot = Fiddle::Pointer.malloc(8, Fiddle::RUBY_FREE).tap { |s| s[0, 8] = "\0" * 8 }
    def self.read_ptr(slot) = slot[0, 8].unpack1("J")

    # Copy an ifcnext_bytes slot into a Ruby string and free it.
    def self.take(slot)
      addr, len = slot[0, 16].unpack("JJ")
      return "".b if addr.zero? || len.zero?

      data = Fiddle::Pointer.new(addr)[0, len]
      WIN ? FREE.call(slot) : FREE.call(addr, len)
      data
    end

    def self.check(status, json)
      doc = json.empty? ? nil : JSON.parse(json.force_encoding(Encoding::UTF_8))
      if status.negative?
        e = (doc.is_a?(Hash) && doc["error"]) || {}
        raise Error.new(e["code"] || (status == PANIC ? "panic" : "error"), e["message"] || "status #{status}")
      end
      doc
    end

    def self.request(op, args) = JSON.generate({ op: op }.merge(args.compact)) + "\0"
  end

  # Any ABI object (model, writer, ...): generic call / stream.
  class Handle
    attr_reader :description

    def initialize(op, **args)
      out, j = Native.ptr_slot, Native.slot
      st = Native::NEW.call(Native.request(op, args), out, j)
      @description = Native.check(st, Native.take(j))
      @h = Native.read_ptr(out)
    end

    # One operation: [json, binary side buffer].
    def call_raw(op, input = nil, **args)
      Ifcnext.call_raw(live, op, input, args)
    end

    def call(op, input = nil, **args) = call_raw(op, input, **args)[0]

    # A streaming operation (Enumerable). Request errors are raised here, eagerly.
    def stream(op, input = nil, **args)
      out, j = Native.ptr_slot, Native.slot
      st = Native::STREAM.call(live, Native.request(op, args), input, input ? input.bytesize : 0, out, j)
      Native.check(st, Native.take(j))
      Records.new(Native.read_ptr(out))
    end

    def close
      Native::CLOSE.call(@h) if @h && !@h.zero?
      @h = nil
    end

    private

    def live
      raise Error.new("closed", "handle is closed") unless @h

      @h
    end
  end

  def self.call_raw(h, op, input, args)
    j, b = Native.slot, Native.slot
    st = Native::CALL.call(h, Native.request(op, args), input, input ? input.bytesize : 0, j, b)
    json, bin = Native.take(j), Native.take(b)
    [Native.check(st, json), bin]
  end

  # A lazy stream of JSON records; closes itself when exhausted or on error.
  class Records
    include Enumerable

    def initialize(s)
      @s = s
    end

    def each
      return enum_for(:each) unless block_given?

      while @s
        j, b = Native.slot, Native.slot
        st = Native::NEXT.call(@s, j, b)
        json = Native.take(j)
        Native.take(b)
        if st == END_
          close
          break
        end
        begin
          rec = Native.check(st, json)
        rescue Error
          close
          raise
        end
        yield rec
      end
    end

    def close
      Native::STREAM_CLOSE.call(@s) if @s
      @s = nil
    end
  end

  # A read-only IFC model.
  class Model < Handle
    def initialize(path) = super("open", path: path.to_s)
    def info = call("info")
    def count(types: nil, where: nil) = call("count", types: types, where: where)["count"]
    def get(*ids) = call("get", ids: ids.flatten)
    def elements(types: nil, where: nil, select: nil, limit: nil) = stream("elements", types: types, where: where, select: select, limit: limit)
    def entities(type: nil) = stream("entities", type: type)
  end

  # Request fields from a Hash / keyword args: string keys, +ifc_class+ sent as "class".
  def self.fields(hash)
    hash.each_with_object({}) do |(k, v), o|
      k = k.to_s
      o[k == "ifc_class" ? "class" : k] = v
    end
  end

  # The building operations shared by Writer and Editor. Lengths are in the file's units;
  # heights (base, elevation, sill, z of beam/box) are relative to the storey; building
  # operations use the last storey unless +storey:+ names another. Extra keyword args are
  # request fields (name, material, type, color, psets, quantities, key, ...), see
  # docs/ABI.md; +ifc_class:+ is sent as "class".
  module Building
    # Any writer operation: fields as a Hash and/or keyword args; returns the decoded reply.
    def call(op, fields = {}, **kw)
      Ifcnext.call_raw(live, op, nil, Ifcnext.fields(fields.merge(kw)))[0]
    end

    def storey(name, elevation = 0.0, **kw) = call("storey", name: name, elevation: elevation, **kw)["id"]
    def material(name, color = nil, **kw) = call("material", name: name, color: color, **kw)["id"]
    def type(ifc_class, name = nil, **kw) = call("type", ifc_class: ifc_class, name: name, **kw)["id"]

    # A triangle mesh (flat x,y,z positions, 0-based triangle indices); returns the geometry item.
    def mesh(positions, indices, color: nil) = call("mesh", positions: positions.to_a, indices: indices.to_a, color: color)["item"]

    def extrusion(profile, depth, position: nil, direction: nil, color: nil)
      call("extrusion", profile: profile, depth: depth, position: position, direction: direction, color: color)["item"]
    end

    # Any element in world coordinates (items, extrusions, meshes, placement, openings, ...): {"id", "guid"}.
    def element(ifc_class, **kw) = call("element", ifc_class: ifc_class, **kw)

    # Cut an opening into +host+; +fill:+ is an element id or an element request.
    def opening(host, **kw) = call("opening", host: host, **kw)

    def pset(element, name, properties: nil, quantities: nil)
      call("pset", element: element, name: name, properties: properties, quantities: quantities)["id"]
    end

    # A straight wall from +from+ to +to+ ([x, y]); openings: [{offset, width, height, sill?, kind?, name?, fill?}].
    def wall(from, to, thickness:, height:, **kw)
      call("wall", start: from.to_a, end: to.to_a, thickness: thickness, height: height, **kw)
    end

    # A slab (or ifc_class: "IfcRoof", ...) from rect: [x0, y0, x1, y1] or outline: [[x, y], ...].
    def slab(thickness:, rect: nil, outline: nil, **kw) = call("slab", thickness: thickness, rect: rect, outline: outline, **kw)
    def space(height:, rect: nil, outline: nil, **kw) = call("space", height: height, rect: rect, outline: outline, **kw)

    # width:/depth: (rectangle) or diameter:; rotation: in degrees.
    def column(at, height:, **kw) = call("column", at: at.to_a, height: height, **kw)

    def beam(from, to, width:, height:, **kw)
      call("beam", start: from.to_a, end: to.to_a, width: width, height: height, **kw)
    end

    # A box-shaped element (furniture, equipment, ...) from its min and max corners.
    def box(ifc_class, min, max, **kw) = call("box", ifc_class: ifc_class, min: min.to_a, max: max.to_a, **kw)
  end

  # Create an IFC file ({"op":"writer.new"}). Every method writes at once; #finish
  # (or #close, or the end of a Writer.open block) completes the file.
  #
  #   Ifcnext::Writer.open("flat.ifc", units: "mm", project: "Flat") do |w|
  #     w.storey("Level 1", 0)
  #     w.wall([0, 0], [6000, 0], thickness: 200, height: 3000, external: true,
  #            openings: [{ offset: 1000, width: 900, height: 2100 },
  #                       { offset: 3000, width: 1500, height: 1200, sill: 900 }])
  #     w.slab(thickness: 200, rect: [0, 0, 6000, 4000])
  #   end
  #
  # Lengths are in +units+; see Building for the operations.
  class Writer < Handle
    include Building

    attr_reader :summary

    def initialize(path, schema: "IFC4", units: "m", **options)
      super("writer.new", path: path.to_s, schema: schema, units: units, **options)
      @summary = nil
    end

    # With a block: yields the writer, then finishes and closes it; returns the summary.
    def self.open(path, **options)
      w = new(path, **options)
      return w unless block_given?

      begin
        yield w
        w.finish
      ensure
        w.close
      end
    end

    # Complete the file; returns the summary (counts and warnings). Cached.
    def finish
      @summary ||= call("finish")
    end

    # Finishes the file if needed, then releases the handle. Idempotent.
    def close
      if @h && @summary.nil?
        begin
          finish
        rescue Error
          nil
        end
      end
      super
    end
  end

  # Edit an existing IFC file ({"op":"editor.open"}): change attributes, properties and
  # quantities, delete elements, add new ones with the Building operations (storey-local
  # coordinates, in the file's units). Nothing is written until #save.
  #
  #   Ifcnext::Editor.open("flat.ifc") do |e|
  #     e.set_property(slab_id, "Pset_SlabCommon", "IsExternal", true)
  #     e.set_attribute(slab_id, "Name", "Floor")
  #     e.delete(wall_id)
  #     e.save("flat-edited.ifc")            # no path: in place, atomically
  #   end
  #
  # Elements are entity ids (Integer) or GlobalIds (String); nil clears an attribute or
  # removes a property.
  class Editor < Handle
    include Building

    def initialize(path) = super("editor.open", path: path.to_s)

    # With a block: yields the editor, then closes it; returns the block's value.
    def self.open(path)
      e = new(path)
      return e unless block_given?

      begin
        yield e
      ensure
        e.close
      end
    end

    # One attribute (Name, Description, ObjectType, Tag, PredefinedType, ... or an index).
    def set_attribute(id, attribute, value) = call("set_attribute", id: id, attributes: { attribute.to_s => value })
    def set_attributes(id, attributes) = call("set_attribute", id: id, attributes: attributes)

    # One property of +element+ in +pset+ (the set is created when missing).
    def set_property(element, pset, name, value) = call("set_property", element: element, pset: pset, properties: { name.to_s => value })
    def set_properties(element, pset, properties) = call("set_property", element: element, pset: pset, properties: properties)

    # One quantity; +kind:+ (length, area, volume, count, weight, time) nil infers it from the name.
    def set_quantity(element, qto, name, value, kind: nil)
      call("set_quantity", element: element, qto: qto, name: name, value: value, kind: kind)
    end

    # quantities: { name => number or { "type" => .., "value" => .. } }.
    def set_quantities(element, qto, quantities) = call("set_quantity", element: element, qto: qto, quantities: quantities)

    # Delete elements with what only they use; returns {"deleted" => [ids], "relationships", ...}.
    def delete(*ids) = call("delete_element", ids: ids.flatten)

    # The current (edited) records; deleted ids are nil.
    def get(*ids) = call("get", ids: ids.flatten)

    # {"path", "schema", "entities", "changed", "added", "deleted", "next_id"}.
    def status = call("status")

    # Write the edits to +path+ (nil: the opened file, atomically); an existing path needs +overwrite:+.
    def save(path = nil, overwrite: false) = call("save", path: path&.to_s, overwrite: overwrite || nil)
  end

  # Write a whole IFC file in one call: writer options plus a list of operations
  # ({"op" => "wall", ...}). Returns {"summary", "results", "path"}; the file
  # appears only when every operation succeeded.
  def self.create(path, ops, **options)
    call_raw(nil, "create", nil, { "path" => path.to_s, "ops" => ops.to_a }.merge(fields(options)))[0]
  end

  # Edit an IFC file in one call: the operations ({"op" => "set_property", ...} or any
  # building operation) run in order and are saved to +output:+ (nil: in place) only
  # when every one succeeded. Returns {"path", "saved", "results"}.
  def self.edit(path, ops, output: nil, overwrite: false)
    call_raw(nil, "edit", nil, { "path" => path.to_s, "ops" => ops.to_a, "output" => output&.to_s, "overwrite" => overwrite || nil })[0]
  end

  # Open a model; with a block, closes it afterwards.
  def self.open(path)
    m = Model.new(path)
    return m unless block_given?

    begin
      yield m
    ensure
      m.close
    end
  end

  # A stateless operation, e.g. Ifcnext.call("version").
  def self.call(op, **args) = call_raw(nil, op, nil, args)[0]
  def self.version = call("version")
end
