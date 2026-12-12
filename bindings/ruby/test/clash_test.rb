# frozen_string_literal: true

# Clash detection unit tests for the Ruby binding (minitest).
#
#   IFCNEXT_LIB=<library> ruby -I bindings/ruby bindings/ruby/test/clash_test.rb
#
# The fixture is crates/ifcnext-core/tests/data/clash.ifc (override with IFCNEXT_CLASH_FIXTURE):
# one storey, Wall A (#36), Wall A copy (#44), Beam 1 (#52) through both walls, Rail 1 (#60)
# 3 cm from the walls and Column far (#68) touching nothing.
require "minitest/autorun"
require_relative "../ifcnext"

class ClashTest < Minitest::Test
  DEFAULT_FIXTURE = File.expand_path("../../../crates/ifcnext-core/tests/data/clash.ifc", __dir__)
  FIXTURE = ENV.fetch("IFCNEXT_CLASH_FIXTURE", "").empty? ? DEFAULT_FIXTURE : ENV.fetch("IFCNEXT_CLASH_FIXTURE")

  W = "1imbKJ$rbU8vnC6J$fTCGl" # Wall A
  C = "0o_W5bz5zHfQHZwkLdRPL2" # Wall A copy
  B = "01GrTtnQ5V0f7ZzvXeFVBS" # Beam 1
  R = "3lK0iS1APSpRN6RGjhSvyT" # Rail 1
  EPS = 1e-6

  def setup
    @m = Ifcnext.open(FIXTURE)
  end

  def teardown
    @m&.close
  end

  def key(g1, g2) = [g1, g2].sort.join("|")

  def names(c) = [c["a"]["name"], c["b"]["name"]].sort

  def hard = @m.clash([{ "kind" => "hard" }])

  def assert_vec(got, want)
    assert_kind_of Array, got
    assert_equal want.size, got.size
    got.zip(want).each do |g, w|
      assert_kind_of Float, g
      assert_in_delta w, g, EPS
    end
  end

  def assert_box(got, want)
    assert_kind_of Array, got
    assert_equal 2, got.size
    assert_vec got[0], want[0]
    assert_vec got[1], want[1]
  end

  def assert_bad(text, code = "bad_request")
    e = assert_raises(Ifcnext::Error) { yield }
    assert_equal code, e.code, e.message
    assert_includes e.detail, text
  end

  # 1
  def test_report_shape
    r = hard
    assert_equal "m", r["units"]
    assert_equal ["clash"], r["models"]
    assert_equal 5, r["elements"]
    assert_equal 60, r["triangles"]
    assert_equal [], r["errors"]
    assert_kind_of Numeric, r["mesh_ms"]
    assert_operator r["mesh_ms"], :>=, 0
    assert_equal 1, r["tests"].size
    t = r["tests"][0]
    test = t["test"]
    assert_equal "hard", test["kind"]
    assert_equal "hard", test["name"]
    assert_in_delta 0.001, test["tolerance"], EPS
    assert_equal 10_000, test["limit"]
    assert_nil test["b"]
    assert_equal true, test["ignore"]["related"]
    assert_equal false, test["ignore"]["same_model"]
    %w[count listed candidates checked].each do |k|
      assert_kind_of Integer, t[k], k
      assert_equal 3, t[k], k
    end
    assert_kind_of Numeric, t["ms"]
    assert_operator t["ms"], :>=, 0
    assert_kind_of Array, t["clashes"]
  end

  # 2
  def test_hard_details
    cs = hard["tests"][0]["clashes"]
    assert_equal 3, cs.size
    c0, c1, c2 = cs
    assert_equal ["Wall A", "Wall A copy"], [c0["a"]["name"], c0["b"]["name"]]
    assert_in_delta(-0.2, c0["distance"], EPS)
    assert_vec c0["point"], [2, 0.1, 1.5]
    assert_box c0["box"], [[0, 0, 0], [4, 0.2, 3]]
    assert_equal key(W, C), c0["key"]
    assert_equal "0o_W5bz5zHfQHZwkLdRPL2|1imbKJ$rbU8vnC6J$fTCGl", c0["key"]

    assert_equal({ "model" => "clash", "id" => 36, "guid" => W, "type" => "IFCWALL", "name" => "Wall A", "storey" => "Level 1" }, c1["a"])
    assert_equal({ "model" => "clash", "id" => 52, "guid" => B, "type" => "IFCBEAM", "name" => "Beam 1", "storey" => "Level 1" }, c1["b"])
    assert_kind_of Integer, c1["a"]["id"]
    assert_kind_of Float, c1["distance"]
    assert_in_delta(-0.2, c1["distance"], EPS)
    assert_vec c1["point"], [1.15, 0.1, 2.15]
    assert_box c1["box"], [[1, 0, 2], [1.3, 0.2, 2.3]]
    assert_equal "01GrTtnQ5V0f7ZzvXeFVBS|1imbKJ$rbU8vnC6J$fTCGl", c1["key"]

    assert_equal ["Wall A copy", "Beam 1"], [c2["a"]["name"], c2["b"]["name"]]
    assert_in_delta(-0.2, c2["distance"], EPS)
    assert_equal "01GrTtnQ5V0f7ZzvXeFVBS|0o_W5bz5zHfQHZwkLdRPL2", c2["key"]

    cs.each do |c|
      refute_equal 68, c["a"]["id"]
      refute_equal 68, c["b"]["id"]
    end
  end

  # 3
  def test_clearance
    t = @m.clash([{ "kind" => "clearance", "tolerance" => 0.05 }])["tests"][0]
    assert_equal 5, t["count"]
    rail = t["clashes"].select { |c| names(c).include?("Rail 1") }
    assert_equal 2, rail.size
    assert_equal [key(W, R), key(C, R)].sort, rail.map { |c| c["key"] }.sort
    rail.each do |c|
      assert_includes [["Rail 1", "Wall A"], ["Rail 1", "Wall A copy"]], names(c)
      assert_in_delta 0.03, c["distance"], EPS
      assert_in_delta 0.215, c["point"][1], EPS
      assert_in_delta 0.2, c["box"][0][1], EPS
      assert_in_delta 0.23, c["box"][1][1], EPS
    end

    sel = { "a" => { "types" => ["IfcMember"] }, "b" => { "types" => ["IfcWall"] } }
    r = @m.clash([{ "kind" => "clearance", "tolerance" => 0.02 }.merge(sel)])
    assert_equal 0, r["tests"][0]["count"]
    r = @m.clash([{ "kind" => "clearance", "tolerance" => 0.05 }.merge(sel)])
    assert_equal 3, r["elements"]
    t = r["tests"][0]
    assert_equal 2, t["count"]
    c = t["clashes"][0]
    assert_equal ["Wall A", "Rail 1"], [c["a"]["name"], c["b"]["name"]]
    assert_equal "1imbKJ$rbU8vnC6J$fTCGl|3lK0iS1APSpRN6RGjhSvyT", c["key"]
  end

  # 4
  def test_duplicate
    t = @m.clash([{ "kind" => "duplicate" }])["tests"][0]
    assert_equal [1, 3, 3], [t["count"], t["candidates"], t["checked"]]
    c = t["clashes"][0]
    assert_equal ["Wall A", "Wall A copy"], names(c)
    assert_equal key(W, C), c["key"]
    assert_in_delta 0.0, c["distance"], EPS
  end

  # 5
  def test_select_by_type
    r = @m.clash([{ "kind" => "hard", "name" => "beam x wall", "a" => { "types" => ["IfcBeam"] }, "b" => { "types" => ["IfcWall"] } }])
    assert_equal 3, r["elements"]
    t = r["tests"][0]
    assert_equal 2, t["count"]
    assert_equal "beam x wall", t["test"]["name"]
    assert_equal [["Beam 1", "Wall A"], ["Beam 1", "Wall A copy"]], t["clashes"].map { |c| names(c) }.sort

    r = @m.clash([{ "kind" => "hard", "a" => { "types" => ["ifcbe*"] }, "b" => { "types" => ["IfcWall"] } }])
    assert_equal 2, r["tests"][0]["count"]
  end

  # 6
  def test_select_by_where
    r = @m.clash([{ "kind" => "hard", "a" => { "where" => ["name=Beam 1"] }, "b" => { "types" => ["IfcWall"] } }])
    assert_equal 2, r["tests"][0]["count"]
    r = @m.clash([{ "kind" => "hard", "a" => { "where" => ["name=Beam 1"] } }])
    assert_equal 1, r["elements"]
    assert_equal 0, r["tests"][0]["count"]
  end

  # 7
  def test_limit
    t = @m.clash([{ "kind" => "hard", "limit" => 1 }])["tests"][0]
    assert_equal 3, t["count"]
    assert_equal 1, t["listed"]
    assert_equal 1, t["clashes"].size
  end

  # 8
  def test_ignore_same_type
    t = @m.clash([{ "kind" => "hard", "ignore" => { "same" => ["type"] } }])["tests"][0]
    assert_equal [2, 3, 2], [t["count"], t["candidates"], t["checked"]]
    t["clashes"].each { |c| refute_equal ["Wall A", "Wall A copy"], names(c) }
  end

  # 9
  def test_several_tests_in_order
    r = @m.clash([{ "kind" => "hard", "name" => "first" }, { "kind" => "duplicate", "name" => "second" }])
    assert_equal 2, r["tests"].size
    assert_equal "first", r["tests"][0]["test"]["name"]
    assert_equal 3, r["tests"][0]["count"]
    assert_equal "second", r["tests"][1]["test"]["name"]
    assert_equal 1, r["tests"][1]["count"]
  end

  # 10
  def test_model_name
    r = @m.clash([{ "kind" => "hard" }], name: "site")
    assert_equal ["site"], r["models"]
    cs = r["tests"][0]["clashes"]
    refute_empty cs
    cs.each do |c|
      assert_equal "site", c["a"]["model"]
      assert_equal "site", c["b"]["model"]
    end
  end

  # 11
  def test_static_two_models
    r = Ifcnext.clash(
      [{ "path" => FIXTURE, "name" => "arch" }, { "path" => FIXTURE, "name" => "mep" }],
      [{ "kind" => "hard", "a" => { "models" => ["arch"], "types" => ["IfcWall"] }, "b" => { "models" => ["mep"], "types" => ["IfcBeam"] } }]
    )
    assert_equal %w[arch mep], r["models"]
    assert_equal 3, r["elements"]
    t = r["tests"][0]
    assert_equal 2, t["count"]
    c = t["clashes"][0]
    assert_equal ["arch", 36, "Wall A"], [c["a"]["model"], c["a"]["id"], c["a"]["name"]]
    assert_equal ["mep", 52, "Beam 1"], [c["b"]["model"], c["b"]["id"], c["b"]["name"]]
    assert_in_delta(-0.2, c["distance"], EPS)
    assert_equal "01GrTtnQ5V0f7ZzvXeFVBS|1imbKJ$rbU8vnC6J$fTCGl", c["key"]
  end

  # 12
  def test_static_plain_path
    r = Ifcnext.clash([FIXTURE], [{ "kind" => "duplicate" }])
    assert_equal ["clash"], r["models"]
    assert_equal 1, r["tests"][0]["count"]
  end

  # 13
  def test_errors
    assert_bad('unknown kind "nope"') { @m.clash([{ "kind" => "nope" }]) }
    assert_bad("no tests given") { @m.clash([]) }
    assert_bad("tolerance") { @m.clash([{ "kind" => "clearance", "tolerance" => -1 }]) }
    assert_bad("bad filter") { @m.clash([{ "kind" => "hard", "a" => { "where" => ["bad filter"] } }]) }
    assert_bad("two models are named") { Ifcnext.clash([{ "path" => FIXTURE }, { "path" => FIXTURE }], [{ "kind" => "hard" }]) }
    assert_bad("models") { Ifcnext.clash([], [{ "kind" => "hard" }]) }
    e = assert_raises(Ifcnext::Error) { Ifcnext.clash(["#{FIXTURE}.missing"], [{ "kind" => "hard" }]) }
    refute_equal "bad_request", e.code
    assert_equal 1, @m.clash([{ "kind" => "duplicate" }])["tests"][0]["count"]
  end

  # 14
  def test_value_types
    r = hard
    assert_kind_of String, r["units"]
    assert_kind_of Array, r["models"]
    assert_kind_of Integer, r["elements"]
    assert_kind_of Integer, r["triangles"]
    assert_kind_of Array, r["errors"]
    assert_kind_of Hash, r["tests"][0]["test"]
    r["tests"][0]["clashes"].each do |c|
      assert_equal %w[a b box distance key point], c.keys.sort
      assert_kind_of String, c["key"]
      assert_kind_of Float, c["distance"]
      assert_equal 3, c["point"].size
      assert(c["point"].all? { |v| v.is_a?(Float) })
      assert_equal [3, 3], c["box"].map(&:size)
      assert(c["box"].flatten.all? { |v| v.is_a?(Float) })
      [c["a"], c["b"]].each do |side|
        assert_equal %w[guid id model name storey type], side.keys.sort
        assert_kind_of Integer, side["id"]
        assert_kind_of String, side["guid"]
        assert_equal 22, side["guid"].size
        assert_kind_of String, side["type"]
      end
    end
  end
end
