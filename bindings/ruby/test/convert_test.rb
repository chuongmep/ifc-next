# frozen_string_literal: true

# Conversion unit tests for the Ruby binding (minitest).
#
#   IFCNEXT_LIB=<library> ruby -I bindings/ruby bindings/ruby/test/convert_test.rb
#
# The fixture is crates/ifcnext-core/tests/data/wall_opening.ifc (override with IFCNEXT_FIXTURE).
require "minitest/autorun"
require "fileutils"
require "tmpdir"
require_relative "../ifcnext"

class ConvertTest < Minitest::Test
  DEFAULT_FIXTURE = File.expand_path("../../../crates/ifcnext-core/tests/data/wall_opening.ifc", __dir__)
  FIXTURE = ENV.fetch("IFCNEXT_FIXTURE", "").empty? ? DEFAULT_FIXTURE : ENV.fetch("IFCNEXT_FIXTURE")

  def setup
    @m = Ifcnext.open(FIXTURE)
    @dir = Dir.mktmpdir("ifcnext-ruby-convert-")
  end

  def teardown
    @m&.close
    FileUtils.remove_entry(@dir) if @dir
  end

  def out(name) = File.join(@dir, name)

  def names(r) = r["tables"].map { |t| t["name"] }

  def test_file_from_extension
    r = @m.convert(out("w.csv"))
    assert_equal "csv", r["format"]
    assert_equal ["elements"], names(r)
    assert_equal 7, r["tables"][0]["rows"]
    assert_equal 1, r["files"].size
    assert_equal "id,type,", File.binread(out("w.csv"), 8)
  end

  def test_bytes
    data, r = @m.convert_bytes("csv", types: ["IfcWall"], select: ["id", "name", "Pset_WallCommon.FireRating"])
    assert_equal "id,name,Pset_WallCommon.FireRating\r\n100,Wall 'A',REI60\r\n", data.dup.force_encoding("UTF-8")
    assert_empty r["files"]
    assert_equal data.bytesize, r["bytes"]
    glb, r = @m.convert_bytes("glb")
    assert_equal "glTF", glb[0, 4]
    assert_equal 2, r["geometry"]["products"]
    e = assert_raises(Ifcnext::Error) { @m.convert_bytes("obj") }
    assert_equal "bad_request", e.code
  end

  def test_static_tables_overwrite
    db = out("w.sqlite")
    r = Ifcnext.convert(FIXTURE, db)
    assert_equal %w[elements properties tree model], names(r)
    assert_equal "SQLite format 3\0", File.binread(db, 16)
    e = assert_raises(Ifcnext::Error) { Ifcnext.convert(FIXTURE, db) }
    assert_equal "exists", e.code
    r = Ifcnext.convert(FIXTURE, db, overwrite: true, tables: ["elements"], wide: true)
    assert_equal 1, r["tables"].size
    assert_operator r["tables"][0]["columns"], :>, 11
  end

  def test_geometry_and_schedule
    r = @m.convert(out("w.glb"), center: true)
    assert_equal 2, r["geometry"]["products"]
    assert_equal 0, r["geometry"]["failed"]
    e = assert_raises(Ifcnext::Error) { @m.convert(out("w.xer")) }
    assert_equal "bad_request", e.code
    refute File.exist?(out("w.xer")), "a failed conversion leaves nothing"
    r = @m.convert(out("w.xer"), activities: "elements")
    assert_equal %w[CALENDAR PROJECT PROJWBS TASK TASKPRED], names(r)
  end

  def test_formats
    fs = Ifcnext.convert_formats
    %w[csv xlsx sqlite parquet duckdb xer obj glb gltf usd].each { |n| assert(fs.any? { |f| f["name"] == n }, n) }
    refute fs.find { |f| f["name"] == "obj" }["bytes"], "obj is two files"
  end
end
