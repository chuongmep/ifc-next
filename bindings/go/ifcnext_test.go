package ifcnext

// IFCNEXT_FIXTURE=<fixture.ifc> CGO_LDFLAGS="-L<libdir> -lifcnext" go test -v
import (
	"bytes"
	"compress/gzip"
	"encoding/json"
	"errors"
	"os"
	"path/filepath"
	"slices"
	"sort"
	"strings"
	"testing"
	"testing/iotest"
)

func TestSmoke(t *testing.T) {
	file := os.Getenv("IFCNEXT_FIXTURE")
	if file == "" {
		t.Skip("IFCNEXT_FIXTURE not set")
	}
	var v struct{ Abi int }
	if err := Call("version", nil, &v); err != nil || v.Abi != 1 {
		t.Fatalf("version: %v %v", v, err)
	}
	m, err := Open(file)
	if err != nil {
		t.Fatal(err)
	}
	defer m.Close()
	info, err := m.Info()
	if err != nil || info.Schema != "IFC4" || info.Entities != 69 {
		t.Fatalf("info: %+v %v", info, err)
	}
	if n, err := m.Count([]string{"IfcWall"}, nil); err != nil || n != 1 {
		t.Fatalf("count: %d %v", n, err)
	}
	ents, err := m.Get(100)
	if err != nil || ents[0].Type != "IFCWALL" {
		t.Fatalf("get: %v", err)
	}
	var name string
	if json.Unmarshal(ents[0].Args[2], &name); name != "Wall 'A'" {
		t.Fatalf("get name: %q", name)
	}
	it, err := m.Elements(Query{Types: []string{"IfcWall", "IfcSlab"}, Select: []string{"id", "name"}})
	if err != nil {
		t.Fatal(err)
	}
	var ids []int
	for it.Next() {
		var r struct{ ID int }
		if err := it.Decode(&r); err != nil {
			t.Fatal(err)
		}
		ids = append(ids, r.ID)
	}
	sort.Ints(ids)
	if it.Err() != nil || len(ids) != 2 || ids[0] != 100 || ids[1] != 300 {
		t.Fatalf("elements: %v %v", ids, it.Err())
	}
	var e *Error
	if _, err := m.Elements(Query{Where: []string{"bad"}}); !errors.As(err, &e) || e.Code != "bad_request" {
		t.Fatalf("bad filter: %v", err)
	}
	if _, err := Open(file + ".missing"); !errors.As(err, &e) || (e.Code != "io" && e.Code != "ifc") {
		t.Fatalf("open missing: %v", err)
	}
	t.Logf("PASS go: %d entities, elements=%v", info.Entities, ids)
}

func TestOpenBytesAndReader(t *testing.T) {
	file := os.Getenv("IFCNEXT_FIXTURE")
	if file == "" {
		t.Skip("IFCNEXT_FIXTURE not set")
	}
	data, err := os.ReadFile(file)
	if err != nil {
		t.Fatal(err)
	}
	var packed bytes.Buffer
	gz := gzip.NewWriter(&packed)
	gz.Write(data)
	gz.Close()
	f, err := os.Open(file)
	if err != nil {
		t.Fatal(err)
	}
	defer f.Close()
	type opener func() (*Model, error)
	ways := []opener{
		func() (*Model, error) { return OpenBytes(data, "mem://model.ifc") },
		func() (*Model, error) { return OpenBytes(packed.Bytes(), "") },
		func() (*Model, error) { return OpenReader(f, int64(len(data)), "") },
		func() (*Model, error) { return OpenReader(iotest.OneByteReader(bytes.NewReader(packed.Bytes())), 0, "") },
	}
	for i, open := range ways {
		m, err := open()
		if err != nil {
			t.Fatalf("way %d: %v", i, err)
		}
		if n, err := m.Count([]string{"IfcWall"}, nil); err != nil || n != 1 {
			t.Fatalf("way %d count: %d %v", i, n, err)
		}
		if i == 0 && !strings.Contains(string(m.Description), "mem://model.ifc") {
			t.Fatalf("name: %s", m.Description)
		}
		m.Close()
	}
	var e *Error
	if _, err := OpenBytes(packed.Bytes()[:packed.Len()/2], ""); !errors.As(err, &e) || e.Code != "ifc" {
		t.Fatalf("cut gzip: %v", err)
	}
	t.Logf("PASS go bytes: %d ways", len(ways))
}

