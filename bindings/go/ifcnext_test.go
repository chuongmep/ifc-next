package ifcnext

// IFCNEXT_FIXTURE=<fixture.ifc> CGO_LDFLAGS="-L<libdir> -lifcnext" go test -v
import (
	"encoding/json"
	"errors"
	"os"
	"sort"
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
