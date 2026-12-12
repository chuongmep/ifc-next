package ifcnext

// Clash unit tests on crates/ifcnext-core/tests/data/clash.ifc (see docs/ABI.md, "clash").
// IFCNEXT_CLASH_FIXTURE=<clash.ifc> (default: the repo's copy) CGO_LDFLAGS="-L<libdir> -lifcnext" go test -v -run Clash
import (
	"errors"
	"math"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
)

const (
	clashW   = "1imbKJ$rbU8vnC6J$fTCGl" // Wall A, #36
	clashC   = "0o_W5bz5zHfQHZwkLdRPL2" // Wall A copy, #44
	clashB   = "01GrTtnQ5V0f7ZzvXeFVBS" // Beam 1, #52
	clashR   = "3lK0iS1APSpRN6RGjhSvyT" // Rail 1, #60
	clashEps = 1e-6
)

// clashFixture is IFCNEXT_CLASH_FIXTURE, else the repo's crates/ifcnext-core/tests/data/clash.ifc.
func clashFixture(t *testing.T) string {
	t.Helper()
	if f := os.Getenv("IFCNEXT_CLASH_FIXTURE"); f != "" {
		return f
	}
	f := filepath.Join("..", "..", "crates", "ifcnext-core", "tests", "data", "clash.ifc")
	if _, err := os.Stat(f); err != nil {
		t.Fatalf("clash fixture: %v (set IFCNEXT_CLASH_FIXTURE)", err)
	}
	return f
}

// openClash opens the clash fixture; it is closed when the test ends.
func openClash(t *testing.T) *Model {
	t.Helper()
	m, err := Open(clashFixture(t))
	if err != nil {
		t.Fatalf("open clash fixture: %v", err)
	}
	t.Cleanup(func() { m.Close() })
	return m
}

// runClash runs tests on m (named name, "" = from the file) and fails the test on an error.
func runClash(t *testing.T, m *Model, name string, tests ...map[string]any) ClashReport {
	t.Helper()
	r, err := m.Clash(tests, name)
	if err != nil {
		t.Fatalf("clash %v: %v", tests, err)
	}
	if len(r.Tests) != len(tests) {
		t.Fatalf("clash %v: %d test results, want %d", tests, len(r.Tests), len(tests))
	}
	return r
}

func clashNear(t *testing.T, what string, want, got float64) {
	t.Helper()
	if math.Abs(want-got) > clashEps {
		t.Fatalf("%s: want %v, got %v", what, want, got)
	}
}

func clashPoint(t *testing.T, what string, want, got [3]float64) {
	t.Helper()
	for i := range want {
		if math.Abs(want[i]-got[i]) > clashEps {
			t.Fatalf("%s: want %v, got %v", what, want, got)
		}
	}
}

// clashNames is the pair of element names of c, sorted.
func clashNames(c ClashPair) [2]string {
	n := [2]string{c.A.Name, c.B.Name}
	if n[1] < n[0] {
		n[0], n[1] = n[1], n[0]
	}
	return n
}

// clashBadRequest checks that err is a bad_request *Error whose message contains part.
func clashBadRequest(t *testing.T, what string, err error, part string) {
	t.Helper()
	var e *Error
	if !errors.As(err, &e) || e.Code != "bad_request" {
		t.Fatalf("%s: want a bad_request *Error, got %v", what, err)
	}
	if !strings.Contains(e.Message, part) {
		t.Fatalf("%s: message %q does not contain %q", what, e.Message, part)
	}
}

func TestClashReportShape(t *testing.T) {
	m := openClash(t)
	r := runClash(t, m, "", map[string]any{"kind": "hard"})
	if r.Units != "m" || !slices.Equal(r.Models, []string{"clash"}) || r.Elements != 5 || r.Triangles != 60 ||
		len(r.Errors) != 0 || r.MeshMs < 0 {
		t.Fatalf("report: %+v", r)
	}
	tr := r.Tests[0]
	if tr.Count != 3 || tr.Listed != 3 || tr.Candidates != 3 || tr.Checked != 3 || tr.Ms < 0 {
		t.Fatalf("test result: count %d listed %d candidates %d checked %d ms %v", tr.Count, tr.Listed, tr.Candidates, tr.Checked, tr.Ms)
	}
	test := tr.Test
	if test["kind"] != "hard" || test["name"] != "hard" {
		t.Fatalf("test echo kind/name: %v", test)
	}
	tol, ok := test["tolerance"].(float64)
	if !ok {
		t.Fatalf("test.tolerance: %v", test["tolerance"])
	}
	clashNear(t, "test.tolerance", 0.001, tol)
	if limit, ok := test["limit"].(float64); !ok || limit != 10000 {
		t.Fatalf("test.limit: %v", test["limit"])
	}
	if b, present := test["b"]; present && b != nil {
		t.Fatalf("test.b: want null, got %v", b)
	}
	ignore, ok := test["ignore"].(map[string]any)
	if !ok || ignore["related"] != true || ignore["same_model"] != false {
		t.Fatalf("test.ignore: %v", test["ignore"])
	}
}

