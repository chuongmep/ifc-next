# SketchUp extension: File > Export IFC (ifcnext).
#
# Every top-level group / component instance becomes one IFC element; loose
# faces of the model become one proxy element. Mapping:
#   - IFC class: the component definition's IFC classification, which SketchUp
#     keeps in its attributes ("AppliedSchemaTypes", "IFC 4" / "IFC 2x3"), else
#     an attribute dictionary "ifc" key "class", else the tag (layer) name when
#     it starts with "Ifc", else IfcBuildingElementProxy.
#   - storey: attribute "ifc"/"storey", else by height from the model's
#     attribute "ifc"/"storeys" ("Ground=0;First=3000", mm), else "Level 0".
#   - property sets: every other attribute dictionary of the instance and its
#     definition ("dictionary.key" = value).
# Needs ifcnext.dll (Windows) / libifcnext.dylib (macOS) next to this file.

require "fiddle"
require "fiddle/import"
require "json"

module IfcNext
  module Native
    extend Fiddle::Importer
    LIB = File.join(__dir__, Sketchup.platform == :platform_win ? "ifcnext.dll" : "libifcnext.dylib")
    dlload LIB
    # ifcnext_bytes is returned through out-pointers: two size_t-sized words
    extern "unsigned int ifcnext_abi_version()"
    extern "int ifcnext_new(const char*, void*, void*)"
    extern "int ifcnext_call(void*, const char*, const char*, size_t, void*, void*)"
    extern "void ifcnext_close(void*)"
    # ifcnext_free(ifcnext_bytes) takes a 16-byte struct by value: Windows x64
    # passes it by hidden pointer, System V / AArch64 in two registers.
    WIN = Sketchup.platform == :platform_win
    FREE = Fiddle::Function.new(handler["ifcnext_free"], WIN ? [Fiddle::TYPE_VOIDP] : [Fiddle::TYPE_VOIDP, Fiddle::TYPE_SIZE_T], Fiddle::TYPE_VOID)

    BYTES = Fiddle::SIZEOF_VOIDP + Fiddle::SIZEOF_SIZE_T

    def self.take(buf)
      ptr, len = buf[0, BYTES].unpack(Fiddle::SIZEOF_VOIDP == 8 ? "QQ" : "LL")
      return "" if ptr.zero? || len.zero?
      s = Fiddle::Pointer.new(ptr)[0, len].force_encoding("UTF-8")
      WIN ? FREE.call(buf) : FREE.call(ptr, len)
      s
    end
  end

  class Writer
    attr_reader :summary

    def initialize(path, options = {})
      raise "ifcnext ABI mismatch" unless Native.ifcnext_abi_version == 1
      req = { op: "writer.new", path: path }.merge(options).to_json
      h = Fiddle::Pointer.malloc(Fiddle::SIZEOF_VOIDP)
      j = Fiddle::Pointer.malloc(Native::BYTES)
      st = Native.ifcnext_new(req, h, j)
      reply(st, Native.take(j))
      @h = h[0, Fiddle::SIZEOF_VOIDP].unpack1(Fiddle::SIZEOF_VOIDP == 8 ? "Q" : "L")
    end

    def call(op, args = {}, bin = "")
      req = args.reject { |_, v| v.nil? }.merge(op: op).to_json
      j = Fiddle::Pointer.malloc(Native::BYTES)
      b = Fiddle::Pointer.malloc(Native::BYTES)
      st = Native.ifcnext_call(@h, req, bin, bin.bytesize, j, b)
      Native.take(b)
      reply(st, Native.take(j))
    end

    def mesh(positions, indices, color = nil)
      bin = positions.pack("E*") + indices.pack("V*") # little-endian f64, u32
      call("mesh", { vertices: positions.size / 3, triangles: indices.size / 3, color: color }, bin)["item"]
    end

    # complete the file and release the writer
    def close
      return unless @h
      @summary ||= call("finish")
      abort
    end

    # release the writer; without a finish before, nothing is written to the path
    def abort
      return unless @h
      Native.ifcnext_close(@h)
      @h = nil
    end

    private

    def reply(status, text)
      v = text.empty? ? {} : JSON.parse(text)
      raise "ifcnext #{v.dig('error', 'code')}: #{v.dig('error', 'message')}" if status < 0
      v
    end
  end

  module Exporter
    INCH_TO_MM = 25.4
    # the attribute dictionary of a definition with its class in each classification system
    CLASSIFICATIONS = "AppliedSchemaTypes"

    def self.ifc_class(inst)
      d = inst.respond_to?(:definition) ? inst.definition : nil
      ["IFC 4", "IFC 2x3"].each do |schema|
        v = d && d.get_attribute(CLASSIFICATIONS, schema)
        return v if v.is_a?(String) && v.start_with?("Ifc")
      end
      v = inst.get_attribute("ifc", "class")
      return v if v
      tag = inst.layer && inst.layer.name
      return tag if tag && tag.start_with?("Ifc")
      "IfcBuildingElementProxy"
    end

    # whether a transformation mirrors: faces put through it come out inside out
    def self.mirrors?(tf)
      (tf.xaxis * tf.yaxis) % tf.zaxis < 0
    end

    # faces of an entity collection, world transform applied, in mm
    def self.collect(entities, tf, parts, mats, default_mat = nil)
      mirrored = mirrors?(tf)
      entities.each do |e|
        case e
        when Sketchup::Face
          mat = e.material || default_mat
          key = mat ? mat.name : nil
          part = (parts[key] ||= { pos: [], idx: [], color: mat && mat.color ? [mat.color.red / 255.0, mat.color.green / 255.0, mat.color.blue / 255.0, mat.alpha] : nil })
          pm = e.mesh(0)
          base = part[:pos].size / 3
          (1..pm.count_points).each do |i|
            p = pm.point_at(i).transform(tf)
            part[:pos].push(p.x.to_f * INCH_TO_MM, p.y.to_f * INCH_TO_MM, p.z.to_f * INCH_TO_MM)
          end
          pm.polygons.each do |poly|
            ids = poly.map { |i| i.abs - 1 + base }
            ids.reverse! if mirrored
            (2...ids.size).each { |k| part[:idx].push(ids[0], ids[k - 1], ids[k]) }
          end
        when Sketchup::Group, Sketchup::ComponentInstance
          d = e.respond_to?(:definition) ? e.definition : e.entities.parent
          collect(d.entities, tf * e.transformation, parts, mats, e.material || default_mat)
        end
      end
    end

    def self.psets(inst)
      out = {}
      [inst, (inst.definition if inst.respond_to?(:definition))].compact.each do |obj|
        (obj.attribute_dictionaries || []).each do |dict|
          next if ["ifc", CLASSIFICATIONS].include?(dict.name) || dict.name.start_with?("SU_") || dict.name == "dynamic_attributes"
          dict.each_pair do |k, v|
            next unless v.is_a?(String) || v.is_a?(Numeric) || v == true || v == false
            (out[dict.name] ||= {})[k] = v
          end
        end
      end
      out
    end

    def self.run(path)
      model = Sketchup.active_model
      storeys = (model.get_attribute("ifc", "storeys") || "Level 0=0").split(";").map { |s| n, e = s.split("="); [n.strip, e.to_f] }.sort_by(&:last)
      w = Writer.new(path, schema: "IFC4", units: "mm", project: model.title.empty? ? "SketchUp" : model.title,
                           application: "SketchUp #{Sketchup.version} (ifcnext exporter)")
      sid = storeys.map { |n, e| [n, w.call("storey", name: n, elevation: e)["id"]] }.to_h
      count = 0
      loose = model.entities.grep(Sketchup::Face)
      targets = model.entities.select { |e| e.is_a?(Sketchup::Group) || e.is_a?(Sketchup::ComponentInstance) }
      targets.each do |inst|
        next unless inst.visible? && (inst.layer.nil? || inst.layer.visible?)
        parts = {}
        d = inst.respond_to?(:definition) ? inst.definition : inst.entities.parent
        collect(d.entities, inst.transformation, parts, {}, inst.material)
        items = parts.values.reject { |p| p[:idx].empty? }.map { |p| w.mesh(p[:pos], p[:idx], p[:color]) }
        next if items.empty?
        min_z = parts.values.flat_map { |p| p[:pos].each_slice(3).map { |q| q[2] } }.min
        storey = inst.get_attribute("ifc", "storey") || (storeys.select { |_, e| e <= min_z + 1 }.last || storeys.first)[0]
        mat = parts.keys.compact.first
        w.call("material", name: mat, color: parts[mat][:color]) if mat
        w.call("element", class: ifc_class(inst), name: inst.name.empty? ? d.name : inst.name, storey: sid[storey] || sid.values.first,
                          items: items, material: mat, key: "sketchup:#{inst.persistent_id}", psets: psets(inst))
        count += 1
      end
      unless loose.empty?
        parts = {}
        collect(loose, Geom::Transformation.new, parts, {})
        items = parts.values.reject { |p| p[:idx].empty? }.map { |p| w.mesh(p[:pos], p[:idx], p[:color]) }
        w.call("element", class: "IfcBuildingElementProxy", name: "Loose geometry", storey: sid.values.first, items: items) unless items.empty?
        count += 1 unless items.empty?
      end
      w.close
      UI.messagebox("IFC export: #{count} elements, #{w.summary['triangles']} triangles")
    rescue => e
      w&.abort # never publish a partial file
      UI.messagebox("IFC export failed: #{e.message}")
    end
  end

  unless file_loaded?(__FILE__)
    UI.menu("File").add_item("Export IFC (ifcnext)...") do
      path = UI.savepanel("Export IFC", "", "model.ifc")
      Exporter.run(path) if path
    end
    file_loaded(__FILE__)
  end
end
