package ifcnext

// Conversion unit tests on crates/ifcnext-core/tests/data/wall_opening.ifc (see docs/ABI.md, "convert").
// IFCNEXT_FIXTURE=<wall_opening.ifc> (default: the repo's copy) CGO_LDFLAGS="-L<libdir> -lifcnext" go test -v -run Convert
import (
	"errors"
	"os"
	"path/filepath"
	"slices"
	"testing"
)

// convertFixture is IFCNEXT_FIXTURE, else the repo's crates/ifcnext-core/tests/data/wall_opening.ifc.
func convertFixture(t *testing.T) string {
	t.Helper()
	if f := os.Getenv("IFCNEXT_FIXTURE"); f != "" {
		return f
	}
	f := filepath.Join("..", "..", "crates", "ifcnext-core", "tests", "data", "wall_opening.ifc")
	if _, err := os.Stat(f); err != nil {
		t.Fatalf("fixture: %v (set IFCNEXT_FIXTURE)", err)
	}
	return f
}

func errCode(err error) string {
	var e *Error
	if errors.As(err, &e) {
		return e.Code
	}
	return ""
}

func tableNames(r ConvertReport) []string {
	var n []string
	for _, t := range r.Tables {
		n = append(n, t.Name)
	}
	return n
}

func TestConvert(t *testing.T) {
	f := convertFixture(t)
	m, err := Open(f)
	if err != nil {
		t.Fatal(err)
	}
	defer m.Close()
	dir := t.TempDir()
	out := func(n string) string { return filepath.Join(dir, n) }

	// a file, the format from the extension
	r, err := m.Convert(out("w.csv"), nil)
	if err != nil || r.Format != "csv" || len(r.Tables) != 1 || r.Tables[0].Name != "elements" || r.Tables[0].Rows != 7 || len(r.Files) != 1 {
		t.Fatalf("csv: %+v %v", r, err)
	}
	if b, _ := os.ReadFile(out("w.csv")); len(b) < 8 || string(b[:8]) != "id,type," {
		t.Fatalf("csv header: %q", b)
	}

	// bytes
	data, r, err := m.ConvertBytes("csv", map[string]any{"types": []string{"IfcWall"}, "select": []string{"id", "name", "Pset_WallCommon.FireRating"}})
	if err != nil || string(data) != "id,name,Pset_WallCommon.FireRating\r\n100,Wall 'A',REI60\r\n" || len(r.Files) != 0 || r.Bytes != int64(len(data)) {
		t.Fatalf("bytes: %q %+v %v", data, r, err)
	}
	glb, r, err := m.ConvertBytes("glb", nil)
	if err != nil || string(glb[:4]) != "glTF" || r.Geometry == nil || r.Geometry.Products != 2 {
		t.Fatalf("glb: %+v %v", r, err)
	}
	if _, _, err := m.ConvertBytes("obj", nil); errCode(err) != "bad_request" {
		t.Fatalf("obj bytes: %v", err)
	}

	// static, tables, overwrite
	r, err = Convert(f, out("w.sqlite"), nil)
	if err != nil || !slices.Equal(tableNames(r), []string{"elements", "properties", "tree", "model"}) {
		t.Fatalf("sqlite: %+v %v", r, err)
	}
	if b, _ := os.ReadFile(out("w.sqlite")); len(b) < 16 || string(b[:16]) != "SQLite format 3\x00" {
		t.Fatalf("sqlite header")
	}
	if _, err := Convert(f, out("w.sqlite"), nil); errCode(err) != "exists" {
		t.Fatalf("existing file: %v", err)
	}
	r, err = Convert(f, out("w.sqlite"), map[string]any{"overwrite": true, "tables": []string{"elements"}, "wide": true})
	if err != nil || len(r.Tables) != 1 || r.Tables[0].Columns <= 11 {
		t.Fatalf("wide: %+v %v", r, err)
	}

	// geometry and schedule
	r, err = m.Convert(out("w.glb"), map[string]any{"center": true})
	if err != nil || r.Geometry == nil || r.Geometry.Products != 2 || r.Geometry.Failed != 0 {
		t.Fatalf("glb file: %+v %v", r, err)
	}
	if _, err := m.Convert(out("w.xer"), nil); errCode(err) != "bad_request" {
		t.Fatalf("xer without tasks: %v", err)
	}
	if _, err := os.Stat(out("w.xer")); err == nil {
		t.Fatal("a failed conversion leaves nothing")
	}
	r, err = m.Convert(out("w.xer"), map[string]any{"activities": "elements"})
	if err != nil || !slices.Equal(tableNames(r), []string{"CALENDAR", "PROJECT", "PROJWBS", "TASK", "TASKPRED"}) {
		t.Fatalf("xer: %+v %v", r, err)
	}

	// formats
	fs, err := ConvertFormats()
	if err != nil {
		t.Fatal(err)
	}
	var names []string
	for _, x := range fs {
		names = append(names, x.Name)
		if x.Name == "obj" && x.InMemory {
			t.Fatal("obj is two files")
		}
	}
	for _, n := range []string{"csv", "xlsx", "sqlite", "parquet", "duckdb", "xer", "obj", "glb", "gltf", "usd"} {
		if !slices.Contains(names, n) {
			t.Fatalf("format %s missing: %v", n, names)
		}
	}
}
