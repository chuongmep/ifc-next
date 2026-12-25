fields = ["Qto_WallBaseQuantities.Length", "Pset_WallCommon.FireRating"]
unit = m.units(fields)["fields"] # {"Qto_WallBaseQuantities.Length" => "mm"}: text has no unit
m.elements(types: ["IfcWall"], select: ["name", *fields]).each do |w|
  fields.each do |f|
    puts "#{w["name"]} #{f} = #{w[f]}"                 # without unit
    puts "#{w["name"]} #{f} = #{w[f]} #{unit[f]}".strip # with unit
  end
end

puts "length unit: #{m.units["project"]["LENGTHUNIT"]}"
