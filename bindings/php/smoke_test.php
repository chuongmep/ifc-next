<?php
// usage: IFCNEXT_LIB=<library> php -d ffi.enable=1 smoke_test.php <fixture.ifc>
declare(strict_types=1);
require __DIR__ . '/Ifcnext.php';

use Ifcnext\IfcException;
use Ifcnext\Model;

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
