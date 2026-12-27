// javac -d out src/dev/ifcnext/Ifcnext.java src/Smoke.java
// java --enable-native-access=ALL-UNNAMED -cp out Smoke <fixture.ifc>
import dev.ifcnext.Ifcnext;
import dev.ifcnext.Ifcnext.IfcException;

import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;

public class Smoke {
    static void check(boolean ok, String what) {
        if (!ok) throw new AssertionError("FAIL " + what);
    }

    public static void main(String[] args) throws Exception {
        String file = args[0];
        Ifcnext.VersionInfo version = Ifcnext.version();
        check(version.abi() == 1 && version.json().contains("\"abi\":1") && version.modelOps().contains("group"), "version " + version);
        List<Ifcnext.ElementRecord> recs = new ArrayList<>();
        try (Ifcnext.Model m = Ifcnext.open(file)) {
            Ifcnext.ModelInfo info = m.info();
            check("IFC4".equals(info.schema()) && info.entities() == 69 && info.json().contains("\"entities\":69")
                    && info.types().getOrDefault("IFCWALL", 0L) == 1, "info " + info);
            check(m.count(List.of("IfcWall"), null) == 1, "count");
            String wall = m.get(100);
            check(wall.contains("\"type\":\"IFCWALL\"") && wall.contains("Wall 'A'"), "get " + wall);
            Ifcnext.EntityRecord entity = m.getEntity(100);
            check(entity != null && entity.id() == 100 && "IFCWALL".equals(entity.type()) && !entity.args().isEmpty(), "getEntity " + entity);
            check(m.getEntity(999999) == null, "getEntity missing");
            for (Ifcnext.ElementRecord r : m.elements(List.of("IfcWall", "IfcSlab"), null, List.of("id", "name"))) recs.add(r);
            check(recs.size() == 2 && recs.stream().anyMatch(r -> r.json().startsWith("{\"id\":100,") && Long.valueOf(100).equals(r.id())
                            && "Wall 'A'".equals(r.name()))
                    && recs.stream().anyMatch(r -> r.json().startsWith("{\"id\":300,")), "elements " + recs);
            List<Ifcnext.TreeNode> roots = m.tree();
            Ifcnext.TreeNode storey = roots.get(0).children().get(0).children().get(0).children().get(0);
            check(roots.size() == 1 && roots.get(0).type().equals("IFCPROJECT") && storey.name().equals("Level 1")
                    && storey.children().size() == 2 && storey.children().get(0).id() == 100
                    && storey.children().get(1).type().equals("IFCSLAB"), "tree " + roots);
            Ifcnext.GroupResult g = m.group(List.of("storey"), List.of("IfcWall", "IfcSlab"));
            check(g.by().equals(List.of("storey")) && g.rows().size() == 1 && g.rows().get(0).count() == 2
                    && g.rows().get(0).keys().equals(List.of("Level 1")), "group " + g);
            Ifcnext.ClashReport hard = m.clash(List.of(Map.of("kind", "hard")));
            check("m".equals(hard.units()) && hard.models().equals(List.of("wall_opening")) && hard.elements() == 2
                    && hard.tests().size() == 1 && hard.tests().get(0).count() == 0, "clash hard " + hard);
            try {
                m.elements(null, List.of("bad"), null);
                check(false, "bad filter accepted");
            } catch (IfcException e) {
                check(e.code.equals("bad_request"), "error code " + e.code);
            }
            // a long message (it quotes the filter) with escapes; it ended in a StackOverflowError
            String filter = "\"\\\u00e9\n".repeat(20_000);
            try {
                m.count(List.of("IfcWall"), List.of(filter));
                check(false, "long bad filter accepted");
            } catch (IfcException e) {
                check(e.code.equals("bad_request") && e.detail.length() > filter.length() / 2 && e.detail.contains("\u00e9"), "long error " + e.code + " " + e.detail.length());
            }
        }
        try {
            Ifcnext.open(file + ".missing");
            check(false, "missing file opened");
        } catch (IfcException e) {
            check(e.code.equals("io") || e.code.equals("ifc"), "open error " + e.code);
        }
        Ifcnext.ClashReport dup = Ifcnext.clash(List.of(Map.of("path", file, "name", "a"), Map.of("path", file, "name", "b")),
                List.of(Map.of("kind", "duplicate")));
        check(dup.models().equals(List.of("a", "b")) && dup.elements() == 4 && dup.tests().get(0).count() == 2
                && "duplicate".equals(dup.tests().get(0).test().get("kind")), "clash duplicate " + dup);
        Ifcnext.Clash first = dup.tests().get(0).clashes().get(0);
        check("a".equals(first.a().model()) && "b".equals(first.b().model()) && "0aS3BCk291UvhgP2a6eflL".equals(first.a().guid())
                && "0aS3BCk291UvhgP2a6eflL|0aS3BCk291UvhgP2a6eflL".equals(first.key()) && first.distance() == 0
                && first.point().length == 3 && first.box().length == 2, "clash first " + first);
        System.out.println("PASS java: 69 entities, elements=" + recs.size());
        bytesAndStreams(file);
        writer();
        editor();
        logging();
    }

