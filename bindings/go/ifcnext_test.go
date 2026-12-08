package ifcnext

// IFCNEXT_FIXTURE=<fixture.ifc> CGO_LDFLAGS="-L<libdir> -lifcnext" go test -v
import (
	"encoding/json"
	"errors"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"testing"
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
	if err != nil || summary["openings"] != float64(2) || summary["elements"] != float64(4) {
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

	r, err := Create(filepath.Join(os.TempDir(), "ifcnext_smoke_create_go.ifc"), []map[string]any{
		{"op": "storey", "name": "L1"},
		{"op": "slab", "rect": []float64{0, 0, 4, 3}, "thickness": 0.2},
	}, nil)
	if err != nil {
		t.Fatalf("create: %v", err)
	}
	if s, _ := r["summary"].(map[string]any); s == nil || s["elements"] != float64(1) {
		t.Fatalf("create summary: %v", r)
	}
	var e *Error
	_, err = Create(filepath.Join(os.TempDir(), "ifcnext_smoke_create_go.ifc"), []map[string]any{
		{"op": "wall", "start": []float64{0, 0}},
	}, nil)
	if !errors.As(err, &e) || e.Code != "bad_request" || !strings.Contains(e.Message, "ops[0] (wall)") {
		t.Fatalf("create bad: %v", err)
	}
	t.Logf("PASS go writer: %v elements, %v openings", summary["elements"], summary["openings"])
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
	results := made["results"].([]any)
	wallID := int64(results[1].(map[string]any)["id"].(float64))
	slabID := int64(results[2].(map[string]any)["id"].(float64))

	e, err := OpenEditor(src)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := e.SetProperty(slabID, "Pset_SlabCommon", "IsExternal", true); err != nil {
		t.Fatal(err)
	}
	if _, err := e.SetAttribute(slabID, "Name", "Floor"); err != nil {
		t.Fatal(err)
	}
	del, err := e.Delete(wallID)
	if err != nil || len(del["deleted"].([]any)) != 3 {
		t.Fatalf("delete: %v %v", del, err)
	}
	if _, err := e.Wall([]float64{0, 4}, []float64{5, 4}, 0.2, 3, map[string]any{"storey": "L1", "name": "W2"}); err != nil {
		t.Fatal(err)
	}
	if _, err := e.Save(dst, false); err != nil {
		t.Fatal(err)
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
	} {
		if n, err := m.Count(c.types, c.where); err != nil || n != c.want {
			t.Fatalf("edited %v %v: %d %v", c.types, c.where, n, err)
		}
	}
	m.Close()

	if _, err := Edit(dst, []map[string]any{{"op": "set_attribute", "id": slabID, "attribute": "Name", "value": "Deck"}}, "", false); err != nil {
		t.Fatal(err)
	}
	if _, err := Edit(dst, []map[string]any{{"op": "delete_element", "id": 999999}}, "", false); !errors.As(err, &ee) || !strings.Contains(ee.Message, "ops[0] (delete_element)") {
		t.Fatalf("edit bad: %v", err)
	}
	os.Remove(src)
	os.Remove(dst)
	t.Log("PASS go editor: edit round trip ok")
}
