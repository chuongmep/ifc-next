# usage: IFCNEXT_LIB=<library> ruby smoke_test.rb <fixture.ifc>
require_relative "ifcnext"

def check(ok, what)
  abort "FAIL #{what}" unless ok
end

file = ARGV.fetch(0)
check Ifcnext.version["abi"] == 1, "version"
ids = nil
Ifcnext.open(file) do |m|
  info = m.info
  check info["schema"] == "IFC4" && info["entities"] == 69, "info #{info}"
  check m.count(types: ["IfcWall"]) == 1, "count"
  wall = m.get(100).first
  check wall["type"] == "IFCWALL" && wall["args"][2] == "Wall 'A'", "get #{wall}"
  ids = m.elements(types: %w[IfcWall IfcSlab], select: %w[id name]).map { |r| r["id"] }.sort
  check ids == [100, 300], "elements #{ids}"
  ent = m.get_entity(100)
  check ent && ent["type"] == "IFCWALL" && ent["id"] == 100, "get_entity #{ent}"
  check m.get_entity(99_999_999).nil?, "get_entity missing"
  roots = m.tree
  storey = roots[0]["children"][0]["children"][0]["children"][0]
  check roots.size == 1 && roots[0]["type"] == "IFCPROJECT" && storey["name"] == "Level 1" &&
        storey["children"].map { |c| c["id"] } == [100, 300] && storey["children"][1]["type"] == "IFCSLAB", "tree #{roots}"
  g = m.group(by: ["storey"], types: %w[IfcWall IfcSlab])
  check g["by"] == ["storey"] && g["rows"].size == 1 && g["rows"][0]["count"] == 2, "group #{g}"
  begin
    m.elements(where: ["bad"])
    check false, "bad filter accepted"
  rescue Ifcnext::Error => e
    check e.code == "bad_request", "error code #{e.code}"
  end
  rep = m.clash([{ "kind" => "hard" }])
  check rep["units"] == "m" && rep["models"] == ["wall_opening"] && rep["elements"] == 2, "clash #{rep}"
  check rep["tests"].size == 1 && rep["tests"][0]["count"].zero?, "clash tests #{rep['tests']}"
end
rep = Ifcnext.clash([{ "path" => file, "name" => "a" }, { "path" => file, "name" => "b" }], [{ "kind" => "duplicate" }])
check rep["models"] == %w[a b] && rep["elements"] == 4, "static clash #{rep}"
t = rep["tests"][0]
check t["count"] == 2, "duplicates #{t['count']}"
c = t["clashes"][0]
check c["a"]["model"] == "a" && c["b"]["model"] == "b" && c["a"]["guid"] == "0aS3BCk291UvhgP2a6eflL", "clash #{c}"
check c["key"] == "0aS3BCk291UvhgP2a6eflL|0aS3BCk291UvhgP2a6eflL" && c["distance"].zero?, "clash key #{c}"
begin
  Ifcnext.open(file + ".missing")
  check false, "missing file opened"
rescue Ifcnext::Error => e
  check %w[io ifc].include?(e.code), "open error #{e.code}"
end
puts "PASS ruby: 69 entities, elements=#{ids}"

# from memory and from streams: plain and gzip
require "stringio"
require "zlib"
data = File.binread(ARGV[0])
packed = Zlib.gzip(data)
opened = [
  Ifcnext.open_bytes(data, name: "mem://model.ifc"),
  Ifcnext.open_bytes(packed),
  File.open(ARGV[0], "rb") { |f| Ifcnext.open_stream(f, size: data.bytesize) },
  Ifcnext.open_stream(StringIO.new(packed)),
  Ifcnext.open_stream(data.bytes.each_slice(5).map { |s| s.pack("C*") }),
]
opened.each do |m|
  check(m.count(types: ["IfcWall"]) == 1, "stream count")
  m.close
end
check(opened[0].description["path"] == "mem://model.ifc", "name #{opened[0].description}")
begin
  Ifcnext.open_bytes(packed[0, packed.bytesize / 2])
  check(false, "cut gzip opened")
rescue Ifcnext::Error => e
  check(e.code == "ifc", "cut gzip code #{e.code}")
end
puts "PASS ruby bytes: #{opened.size} ways"

# writer
require "fileutils"
require "tmpdir"
out = File.join(Dir.tmpdir, "ifcnext_smoke_writer_ruby.ifc")
summary = nil
Ifcnext::Writer.open(out, units: "mm") do |w|
  w.storey("Level 1", 0)
  w.wall([0, 0], [6000, 0], thickness: 200, height: 3000, external: true,
         openings: [{ offset: 1000, width: 900, height: 2100 },
                    { offset: 3000, width: 1500, height: 1200, sill: 900 }])
  w.slab(thickness: 200, rect: [0, 0, 6000, 4000])
  summary = w.finish
end
check summary["openings"] == 2 && summary["elements"] == 4, "writer summary #{summary}"
Ifcnext.open(out) do |m|
  n = m.count(types: %w[IfcDoor IfcWindow])
  check n == 2, "writer doors+windows #{n}"
