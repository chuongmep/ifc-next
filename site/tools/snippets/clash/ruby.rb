tests = [
  { "name" => "beam in wall", "kind" => "hard", "a" => { "types" => ["IfcBeam"] }, "b" => { "types" => ["IfcWall"] } },
  { "name" => "rail near wall", "kind" => "clearance", "tolerance" => 0.05,
    "a" => { "types" => ["IfcMember"] }, "b" => { "types" => ["IfcWall"] } },
]
report = m.clash(tests)
report["tests"].each do |t|
  puts "#{t["test"]["name"]}: #{t["count"]} clashes"
  t["clashes"].each { |c| puts "  #{c["a"]["name"]} x #{c["b"]["name"]}, distance #{c["distance"]} m" }
end