func TestClashHardDetails(t *testing.T) {
	m := openClash(t)
	cs := runClash(t, m, "", map[string]any{"kind": "hard"}).Tests[0].Clashes
	if len(cs) != 3 {
		t.Fatalf("clashes: %d, want 3", len(cs))
	}
	c0 := cs[0]
	if c0.A.Name != "Wall A" || c0.B.Name != "Wall A copy" || c0.Key != clashC+"|"+clashW {
		t.Fatalf("clash 0: %+v", c0)
	}
	clashNear(t, "clash 0 distance", -0.2, c0.Distance)
	clashPoint(t, "clash 0 point", [3]float64{2, 0.1, 1.5}, c0.Point)
	clashPoint(t, "clash 0 box min", [3]float64{0, 0, 0}, c0.Box[0])
	clashPoint(t, "clash 0 box max", [3]float64{4, 0.2, 3}, c0.Box[1])

	c1 := cs[1]
	wantA := ClashItem{Model: "clash", ID: 36, GUID: clashW, Type: "IFCWALL", Name: "Wall A", Storey: "Level 1"}
	wantB := ClashItem{Model: "clash", ID: 52, GUID: clashB, Type: "IFCBEAM", Name: "Beam 1", Storey: "Level 1"}
	if c1.A != wantA {
		t.Fatalf("clash 1 a: %+v, want %+v", c1.A, wantA)
	}
	if c1.B != wantB {
		t.Fatalf("clash 1 b: %+v, want %+v", c1.B, wantB)
	}
	if c1.Key != clashB+"|"+clashW {
		t.Fatalf("clash 1 key: %q", c1.Key)
	}
	clashNear(t, "clash 1 distance", -0.2, c1.Distance)
	clashPoint(t, "clash 1 point", [3]float64{1.15, 0.1, 2.15}, c1.Point)
	clashPoint(t, "clash 1 box min", [3]float64{1, 0, 2}, c1.Box[0])
	clashPoint(t, "clash 1 box max", [3]float64{1.3, 0.2, 2.3}, c1.Box[1])

	c2 := cs[2]
	if c2.A.Name != "Wall A copy" || c2.B.Name != "Beam 1" || c2.Key != clashB+"|"+clashC {
		t.Fatalf("clash 2: %+v", c2)
	}
	clashNear(t, "clash 2 distance", -0.2, c2.Distance)

	for _, c := range cs {
		if c.A.ID == 68 || c.B.ID == 68 {
			t.Fatalf("column #68 clashes: %+v", c)
		}
	}
}

func TestClashClearance(t *testing.T) {
	m := openClash(t)
	tr := runClash(t, m, "", map[string]any{"kind": "clearance", "tolerance": 0.05}).Tests[0]
	if tr.Count != 5 {
		t.Fatalf("clearance count: %d, want 5", tr.Count)
	}
	var rails [][2]string
	for _, c := range tr.Clashes {
		if c.A.Name != "Rail 1" && c.B.Name != "Rail 1" {
			continue
		}
		rails = append(rails, clashNames(c))
		clashNear(t, "rail distance", 0.03, c.Distance)
		clashNear(t, "rail point y", 0.215, c.Point[1])
		clashNear(t, "rail box min y", 0.2, c.Box[0][1])
		clashNear(t, "rail box max y", 0.23, c.Box[1][1])
	}
	if len(rails) != 2 || !slices.Contains(rails, [2]string{"Rail 1", "Wall A"}) ||
		!slices.Contains(rails, [2]string{"Rail 1", "Wall A copy"}) {
		t.Fatalf("rail clashes: %v", rails)
	}

	memberXWall := func(tolerance float64) map[string]any {
		return map[string]any{
			"kind":      "clearance",
			"tolerance": tolerance,
			"a":         map[string]any{"types": []string{"IfcMember"}},
			"b":         map[string]any{"types": []string{"IfcWall"}},
		}
	}
	if n := runClash(t, m, "", memberXWall(0.02)).Tests[0].Count; n != 0 {
		t.Fatalf("clearance 0.02 member x wall: %d, want 0", n)
	}
	sel := runClash(t, m, "", memberXWall(0.05))
	if sel.Elements != 3 || sel.Tests[0].Count != 2 || len(sel.Tests[0].Clashes) == 0 {
		t.Fatalf("clearance 0.05 member x wall: elements %d count %d", sel.Elements, sel.Tests[0].Count)
	}
	if c := sel.Tests[0].Clashes[0]; c.A.Name != "Wall A" || c.B.Name != "Rail 1" || c.Key != clashW+"|"+clashR {
		t.Fatalf("clearance first clash: %+v", c)
	}
}