func TestWriter(t *testing.T) {
	path := filepath.Join(os.TempDir(), "ifcnext_smoke_writer_go.ifc")
	w, err := NewWriter(path, map[string]any{"units": "mm"})
	if err != nil {
		t.Fatal(err)
	}
	defer w.Close()
	if _, err := w.Storey("Level 1", 0, nil); err != nil {
		t.Fatalf("storey: %v", err)
	}
	if _, err := w.Wall([]float64{0, 0}, []float64{6000, 0}, 200, 3000, map[string]any{
		"external": true,
		"openings": []map[string]any{
			{"offset": 1000, "width": 900, "height": 2100},
			{"offset": 3000, "width": 1500, "height": 1200, "sill": 900},
		},
	}); err != nil {
		t.Fatalf("wall: %v", err)
	}
	if _, err := w.Slab(200, map[string]any{"rect": []float64{0, 0, 6000, 4000}}); err != nil {
		t.Fatalf("slab: %v", err)
	}
	summary, err := w.Finish()
	if err != nil || summary.Openings != 2 || summary.Elements != 4 || summary.Get("openings") != float64(2) {
		t.Fatalf("finish: %v %v", summary, err)
	}
	if err := w.Close(); err != nil {
		t.Fatalf("close: %v", err)
	}

	m, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer m.Close()
	if n, err := m.Count([]string{"IfcDoor", "IfcWindow"}, nil); err != nil || n != 2 {
		t.Fatalf("reopen count: %d %v", n, err)
	}

	_ = os.Remove(filepath.Join(os.TempDir(), "ifcnext_smoke_create_go.ifc"))
	r, err := Create(filepath.Join(os.TempDir(), "ifcnext_smoke_create_go.ifc"), []map[string]any{
		{"op": "storey", "name": "L1"},
		{"op": "slab", "rect": []float64{0, 0, 4, 3}, "thickness": 0.2},
	}, nil)
	if err != nil {
		t.Fatalf("create: %v", err)
	}
	if r.Summary.Elements != 1 || r.Path == "" || len(r.Results) != 2 {
		t.Fatalf("create summary: %v", r)
	}
	var e *Error
	_, err = Create(filepath.Join(os.TempDir(), "ifcnext_smoke_create_bad_go.ifc"), []map[string]any{
		{"op": "wall", "start": []float64{0, 0}},
	}, nil)
	if !errors.As(err, &e) || e.Code != "bad_request" || !strings.Contains(e.Message, "ops[0] (wall)") {
		t.Fatalf("create bad: %v", err)
	}
	t.Logf("PASS go writer: %d elements, %d openings", summary.Elements, summary.Openings)
}

