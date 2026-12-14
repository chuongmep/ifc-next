package ifcnext

// Validation unit tests on crates/ifcnext-core/tests/data/wall_opening.ifc (see docs/ABI.md, "validate"):
// Wall 'A' (#100, Pset_WallCommon.FireRating REI60, no Tag) with an opening, and a slab.
// IFCNEXT_FIXTURE=<wall_opening.ifc> (default: the repo's copy) CGO_LDFLAGS="-L<libdir> -lifcnext" go test -v -run Validate
import (
	"slices"
	"strings"
	"testing"
)

var validateRules = []any{
	`IfcWall: [Pset_WallCommon.FireRating] =~ '^REI\d+$'`,
	map[string]any{"id": "T", "types": "IfcWall", "check": "[Tag] is not null", "message": "{[Name]} has no tag"},
}

func TestValidate(t *testing.T) {
	f := convertFixture(t)
	m, err := Open(f)
	if err != nil {
		t.Fatal(err)
	}
	defer m.Close()

	// rules that pass and fail
	r, err := m.Validate(validateRules, nil)
	if err != nil || r.OK || len(r.Rules) != 2 || r.Rules[0].Status != "passed" {
		t.Fatalf("rules: %+v %v", r, err)
	}
	rt := r.Rules[1]
	if rt.ID != "T" || rt.Status != "failed" || rt.Failed != 1 || len(rt.Failures) == 0 {
		t.Fatalf("rule T: %+v", rt)
	}
	if fl := rt.Failures[0]; fl.ID != 100 || fl.Type != "IFCWALL" || fl.Result != "fail" || fl.Message != "Wall 'A' has no tag" {
		t.Fatalf("failure: %+v", fl)
	}

	// text rule sets and options
	r, err = m.Validate("# two rules\nIfcWall: true\nIfcSlab: count(elements('IfcWall')) == 1", nil)
	if err != nil || !r.OK || len(r.Rules) != 2 {
		t.Fatalf("text rules: %+v %v", r, err)
	}
	r, err = m.Validate(map[string]any{"name": "set", "rules": validateRules}, map[string]any{"max_failures": 0, "only": []string{"T"}})
	if err != nil || r.Name != "set" || len(r.Rules) != 1 || r.Rules[0].Failed != 1 || len(r.Rules[0].Failures) != 0 {
		t.Fatalf("rule set: %+v %v", r, err)
	}
	r, err = m.Validate(validateRules, map[string]any{"format": "csv"})
	if err != nil || !strings.HasPrefix(r.Text, "rule,severity,id,guid,type,name,result,message\n") {
		t.Fatalf("csv: %q %v", r.Text, err)
	}
	r, err = m.Validate([]any{map[string]any{"types": "IfcWall", "check": "false", "severity": "warning"}}, nil)
	if err != nil || !r.OK {
		t.Fatalf("a warning is ok: %+v %v", r, err)
	}

	// evaluate
	v, err := m.Evaluate("upper([Name])", Query{Types: []string{"IfcWall"}})
	if err != nil || len(v) == 0 || v[0].Value != "WALL 'A'" || v[0].ID != 100 {
		t.Fatalf("evaluate: %+v %v", v, err)
	}
	v, err = m.Evaluate("count(elements('IfcWall'))", Query{})
	if err != nil || len(v) == 0 || v[0].ID != 0 || v[0].Value != float64(1) {
		t.Fatalf("model formula: %+v %v", v, err)
	}
	v, err = m.Evaluate("[Name] + 1", Query{Types: []string{"IfcWall"}})
	if err != nil || len(v) == 0 || !strings.Contains(v[0].Error, "not a number") {
		t.Fatalf("evaluate error: %+v %v", v, err)
	}

	// errors and formula checks
	if _, err := m.Validate([]string{"IfcWall: [Name] =="}, nil); errCode(err) != "bad_request" {
		t.Fatalf("rule that does not compile: %v", err)
	}
	c, err := CheckFormula("[A] > 1")
	if err != nil || !c.OK || !slices.Equal(c.Fields, []string{"A"}) {
		t.Fatalf("check: %+v %v", c, err)
	}
	c, err = CheckFormula("lenn(1)")
	if err != nil || c.OK || c.Problem == nil || !strings.Contains(c.Problem.Message, `did you mean "len"`) {
		t.Fatalf("check lenn: %+v %v", c, err)
	}
	c, err = CheckFormula("")
	if err != nil || !slices.Contains(c.Functions, "regex_replace") {
		t.Fatalf("functions: %v", err)
	}

	// without keeping the model open
	r, err = Validate(f, validateRules, nil)
	if err != nil || len(r.Rules) != 2 || r.Rules[1].Failed != 1 {
		t.Fatalf("static validate: %+v %v", r, err)
	}
}