func TestClashDuplicate(t *testing.T) {
	m := openClash(t)
	tr := runClash(t, m, "", map[string]any{"kind": "duplicate"}).Tests[0]
	if tr.Count != 1 || tr.Candidates != 3 || tr.Checked != 3 || len(tr.Clashes) != 1 {
		t.Fatalf("duplicate: count %d candidates %d checked %d clashes %d", tr.Count, tr.Candidates, tr.Checked, len(tr.Clashes))
	}
	c := tr.Clashes[0]
	if clashNames(c) != [2]string{"Wall A", "Wall A copy"} {
		t.Fatalf("duplicate pair: %+v", c)
	}
	clashNear(t, "duplicate distance", 0, c.Distance)
}

func TestClashSelectionsByType(t *testing.T) {
	m := openClash(t)
	r := runClash(t, m, "", map[string]any{
		"kind": "hard",
		"name": "beam x wall",
		"a":    map[string]any{"types": []string{"IfcBeam"}},
		"b":    map[string]any{"types": []string{"IfcWall"}},
	})
	tr := r.Tests[0]
	if r.Elements != 3 || tr.Count != 2 || tr.Test["name"] != "beam x wall" || len(tr.Clashes) != 2 {
		t.Fatalf("beam x wall: elements %d count %d name %v clashes %d", r.Elements, tr.Count, tr.Test["name"], len(tr.Clashes))
	}
	pairs := [][2]string{clashNames(tr.Clashes[0]), clashNames(tr.Clashes[1])}
	if !slices.Contains(pairs, [2]string{"Beam 1", "Wall A"}) || !slices.Contains(pairs, [2]string{"Beam 1", "Wall A copy"}) {
		t.Fatalf("beam x wall pairs: %v", pairs)
	}
	wild := runClash(t, m, "", map[string]any{
		"kind": "hard",
		"a":    map[string]any{"types": []string{"ifcbe*"}},
		"b":    map[string]any{"types": []string{"IfcWall"}},
	})
	if wild.Tests[0].Count != 2 {
		t.Fatalf("ifcbe* x wall: %d, want 2", wild.Tests[0].Count)
	}
}

func TestClashSelectionsByWhere(t *testing.T) {
	m := openClash(t)
	r := runClash(t, m, "", map[string]any{
		"kind": "hard",
		"a":    map[string]any{"where": []string{"name=Beam 1"}},
		"b":    map[string]any{"types": []string{"IfcWall"}},
	})
	if r.Tests[0].Count != 2 {
		t.Fatalf("where beam x wall: %d, want 2", r.Tests[0].Count)
	}
	self := runClash(t, m, "", map[string]any{"kind": "hard", "a": map[string]any{"where": []string{"name=Beam 1"}}})
	if self.Elements != 1 || self.Tests[0].Count != 0 {
		t.Fatalf("where beam alone: elements %d count %d", self.Elements, self.Tests[0].Count)
	}
}

func TestClashLimit(t *testing.T) {
	m := openClash(t)
	tr := runClash(t, m, "", map[string]any{"kind": "hard", "limit": 1}).Tests[0]
	if tr.Count != 3 || tr.Listed != 1 || len(tr.Clashes) != 1 {
		t.Fatalf("limit: count %d listed %d clashes %d", tr.Count, tr.Listed, len(tr.Clashes))
	}
}

func TestClashIgnoreSame(t *testing.T) {
	m := openClash(t)
	tr := runClash(t, m, "", map[string]any{"kind": "hard", "ignore": map[string]any{"same": []string{"type"}}}).Tests[0]
	if tr.Count != 2 || tr.Candidates != 3 || tr.Checked != 2 {
		t.Fatalf("ignore same: count %d candidates %d checked %d", tr.Count, tr.Candidates, tr.Checked)
	}
	for _, c := range tr.Clashes {
		if clashNames(c) == [2]string{"Wall A", "Wall A copy"} {
			t.Fatalf("ignore same: the walls still clash: %+v", c)
		}
	}
}

func TestClashSeveralTests(t *testing.T) {
	m := openClash(t)
	r := runClash(t, m, "", map[string]any{"kind": "hard", "name": "first"}, map[string]any{"kind": "duplicate", "name": "second"})
	if r.Tests[0].Test["name"] != "first" || r.Tests[0].Count != 3 {
		t.Fatalf("tests[0]: name %v count %d", r.Tests[0].Test["name"], r.Tests[0].Count)
	}
	if r.Tests[1].Test["name"] != "second" || r.Tests[1].Count != 1 {
		t.Fatalf("tests[1]: name %v count %d", r.Tests[1].Test["name"], r.Tests[1].Count)
	}
}