func TestEditor(t *testing.T) {
	if os.Getenv("IFCNEXT_FIXTURE") == "" {
		t.Skip("IFCNEXT_FIXTURE not set")
	}
	src := filepath.Join(os.TempDir(), "ifcnext_smoke_edit_go.ifc")
	dst := filepath.Join(os.TempDir(), "ifcnext_smoke_edited_go.ifc")
	os.Remove(dst)
	made, err := Create(src, []map[string]any{
		{"op": "storey", "name": "L1"},
		{"op": "wall", "name": "W1", "start": []float64{0, 0}, "end": []float64{5, 0}, "thickness": 0.2, "height": 3,
			"openings": []map[string]any{{"offset": 1, "width": 0.9, "height": 2.1}}},
		{"op": "slab", "name": "S1", "rect": []float64{0, 0, 5, 4}, "thickness": 0.2},
	}, nil)
	if err != nil {
		t.Fatal(err)
	}
	var wall, slab ElementResult
	if err := json.Unmarshal(made.Results[1], &wall); err != nil {
		t.Fatal(err)
	}
	if err := json.Unmarshal(made.Results[2], &slab); err != nil {
		t.Fatal(err)
	}
	wallID, slabID := wall.ID, slab.ID
	if len(wall.Openings) != 1 || wall.Openings[0].Fill == nil {
		t.Fatalf("create wall reply: %s", made.Results[1])
	}

	e, err := OpenEditor(src)
	if err != nil {
		t.Fatal(err)
	}
	ps, err := e.SetProperty(slabID, "Pset_SlabCommon", "IsExternal", true)
	if err != nil || ps.Element != slabID || ps.SetID == 0 {
		t.Fatalf("set_property: %+v %v", ps, err)
	}
	qs, err := e.SetQuantity(slabID, "Qto_SlabBaseQuantities", "Width", 0.2, "length")
	if err != nil || qs.Element != slabID || qs.SetID == 0 {
		t.Fatalf("set_quantity: %+v %v", qs, err)
	}
	at, err := e.SetAttribute(slabID, "Name", "Floor")
	if err != nil || at.ID != slabID {
		t.Fatalf("set_attribute: %+v %v", at, err)
	}
	if _, ok := at.Set["Name"]; !ok {
		t.Fatalf("set_attribute set: %v", at.Set)
	}
	// nil removes a property and clears an attribute (it must reach the library as null)
	for _, v := range []any{"A", nil} {
		if _, err := e.SetProperty(slabID, "Custom", "Code", v); err != nil {
			t.Fatalf("set_property %v: %v", v, err)
		}
		if _, err := e.SetAttribute(slabID, "Description", v); err != nil {
			t.Fatalf("set_attribute %v: %v", v, err)
		}
	}
	if _, err := e.SetProperty(slabID, "Custom", "Keep", "B"); err != nil {
		t.Fatal(err)
	}
	if ent, err := e.GetEntity(slabID); err != nil || ent == nil || string(ent.Args[3]) != "null" {
		t.Fatalf("set_attribute nil: %v %v", ent, err)
	}
	if ent, err := e.GetEntity(slabID); err != nil || ent == nil || ent.Type != "IFCSLAB" {
		t.Fatalf("editor get_entity: %v %v", ent, err)
	}
	del, err := e.Delete(wallID)
	if err != nil || len(del.Deleted) != 3 {
		t.Fatalf("delete: %+v %v", del, err)
	}
	if ent, err := e.GetEntity(wallID); err != nil || ent != nil {
		t.Fatalf("editor get_entity deleted: %v %v", ent, err)
	}
	w2, err := e.Wall([]float64{0, 4}, []float64{5, 4}, 0.2, 3, WallOptions{ElementFields: ElementFields{Storey: "L1", Name: "W2"}})
	if err != nil || w2.ID == 0 || w2.GUID == "" {
		t.Fatalf("editor wall: %+v %v", w2, err)
	}
	st, err := e.Status()
	if err != nil || st.Schema != "IFC4" || st.Deleted == 0 || st.Added == 0 || st.NextID == 0 {
		t.Fatalf("status: %+v %v", st, err)
	}
	saved, err := e.Save(dst, false)
	if err != nil || saved.Bytes == 0 || saved.Path == "" {
		t.Fatalf("save: %+v %v", saved, err)
	}
	var ee *Error
	if _, err := e.Save(dst, false); !errors.As(err, &ee) || ee.Code != "exists" {
		t.Fatalf("save exists: %v", err)
	}
	e.Close()

	m, err := Open(dst)
	if err != nil {
		t.Fatal(err)
	}
	for _, c := range []struct {
		types, where []string
		want         int64
	}{
		{[]string{"IfcDoor", "IfcOpeningElement"}, nil, 0},
		{[]string{"IfcSlab"}, []string{"name=Floor", "Pset_SlabCommon.IsExternal=true"}, 1},
		{[]string{"IfcWall"}, []string{"name=W2"}, 1},
		{[]string{"IfcSlab"}, []string{"Custom.Code?"}, 0},
		{[]string{"IfcSlab"}, []string{"Custom.Keep?"}, 1},
	} {
		if n, err := m.Count(c.types, c.where); err != nil || n != c.want {
			t.Fatalf("edited %v %v: %d %v", c.types, c.where, n, err)
		}
	}
	m.Close()

	ed, err := Edit(dst, []map[string]any{{"op": "set_attribute", "id": slabID, "attribute": "Name", "value": "Deck"}}, "", false)
	if err != nil || ed.Path == "" || len(ed.Results) != 1 || ed.Saved.Bytes == 0 {
		t.Fatalf("edit: %+v %v", ed, err)
	}
	if _, err := Edit(dst, []map[string]any{{"op": "delete_element", "id": 999999}}, "", false); !errors.As(err, &ee) || !strings.Contains(ee.Message, "ops[0] (delete_element)") {
		t.Fatalf("edit bad: %v", err)
	}
	os.Remove(src)
	os.Remove(dst)
	t.Log("PASS go editor: edit round trip ok")
}

