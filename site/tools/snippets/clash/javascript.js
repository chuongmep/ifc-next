const tests = [
  { name: "beam in wall", kind: "hard", a: { types: ["IfcBeam"] }, b: { types: ["IfcWall"] } },
  { name: "rail near wall", kind: "clearance", tolerance: 0.05, a: { types: ["IfcMember"] }, b: { types: ["IfcWall"] } },
];
const report = m.clash(tests);
for (const t of report.tests) {
  console.log(`${t.test.name}: ${t.count} clashes`);
  for (const c of t.clashes) console.log(`  ${c.a.name} x ${c.b.name}, distance ${c.distance} m`);
}
