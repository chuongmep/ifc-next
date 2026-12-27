<?php
// usage: IFCNEXT_LIB=<library> php -d ffi.enable=1 smoke_test.php <fixture.ifc>
declare(strict_types=1);
require __DIR__ . '/Ifcnext.php';

use Ifcnext\IfcException;
use Ifcnext\Model;
use Ifcnext\Writer;
use Ifcnext\Editor;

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
$ent = $m->getEntity(100);
check($ent !== null && $ent['type'] === 'IFCWALL' && $ent['id'] === 100, 'getEntity ' . json_encode($ent));
check($m->getEntity(99999999) === null, 'getEntity missing');
$roots = $m->tree();
$storey = $roots[0]['children'][0]['children'][0]['children'][0];
check(count($roots) === 1 && $roots[0]['type'] === 'IFCPROJECT' && $storey['name'] === 'Level 1'
    && array_column($storey['children'], 'id') === [100, 300] && $storey['children'][1]['type'] === 'IFCSLAB', 'tree ' . json_encode($roots));
$g = $m->group(['storey'], types: ['IfcWall', 'IfcSlab']);
check($g['by'] === ['storey'] && count($g['rows']) === 1 && $g['rows'][0]['count'] === 2, 'group ' . json_encode($g));
try {
    $m->elements(where: ['bad']);
    check(false, 'bad filter accepted');
} catch (IfcException $e) {
    check($e->errorCode === 'bad_request', "error code {$e->errorCode}");
}
$rep = $m->clash([['kind' => 'hard']]);
check($rep['units'] === 'm' && $rep['models'] === ['wall_opening'] && $rep['elements'] === 2, 'clash ' . json_encode($rep));
check(count($rep['tests']) === 1 && $rep['tests'][0]['count'] === 0, 'clash tests ' . json_encode($rep['tests']));
$m->close();
$rep = Ifcnext\clash([['path' => $file, 'name' => 'a'], ['path' => $file, 'name' => 'b']], [['kind' => 'duplicate']]);
check($rep['models'] === ['a', 'b'] && $rep['elements'] === 4, 'static clash ' . json_encode($rep));
check($rep['tests'][0]['count'] === 2, 'duplicates ' . json_encode($rep['tests'][0]['count']));
$c = $rep['tests'][0]['clashes'][0];
check($c['a']['model'] === 'a' && $c['b']['model'] === 'b' && $c['a']['guid'] === '0aS3BCk291UvhgP2a6eflL', 'clash ' . json_encode($c));
check($c['key'] === '0aS3BCk291UvhgP2a6eflL|0aS3BCk291UvhgP2a6eflL' && $c['distance'] == 0, 'clash key ' . json_encode($c));
try {
    Model::open($file . '.missing');
    check(false, 'missing file opened');
} catch (IfcException $e) {
    check(in_array($e->errorCode, ['io', 'ifc'], true), "open error {$e->errorCode}");
}
echo 'PASS php: 69 entities, elements=' . json_encode($ids) . "\n";

// from memory and from streams: plain and gzip
$data = file_get_contents($file);
$packed = gzencode($data);
$mem = fopen('php://memory', 'w+b');
fwrite($mem, $packed);
rewind($mem);
$fh = fopen($file, 'rb');
$opened = [
    Model::openBytes($data, 'mem://model.ifc'),
    Model::openBytes($packed),
    Model::openStream($fh, strlen($data)),
    Model::openStream($mem),
    Model::openStream(str_split($data, 5)),
];
fclose($fh);
fclose($mem);
foreach ($opened as $s) {
    check($s->count(types: ['IfcWall']) === 1, 'stream count');
    $s->close();
}
check($opened[0]->description['path'] === 'mem://model.ifc', 'name ' . json_encode($opened[0]->description));
try {
    Model::openBytes(substr($packed, 0, intdiv(strlen($packed), 2)));
    check(false, 'cut gzip opened');
} catch (IfcException $e) {
    check($e->errorCode === 'ifc', "cut gzip code {$e->errorCode}");
}
echo 'PASS php bytes: ' . count($opened) . " ways\n";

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
@unlink($tmp . DIRECTORY_SEPARATOR . 'ifcnext_smoke_create_php.ifc');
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