func TestTypedModel(t *testing.T) {
	file := os.Getenv("IFCNEXT_FIXTURE")
	if file == "" {
		t.Skip("IFCNEXT_FIXTURE not set")
	}
	v, err := Version()
	if err != nil || v.Abi != 1 || v.Version == "" || !slices.Contains(v.Objects, "open.stream") || len(v.ModelOps) == 0 {
		t.Fatalf("version: %+v %v", v, err)
	}
	m, err := Open(file)
	if err != nil {
		t.Fatal(err)
	}
	defer m.Close()
	info, err := m.Info()
	if err != nil || info.Types["IFCWALL"] != 1 {
		t.Fatalf("info types: %+v %v", info, err)
	}
	ent, err := m.GetEntity(100)
	if err != nil || ent == nil || ent.ID != 100 || ent.Type != "IFCWALL" {
		t.Fatalf("get_entity: %v %v", ent, err)
	}
	if ent, err := m.GetEntity(999999); err != nil || ent != nil {
		t.Fatalf("get_entity missing: %v %v", ent, err)
	}

	it, err := m.Elements(Query{Types: []string{"IfcWall"}, Select: []string{"id", "guid", "name", "storey", "props", "Pset_WallCommon.IsExternal"}})
	if err != nil {
		t.Fatal(err)
	}
	var recs []ElementRecord
	for it.Next() {
		rec, err := it.Element()
		if err != nil {
			t.Fatal(err)
		}
		recs = append(recs, rec)
	}
	if it.Err() != nil || len(recs) != 1 {
		t.Fatalf("elements: %d %v", len(recs), it.Err())
	}
	w := recs[0]
	if w.ID != 100 || w.Name != "Wall 'A'" || w.Storey != "Level 1" || len(w.GUID) != 22 || w.Type != "" {
		t.Fatalf("element record: %+v", w)
	}
	if w.Property("Pset_WallCommon", "IsExternal") != true || w.Property("Pset_WallCommon", "Missing") != nil || w.Property("NoSet", "X") != nil {
		t.Fatalf("element props: %v", w.Props)
	}
	if w.Value("Pset_WallCommon.IsExternal") != true || w.Value("name") != "Wall 'A'" || w.Value("nothing") != nil {
		t.Fatalf("element value: %s", w.Raw)
	}

	es, err := m.Entities("IfcWall")
	if err != nil {
		t.Fatal(err)
	}
	var ents []Entity
	for es.Next() {
		e, err := es.Entity()
		if err != nil {
			t.Fatal(err)
		}
		ents = append(ents, e)
	}
	if es.Err() != nil || len(ents) != 1 || ents[0].ID != 100 {
		t.Fatalf("entities: %v %v", ents, es.Err())
	}

	roots, err := m.Tree()
	if err != nil || len(roots) != 1 || roots[0].Type != "IFCPROJECT" || roots[0].Name != "Demo École" {
		t.Fatalf("tree: %+v %v", roots, err)
	}
	if storey := roots[0].Children[0].Children[0].Children[0]; storey.Name != "Level 1" || len(storey.Children) != 2 ||
		storey.Children[0].ID != 100 || storey.Children[1].Type != "IFCSLAB" || len(storey.Children[0].GUID) != 22 {
		t.Fatalf("tree storey: %+v", storey)
	}

	g, err := m.Group([]string{"storey"}, []string{"IfcWall", "IfcSlab"}, nil, nil)
	if err != nil || len(g.By) != 1 || g.By[0] != "storey" || len(g.Rows) != 1 {
		t.Fatalf("group: %+v %v", g, err)
	}
	if row := g.Rows[0]; len(row.Keys) != 1 || row.Keys[0] != "Level 1" || row.Count != 2 || len(row.Sums) != 0 {
		t.Fatalf("group row: %+v", row)
	}

	cr, err := m.Clash([]map[string]any{{"kind": "hard"}}, "")
	if err != nil || cr.Units != "m" || !slices.Equal(cr.Models, []string{"wall_opening"}) || cr.Elements != 2 ||
		len(cr.Tests) != 1 || cr.Tests[0].Count != 0 {
		t.Fatalf("clash: %+v %v", cr, err)
	}
	cr, err = Clash([]any{map[string]any{"path": file, "name": "a"}, map[string]any{"path": file, "name": "b"}},
		[]map[string]any{{"kind": "duplicate"}})
	if err != nil || !slices.Equal(cr.Models, []string{"a", "b"}) || cr.Elements != 4 || len(cr.Tests) != 1 ||
		cr.Tests[0].Count != 2 || len(cr.Tests[0].Clashes) == 0 {
		t.Fatalf("static clash: %+v %v", cr, err)
	}
	if c := cr.Tests[0].Clashes[0]; c.A.Model != "a" || c.B.Model != "b" || c.A.GUID != "0aS3BCk291UvhgP2a6eflL" ||
		c.Key != "0aS3BCk291UvhgP2a6eflL|0aS3BCk291UvhgP2a6eflL" || c.Distance != 0 {
		t.Fatalf("static clash pair: %+v", c)
	}
}

