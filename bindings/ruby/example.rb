# ifcnext from Ruby (3.1+, Fiddle from the standard library): the example used in the docs
# (ifcnext.org/docs/sdk-ruby.html).
# usage: ruby example.rb <model.ifc>   (from source: ruby -I bindings/ruby, with IFCNEXT_LIB=<library>)
require "ifcnext"                                       # gem install ifcnext

Ifcnext.open(ARGV.fetch(0)) do |m|                      # closed at the end of the block
  info = m.info
  puts "schema #{info["schema"]}, #{info["entities"]} entities"

  puts "walls: #{m.count(types: ["IfcWall"])}"          # answered from the index

  # elements: a lazy Enumerable of hashes
  m.elements(types: %w[IfcWall IfcSlab], select: %w[id name storey]).each do |rec|
    puts "#{rec["id"]} #{rec["name"]} #{rec["storey"]}"
  end

  # group by storey and count (any other operation by name: m.call("op", ...))
  m.group(by: ["storey"], types: %w[IfcWall IfcSlab])["rows"].each do |row|
    puts "#{row["keys"][0]}: #{row["count"]} elements"
  end

  # errors are Ifcnext::Error with a machine-readable code
  begin
    m.elements(where: ["bad filter"])
  rescue Ifcnext::Error => e
    puts "error: #{e.code}"
  end
end
