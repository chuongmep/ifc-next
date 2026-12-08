# ifcnext for Ruby via Fiddle (stdlib): no gem, no compile step.
#
#   require_relative "ifcnext"
#   Ifcnext.open("model.ifc") do |m|
#     p m.info["schema"], m.count(types: ["IfcWall"])
#     m.elements(types: ["IfcWall"], select: %w[id name]).each { |rec| p rec }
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