func TestLogAndDiagnostics(t *testing.T) {
	v, err := Version()
	if err != nil || !slices.Equal(v.StaticOps, []string{"version", "create", "edit", "merge", "clash", "convert", "validate", "validate_check", "log", "diagnostics"}) {
		t.Fatalf("static ops: %v %v", v.StaticOps, err)
	}
	d, err := Diagnostics(0)
	if err != nil || d.Abi != 1 || d.Version == "" || d.Recent == nil || d.Host != "c-abi" || d.Target.PointerWidth < 32 {
		t.Fatalf("diagnostics: %+v %v", d, err)
	}
	if d1, err := Diagnostics(1); err != nil || len(d1.Recent) > 1 {
		t.Fatalf("diagnostics(1): %d %v", len(d1.Recent), err)
	}
	before, err := SetLog(LogOptions{})
	if err != nil {
		t.Fatal(err)
	}
	defer func() {
		restore := LogOptions{Level: before.Level, File: before.File, Stderr: Ptr(before.Stderr)}
		if _, err := SetLog(restore); err != nil {
			t.Error(err)
		}
		if before.File == "" {
			if _, err := StopLogFile(); err != nil {
				t.Error(err)
			}
		}
		if c, err := SetLog(LogOptions{}); err != nil || c.Level != before.Level {
			t.Errorf("restore: %+v %v", c, err)
		}
	}()
	c, err := SetLog(LogOptions{Level: "debug"})
	if err != nil || c.Level != "debug" || c.Capacity != 500 || c.File != before.File {
		t.Fatalf("setLog: %+v %v", c, err)
	}
	if _, err := Version(); err != nil {
		t.Fatal(err)
	}
	recs, err := LogRecords(c.Seq)
	if err != nil || !slices.ContainsFunc(recs, func(r LogRecord) bool { return r.Op == "version" }) {
		t.Fatalf("logRecords: %+v %v", recs, err)
	}
	for _, r := range recs {
		if r.Seq <= c.Seq {
			t.Fatalf("record %d not after %d", r.Seq, c.Seq)
		}
	}
	if s, err := StopLogFile(); err != nil || s.File != "" {
		t.Fatalf("stopLogFile: %+v %v", s, err)
	}
	var e *Error
	if _, err := SetLog(LogOptions{Level: "loud"}); !errors.As(err, &e) || e.Code != "bad_request" {
		t.Fatalf("bad level: %v", err)
	}
}

