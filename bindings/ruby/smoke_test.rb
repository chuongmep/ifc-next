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