func TestClashModelName(t *testing.T) {
	m := openClash(t)
	r := runClash(t, m, "site", map[string]any{"kind": "hard"})
	if !slices.Equal(r.Models, []string{"site"}) || len(r.Tests[0].Clashes) == 0 {
		t.Fatalf("named: models %v clashes %d", r.Models, len(r.Tests[0].Clashes))
	}
	for _, c := range r.Tests[0].Clashes {
		if c.A.Model != "site" || c.B.Model != "site" {
			t.Fatalf("named: %+v", c)
		}
	}
}

func TestClashStaticTwoModels(t *testing.T) {
	file := clashFixture(t)
	r, err := Clash([]any{map[string]any{"path": file, "name": "arch"}, map[string]any{"path": file, "name": "mep"}},
		[]map[string]any{{
			"kind": "hard",
			"a":    map[string]any{"models": []string{"arch"}, "types": []string{"IfcWall"}},
			"b":    map[string]any{"models": []string{"mep"}, "types": []string{"IfcBeam"}},
		}})
	if err != nil {
		t.Fatal(err)
	}
	if !slices.Equal(r.Models, []string{"arch", "mep"}) || r.Elements != 3 || len(r.Tests) != 1 ||
		r.Tests[0].Count != 2 || len(r.Tests[0].Clashes) == 0 {
		t.Fatalf("static: %+v", r)
	}
	c := r.Tests[0].Clashes[0]
	if c.A.Model != "arch" || c.A.ID != 36 || c.A.Name != "Wall A" || c.B.Model != "mep" || c.B.ID != 52 ||
		c.B.Name != "Beam 1" || c.Key != clashB+"|"+clashW {
		t.Fatalf("static first clash: %+v", c)
	}
	clashNear(t, "static distance", -0.2, c.Distance)
}

func TestClashStaticPlainPath(t *testing.T) {
	r, err := Clash([]any{clashFixture(t)}, []map[string]any{{"kind": "duplicate"}})
	if err != nil {
		t.Fatal(err)
	}
	if !slices.Equal(r.Models, []string{"clash"}) || len(r.Tests) != 1 || r.Tests[0].Count != 1 {
		t.Fatalf("plain path: models %v tests %d", r.Models, len(r.Tests))
	}
}

func TestClashErrors(t *testing.T) {
	m := openClash(t)
	file := clashFixture(t)
	_, err := m.Clash([]map[string]any{{"kind": "nope"}}, "")
	clashBadRequest(t, "unknown kind", err, `unknown kind "nope"`)
	_, err = m.Clash([]map[string]any{}, "")
	clashBadRequest(t, "no tests", err, "no tests given")
	_, err = m.Clash([]map[string]any{{"kind": "clearance", "tolerance": -1}}, "")
	clashBadRequest(t, "negative tolerance", err, "tolerance")
	_, err = m.Clash([]map[string]any{{"kind": "hard", "a": map[string]any{"where": []string{"bad filter"}}}}, "")
	clashBadRequest(t, "bad filter", err, "bad filter")
	_, err = Clash([]any{map[string]any{"path": file}, map[string]any{"path": file}}, []map[string]any{{"kind": "hard"}})
	clashBadRequest(t, "same name twice", err, "two models are named")
	_, err = Clash([]any{}, []map[string]any{{"kind": "hard"}})
	clashBadRequest(t, "no models", err, "models")
	_, err = Clash([]any{file + ".missing"}, []map[string]any{{"kind": "hard"}})
	var e *Error
	if !errors.As(err, &e) || e.Code == "bad_request" {
		t.Fatalf("missing file: want an *Error other than bad_request, got %v", err)
	}
	if n := runClash(t, m, "", map[string]any{"kind": "duplicate"}).Tests[0].Count; n != 1 {
		t.Fatalf("after errors: duplicate count %d, want 1", n)
	}
}

// TestClashTypedViews checks the typed report: ids are int64, Point is [3]float64, Box is
// [2][3]float64, and the point lies in the box.
func TestClashTypedViews(t *testing.T) {
	m := openClash(t)
	c := runClash(t, m, "", map[string]any{"kind": "hard"}).Tests[0].Clashes[1]
	var id int64 = c.A.ID
	var point [3]float64 = c.Point
	var box [2][3]float64 = c.Box
	if id != 36 {
		t.Fatalf("typed a.id: %d", id)
	}
	for i := range point {
		if point[i] < box[0][i]-clashEps || point[i] > box[1][i]+clashEps {
			t.Fatalf("point %v outside box %v", point, box)
		}
	}
}