func TestOptionMap(t *testing.T) {
	m, err := optionMap(WallOptions{
		ElementFields: ElementFields{Name: "W1", Storey: "L1", Extra: map[string]any{"color": "#ff0000", "custom": 1}},
		External:      Ptr(false),
		Openings: []WallOpening{
			{Offset: 1, Width: 0.9, Height: 2.1},
			{Offset: 3, Width: 1.5, Height: 1.2, Sill: 0.9, Extra: map[string]any{"kind": "window"}},
		},
	})
	if err != nil {
		t.Fatal(err)
	}
	b, err := json.Marshal(m)
	if err != nil {
		t.Fatal(err)
	}
	want := `{"color":"#ff0000","custom":1,"external":false,"name":"W1",` +
		`"openings":[{"height":2.1,"offset":1,"width":0.9},{"height":1.2,"kind":"window","offset":3,"sill":0.9,"width":1.5}],"storey":"L1"}`
	if string(b) != want {
		t.Fatalf("wall options:\n got %s\nwant %s", b, want)
	}
	for _, o := range []any{nil, (*SlabOptions)(nil), map[string]any(nil)} {
		if m, err := optionMap(o); err != nil || len(m) != 0 {
			t.Fatalf("nil options %T: %v %v", o, m, err)
		}
	}
	if m, err := optionMap(&SlabOptions{Rect: []float64{0, 0, 4, 3}, Class: "IfcRoof"}); err != nil || m["class"] != "IfcRoof" || len(m) != 2 {
		t.Fatalf("slab options: %v %v", m, err)
	}
	if m, err := optionMap(WriterOptions{Units: "mm", Seed: 9007199254740993}); err != nil || m["units"] != "mm" || m["seed"] != json.Number("9007199254740993") {
		t.Fatalf("writer options: %v %v", m, err)
	}
	if _, err := optionMap([]int{1}); err == nil {
		t.Fatal("array options accepted")
	}
	var ps PropertySetResult
	if err := json.Unmarshal([]byte(`{"element":5,"qto":7,"created":true}`), &ps); err != nil || ps.Element != 5 || ps.SetID != 7 || !ps.Created {
		t.Fatalf("qto reply: %+v %v", ps, err)
	}
	if err := json.Unmarshal([]byte(`{"element":5,"pset":null,"created":false}`), &ps); err != nil || ps.SetID != 0 || ps.Created {
		t.Fatalf("pset null reply: %+v %v", ps, err)
	}
}