end
File.delete(File.join(Dir.tmpdir, "ifcnext_smoke_create_ruby.ifc")) if File.exist?(File.join(Dir.tmpdir, "ifcnext_smoke_create_ruby.ifc"))
res = Ifcnext.create(File.join(Dir.tmpdir, "ifcnext_smoke_create_ruby.ifc"),
                     [{ "op" => "storey", "name" => "L1" }, { "op" => "slab", "rect" => [0, 0, 4, 3], "thickness" => 0.2 }])
check res["summary"]["elements"] == 1, "create summary #{res}"
begin
  Ifcnext.create(File.join(Dir.tmpdir, "ifcnext_smoke_create_bad_ruby.ifc"), [{ "op" => "wall", "start" => [0, 0] }])
  check false, "create accepted a bad wall"
rescue Ifcnext::Error => e
  check e.code == "bad_request" && e.detail.include?("ops[0] (wall)"), "create error #{e.code}: #{e.detail}"
end
puts "PASS ruby writer: #{summary['elements']} elements, #{summary['openings']} openings"

# editor: create -> edit (property, rename, delete, add wall) -> save elsewhere -> reopen
src = File.join(Dir.tmpdir, "ifcnext_smoke_edit_ruby.ifc")
dst = File.join(Dir.tmpdir, "ifcnext_smoke_edited_ruby.ifc")
FileUtils.rm_f(dst)
made = Ifcnext.create(src, [
  { "op" => "storey", "name" => "L1" },
  { "op" => "wall", "name" => "W1", "start" => [0, 0], "end" => [5, 0], "thickness" => 0.2, "height" => 3,
    "openings" => [{ "offset" => 1, "width" => 0.9, "height" => 2.1 }] },
  { "op" => "slab", "name" => "S1", "rect" => [0, 0, 5, 4], "thickness" => 0.2 }
])
wall_id = made["results"][1]["id"]
slab_id = made["results"][2]["id"]
Ifcnext::Editor.open(src) do |e|
  check e.description["kind"] == "editor", "editor kind #{e.description}"
  e.set_property(slab_id, "Pset_SlabCommon", "IsExternal", true)
  e.set_attribute(slab_id, "Name", "Floor")
  del = e.delete(wall_id)
  check del["deleted"].size == 3, "delete #{del}"
  e.wall([0, 4], [5, 4], thickness: 0.2, height: 3, storey: "L1", name: "W2")
  check e.get(wall_id) == [nil], "deleted get"
  check e.get_entity(wall_id).nil?, "deleted get_entity"
  check e.get_entity(slab_id)&.fetch("type") == "IFCSLAB", "editor get_entity"
  e.save(dst)
  begin
    e.save(dst)
    check false, "save over an existing file accepted"
  rescue Ifcnext::Error => x
    check x.code == "exists", "save exists #{x.code}"
  end
end
Ifcnext.open(dst) do |m|
  check m.count(types: %w[IfcDoor IfcOpeningElement]).zero?, "edited: door gone"
  check m.count(types: ["IfcSlab"], where: ["name=Floor", "Pset_SlabCommon.IsExternal=true"]) == 1, "edited: slab"
  check m.count(types: ["IfcWall"], where: ["name=W2"]) == 1, "edited: new wall"
end
r = Ifcnext.edit(dst, [{ "op" => "set_attribute", "id" => slab_id, "attribute" => "Name", "value" => "Deck" }])
check r.key?("saved"), "edit #{r}"
FileUtils.rm_f([src, dst])
puts "PASS ruby editor: edit round trip ok"

# logging and the diagnostics report
check Ifcnext.version["static_ops"] == %w[version create edit merge clash convert validate validate_check log diagnostics], "static ops"
d = Ifcnext.diagnostics
check d["abi"] == 1 && !d["version"].to_s.empty? && d["recent"].is_a?(Array) && d["host"] == "c-abi", "diagnostics #{d}"
check Ifcnext.diagnostics(recent: 1)["recent"].size <= 1, "diagnostics recent"
before = Ifcnext.set_log
begin
  c = Ifcnext.set_log(level: "debug")
  check c["level"] == "debug" && c["capacity"] == 500 && c["file"] == before["file"], "set_log #{c}"
  Ifcnext.version
  recs = Ifcnext.log_records(c["seq"])
  check recs.any? { |rec| rec["op"] == "version" } && recs.all? { |rec| rec["seq"] > c["seq"] }, "log_records #{recs}"
  check Ifcnext.set_log(file: nil)["file"].nil?, "set_log file: nil"
ensure
  Ifcnext.set_log(level: before["level"], file: before["file"], stderr: before["stderr"])
end
check Ifcnext.set_log["level"] == before["level"], "set_log restored"
begin
  Ifcnext.set_log(level: "loud")
  check false, "bad level accepted"
rescue Ifcnext::Error => e
  check e.code == "bad_request", "set_log error code #{e.code}"
end
puts "PASS ruby logging: diagnostics abi=#{d['abi']}"