    /** setLog / logRecords / diagnostics: the static log and diagnostics operations. */
    static void logging() {
        check(Ifcnext.version().staticOps().equals(List.of("version", "create", "edit", "merge", "clash", "convert", "validate", "validate_check", "log", "diagnostics")), "static ops");
        Ifcnext.DiagnosticsReport d = Ifcnext.diagnostics();
        check(d.abi() == 1 && d.version() != null && !d.version().isEmpty() && d.recent() != null && d.get("recent") instanceof List<?>
                && "c-abi".equals(d.host()) && d.target().pointerWidth() >= 32, "diagnostics " + d);
        check(Ifcnext.diagnostics(1).recent().size() <= 1, "diagnostics recent");
        Ifcnext.LogConfig before = Ifcnext.setLog(null, null, null);
        try {
            Ifcnext.LogConfig c = Ifcnext.setLog("debug", null, null);
            check("debug".equals(c.level()) && c.capacity() == 500 && java.util.Objects.equals(c.file(), before.file()), "setLog " + c);
            Ifcnext.version();
            List<Ifcnext.LogRecord> recs = Ifcnext.logRecords(c.seq());
            check(recs.stream().anyMatch(r -> "version".equals(r.op())) && recs.stream().allMatch(r -> r.seq() > c.seq()), "logRecords " + recs);
            check(Ifcnext.stopLogFile().file() == null, "stopLogFile");
        } finally {
            Ifcnext.setLog(before.level(), before.file(), before.stderr());
        }
        check(before.level().equals(Ifcnext.setLog(null, null, null).level()), "setLog restored");
        try {
            Ifcnext.setLog("loud", null, null);
            check(false, "bad level accepted");
        } catch (IfcException e) {
            check(e.code.equals("bad_request"), "setLog error code " + e.code);
        }
        System.out.println("PASS java logging: diagnostics abi=" + d.abi());
    }

    /** openBytes / openStream: plain and gzip, from memory and from streams. */
    static void bytesAndStreams(String file) throws Exception {
        byte[] data = Files.readAllBytes(Path.of(file));
        java.io.ByteArrayOutputStream packed = new java.io.ByteArrayOutputStream();
        try (java.util.zip.GZIPOutputStream gz = new java.util.zip.GZIPOutputStream(packed)) {
            gz.write(data);
        }
        byte[] gzipped = packed.toByteArray();
        List<Ifcnext.Model> opened = List.of(
                Ifcnext.openBytes(data, "mem://model.ifc"),
                Ifcnext.openBytes(gzipped),
                Ifcnext.openStream(Files.newInputStream(Path.of(file)), data.length, null),
                Ifcnext.openStream(new java.io.ByteArrayInputStream(gzipped)));
        for (Ifcnext.Model m : opened) {
            try (m) {
                check(m.count(List.of("IfcWall"), null) == 1, "stream count");
                check(m.get(100).contains("Wall 'A'"), "stream get 100");
            }
        }
        check(opened.get(0).description.contains("mem://model.ifc"), "name " + opened.get(0).description);
        try {
            Ifcnext.openBytes(java.util.Arrays.copyOf(gzipped, gzipped.length / 2));
            check(false, "cut gzip opened");
        } catch (IfcException e) {
            check(e.code.equals("ifc"), "cut gzip code " + e.code);
        }
        System.out.println("PASS java bytes: " + opened.size() + " ways");
    }