func TestTypedWriter(t *testing.T) {
	path := filepath.Join(os.TempDir(), "ifcnext_smoke_typed_go.ifc")
	w, err := NewWriter(path, WriterOptions{Units: "mm", Project: "P", Seed: 42})
	if err != nil {
		t.Fatal(err)
	}
	defer w.Close()
	if _, err := w.Storey("Level 1", 0, nil); err != nil {
		t.Fatalf("storey: %v", err)
	}
	wall, err := w.Wall([]float64{0, 0}, []float64{6000, 0}, 200, 3000, WallOptions{
		ElementFields: ElementFields{Name: "W1", Psets: map[string]map[string]any{"Pset_Custom": {"Code": "X1"}}},
		External:      Ptr(true),
		Openings: []WallOpening{
			{Offset: 1000, Width: 900, Height: 2100},
			{Offset: 3000, Width: 1500, Height: 1200, Sill: 900},
		},
	})
	if err != nil || wall.ID == 0 || wall.GUID == "" || len(wall.Openings) != 2 || len(wall.Raw) == 0 {
		t.Fatalf("wall: %+v %v", wall, err)
	}
	for _, o := range wall.Openings {
		if o.ID == 0 || o.Fill == nil || o.Fill.ID == 0 || o.Fill.GUID == "" {
			t.Fatalf("wall opening: %s", wall.Raw)
		}
	}
	slab, err := w.Slab(200, SlabOptions{Rect: []float64{0, 0, 6000, 4000}, ElementFields: ElementFields{Name: "S1"}})
	if err != nil || slab.ID == 0 || slab.GUID == "" {
		t.Fatalf("slab: %+v %v", slab, err)
	}
	if _, err := w.Column([]float64{0, 0}, 3000, ColumnOptions{Width: 300, Depth: 300}); err != nil {
		t.Fatalf("column: %v", err)
	}
	if _, err := w.Beam([]float64{0, 0, 3000}, []float64{6000, 0, 3000}, 200, 400, BeamOptions{Justify: "top"}); err != nil {
		t.Fatalf("beam: %v", err)
	}
	if _, err := w.Space(3000, SpaceOptions{Rect: []float64{0, 0, 6000, 4000}, ElementFields: ElementFields{Name: "101", LongName: "Office"}}); err != nil {
		t.Fatalf("space: %v", err)
	}
	s, err := w.Finish()
	if err != nil || s.Spaces != 1 || s.Storeys != 1 || s.Openings < 2 || s.Entities == 0 {
		t.Fatalf("finish: %+v %v", s, err)
	}
	if again, err := w.Finish(); err != nil || again.Entities != s.Entities {
		t.Fatalf("finish again: %+v %v", again, err)
	}
	if err := w.Close(); err != nil {
		t.Fatalf("close: %v", err)
	}
	m, err := Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer m.Close()
	if n, err := m.Count([]string{"IfcWall"}, []string{"Pset_WallCommon.IsExternal=true", "Pset_Custom.Code=X1"}); err != nil || n != 1 {
		t.Fatalf("typed wall props: %d %v", n, err)
	}
	os.Remove(path)
}

func TestUnitsAndCloseWhileCallsRun(t *testing.T) {
	file := os.Getenv("IFCNEXT_FIXTURE")
	if file == "" {
		t.Skip("IFCNEXT_FIXTURE not set")
	}
	m, err := Open(file)
	if err != nil {
		t.Fatal(err)
	}
	u, err := m.Units(nil)
	if err != nil || u.Project["LENGTHUNIT"] == "" {
		t.Fatalf("units: %+v %v", u, err)
	}
	// Close while other goroutines are in calls: they end with "closed", never a crash
	done := make(chan error, 3)
	for i := 0; i < 3; i++ {
		go func() {
			for {
				if _, err := m.Tree(); err != nil {
					done <- err
					return
				}
			}
		}()
	}
	m.Close()
	for i := 0; i < 3; i++ {
		var e *Error
		if err := <-done; !errors.As(err, &e) || e.Code != "closed" {
			t.Fatalf("after close: %v", err)
		}
	}
}
