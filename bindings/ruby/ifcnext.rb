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
# Close handles (the block forms above do it) and streams you stop early
# (+m.elements.use { |r| r.first(5) }+); anything forgotten is freed by a finalizer at some
# later GC. Writer#close raises when finishing the file fails.
#
# Library: IFCNEXT_LIB (a path), else the one packed in the gem (native/<rid>/; musl Linux
# uses linux-musl-<arch> and fails clearly without it). Never searched by name. Every
# feature is a JSON op: handle.call(op, **args) / handle.stream(op, **args).
require "fiddle"
require "rbconfig"
require "json"

module Ifcnext
  ABI_VERSION = 1
  OK = 0
  END_ = 1
  PANIC = -2

  # An operation failed; +code+ is the ABI error code (bad_request, unknown_op,
  # not_implemented, not_found, exists, ifc, io, panic, or "closed" for a closed handle).
  class Error < StandardError
    # @return [String] machine-readable error code, e.g. "not_found", "bad_request", "io".
    attr_reader :code
    # @return [String] the message without the code prefix.
    attr_reader :detail

    # @param code [String] machine-readable error code.
    # @param detail [String] the message without the code prefix.
    def initialize(code, detail)
      super("#{code}: #{detail}")
      @code = code
      @detail = detail
    end
  end

  # The C ABI through Fiddle (internal).
  # @api private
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

    # Whether this Linux uses musl libc (Alpine, ...): the glibc build must not be loaded there.
    def self.musl?
      return true if RbConfig::CONFIG["host_os"].to_s.include?("musl")

      # The libc mapped into this process decides (a glibc system may also have musl installed).
      maps = begin
        File.read("/proc/self/maps")
      rescue SystemCallError, IOError
        nil
      end
      return maps.match?(%r{/ld-musl-|/libc\.musl-}) if maps

      !Dir.glob("/lib/ld-musl-*").empty? && Dir.glob("/lib*/ld-linux*").empty?
    end

    # The gem's native folder for this platform: win-x64, linux-arm64, linux-musl-x64, osx-arm64, ...
    def self.rid
      os = case RbConfig::CONFIG["host_os"]
           when /mswin|mingw|cygwin/ then "win"
           when /darwin/ then "osx"
           else musl? ? "linux-musl" : "linux"
           end
      arch = RbConfig::CONFIG["host_cpu"] =~ /arm64|aarch64/ ? "arm64" : "x64"
      "#{os}-#{arch}"
    end

    # IFCNEXT_LIB (a path), else the library packed in the gem (native/<rid>/). Never searched
    # by name: the loader path includes the current directory on Windows.
    # @raise [LoadError] when neither exists (e.g. musl Linux without a musl build).
    def self.lib_path
      return ENV["IFCNEXT_LIB"] unless ENV.fetch("IFCNEXT_LIB", "").empty?

      r = rid
      bundled = File.join(__dir__, "native", r, lib_name)
      return bundled if File.file?(bundled)

      if r.start_with?("linux-musl")
        raise LoadError, "ifcnext: musl libc detected, but there is no musl build at #{bundled} " \
                         "(the glibc build cannot be used); set IFCNEXT_LIB to a musl build of #{lib_name}"
      end
      raise LoadError, "ifcnext: no native library for #{r} at #{bundled}; set IFCNEXT_LIB to the path of #{lib_name}"
    end

    raise LoadError, "ifcnext: 64-bit Ruby required" unless Fiddle::SIZEOF_VOIDP == 8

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
    # void ifcnext_free(ifcnext_bytes bytes): one 16-byte struct {uint8_t *ptr; size_t len}
    # passed BY VALUE. Fiddle cannot declare a struct parameter, so it is declared exactly as
    # the platform's C calling convention passes that struct:
    #  - Windows x64: an aggregate larger than 8 bytes is passed as a pointer to a
    #    caller-owned copy, i.e. one pointer argument (we pass the 16-byte slot itself);
    #  - AArch64 (Linux, macOS and Windows ARM64, whose ABI follows AAPCS64 here) and
    #    SysV x86-64: a 16-byte aggregate of two integers goes in two integer registers,
    #    i.e. exactly like the two arguments (ptr, len).
    # Only Windows *x64* uses the pointer form; Windows ARM64 must use (ptr, len).
    FREE_BY_REFERENCE = WIN && RbConfig::CONFIG["host_cpu"] =~ /\A(x86_64|x64|amd64)\z/i ? true : false
    FREE = FREE_BY_REFERENCE ? fn("ifcnext_free", [P], V) : fn("ifcnext_free", [P, Z], V)

    raise "ifcnext ABI #{ABI.call} loaded, binding expects #{ABI_VERSION}" unless ABI.call == ABI_VERSION

    def self.slot = Fiddle::Pointer.malloc(16, Fiddle::RUBY_FREE).tap { |s| s[0, 16] = "\0" * 16 }
    def self.ptr_slot = Fiddle::Pointer.malloc(8, Fiddle::RUBY_FREE).tap { |s| s[0, 8] = "\0" * 8 }
    def self.read_ptr(slot) = slot[0, 8].unpack1("J")

    # Copy an ifcnext_bytes slot into a Ruby string and free it.
    def self.take(slot)
      addr, len = slot[0, 16].unpack("JJ")
      return "".b if addr.zero? || len.zero?

      data = Fiddle::Pointer.new(addr)[0, len]
      FREE_BY_REFERENCE ? FREE.call(slot) : FREE.call(addr, len)
      data
    end

    def self.check(status, json)
      # deep trees (Model#tree) nest past JSON's default limit of 100
      doc = json.empty? ? nil : JSON.parse(json.force_encoding(Encoding::UTF_8), max_nesting: 256)
      if status.negative?
        e = (doc.is_a?(Hash) && doc["error"]) || {}
        raise Error.new(e["code"] || (status == PANIC ? "panic" : "error"), e["message"] || "status #{status}")
      end
      doc
    end

    def self.request(op, args) = JSON.generate({ op: op }.merge(args.compact)) + "\0"

    # A native pointer shared by threads (the model of .NET's SafeHandle): every call runs
    # inside #use, counted as in flight; #close only marks it closed, and the native release
    # (+fn+) runs when the last call in flight returns, so closing on one thread never frees
    # the object under a call on another. After #close, #use raises Error("closed").
    class Guard
      def initialize(ptr, fn, what)
        @ptr = ptr
        @fn = fn
        @what = what
        @lock = Mutex.new
        @busy = 0
        @closed = false
      end

      def closed? = @lock.synchronize { @closed }

      # Yields the pointer, counted as a call in flight.
      def use
        p = @lock.synchronize do
          raise Error.new("closed", "#{@what} is closed") if @closed

          @busy += 1
          @ptr
        end
        begin
          yield p
        ensure
          free = @lock.synchronize do
            @busy -= 1
            take_if_idle
          end
          @fn.call(free) if free
        end
      end

      # Marks it closed; frees it now unless a call is in flight. Idempotent.
      def close
        free = @lock.synchronize do
          next nil if @closed

          @closed = true
          take_if_idle
        end
        @fn.call(free) if free
        nil
      end

      # The finalizer: it captures this guard, never the owner (a finalizer that
      # references its object keeps it alive forever).
      def finalizer
        proc do
          close
        rescue StandardError
          nil
        end
      end

      private

      def take_if_idle
        return nil unless @closed && @busy.zero? && @ptr

        p = @ptr
        @ptr = nil
        p.zero? ? nil : p
      end
    end
  end

  # Any ABI object (model, writer, editor): generic call / stream.
  #
  # Close it, best with the block forms (Ifcnext.open, Writer.open, Editor.open) or
  # begin/ensure. A handle that is garbage-collected without #close is still freed by a
  # finalizer, but only at some later GC (and a writer's errors are then lost).
  class Handle
    # @return [Hash{String=>Object}] the reply of the open operation (kind, path, schema, operations).
    attr_reader :description

    # Opens an ABI object with +op+ (open, open.stream, writer.new, editor.open).
    # @param op [String] the opening operation.
    # @param args [Hash] request fields.
    # @raise [Error] when the object cannot be opened.
    def initialize(op, **args)
      out, j = Native.ptr_slot, Native.slot
      st = Native::NEW.call(Native.request(op, args), out, j)
      json = Native.take(j)
      h = Native.read_ptr(out)
      Native::CLOSE.call(h) if st.negative? && !h.zero?
      @description = Native.check(st, json)
      @h = Native::Guard.new(h, Native::CLOSE, "handle")
      ObjectSpace.define_finalizer(self, @h.finalizer)
    end

    # @return [Boolean] whether the handle was closed.
    def closed? = @h.closed?

    # Runs an operation by name and returns the reply with its binary payload.
    # @param op [String] operation name, see docs/ABI.md.
    # @param input [String, nil] binary input (e.g. mesh buffers).
    # @param args [Hash] request fields; nil values are left out.
    # @return [Array(Object, String)] the decoded reply and the binary side buffer.
    # @raise [Error] when the operation fails or the handle is closed.
    def call_raw(op, input = nil, **args)
      with_live { |h| Ifcnext.call_raw(h, op, input, args) }
    end

    # Runs an operation by name, e.g. +call("group", by: ["storey"])+.
    # @param op [String] operation name, see docs/ABI.md.
    # @param input [String, nil] binary input.
    # @param args [Hash] request fields; nil values are left out.
    # @return [Object] the decoded reply (Hashes have String keys).
    # @raise [Error] when the operation fails or the handle is closed.
    def call(op, input = nil, **args) = call_raw(op, input, **args)[0]

    # A streaming operation (Enumerable). Request errors are raised here, eagerly.
    # @param op [String] streaming operation name (elements, entities).
    # @param input [String, nil] binary input.
    # @param args [Hash] request fields; nil values are left out.
    # @return [Records] the lazy records (close them if you stop early; see Records).
    # @raise [Error] when the request is invalid or the handle is closed.
    def stream(op, input = nil, **args)
      out, j = Native.ptr_slot, Native.slot
      req = Native.request(op, args)
      st = with_live { |h| Native::STREAM.call(h, req, input, input ? input.bytesize : 0, out, j) }
      json = Native.take(j)
      s = Native.read_ptr(out)
      Native::STREAM_CLOSE.call(s) if st.negative? && !s.zero?
      Native.check(st, json)
      Records.new(s, self)
    end

    # Closes the object (a writer completes its file; an editor discards unsaved edits).
    # Idempotent: later calls do nothing (no double free). Safe while other threads are in
    # a call: the object is freed when the last of them returns; later calls raise "closed".
    # @return [nil]
    def close
      ObjectSpace.undefine_finalizer(self)
      @h.close
    end

    private

    # Yields the native pointer for one call (raises Error "closed" once closed).
    def with_live(&block) = @h.use(&block)
  end

  # Runs an operation on a native handle (nil: a stateless operation).
  # @api private
  # @return [Array(Object, String)] the decoded reply and the binary side buffer.
  # @raise [Error] when the operation fails.
  def self.call_raw(h, op, input, args)
    j, b = Native.slot, Native.slot
    st = Native::CALL.call(h, Native.request(op, args), input, input ? input.bytesize : 0, j, b)
    json, bin = Native.take(j), Native.take(b)
    [Native.check(st, json), bin]
  end

  # A lazy stream of JSON records; closes itself when exhausted or on error.
  #
  # Stopping early (+first+, +take+, +break+, an exception) leaves the native stream open
  # until #close, or until a finalizer frees it at some later GC. Close it with #use:
  #
  #   m.elements(types: ["IfcWall"]).use { |walls| walls.first(5) }
  class Records
    include Enumerable

    # @param s [Integer] the native stream (from Handle#stream).
    # @param owner [Handle, nil] the handle it reads, kept alive while the stream is.
    def initialize(s, owner = nil)
      @s = Native::Guard.new(s, Native::STREAM_CLOSE, "stream")
      @owner = owner
      ObjectSpace.define_finalizer(self, @s.finalizer)
    end

    # Yields the records to the block and closes the stream afterwards, even if the block
    # stops early or raises.
    # @yieldparam records [Records] this stream.
    # @return [Object] the block's value.
    def use
      yield self
    ensure
      close
    end

    # @return [Boolean] whether the native stream was released (closed, exhausted or failed).
    def closed? = @s.closed?

    # Yields the records, one at a time.
    # @yieldparam rec [Hash{String=>Object}] one record.
    # @return [Enumerator, nil] an Enumerator without a block.
    # @raise [Error] when reading a record fails (the stream is closed first).
    def each
      return enum_for(:each) unless block_given?

      loop do
        j, b = Native.slot, Native.slot
        st = begin
          @s.use { |s| Native::NEXT.call(s, j, b) }
        rescue Error
          break # closed, here or on another thread: the end
        end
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

    # Stops the stream early and releases it. Idempotent: later calls do nothing (no double free).
    # @return [nil]
    def close
      ObjectSpace.undefine_finalizer(self)
      @s.close
    end
  end

  # A read-only IFC model (IFC2X3, IFC4, IFC4X3). The file is memory-mapped, not loaded, so
  # opening is instant and files larger than RAM work.
  #
  #   Ifcnext.open("model.ifc") do |m|
  #     puts "#{m.info["schema"]}: #{m.count(types: ["IfcWall"])} walls"
  #     m.elements(types: ["IfcDoor"], select: %w[guid name storey]).each do |door|
  #       puts "#{door["guid"]} #{door["name"]} on #{door["storey"]}"
  #     end
  #   end
  #
  # Replies are Hashes with String keys (see sig/ifcnext.rbs for their shapes).
  class Model < Handle
    # Opens an IFC file (STEP, .ifc, or .ifc.gz). To read one from memory or a stream (S3,
    # Azure Blob, HTTP, ...) use Ifcnext.open_bytes / Ifcnext.open_stream.
    # @param path [String, #to_s] path of the .ifc file.
    # @raise [Error] when the file cannot be read (io, ifc).
    def initialize(path = nil, _loading: nil)
      _loading ? super("open.stream", **_loading) : super("open", path: path.to_s)
    end

    # Builds a model from pieces yielded to the block given (plain or gzip).
    # @api private
    def self.from_pieces(size, name)
      m = new(_loading: { size: size, name: name })
      begin
        yield ->(piece) { m.call("append", piece.b) unless piece.nil? || piece.empty? }
        m.instance_variable_set(:@description, m.call("finish"))
        m
      rescue Exception # rubocop:disable Lint/RescueException - release, then re-raise anything
        m.close
        raise
      end
    end

    # Schema, entity count, file size and the number of entities of each IFC type.
    # @return [Hash{String=>Object}] {"schema" => String ("IFC2X3", "IFC4", ...), "entities" => Integer,
    #   "bytes" => Integer (file size), "duplicates" => Integer (duplicate ids, 0 for a valid file),
    #   "types" => Hash{String=>Integer} (count per upper-case IFC type, e.g. "IFCWALL")}.
    # @raise [Error] when the model is closed.
    def info = call("info")

    # Counts elements; answered from the index when there are no filters.
    # @param types [Array<String>, nil] IFC classes, e.g. ["IfcWall", "IfcDoor"] (case-insensitive, subtypes not included).
    # @param where [Array<String>, nil] filters, all must match: "Pset_WallCommon.IsExternal=true",
    #   "Qto_WallBaseQuantities.NetVolume>2.5", "storey=Level 1", "Pset_DoorCommon.FireRating?" (exists).
    # @return [Integer] the number of matching elements.
    # @raise [Error] when a filter is invalid (bad_request) or the model is closed.
    def count(types: nil, where: nil) = call("count", types: types, where: where)["count"]

    # Raw entity records by STEP id (#12 is 12); a missing id gives nil. See #get_entity for one record.
    # @param ids [Array<Integer>] STEP ids (arrays are flattened).
    # @return [Array<Hash{String=>Object}, nil>] one {"id", "type", "args"} record (or nil) per id, in order.
    # @raise [Error] when the model is closed.
    def get(*ids) = call("get", ids: ids.flatten)

    # One entity by STEP id (#12 is 12), or nil when there is none.
    # @param id [Integer] STEP id.
    # @return [Hash{String=>Object}, nil] {"id" => Integer, "type" => String (upper-case IFC type),
    #   "args" => Array (attribute values in schema order; references are strings like "#12")}.
    # @raise [Error] when the model is closed.
    def get_entity(id)
      r = get(id).first
      r.is_a?(Hash) ? r : nil
    end

    # Elements (products with a GlobalId) as a lazy Enumerable; nothing is held in memory.
    # @param types [Array<String>, nil] IFC classes, e.g. ["IfcWall"]; all elements when nil.
    # @param where [Array<String>, nil] filters, as for #count.
    # @param select [Array<String>, nil] fields to return: id, guid, type, name, storey, container, props,
    #   or one property as "Pset.Name" (returned under that key).
    # @param limit [Integer, nil] stop after this many records.
    # @return [Records] of Hash{String=>Object}: the selected fields of "id" (Integer), "guid",
    #   "type", "name", "storey", "container" (String or nil), "props" (set name => property name => value).
    # @raise [Error] when the request is invalid (bad_request), eagerly, or the model is closed.
    def elements(types: nil, where: nil, select: nil, limit: nil) = stream("elements", types: types, where: where, select: select, limit: limit)

    # Every entity of one IFC type (or all), as a lazy Enumerable of raw records.
    # @param type [String, nil] an IFC type such as "IfcCartesianPoint"; every entity when nil.
    # @return [Records] of {"id", "type", "args"} records.
    # @raise [Error] when the model is closed.
    def entities(type: nil) = stream("entities", type: type)

    # Counts (and sums) elements grouped by fields, like SQL GROUP BY.
    # @param by [Array<String>] grouping fields: storey, type, name, or a property "Pset.Name".
    # @param types [Array<String>, nil] IFC classes to include.
    # @param where [Array<String>, nil] filters, as for #count.
    # @param sum [Array<String>, nil] numeric properties to add up per group, e.g. "Qto_WallBaseQuantities.NetVolume".
    # @return [Hash{String=>Object}] {"by" => Array<String>, "sum" => Array<String>, "rows" => [{"keys" =>
    #   Array<String> (the group's values of the by fields, "" when an element has none), "count" => Integer,
    #   "sums" => Array<Float> (in the order of "sum")}, ...]}.
    # @raise [Error] when a field or filter is invalid (bad_request) or the model is closed.
    def group(by:, types: nil, where: nil, sum: nil) = call("group", by: by, types: types, where: where, sum: sum)

    # The spatial structure: project, site, building, storeys, spaces and the elements in them.
    #   m.tree.each { |root| puts "#{root["type"]} #{root["name"]}" }
    # @return [Array<Hash{String=>Object}>] one root per IfcProject; each node is {"id" => Integer,
    #   "type" => String (upper-case), "name" => String ("" when unset), "guid" => String ("" when absent),
    #   "children" => Array<Hash>} (what it aggregates, nests or contains, sorted by id).
    # @raise [Error] when the model is closed.
    def tree = call("tree")

    # The project's units, and the unit of each property field that has one (the unit named on
    # the property, else the project's unit of the value's kind).
    #   m.units(["Qto_WallBaseQuantities.Length"]) # => {"project" => {"LENGTHUNIT" => "mm", ...},
    #                                              #     "fields" => {"Qto_WallBaseQuantities.Length" => "mm"}}
    # @param fields [Array<String>] "Pset.Property" names, as for #elements select:.
    # @return [Hash{String=>Hash{String=>String}}] "project" (unit type to symbol) and "fields" (field to symbol).
    # @raise [Error] when a field is invalid (bad_request) or the model is closed.
    def units(fields = []) = call("units", fields: fields.to_a)

    # Clash detection inside this model: hard clashes, clearance, duplicates.
    #   m.clash([{ "kind" => "clearance", "tolerance" => 0.05, "a" => { "types" => ["IfcPipeSegment"] } }])
    # @param tests [Array<Hash>] the tests, each { "kind" => "hard" | "clearance" | "duplicate", "name",
    #   "tolerance" (m), "a"/"b" => {"models", "types", "where"}, "ignore" => {"same", "related", "same_model"},
    #   "limit" } (see docs/ABI.md).
    # @param name [String, nil] the model's name in the report; nil uses the file name without .ifc.
    # @return [Hash{String=>Object}] a clash report: {"units" => "m", "models" => Array<String>, "elements",
    #   "triangles" => Integer, "mesh_ms" => Float, "errors" => [{"model", "id", "error"}], "tests" => [{"test" => Hash
    #   (the test as run), "count", "listed", "candidates", "checked" => Integer, "ms" => Float, "clashes" => [{"key"
    #   => "guidA|guidB", "a", "b" => {"model", "id", "guid", "type", "name", "storey"}, "distance" => Float (m:
    #   negative = overlap depth, positive = gap), "point" => [x, y, z], "box" => [[x, y, z], [x, y, z]]}]}]}.
    # @raise [Error] when a test is invalid (bad_request) or the model is closed.
    def clash(tests, name: nil) = call("clash", tests: tests.to_a, name: name)

    # Converts this model to another format, written to +output+ (its extension gives the format unless
    # +format:+ is given): tables (.csv .tsv .json .ndjson .xlsx .sqlite .parquet .duckdb), a Primavera P6
    # schedule (.xer) or 3D (.obj .stl .glb .gltf .usda). The file appears only when complete.
    #   m.convert("walls.xlsx", types: ["IfcWall"], wide: true)
    # @param output [String, #to_s] the file to write.
    # @param options [Hash] the fields of docs/ABI.md, "convert": types, where, tables, wide, select, overwrite,
    #   activities, y_up, center, ...
    # @return [Hash{String=>Object}] the report: {"format", "files" => Array<String>, "bytes" => Integer,
    #   "tables" => [{"name", "rows", "columns"}], "geometry" => {"products", "triangles", "failed", "warnings",
    #   "errors"} or nil, "warnings" => Array<String>, "seconds" => Float}.
    # @raise [Error] "exists" when the file exists and overwrite is off; "bad_request" for a bad option or a
    #   model the format cannot hold (XER without tasks, ...).
    def convert(output, **options) = call("convert", **options, output: output.to_s)

    # Converts this model to bytes in memory (every format but obj and duckdb).
    # @param format [String] csv, tsv, json, ndjson, xlsx, sqlite, parquet, xer, stl, glb, gltf or usd.
    # @param options [Hash] as for #convert.
    # @return [Array(String, Hash)] the bytes (binary String) and their report.
    def convert_bytes(format, **options)
      opts = options.reject { |k, _| k.to_s == "output" }
      js, bin = call_raw("convert", nil, **opts, format: format.to_s)
      [bin, js]
    end

    # Checks this model's data against rules. A rule is a formula over an element's attributes, properties and
    # relations, with regular expressions; a missing value is null, and a check that reads null counts as
    # "missing", not as passed.
    #   r = m.validate(["IfcDoor, IfcWindow: exists([Identity Data].[Mark])",
    #                   { "id" => "T", "types" => "IfcWall", "check" => "[Tag] is not null", "message" => "{[Name]} has no tag" }])
    #   warn "invalid" unless r["ok"]
    # @param rules [Array<String, Hash>, Hash, String] a list of rules (strings "TYPES: FORMULA" or Hashes with
    #   types, where, if, check, message, severity, id, name), a rule set { "name", "rules" }, or text (JSON, an
    #   IDS file, a CSV check table, or one formula per line).
    # @param options [Hash] the fields of docs/ABI.md, "validate": max_failures, values, ids, only, severity,
    #   format ("json", "csv" or "text": then the reply is {"ok", "text"}).
    # @return [Hash{String=>Object}] the report: {"name", "schema", "ok" => bool, "elements" => Integer, "ms" =>
    #   Float, "summary" => Hash, "rules" => [{"id", "name", "severity", "status", "scope", "applicable", "passed",
    #   "failed", "missing", "errors" => Integer, "failures" => [{"id", "guid", "type", "name", "result",
    #   "message", "values"}], "truncated" => bool, ...}]}.
    # @raise [Error] "bad_request" for a rule that does not compile (the message shows where).
    def validate(rules, **options) = call("validate", **options, rules: rules)

    # The value of a formula on each element (or once, for a model formula); try a formula before writing a rule.
    #   m.evaluate("[Host].[Name]", types: ["IfcDoor"], limit: 5)
    # @param formula [String] the formula.
    # @param types [Array<String>, String, nil] entity types; nil: every element.
    # @param where [Array<String>, String, nil] filters (FIELD OP VALUE).
    # @param limit [Integer, nil] at most this many elements.
    # @return [Array<Hash{String=>Object}>] one Hash per element: "id", "type", "name", and "value" or "error".
    # @raise [Error] "bad_request" for a formula that does not compile.
    def evaluate(formula, types: nil, where: nil, limit: nil)
      call("evaluate", formula: formula, types: types, where: where, limit: limit)["values"]
    end
  end

  # Request fields from a Hash / keyword args: string keys, +ifc_class+ sent as "class".
  # @param hash [Hash] request fields (String or Symbol keys).
  # @return [Hash{String=>Object}] the fields as sent.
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
    # Any writer or editor operation by name: fields as a Hash and/or keyword args.
    # @param op [String] operation name, see docs/ABI.md.
    # @param fields [Hash] request fields (+ifc_class+ is sent as "class"); nil values are left out.
    # @param kw [Hash] more request fields.
    # @return [Object] the decoded reply.
    # @raise [Error] when the operation fails or the handle is closed.
    def call(op, fields = {}, **kw)
      with_live { |h| Ifcnext.call_raw(h, op, nil, Ifcnext.fields(fields.merge(kw))) }[0]
    end

    # A storey (IfcBuildingStorey); the same name returns the existing one.
    # @param name [String] storey name, e.g. "Level 1".
    # @param elevation [Numeric] elevation of the storey.
    # @param kw [Hash] extra fields.
    # @option kw [String] :long_name LongName.
    # @option kw [String] :guid GlobalId to use.
    # @option kw [String] :key stable host id that gives the same GlobalId on every export.
    # @option kw [Hash{String=>Hash{String=>Object}}] :psets property sets: set name => property name => value.
    # @return [Integer] the storey id.
    # @raise [Error] when the request is invalid or the handle is closed.
    def storey(name, elevation = 0.0, **kw) = call("storey", name: name, elevation: elevation, **kw)["id"]

    # A material; the same name returns the existing one.
    # @param name [String] material name, e.g. "Concrete".
    # @param color [String, Array<Float>, nil] "#RRGGBB" / "#RRGGBBAA" or [r, g, b] (0..1).
    # @param kw [Hash] extra fields.
    # @option kw [String] :category material category.
    # @return [Integer] the material id.
    # @raise [Error] when the request is invalid or the handle is closed.
    def material(name, color = nil, **kw) = call("material", name: name, color: color, **kw)["id"]

    # An element type (IfcWallType, IfcDoorType, ...) that elements can reference by id or name.
    # @param ifc_class [String] "IfcWall" or "IfcWallType", ...
    # @param name [String, nil] type name.
    # @param kw [Hash] extra fields.
    # @option kw [String] :predefined_type PredefinedType.
    # @option kw [String] :element_type ElementType.
    # @option kw [String] :tag Tag.
    # @option kw [String, Integer] :material material name or id.
    # @option kw [Hash{String=>Hash{String=>Object}}] :psets property sets: set name => property name => value.
    # @option kw [String] :guid GlobalId to use.
    # @option kw [String] :key stable host id that gives the same GlobalId on every export.
    # @return [Integer] the type id.
    # @raise [Error] when the request is invalid or the handle is closed.
    def type(ifc_class, name = nil, **kw) = call("type", ifc_class: ifc_class, name: name, **kw)["id"]

    # A triangle mesh (flat x,y,z positions, 0-based triangle indices); returns the geometry item.
    # @param positions [Array<Float>] flat x, y, z positions.
    # @param indices [Array<Integer>] 0-based triangle indices, three per triangle.
    # @param color [String, Array<Float>, nil] colour of the mesh.
    # @return [Integer] the geometry item id (for +items:+).
    # @raise [Error] when the request is invalid or the handle is closed.
    def mesh(positions, indices, color: nil) = call("mesh", positions: positions.to_a, indices: indices.to_a, color: color)["item"]

    # An extruded profile that elements can use as geometry (+items:+).
    # @param profile [Hash] { type: "rectangle", x:, y: } or { type: "circle", radius: }, ...
    # @param depth [Numeric] extrusion depth.
    # @param position [Hash, nil] placement of the profile ({ origin: [x, y, z], ... }).
    # @param direction [Array<Float>, nil] extrusion direction [x, y, z] (default up).
    # @param color [String, Array<Float>, nil] colour.
    # @return [Integer] the geometry item id.
    # @raise [Error] when the request is invalid or the handle is closed.
    def extrusion(profile, depth, position: nil, direction: nil, color: nil)
      call("extrusion", profile: profile, depth: depth, position: position, direction: direction, color: color)["item"]
    end

    # Any element in world coordinates (items, extrusions, meshes, placement, openings, ...).
    # @param ifc_class [String] IFC class, e.g. "IfcWall", "IfcFurniture"; unknown classes become
    #   IfcBuildingElementProxy with a warning.
    # @param kw [Hash] element fields.
    # @option kw [String] :name Name (for a space: its number).
    # @option kw [String] :description Description.
    # @option kw [String] :object_type ObjectType.
    # @option kw [String] :tag Tag (e.g. a host id or mark).
    # @option kw [String] :predefined_type PredefinedType, e.g. "FLOOR", "SOLIDWALL".
    # @option kw [String] :long_name LongName (spaces).
    # @option kw [String] :guid GlobalId to use (22-char IFC form or a UUID).
    # @option kw [String] :key Stable host id (e.g. a Revit UniqueId) that gives the same GlobalId on every export.
    # @option kw [String, Integer] :storey Storey name or id; the last storey added when absent.
    # @option kw [String, Integer] :material Material name or id.
    # @option kw [String, Integer] :type Element type name or id (from #type).
    # @option kw [String, Array<Float>] :color Colour: "#RRGGBB", "#RRGGBBAA" or [r, g, b].
    # @option kw [Hash, Array<Float>] :placement Placement: { origin: [x, y, z], x_axis: [..], z_axis: [..] } or a 16-number matrix.
    # @option kw [Array<Integer>] :items Geometry items from #mesh / #extrusion.
    # @option kw [Array<Hash>] :extrusions Inline extrusions: { profile:, depth:, position:, direction:, color: }.
    # @option kw [Float] :overall_height OverallHeight (doors, windows).
    # @option kw [Float] :overall_width OverallWidth (doors, windows).
    # @option kw [Hash{String=>Object}] :attributes Attributes only this class has, by name, e.g. { "NominalDiameter" => 0.016 }.
    # @option kw [Hash{String=>Hash{String=>Object}}] :psets Property sets: set name => property name => value, e.g. { "Pset_WallCommon" => { "FireRating" => "REI60" } }.
    # @option kw [Hash{String=>Hash{String=>Object}}] :quantities Quantity sets: set name => quantity name => value (type from the name, or { "type" => "volume", "value" => 2.4 }).
    # @option kw [String] :ifc_class IFC class, sent as "class".
    # @return [Hash{String=>Object}] {"id" => Integer, "guid" => String}, and for a wall
    #   "openings" => [{"id" => Integer, "fill" => {"id", "guid"}?}, ...] in request order.
    # @raise [Error] when the request is invalid or the handle is closed.
    def element(ifc_class, **kw) = call("element", ifc_class: ifc_class, **kw)

    # Cut an opening into +host+; +fill:+ is an element id or an element request.
    # @param host [Integer] the element to cut.
    # @param kw [Hash] geometry as for #element (world coordinates), and:
    # @option kw [Integer, Hash] :fill an element id, or element fields for the door or window created in the opening.
    # @option kw [String] :name Name.
    # @option kw [String] :guid GlobalId to use.
    # @option kw [String] :key stable host id that gives the same GlobalId on every export.
    # @option kw [Hash, Array<Float>] :placement placement of the opening geometry.
    # @option kw [Array<Integer>] :items geometry items from #mesh / #extrusion.
    # @option kw [Array<Hash>] :extrusions inline extrusions.
    # @return [Hash{String=>Object}] {"id" => Integer}, plus "fill" => {"id", "guid"} when filled (no guid of its own).
    # @raise [Error] when the request is invalid or the handle is closed.
    def opening(host, **kw) = call("opening", host: host, **kw)

    # A property set or element quantity on an element, storey name, "project", "site" or "building".
    # @param element [Integer, String] element id, or a name as above.
    # @param name [String] set name, e.g. "Pset_WallCommon".
    # @param properties [Hash, nil] name => value (String, true/false, Numeric, or { "type" => "IfcLengthMeasure", "value" => 2.5 }).
    # @param quantities [Hash, nil] name => value for an element quantity (Qto_*).
    # @return [Integer, nil] the set id, or nil when it was empty.
    # @raise [Error] when the request is invalid or the handle is closed.
    def pset(element, name, properties: nil, quantities: nil)
      call("pset", element: element, name: name, properties: properties, quantities: quantities)["id"]
    end

    # A straight wall from +from+ to +to+ ([x, y]); openings: [{offset, width, height, sill?, kind?, name?, fill?}].
    # Adds base quantities and Pset_WallCommon.
    # @param from [Array<Numeric>] plan point [x, y].
    # @param to [Array<Numeric>] plan point [x, y].
    # @param thickness [Numeric] wall thickness.
    # @param height [Numeric] wall height.
    # @param kw [Hash] wall options and element fields.
    # @option kw [Float] :base Base height above the storey.
    # @option kw [Boolean] :external Pset_WallCommon.IsExternal.
    # @option kw [Boolean] :load_bearing Pset_WallCommon.LoadBearing.
    # @option kw [Float] :extend_start Extend the wall beyond its start point (e.g. half a thickness to close a corner).
    # @option kw [Float] :extend_end Extend the wall beyond its end point.
    # @option kw [Array<Hash>] :openings Doors and windows: { offset:, width:, height:, sill: (0, the default, makes a door; more a window), kind: ("door", "window", "opening"), name:, fill: (false for a bare hole, or element fields) }.
    # @option kw [String] :name Name (for a space: its number).
    # @option kw [String] :description Description.
    # @option kw [String] :object_type ObjectType.
    # @option kw [String] :tag Tag (e.g. a host id or mark).
    # @option kw [String] :predefined_type PredefinedType, e.g. "FLOOR", "SOLIDWALL".
    # @option kw [String] :long_name LongName (spaces).
    # @option kw [String] :guid GlobalId to use (22-char IFC form or a UUID).
    # @option kw [String] :key Stable host id (e.g. a Revit UniqueId) that gives the same GlobalId on every export.
    # @option kw [String, Integer] :storey Storey name or id; the last storey added when absent.
    # @option kw [String, Integer] :material Material name or id.
    # @option kw [String, Integer] :type Element type name or id (from #type).
    # @option kw [String, Array<Float>] :color Colour: "#RRGGBB", "#RRGGBBAA" or [r, g, b].
    # @option kw [Hash, Array<Float>] :placement Placement: { origin: [x, y, z], x_axis: [..], z_axis: [..] } or a 16-number matrix.
    # @option kw [Array<Integer>] :items Geometry items from #mesh / #extrusion.
    # @option kw [Array<Hash>] :extrusions Inline extrusions: { profile:, depth:, position:, direction:, color: }.
    # @option kw [Float] :overall_height OverallHeight (doors, windows).
    # @option kw [Float] :overall_width OverallWidth (doors, windows).
    # @option kw [Hash{String=>Object}] :attributes Attributes only this class has, by name, e.g. { "NominalDiameter" => 0.016 }.
    # @option kw [Hash{String=>Hash{String=>Object}}] :psets Property sets: set name => property name => value, e.g. { "Pset_WallCommon" => { "FireRating" => "REI60" } }.
    # @option kw [Hash{String=>Hash{String=>Object}}] :quantities Quantity sets: set name => quantity name => value (type from the name, or { "type" => "volume", "value" => 2.4 }).
    # @option kw [String] :ifc_class IFC class, sent as "class".
    # @return [Hash{String=>Object}] {"id" => Integer, "guid" => String}, and for a wall
    #   "openings" => [{"id" => Integer, "fill" => {"id", "guid"}?}, ...] in request order.
    # @raise [Error] when the request is invalid or the handle is closed.
    def wall(from, to, thickness:, height:, **kw)
      call("wall", start: from.to_a, end: to.to_a, thickness: thickness, height: height, **kw)
    end

    # A slab (or ifc_class: "IfcRoof", ...) from rect: [x0, y0, x1, y1] or outline: [[x, y], ...].
    # Its top is at +elevation:+.
    # @param thickness [Numeric] slab thickness.
    # @param rect [Array<Numeric>, nil] rectangle [x0, y0, x1, y1].
    # @param outline [Array<Array<Numeric>>, nil] outline [[x, y], ...] (instead of rect).
    # @param kw [Hash] slab options and element fields.
    # @option kw [Float] :elevation Height of the top face above the storey (default 0).
    # @option kw [Array<Array<Array<Float>>>] :holes Holes, each an outline [[x, y], ...].
    # @option kw [String] :class IFC class: "IfcSlab" (default), "IfcRoof", "IfcCovering", ... (or :ifc_class).
    # @option kw [String] :name Name (for a space: its number).
    # @option kw [String] :description Description.
    # @option kw [String] :object_type ObjectType.
    # @option kw [String] :tag Tag (e.g. a host id or mark).
    # @option kw [String] :predefined_type PredefinedType, e.g. "FLOOR", "SOLIDWALL".
    # @option kw [String] :long_name LongName (spaces).
    # @option kw [String] :guid GlobalId to use (22-char IFC form or a UUID).
    # @option kw [String] :key Stable host id (e.g. a Revit UniqueId) that gives the same GlobalId on every export.
    # @option kw [String, Integer] :storey Storey name or id; the last storey added when absent.
    # @option kw [String, Integer] :material Material name or id.
    # @option kw [String, Integer] :type Element type name or id (from #type).
    # @option kw [String, Array<Float>] :color Colour: "#RRGGBB", "#RRGGBBAA" or [r, g, b].
    # @option kw [Hash, Array<Float>] :placement Placement: { origin: [x, y, z], x_axis: [..], z_axis: [..] } or a 16-number matrix.
    # @option kw [Array<Integer>] :items Geometry items from #mesh / #extrusion.
    # @option kw [Array<Hash>] :extrusions Inline extrusions: { profile:, depth:, position:, direction:, color: }.
    # @option kw [Float] :overall_height OverallHeight (doors, windows).
    # @option kw [Float] :overall_width OverallWidth (doors, windows).
    # @option kw [Hash{String=>Object}] :attributes Attributes only this class has, by name, e.g. { "NominalDiameter" => 0.016 }.
    # @option kw [Hash{String=>Hash{String=>Object}}] :psets Property sets: set name => property name => value, e.g. { "Pset_WallCommon" => { "FireRating" => "REI60" } }.
    # @option kw [Hash{String=>Hash{String=>Object}}] :quantities Quantity sets: set name => quantity name => value (type from the name, or { "type" => "volume", "value" => 2.4 }).
    # @option kw [String] :ifc_class IFC class, sent as "class".
    # @return [Hash{String=>Object}] {"id" => Integer, "guid" => String}, and for a wall
    #   "openings" => [{"id" => Integer, "fill" => {"id", "guid"}?}, ...] in request order.
    # @raise [Error] when the request is invalid or the handle is closed.
    def slab(thickness:, rect: nil, outline: nil, **kw) = call("slab", thickness: thickness, rect: rect, outline: outline, **kw)

    # A space (room, IfcSpace) from a rectangle or outline; +name:+ is the room number, +long_name:+ the room name.
    # @param height [Numeric] space height.
    # @param rect [Array<Numeric>, nil] rectangle [x0, y0, x1, y1].
    # @param outline [Array<Array<Numeric>>, nil] outline [[x, y], ...] (instead of rect).
    # @param kw [Hash] space options and element fields.
    # @option kw [Float] :base Base height above the storey.
    # @option kw [String] :name Name (for a space: its number).
    # @option kw [String] :description Description.
    # @option kw [String] :object_type ObjectType.
    # @option kw [String] :tag Tag (e.g. a host id or mark).
    # @option kw [String] :predefined_type PredefinedType, e.g. "FLOOR", "SOLIDWALL".
    # @option kw [String] :long_name LongName (spaces).
    # @option kw [String] :guid GlobalId to use (22-char IFC form or a UUID).
    # @option kw [String] :key Stable host id (e.g. a Revit UniqueId) that gives the same GlobalId on every export.
    # @option kw [String, Integer] :storey Storey name or id; the last storey added when absent.
    # @option kw [String, Integer] :material Material name or id.
    # @option kw [String, Integer] :type Element type name or id (from #type).
    # @option kw [String, Array<Float>] :color Colour: "#RRGGBB", "#RRGGBBAA" or [r, g, b].
    # @option kw [Hash, Array<Float>] :placement Placement: { origin: [x, y, z], x_axis: [..], z_axis: [..] } or a 16-number matrix.
    # @option kw [Array<Integer>] :items Geometry items from #mesh / #extrusion.
    # @option kw [Array<Hash>] :extrusions Inline extrusions: { profile:, depth:, position:, direction:, color: }.
    # @option kw [Float] :overall_height OverallHeight (doors, windows).
    # @option kw [Float] :overall_width OverallWidth (doors, windows).
    # @option kw [Hash{String=>Object}] :attributes Attributes only this class has, by name, e.g. { "NominalDiameter" => 0.016 }.
    # @option kw [Hash{String=>Hash{String=>Object}}] :psets Property sets: set name => property name => value, e.g. { "Pset_WallCommon" => { "FireRating" => "REI60" } }.
    # @option kw [Hash{String=>Hash{String=>Object}}] :quantities Quantity sets: set name => quantity name => value (type from the name, or { "type" => "volume", "value" => 2.4 }).
    # @option kw [String] :ifc_class IFC class, sent as "class".
    # @return [Hash{String=>Object}] {"id" => Integer, "guid" => String}, and for a wall
    #   "openings" => [{"id" => Integer, "fill" => {"id", "guid"}?}, ...] in request order.
    # @raise [Error] when the request is invalid or the handle is closed.
    def space(height:, rect: nil, outline: nil, **kw) = call("space", height: height, rect: rect, outline: outline, **kw)

    # width:/depth: (rectangle) or diameter:; rotation: in degrees.
    # @param at [Array<Numeric>] plan point [x, y].
    # @param height [Numeric] column height.
    # @param kw [Hash] column options and element fields.
    # @option kw [Float] :width Section width (rectangular column).
    # @option kw [Float] :depth Section depth (rectangular column).
    # @option kw [Float] :diameter Diameter (round column).
    # @option kw [Float] :rotation Rotation in degrees.
    # @option kw [Float] :base Base height above the storey.
    # @option kw [String] :name Name (for a space: its number).
    # @option kw [String] :description Description.
    # @option kw [String] :object_type ObjectType.
    # @option kw [String] :tag Tag (e.g. a host id or mark).
    # @option kw [String] :predefined_type PredefinedType, e.g. "FLOOR", "SOLIDWALL".
    # @option kw [String] :long_name LongName (spaces).
    # @option kw [String] :guid GlobalId to use (22-char IFC form or a UUID).
    # @option kw [String] :key Stable host id (e.g. a Revit UniqueId) that gives the same GlobalId on every export.
    # @option kw [String, Integer] :storey Storey name or id; the last storey added when absent.
    # @option kw [String, Integer] :material Material name or id.
    # @option kw [String, Integer] :type Element type name or id (from #type).
    # @option kw [String, Array<Float>] :color Colour: "#RRGGBB", "#RRGGBBAA" or [r, g, b].
    # @option kw [Hash, Array<Float>] :placement Placement: { origin: [x, y, z], x_axis: [..], z_axis: [..] } or a 16-number matrix.
    # @option kw [Array<Integer>] :items Geometry items from #mesh / #extrusion.
    # @option kw [Array<Hash>] :extrusions Inline extrusions: { profile:, depth:, position:, direction:, color: }.
    # @option kw [Float] :overall_height OverallHeight (doors, windows).
    # @option kw [Float] :overall_width OverallWidth (doors, windows).
    # @option kw [Hash{String=>Object}] :attributes Attributes only this class has, by name, e.g. { "NominalDiameter" => 0.016 }.
    # @option kw [Hash{String=>Hash{String=>Object}}] :psets Property sets: set name => property name => value, e.g. { "Pset_WallCommon" => { "FireRating" => "REI60" } }.
    # @option kw [Hash{String=>Hash{String=>Object}}] :quantities Quantity sets: set name => quantity name => value (type from the name, or { "type" => "volume", "value" => 2.4 }).
    # @option kw [String] :ifc_class IFC class, sent as "class".
    # @return [Hash{String=>Object}] {"id" => Integer, "guid" => String}, and for a wall
    #   "openings" => [{"id" => Integer, "fill" => {"id", "guid"}?}, ...] in request order.
    # @raise [Error] when the request is invalid or the handle is closed.
    def column(at, height:, **kw) = call("column", at: at.to_a, height: height, **kw)

    # A beam between two 3D points (z relative to the storey).
    # @param from [Array<Numeric>] [x, y, z].
    # @param to [Array<Numeric>] [x, y, z].
    # @param width [Numeric] section width.
    # @param height [Numeric] section height.
    # @param kw [Hash] beam options and element fields.
    # @option kw [String] :justify Where the axis runs in the section: "center" (default), "top" or "bottom".
    # @option kw [String] :name Name (for a space: its number).
    # @option kw [String] :description Description.
    # @option kw [String] :object_type ObjectType.
    # @option kw [String] :tag Tag (e.g. a host id or mark).
    # @option kw [String] :predefined_type PredefinedType, e.g. "FLOOR", "SOLIDWALL".
    # @option kw [String] :long_name LongName (spaces).
    # @option kw [String] :guid GlobalId to use (22-char IFC form or a UUID).
    # @option kw [String] :key Stable host id (e.g. a Revit UniqueId) that gives the same GlobalId on every export.
    # @option kw [String, Integer] :storey Storey name or id; the last storey added when absent.
    # @option kw [String, Integer] :material Material name or id.
    # @option kw [String, Integer] :type Element type name or id (from #type).
    # @option kw [String, Array<Float>] :color Colour: "#RRGGBB", "#RRGGBBAA" or [r, g, b].
    # @option kw [Hash, Array<Float>] :placement Placement: { origin: [x, y, z], x_axis: [..], z_axis: [..] } or a 16-number matrix.
    # @option kw [Array<Integer>] :items Geometry items from #mesh / #extrusion.
    # @option kw [Array<Hash>] :extrusions Inline extrusions: { profile:, depth:, position:, direction:, color: }.
    # @option kw [Float] :overall_height OverallHeight (doors, windows).
    # @option kw [Float] :overall_width OverallWidth (doors, windows).
    # @option kw [Hash{String=>Object}] :attributes Attributes only this class has, by name, e.g. { "NominalDiameter" => 0.016 }.
    # @option kw [Hash{String=>Hash{String=>Object}}] :psets Property sets: set name => property name => value, e.g. { "Pset_WallCommon" => { "FireRating" => "REI60" } }.
    # @option kw [Hash{String=>Hash{String=>Object}}] :quantities Quantity sets: set name => quantity name => value (type from the name, or { "type" => "volume", "value" => 2.4 }).
    # @option kw [String] :ifc_class IFC class, sent as "class".
    # @return [Hash{String=>Object}] {"id" => Integer, "guid" => String}, and for a wall
    #   "openings" => [{"id" => Integer, "fill" => {"id", "guid"}?}, ...] in request order.
    # @raise [Error] when the request is invalid or the handle is closed.
    def beam(from, to, width:, height:, **kw)
      call("beam", start: from.to_a, end: to.to_a, width: width, height: height, **kw)
    end

    # A box-shaped element (furniture, equipment, ...) from its min and max corners.
    # @param ifc_class [String] IFC class, e.g. "IfcFurniture", "IfcSanitaryTerminal".
    # @param min [Array<Numeric>] [x, y, z].
    # @param max [Array<Numeric>] [x, y, z].
    # @param kw [Hash] element fields.
    # @option kw [String] :name Name (for a space: its number).
    # @option kw [String] :description Description.
    # @option kw [String] :object_type ObjectType.
    # @option kw [String] :tag Tag (e.g. a host id or mark).
    # @option kw [String] :predefined_type PredefinedType, e.g. "FLOOR", "SOLIDWALL".
    # @option kw [String] :long_name LongName (spaces).
    # @option kw [String] :guid GlobalId to use (22-char IFC form or a UUID).
    # @option kw [String] :key Stable host id (e.g. a Revit UniqueId) that gives the same GlobalId on every export.
    # @option kw [String, Integer] :storey Storey name or id; the last storey added when absent.
    # @option kw [String, Integer] :material Material name or id.
    # @option kw [String, Integer] :type Element type name or id (from #type).
    # @option kw [String, Array<Float>] :color Colour: "#RRGGBB", "#RRGGBBAA" or [r, g, b].
    # @option kw [Hash, Array<Float>] :placement Placement: { origin: [x, y, z], x_axis: [..], z_axis: [..] } or a 16-number matrix.
    # @option kw [Array<Integer>] :items Geometry items from #mesh / #extrusion.
    # @option kw [Array<Hash>] :extrusions Inline extrusions: { profile:, depth:, position:, direction:, color: }.
    # @option kw [Float] :overall_height OverallHeight (doors, windows).
    # @option kw [Float] :overall_width OverallWidth (doors, windows).
    # @option kw [Hash{String=>Object}] :attributes Attributes only this class has, by name, e.g. { "NominalDiameter" => 0.016 }.
    # @option kw [Hash{String=>Hash{String=>Object}}] :psets Property sets: set name => property name => value, e.g. { "Pset_WallCommon" => { "FireRating" => "REI60" } }.
    # @option kw [Hash{String=>Hash{String=>Object}}] :quantities Quantity sets: set name => quantity name => value (type from the name, or { "type" => "volume", "value" => 2.4 }).
    # @option kw [String] :ifc_class IFC class, sent as "class".
    # @return [Hash{String=>Object}] {"id" => Integer, "guid" => String}, and for a wall
    #   "openings" => [{"id" => Integer, "fill" => {"id", "guid"}?}, ...] in request order.
    # @raise [Error] when the request is invalid or the handle is closed.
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

    # @return [Hash{String=>Object}, nil] the summary once the file is finished (see #finish).
    attr_reader :summary

    # Starts a new IFC file.
    # @param path [String, #to_s] output .ifc path.
    # @param schema [String] "IFC4" (default), "IFC2X3" or "IFC4X3".
    # @param units [String] length unit of every coordinate: m, cm, mm, ft, in.
    # @param options [Hash] writer options.
    # @option options [String] :project IfcProject name.
    # @option options [String] :site IfcSite name.
    # @option options [String] :building IfcBuilding name.
    # @option options [String] :author author in the file header and owner history.
    # @option options [String] :organization organization in the file header and owner history.
    # @option options [String] :application application name in the owner history.
    # @option options [String] :application_version application version.
    # @option options [Integer] :timestamp file timestamp (Unix seconds); now when absent.
    # @option options [Integer] :seed seed for reproducible GlobalIds.
    # @option options [String] :project_key stable key that gives the project the same GlobalId on every export.
    # @raise [Error] when the file cannot be created or an option is invalid.
    def initialize(path, schema: "IFC4", units: "m", **options)
      super("writer.new", path: path.to_s, schema: schema, units: units, **options)
      @summary = nil
    end

    # With a block: yields the writer, then finishes and closes it; returns the summary.
    # @param path [String, #to_s] output .ifc path.
    # @param options [Hash] schema:, units: and the writer options of #initialize.
    # @yieldparam w [Writer] the writer.
    # @return [Writer, Hash{String=>Object}] the writer without a block, else the summary.
    # @raise [Error] when the file cannot be created or finishing fails.
    def self.open(path, **options)
      w = new(path, **options)
      return w unless block_given?

      begin
        yield w
        w.finish
      ensure
        if $! # rubocop:disable Style/SpecialGlobalVars
          begin
            w.close # already failing: keep that error, not a second one from closing
          rescue Error
            nil
          end
        else
          w.close
        end
      end
    end

    # Complete the file; returns the summary (counts and warnings). Cached; later operations fail.
    # @return [Hash{String=>Object}]
    #   {"entities", "elements", "spaces", "storeys", "types", "materials", "items", "triangles",
    #   "psets", "openings" => Integer, "warnings" => Array<String>}.
    # @raise [Error] when finishing fails or the writer is closed.
    def finish
      @summary ||= call("finish")
    end

    # Finishes the file if needed, then releases the handle (always). Idempotent.
    # @return [nil]
    # @raise [Error] when finishing the file fails (the handle is released anyway).
    def close
      return nil if closed?

      begin
        finish if @summary.nil?
      ensure
        super
      end
      nil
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

    # Opens an IFC file for editing (nothing is loaded into memory).
    # @param path [String, #to_s] the .ifc file.
    # @raise [Error] when the file cannot be read (io, ifc).
    def initialize(path) = super("editor.open", path: path.to_s)

    # With a block: yields the editor, then closes it; returns the block's value.
    # @param path [String, #to_s] the .ifc file.
    # @yieldparam e [Editor] the editor.
    # @return [Editor, Object] the editor without a block, else the block's value.
    # @raise [Error] when the file cannot be read (io, ifc).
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
    # @param id [Integer, String] entity id or GlobalId.
    # @param attribute [String, Symbol, Integer] Name, Description, ObjectType, Tag, LongName, PredefinedType, ... or a 0-based index.
    # @param value [Object] new value; nil clears it.
    # @return [Hash{String=>Object}] {"id" => Integer, "set" => Hash{String=>Integer} (attribute name => 0-based index)}.
    # @raise [Error] when the entity or attribute does not exist or the value does not fit.
    def set_attribute(id, attribute, value) = call("set_attribute", id: id, attributes: { attribute.to_s => value })

    # Several attributes of an entity at once.
    # @param id [Integer, String] entity id or GlobalId.
    # @param attributes [Hash{String=>Object}] attribute name (or index) => value; nil clears it.
    # @return [Hash{String=>Object}] {"id" => Integer, "set" => Hash{String=>Integer} (attribute name => 0-based index)}.
    # @raise [Error] when the entity or attribute does not exist or the value does not fit.
    def set_attributes(id, attributes) = call("set_attribute", id: id, attributes: attributes)

    # One property of +element+ in +pset+ (the set is created when missing); nil removes it.
    # @param element [Integer, String] element id or GlobalId.
    # @param pset [String] property set name, e.g. "Pset_WallCommon".
    # @param name [String, Symbol] property name, e.g. "FireRating".
    # @param value [Object] String, true/false, Numeric, { "type" => "IfcLabel", "value" => "x" }, or nil.
    # @return [Hash{String=>Object}] {"element" => Integer, "pset" => Integer or nil (the set that holds the value),
    #   "created" => Boolean (true when the set was created by this call)}.
    # @raise [Error] when the element does not exist (not_found) or the value is invalid.
    def set_property(element, pset, name, value) = call("set_property", element: element, pset: pset, properties: { name.to_s => value })

    # Several properties of one set.
    # @param element [Integer, String] element id or GlobalId.
    # @param pset [String] property set name.
    # @param properties [Hash{String=>Object}] name => value (nil removes it).
    # @return [Hash{String=>Object}] {"element" => Integer, "pset" => Integer or nil (the set that holds the value),
    #   "created" => Boolean (true when the set was created by this call)}.
    # @raise [Error] when the element does not exist (not_found) or the value is invalid.
    def set_properties(element, pset, properties) = call("set_property", element: element, pset: pset, properties: properties)

    # One quantity; +kind:+ (length, area, volume, count, weight, time) nil infers it from the name.
    # @param element [Integer, String] element id or GlobalId.
    # @param qto [String] quantity set name, e.g. "Qto_WallBaseQuantities".
    # @param name [String] quantity name, e.g. "NetVolume".
    # @param value [Numeric] the value.
    # @param kind [String, nil] length, area, volume, count, weight, time; nil infers it from the name.
    # @return [Hash{String=>Object}] {"element" => Integer, "qto" => Integer or nil (the element quantity that holds
    #   the value), "created" => Boolean}.
    # @raise [Error] when the element does not exist (not_found) or the quantity is invalid.
    def set_quantity(element, qto, name, value, kind: nil)
      call("set_quantity", element: element, qto: qto, name: name, value: value, kind: kind)
    end

    # quantities: { name => number or { "type" => .., "value" => .. } }.
    # @param element [Integer, String] element id or GlobalId.
    # @param qto [String] quantity set name.
    # @param quantities [Hash{String=>Object}] name => number or { "type" => .., "value" => .. }.
    # @return [Hash{String=>Object}] {"element" => Integer, "qto" => Integer or nil (the element quantity that holds
    #   the value), "created" => Boolean}.
    # @raise [Error] when the element does not exist (not_found) or the quantity is invalid.
    def set_quantities(element, qto, quantities) = call("set_quantity", element: element, qto: qto, quantities: quantities)

    # Delete elements with what only they use (openings, fillings, parts), and clean up the
    # relationships and property sets that pointed at them.
    # @param ids [Array<Integer, String>] element ids or GlobalIds (arrays are flattened).
    # @return [Hash{String=>Object}] {"deleted" => Array<Integer> (including openings, fillings and parts),
    #   "relationships" => Integer (removed because they became empty), "property_sets" => Integer
    #   (removed with the elements), "updated" => Integer (relationships updated)}.
    # @raise [Error] when an element does not exist (not_found).
    def delete(*ids) = call("delete_element", ids: ids.flatten)

    # The current (edited) records; deleted ids are nil. See #get_entity for one record.
    # @param ids [Array<Integer>] STEP ids (arrays are flattened).
    # @return [Array<Hash{String=>Object}, nil>] one {"id", "type", "args"} record (or nil) per id, in order.
    # @raise [Error] when the editor is closed.
    def get(*ids) = call("get", ids: ids.flatten)

    # One entity as edited, or nil when it does not exist or was deleted.
    # @param id [Integer] STEP id.
    # @return [Hash{String=>Object}, nil] {"id" => Integer, "type" => String, "args" => Array}.
    # @raise [Error] when the editor is closed.
    def get_entity(id)
      r = get(id).first
      r.is_a?(Hash) ? r : nil
    end

    # What has changed so far.
    # @return [Hash{String=>Object}] {"path" => String, "schema" => String, "entities", "added", "changed",
    #   "deleted", "next_id" (the id the next new entity gets) => Integer, "warnings" => Array<String>}.
    # @raise [Error] when the editor is closed.
    def status = call("status")

    # Write the edits to +path+ (nil: the opened file, atomically); an existing path needs +overwrite:+.
    # @param path [String, #to_s, nil] output path; nil replaces the opened file.
    # @param overwrite [Boolean] allow replacing an existing +path+.
    # @return [Hash{String=>Object}] {"path" => String, "bytes" => Integer (file size), "entities", "added",
    #   "changed", "deleted" => Integer}.
    # @raise [Error] when +path+ exists without +overwrite+ (exists) or writing fails (io).
    def save(path = nil, overwrite: false) = call("save", path: path&.to_s, overwrite: overwrite || nil)
  end

  # Write a whole IFC file in one call: writer options plus a list of operations
  # ({"op" => "wall", ...}). Returns {"summary", "results", "path"}; the file
  # appears only when every operation succeeded.
  # @param path [String, #to_s] output .ifc path.
  # @param ops [Array<Hash>] the operations, in order, each { "op" => name, ... } (see docs/ABI.md, Writer).
  # @param options [Hash] writer options.
  # @option options [String] :schema "IFC4" (default), "IFC2X3" or "IFC4X3".
  # @option options [String] :units length unit: m (default), cm, mm, ft, in.
  # @option options [Boolean] :overwrite replace an existing file.
  # @option options [String] :project IfcProject name.
  # @option options [String] :site IfcSite name.
  # @option options [String] :building IfcBuilding name.
  # @option options [String] :author author in the file header and owner history.
  # @option options [String] :organization organization in the file header and owner history.
  # @option options [String] :application application name in the owner history.
  # @option options [String] :application_version application version.
  # @option options [Integer] :timestamp file timestamp (Unix seconds); now when absent.
  # @option options [Integer] :seed seed for reproducible GlobalIds.
  # @option options [String] :project_key stable key that gives the project the same GlobalId on every export.
  # @return [Hash{String=>Object}] {"path" => String, "summary" => Hash (as Writer#finish),
  #   "results" => Array (the reply of each operation, in order)}.
  # @raise [Error] when an operation fails (the message names it: "ops[2] (wall): ...").
  def self.create(path, ops, **options)
    call_raw(nil, "create", nil, { "path" => path.to_s, "ops" => ops.to_a }.merge(fields(options)))[0]
  end

  # Edit an IFC file in one call: the operations ({"op" => "set_property", ...} or any
  # building operation) run in order and are saved to +output:+ (nil: in place) only
  # when every one succeeded. Returns {"path", "saved", "results"}.
  # @param path [String, #to_s] the .ifc file to edit.
  # @param ops [Array<Hash>] the operations, in order, each { "op" => name, ... } (see docs/ABI.md, Editor).
  # @param output [String, #to_s, nil] output path; nil replaces +path+ atomically.
  # @param overwrite [Boolean] allow replacing an existing +output+.
  # @return [Hash{String=>Object}] {"path" => String, "saved" => {"bytes", "entities", "added", "changed",
  #   "deleted" => Integer, "warnings" => Array<String>}, "results" => Array}.
  # @raise [Error] when an operation fails (the message names it) or the file cannot be written.
  def self.edit(path, ops, output: nil, overwrite: false)
    call_raw(nil, "edit", nil, { "path" => path.to_s, "ops" => ops.to_a, "output" => output&.to_s, "overwrite" => overwrite || nil })[0]
  end

  # Clash detection across several IFC files: opens them and checks them together.
  #   Ifcnext.clash([{ "path" => "arch.ifc", "name" => "arch" }, "mep.ifc"],
  #                 [{ "kind" => "hard", "a" => { "models" => ["arch"] }, "b" => { "models" => ["mep"] } }])
  # @param models [Array<String, #to_s, Hash>] the files: paths, or { "path" => ..., "name" => ... } (names must
  #   differ, so name them when the same file is passed twice; a path's name is its file name without .ifc).
  # @param tests [Array<Hash>] the tests, as for Model#clash.
  # @return [Hash{String=>Object}] a clash report, as Model#clash.
  # @raise [Error] when a file cannot be opened or a test is invalid (bad_request, also for duplicate names).
  def self.clash(models, tests)
    ms = models.to_a.map { |m| m.is_a?(Hash) ? m : m.to_s }
    call_raw(nil, "clash", nil, { "models" => ms, "tests" => tests.to_a })[0]
  end

  # Converts the IFC file +path+ to +output+ without keeping it open (see Model#convert).
  # @param path [String, #to_s] the IFC file.
  # @param output [String, #to_s] the file to write.
  # @param options [Hash] as for Model#convert.
  # @return [Hash{String=>Object}] the report, as Model#convert.
  # @raise [Error] as Model#convert, and when the file cannot be read (io, ifc).
  def self.convert(path, output, **options)
    call_raw(nil, "convert", nil, { **options, path: path.to_s, output: output.to_s })[0]
  end

  # The formats Ifcnext.convert writes.
  # @return [Array<Hash{String=>Object}>] {"name", "extensions" => Array<String>, "kind" ("data", "schedule",
  #   "geometry"), "multi_table", "bytes" (Model#convert_bytes can make it) => bool, "description"}.
  def self.convert_formats = call_raw(nil, "convert", nil, { "formats" => true })[0]["formats"]

  # Checks the IFC file +path+ against rules without keeping it open (see Model#validate).
  # @param path [String, #to_s] the IFC file.
  # @param rules [Array<String, Hash>, Hash, String] the rules, as for Model#validate.
  # @param options [Hash] as for Model#validate.
  # @return [Hash{String=>Object}] the report, as Model#validate.
  # @raise [Error] as Model#validate, and when the file cannot be read (io, ifc).
  def self.validate(path, rules, **options)
    call_raw(nil, "validate", nil, { **options, path: path.to_s, rules: rules })[0]
  end

  # Compiles a validation formula without a model.
  # @param formula [String, nil] the formula; nil lists every function name.
  # @return [Hash{String=>Object}] {"ok" => true, "fields" => Array<String>} with the fields it reads, or
  #   {"ok" => false, "problem" => {"message", "line", "column", "snippet"}}; with no formula, {"functions" =>
  #   Array<String>}.
  def self.check_formula(formula = nil) = call_raw(nil, "validate_check", nil, { formula: formula })[0]

  # Open a model; with a block, closes it afterwards.
  # @param path [String, #to_s] path of the .ifc file.
  # @yieldparam m [Model] the model.
  # @return [Model, Object] the model without a block, else the block's value.
  # @raise [Error] when the file cannot be read (io, ifc).
  def self.open(path)
    m = Model.new(path)
    return m unless block_given?

    begin
      yield m
    ensure
      m.close
    end
  end

  # Open a model held in memory (plain or gzip), with no file on disk; with a block, closes it
  # afterwards.
  #   body = s3.get_object(bucket: "models", key: "tower.ifc").body.read
  #   Ifcnext.open_bytes(body, name: "s3://models/tower.ifc") { |m| puts m.info["entities"] }
  # @param data [String] the whole file (binary), or the file compressed with gzip.
  # @param name [String, nil] what +description["path"]+ shows (e.g. the object's URL).
  # @yieldparam m [Model] the model.
  # @return [Model, Object] the model without a block, else the block's value.
  # @raise [Error] when the bytes are not an IFC file (ifc).
  def self.open_bytes(data, name: nil, &block)
    with_model(Model.from_pieces(data.bytesize, name) { |append| append.(data) }, &block)
  end

  # Open a model from a stream, read 1 MB at a time (plain or gzip): a File, an HTTP body
  # (Net::HTTP#read_body), an S3 object body (Aws::S3), an Azure blob, a socket, ... Anything
  # with +read(n)+ works, or with +each+ yielding String pieces. Only one piece is held in
  # Ruby memory at a time; with a block, closes the model afterwards.
  # @param io [#read, #each] the stream.
  # @param size [Integer, nil] bytes expected (e.g. Content-Length), so memory is reserved once.
  # @param name [String, nil] what +description["path"]+ shows.
  # @yieldparam m [Model] the model.
  # @return [Model, Object] the model without a block, else the block's value.
  # @raise [Error] when the data is not an IFC file (ifc) or gzip data is cut short.
  def self.open_stream(io, size: nil, name: nil, &block)
    m = Model.from_pieces(size, name) do |append|
      if io.respond_to?(:read)
        while (piece = io.read(1 << 20))
          append.(piece)
        end
      else
        io.each { |piece| append.(piece) }
      end
    end
    with_model(m, &block)
  end

  def self.with_model(m)
    return m unless block_given?

    begin
      yield m
    ensure
      m.close
    end
  end
  private_class_method :with_model

  # A stateless operation, e.g. Ifcnext.call("version").
  # @param op [String] operation name: version, create, edit, merge, clash, convert, validate, validate_check, log, diagnostics.
  # @param args [Hash] request fields; nil values are left out.
  # @return [Object] the decoded reply.
  # @raise [Error] when the operation fails.
  def self.call(op, **args) = call_raw(nil, op, nil, args)[0]

  # ABI and library version, and every operation this library offers.
  # @return [Hash{String=>Object}] {"abi" => Integer (1), "version" => String, "objects" => Array<String>
  #   (open, open.stream, writer.new, editor.open), "model_ops", "writer_ops", "editor_ops", "static_ops" => Array<String>}.
  def self.version = call("version")

  # Default of +set_log(file:)+: leave the log file as it is (+nil+ stops writing to a file).
  KEEP = Object.new.tap { |o| def o.inspect = "Ifcnext::KEEP" }.freeze

  # Changes where the library's log records go, for the whole process; with no argument it only
  # reports. The environment variables IFCNEXT_LOG and IFCNEXT_LOG_FILE set the same at start-up.
  # @param level [String, Symbol, nil] off, error, warn, info, debug or trace; nil keeps the level.
  # @param file [#to_s, nil] a file to append the records to; nil stops writing to a file;
  #   left out (KEEP), the file is unchanged.
  # @param stderr [Boolean, nil] print the records on stderr; nil keeps the setting.
  # @return [Hash{String=>Object}] {"level" => String, "file" => String?, "stderr" => Boolean,
  #   "capacity" => Integer (500 records kept), "seq" => Integer (the last record's number)}.
  # @raise [Error] bad_request for a bad level; io when the file cannot be opened (nothing changes).
  def self.set_log(level: nil, file: KEEP, stderr: nil)
    req = { "op" => "log" }
    req["level"] = level.to_s unless level.nil?
    req["file"] = file&.to_s unless file.equal?(KEEP)
    req["stderr"] = stderr unless stderr.nil?
    j, b = Native.slot, Native.slot
    st = Native::CALL.call(nil, JSON.generate(req) + "\0", nil, 0, j, b)
    json = Native.take(j)
    Native.take(b)
    Native.check(st, json)
  end

  # The log records after sequence number +since+, oldest first (the last 500 are kept). To
  # follow the log, pass the "seq" of the last record seen (or of set_log).
  # @param since [Integer] a record's "seq"; 0 returns every record kept.
  # @return [Array<Hash{String=>Object}>] records {"seq", "time", "level", "target", "op"?, "message"}.
  def self.log_records(since = 0) = call("log", since: since)["records"]

  # The diagnostics report: version, platform, build, log configuration, names of the
  # environment variables set, the last log records and the last error. Attach it to bug
  # reports: it contains no model contents or secrets.
  # @param recent [Integer, nil] how many of the last log records to include (nil: 200; at most 500).
  # @return [Hash{String=>Object}] {"version", "abi" => 1, "host", "target" => Hash, "build",
  #   "threads", "log" => Hash, "env" => Array<String>, "recent" => Array<Hash>, "last_error" => Hash?}.
  def self.diagnostics(recent: nil) = call("diagnostics", recent: recent)
end