    static void writer() throws Exception {
        String tmp = System.getProperty("java.io.tmpdir");
        String out = Path.of(tmp, "ifcnext_smoke_writer_java.ifc").toString();
        Ifcnext.WriteSummary summary;
        Ifcnext.ElementResult wall;
        try (Ifcnext.Writer w = new Ifcnext.Writer(out, "mm")) {
            w.storey("Level 1", 0);
            wall = w.wall(new double[]{0, 0}, new double[]{6000, 0}, 200, 3000, new Ifcnext.WallOptions()
                    .external(true)
                    .opening(new Ifcnext.WallOpening(1000, 900, 2100))
                    .opening(new Ifcnext.WallOpening(3000, 1500, 1200).sill(900)));
            w.slab(200, new double[]{0, 0, 6000, 4000}, Map.of("name", "Floor"));
            summary = w.finish();
        }
        check(wall.id() > 0 && wall.guid() != null && wall.openings().size() == 2
                && wall.openings().get(0).id() > 0 && wall.openings().get(0).fill() != null, "wall " + wall);
        long openings = summary.openings(), elements = summary.elements();
        check(openings == 2 && elements == 4 && Ifcnext.jsonLong(summary.json(), "openings") == 2, "writer summary " + summary);
        try (Ifcnext.Model m = Ifcnext.open(out)) {
            check(m.count(List.of("IfcDoor", "IfcWindow"), null) == 2, "writer reopen " + m.info());
        }

        String created = Path.of(tmp, "ifcnext_smoke_create_java.ifc").toString();
        Files.deleteIfExists(Path.of(created));
        Ifcnext.CreateResult r = Ifcnext.create(created, List.of(
                Map.of("op", "storey", "name", "L1"),
                Map.of("op", "slab", "rect", List.of(0, 0, 4, 3), "thickness", 0.2)));
        check(r.summary().elements() == 1 && r.results().size() == 2, "create " + r);
        check(Files.exists(Path.of(created)), "create wrote no file");
        try {
            Ifcnext.create(Path.of(tmp, "ifcnext_smoke_create_bad_java.ifc").toString(), List.of(Map.of("op", "wall", "start", List.of(0, 0))));
            check(false, "create accepted a wall without end");
        } catch (IfcException e) {
            check(e.code.equals("bad_request") && e.getMessage().contains("ops[0] (wall)"), "create error " + e.getMessage());
        }
        System.out.println("PASS java writer: " + elements + " elements, " + openings + " openings");
    }

    static void editor() throws Exception {
        String tmp = System.getProperty("java.io.tmpdir");
        String src = Path.of(tmp, "ifcnext_smoke_edit_java.ifc").toString();
        String dst = Path.of(tmp, "ifcnext_smoke_edited_java.ifc").toString();
        Files.deleteIfExists(Path.of(dst));
        long wallId, slabId;
        try (Ifcnext.Writer w = new Ifcnext.Writer(src)) {
            w.storey("L1", 0);
            wallId = w.wall(new double[]{0, 0}, new double[]{5, 0}, 0.2, 3, Map.of(
                    "name", "W1", "openings", List.of(Map.of("offset", 1, "width", 0.9, "height", 2.1)))).id();
            slabId = w.slab(0.2, new double[]{0, 0, 5, 4}, new Ifcnext.SlabOptions().name("S1")).id();
        }
        try (Ifcnext.Editor e = new Ifcnext.Editor(src)) {
            check(e.description.contains("\"kind\":\"editor\""), "editor kind " + e.description);
            Ifcnext.PropertySetResult p = e.setProperty(slabId, "Pset_SlabCommon", "IsExternal", true);
            check(p.element() == slabId && p.setId() > 0, "set_property " + p);
            Ifcnext.AttributeResult a = e.setAttribute(slabId, "Name", "Floor");
            check(a.id() == slabId && a.set().containsKey("Name"), "set_attribute " + a);
            Ifcnext.EntityRecord slab = e.getEntity(slabId);
            check(slab != null && slab.json().contains("Floor"), "editor getEntity " + slab);
            Ifcnext.DeleteResult del = e.delete(wallId);
            check(!del.deleted().isEmpty() && del.json().contains("\"deleted\""), "delete " + del);
            check(e.getEntity(wallId) == null, "deleted wall still there");
            e.wall(new double[]{0, 4}, new double[]{5, 4}, 0.2, 3, new Ifcnext.WallOptions().storey("L1").name("W2"));
            Ifcnext.EditorStatus st = e.status();
            check(st.added() > 0 && st.deleted() > 0 && st.changed() > 0, "status " + st);
            Ifcnext.SaveResult saved = e.save(dst);
            check(saved.bytes() > 0 && saved.entities() > 0, "save " + saved);
            try {
                e.save(dst);
                check(false, "save over an existing file accepted");
            } catch (IfcException x) {
                check(x.code.equals("exists"), "save exists " + x.code);
            }
        }
        try (Ifcnext.Model m = Ifcnext.open(dst)) {
            check(m.count(List.of("IfcDoor", "IfcOpeningElement"), null) == 0, "edited: door gone");
            check(m.count(List.of("IfcSlab"), List.of("name=Floor", "Pset_SlabCommon.IsExternal=true")) == 1, "edited: slab");
            check(m.count(List.of("IfcWall"), List.of("name=W2")) == 1, "edited: new wall");
        }
        Ifcnext.EditResult r = Ifcnext.edit(dst, List.of(Map.of("op", "set_attribute", "id", slabId, "attribute", "Name", "value", "Deck")));
        check(r.has("saved") && r.saved().entities() > 0 && r.results().size() == 1, "edit " + r);
        Files.deleteIfExists(Path.of(src));
        Files.deleteIfExists(Path.of(dst));
        System.out.println("PASS java editor: edit round trip ok");
    }
}