// editor: create -> edit (property, rename, delete, add wall) -> save elsewhere -> reopen
$src = $tmp . DIRECTORY_SEPARATOR . 'ifcnext_smoke_edit_php.ifc';
$dst = $tmp . DIRECTORY_SEPARATOR . 'ifcnext_smoke_edited_php.ifc';
@unlink($dst);
$made = Ifcnext\create($src, [
    ['op' => 'storey', 'name' => 'L1'],
    ['op' => 'wall', 'name' => 'W1', 'start' => [0, 0], 'end' => [5, 0], 'thickness' => 0.2, 'height' => 3,
     'openings' => [['offset' => 1, 'width' => 0.9, 'height' => 2.1]]],
    ['op' => 'slab', 'name' => 'S1', 'rect' => [0, 0, 5, 4], 'thickness' => 0.2],
]);
$wallId = $made['results'][1]['id'];
$slabId = $made['results'][2]['id'];
$e = new Editor($src);
check($e->description['kind'] === 'editor', 'editor kind ' . json_encode($e->description));
$e->setProperty($slabId, 'Pset_SlabCommon', 'IsExternal', true);
$e->setAttribute($slabId, 'Name', 'Floor');
$del = $e->delete($wallId);
check(count($del['deleted']) === 3, 'delete ' . json_encode($del));
$e->wall([0, 4], [5, 4], 0.2, 3, ['storey' => 'L1', 'name' => 'W2']);
check($e->get($wallId) === [null], 'deleted get');
check($e->getEntity($wallId) === null, 'deleted getEntity');
check(($e->getEntity($slabId)['type'] ?? null) === 'IFCSLAB', 'editor getEntity');
$e->save($dst);
try {
    $e->save($dst);
    check(false, 'save over an existing file accepted');
} catch (IfcException $x) {
    check($x->errorCode === 'exists', "save exists {$x->errorCode}");
}
$e->close();
$m = Model::open($dst);
check($m->count(types: ['IfcDoor', 'IfcOpeningElement']) === 0, 'edited: door gone');
check($m->count(types: ['IfcSlab'], where: ['name=Floor', 'Pset_SlabCommon.IsExternal=true']) === 1, 'edited: slab');
check($m->count(types: ['IfcWall'], where: ['name=W2']) === 1, 'edited: new wall');
$m->close();
$r = Ifcnext\edit($dst, [['op' => 'set_attribute', 'id' => $slabId, 'attribute' => 'Name', 'value' => 'Deck']]);
check(isset($r['saved']), 'edit ' . json_encode($r));
@unlink($src);
@unlink($dst);
echo "PASS php editor: edit round trip ok\n";

// logging and the diagnostics report
check(Ifcnext\call('version')['static_ops'] === ['version', 'create', 'edit', 'merge', 'clash', 'convert', 'validate', 'validate_check', 'log', 'diagnostics'], 'static ops');
$d = Ifcnext\diagnostics();
check($d['abi'] === 1 && $d['version'] !== '' && is_array($d['recent']) && $d['host'] === 'c-abi', 'diagnostics ' . json_encode($d));
check(count(Ifcnext\diagnostics(1)['recent']) <= 1, 'diagnostics recent');
$before = Ifcnext\setLog();
try {
    $c = Ifcnext\setLog(['level' => 'debug']);
    check($c['level'] === 'debug' && $c['capacity'] === 500 && $c['file'] === $before['file'], 'setLog ' . json_encode($c));
    Ifcnext\call('version');
    $recs = Ifcnext\logRecords($c['seq']);
    $seen = false;
    foreach ($recs as $rec) {
        check($rec['seq'] > $c['seq'], 'logRecords seq');
        $seen = $seen || ($rec['op'] ?? null) === 'version';
    }
    check($seen, 'logRecords ' . json_encode($recs));
    check(Ifcnext\setLog(['file' => null])['file'] === null, 'setLog file null');
} finally {
    Ifcnext\setLog(['level' => $before['level'], 'file' => $before['file'], 'stderr' => $before['stderr']]);
}
check(Ifcnext\setLog()['level'] === $before['level'], 'setLog restored');
try {
    Ifcnext\setLog(['level' => 'loud']);
    check(false, 'bad level accepted');
} catch (IfcException $e) {
    check($e->errorCode === 'bad_request', 'setLog error code ' . $e->errorCode);
}
echo "PASS php logging: diagnostics abi={$d['abi']}\n";
