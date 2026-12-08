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
  begin
    m.elements(where: ["bad"])
    check false, "bad filter accepted"
  rescue Ifcnext::Error => e
    check e.code == "bad_request", "error code #{e.code}"
  end
end
begin
  Ifcnext.open(file + ".missing")
  check false, "missing file opened"
rescue Ifcnext::Error => e
  check %w[io ifc].include?(e.code), "open error #{e.code}"
end
puts "PASS ruby: 69 entities, elements=#{ids}"

# writer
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
