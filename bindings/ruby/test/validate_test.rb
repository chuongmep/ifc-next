# frozen_string_literal: true

# Validation unit tests for the Ruby binding (minitest).
#
#   IFCNEXT_LIB=<library> ruby -I bindings/ruby bindings/ruby/test/validate_test.rb
#
# The fixture is crates/ifcnext-core/tests/data/wall_opening.ifc (override with IFCNEXT_FIXTURE): Wall 'A'
# (#100, Pset_WallCommon.FireRating REI60, no Tag) with an opening, and a slab.
require "minitest/autorun"
require_relative "../ifcnext"

class ValidateTest < Minitest::Test
  DEFAULT_FIXTURE = File.expand_path("../../../crates/ifcnext-core/tests/data/wall_opening.ifc", __dir__)
  FIXTURE = ENV.fetch("IFCNEXT_FIXTURE", "").empty? ? DEFAULT_FIXTURE : ENV.fetch("IFCNEXT_FIXTURE")

  RULES = [
    %q(IfcWall: [Pset_WallCommon.FireRating] =~ '^REI\d+$'),
    { "id" => "T", "types" => "IfcWall", "check" => "[Tag] is not null", "message" => "{[Name]} has no tag" }
  ].freeze

  def setup
    @m = Ifcnext.open(FIXTURE)
  end

  def teardown
    @m&.close
  end

  def test_rules_pass_and_fail
    r = @m.validate(RULES)
    refute r["ok"]
    assert_equal "passed", r["rules"][0]["status"]
    t = r["rules"][1]
    assert_equal ["T", "failed", 1], [t["id"], t["status"], t["failed"]]
    f = t["failures"][0]
    assert_equal [100, "IFCWALL", "fail"], [f["id"], f["type"], f["result"]]
    assert_equal "Wall 'A' has no tag", f["message"]
  end

  def test_text_rule_sets_and_options
    r = @m.validate("# two rules\nIfcWall: true\nIfcSlab: count(elements('IfcWall')) == 1")
    assert r["ok"]
    assert_equal 2, r["rules"].size
    r = @m.validate({ "name" => "set", "rules" => RULES }, max_failures: 0, only: ["T"])
    assert_equal "set", r["name"]
    assert_equal 1, r["rules"].size
    assert_equal [1, []], [r["rules"][0]["failed"], r["rules"][0]["failures"]]
    r = @m.validate(RULES, format: "csv")
    assert r["text"].start_with?("rule,severity,id,guid,type,name,result,message\n"), r["text"]
    assert @m.validate([{ "types" => "IfcWall", "check" => "false", "severity" => "warning" }])["ok"]
  end

  def test_evaluate
    v = @m.evaluate("upper([Name])", types: ["IfcWall"])
    assert_equal "WALL 'A'", v[0]["value"]
    assert_equal 100, v[0]["id"]
    v = @m.evaluate("count(elements('IfcWall'))")
    assert_equal [0, 1], [v[0]["id"], v[0]["value"]]
    assert_includes @m.evaluate("[Name] + 1", types: "IfcWall")[0]["error"], "not a number"
  end

  def test_errors_and_check
    e = assert_raises(Ifcnext::Error) { @m.validate(["IfcWall: [Name] =="]) }
    assert_equal "bad_request", e.code
    assert_equal({ "ok" => true, "fields" => ["A"] }, Ifcnext.check_formula("[A] > 1"))
    c = Ifcnext.check_formula("lenn(1)")
    refute c["ok"]
    assert_includes c["problem"]["message"], 'did you mean "len"'
    assert_includes Ifcnext.check_formula["functions"], "regex_replace"
  end

  def test_without_keeping_the_model_open
    r = Ifcnext.validate(FIXTURE, RULES)
    assert_equal 1, r["rules"][1]["failed"]
  end
end
