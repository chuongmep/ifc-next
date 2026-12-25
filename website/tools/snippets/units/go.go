fields := []string{"Qto_WallBaseQuantities.Length", "Pset_WallCommon.FireRating"}
u, err := m.Units(fields) // u.Fields: {"Qto_WallBaseQuantities.Length": "mm"}: text has no unit
if err != nil {
	return err
}
it, err := m.Elements(ifcnext.Query{Types: []string{"IfcWall"}, Select: append([]string{"name"}, fields...)})
if err != nil {
	return err
}
defer it.Close()
for it.Next() {
	w, err := it.Element()
	if err != nil {
		return err
	}
	for _, f := range fields {
		fmt.Println(w.Name, f, "=", w.Value(f))                                                 // without unit
		fmt.Println(w.Name, f, "=", strings.TrimSpace(fmt.Sprint(w.Value(f), " ", u.Fields[f]))) // with unit
	}
}

p, err := m.Units(nil)
if err != nil {
	return err
}
fmt.Println("length unit:", p.Project["LENGTHUNIT"])
