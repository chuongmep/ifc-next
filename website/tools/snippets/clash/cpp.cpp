auto report = m.clash(R"([
  {"name": "beam in wall", "kind": "hard", "a": {"types": ["IfcBeam"]}, "b": {"types": ["IfcWall"]}},
  {"name": "rail near wall", "kind": "clearance", "tolerance": 0.05,
   "a": {"types": ["IfcMember"]}, "b": {"types": ["IfcWall"]}}
])");
for (const auto& t : report.tests()) {
    std::cout << t.test()["name"].as_string() << ": " << t.count() << " clashes\n";
    for (const auto& c : t.clashes())
        std::cout << "  " << c.a().name() << " x " << c.b().name() << ", distance " << c.distance() << " m\n";
}
