<?php
// usage: IFCNEXT_LIB=<library> php -d ffi.enable=1 smoke_test.php <fixture.ifc>
declare(strict_types=1);
require __DIR__ . '/Ifcnext.php';

use Ifcnext\IfcException;
use Ifcnext\Model;
use Ifcnext\Writer;

function check(bool $ok, string $what): void
{
    if (!$ok) {
        fwrite(STDERR, "FAIL $what\n");
        exit(1);
    }
}

$file = $argv[1];
check(Ifcnext\call('version')['abi'] === 1, 'version');
$m = Model::open($file);
$info = $m->info();
check($info['schema'] === 'IFC4' && $info['entities'] === 69, 'info');
check($m->count(types: ['IfcWall']) === 1, 'count');
$wall = $m->get(100)[0];
check($wall['type'] === 'IFCWALL' && $wall['args'][2] === "Wall 'A'", 'get');
$ids = [];
foreach ($m->elements(types: ['IfcWall', 'IfcSlab'], select: ['id', 'name']) as $r) {
    $ids[] = $r['id'];
}
sort($ids);
check($ids === [100, 300], 'elements ' . json_encode($ids));
try {
    $m->elements(where: ['bad']);
    check(false, 'bad filter accepted');
} catch (IfcException $e) {
    check($e->errorCode === 'bad_request', "error code {$e->errorCode}");
}
$m->close();
try {
    Model::open($file . '.missing');
    check(false, 'missing file opened');
} catch (IfcException $e) {
    check(in_array($e->errorCode, ['io', 'ifc'], true), "open error {$e->errorCode}");
}
echo 'PASS php: 69 entities, elements=' . json_encode($ids) . "\n";

// writer
$tmp = rtrim(sys_get_temp_dir(), '/\\');
$out = $tmp . DIRECTORY_SEPARATOR . 'ifcnext_smoke_writer_php.ifc';
$w = new Writer($out, units: 'mm');
$w->storey('Level 1', 0);
$w->wall([0, 0], [6000, 0], 200, 3000, ['external' => true, 'openings' => [
    ['offset' => 1000, 'width' => 900, 'height' => 2100],
    ['offset' => 3000, 'width' => 1500, 'height' => 1200, 'sill' => 900],
]]);
$w->slab(200, rect: [0, 0, 6000, 4000]);
$summary = $w->finish();
$w->close();
$w->close();
check($summary['openings'] === 2 && $summary['elements'] === 4, 'writer summary ' . json_encode($summary));
$m = Model::open($out);
$n = $m->count(types: ['IfcDoor', 'IfcWindow']);
$m->close();
check($n === 2, "writer doors+windows $n");
$res = Ifcnext\create($tmp . DIRECTORY_SEPARATOR . 'ifcnext_smoke_create_php.ifc', [
    ['op' => 'storey', 'name' => 'L1'],
    ['op' => 'slab', 'rect' => [0, 0, 4, 3], 'thickness' => 0.2],
]);
check($res['summary']['elements'] === 1, 'create summary ' . json_encode($res));
try {
    Ifcnext\create($tmp . DIRECTORY_SEPARATOR . 'ifcnext_smoke_create_bad_php.ifc', [['op' => 'wall', 'start' => [0, 0]]]);
    check(false, 'create accepted a bad wall');
} catch (IfcException $e) {
    check($e->errorCode === 'bad_request' && str_contains($e->detail, 'ops[0] (wall)'), "create error {$e->errorCode}: {$e->detail}");
}
echo "PASS php writer: {$summary['elements']} elements, {$summary['openings']} openings\n";
