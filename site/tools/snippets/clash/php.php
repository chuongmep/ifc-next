$tests = [
    ['name' => 'beam in wall', 'kind' => 'hard', 'a' => ['types' => ['IfcBeam']], 'b' => ['types' => ['IfcWall']]],
    ['name' => 'rail near wall', 'kind' => 'clearance', 'tolerance' => 0.05,
     'a' => ['types' => ['IfcMember']], 'b' => ['types' => ['IfcWall']]],
];
$report = $m->clash($tests);
foreach ($report['tests'] as $t) {
    echo "{$t['test']['name']}: {$t['count']} clashes\n";
    foreach ($t['clashes'] as $c) {
        echo "  {$c['a']['name']} x {$c['b']['name']}, distance {$c['distance']} m\n";
    }
}
