std::vector<std::string> fields = {"Qto_WallBaseQuantities.Length", "Pset_WallCommon.FireRating"};
auto unit = m.units(fields).fields(); // {"Qto_WallBaseQuantities.Length": "mm"}: text has no unit
for (const auto& w : m.elements(R"(["IfcWall"])", "", R"(["name", "Qto_WallBaseQuantities.Length", "Pset_WallCommon.FireRating"])")) {
    for (const auto& f : fields) {
        auto v = w.value(f);
        std::string value = !v ? "" : v->is_string() ? v->as_string() : v->dump();
        std::cout << w.name().value_or("") << ' ' << f << " = " << value << '\n';                               // without unit
        std::cout << w.name().value_or("") << ' ' << f << " = " << value << (unit.count(f) ? " " + unit[f] : "") << '\n'; // with unit
    }
}

std::cout << "length unit: " << m.units().project()["LENGTHUNIT"] << '\n';
