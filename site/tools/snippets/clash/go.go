tests := []map[string]any{
	{"name": "beam in wall", "kind": "hard",
		"a": map[string]any{"types": []string{"IfcBeam"}}, "b": map[string]any{"types": []string{"IfcWall"}}},
	{"name": "rail near wall", "kind": "clearance", "tolerance": 0.05,
		"a": map[string]any{"types": []string{"IfcMember"}}, "b": map[string]any{"types": []string{"IfcWall"}}},
}
report, err := m.Clash(tests, "")
if err != nil {
	return err
}
for _, t := range report.Tests {
	fmt.Printf("%v: %d clashes\n", t.Test["name"], t.Count)
	for _, c := range t.Clashes {
		fmt.Printf("  %s x %s, distance %v m\n", c.A.Name, c.B.Name, c.Distance)
	}
}
