<?php
// Conversion unit tests for the PHP binding (plain script, no PHPUnit).
//
//   IFCNEXT_LIB=<library> php -d ffi.enable=1 convert_test.php [wall_opening.ifc]
//
// The fixture is argv[1], else IFCNEXT_FIXTURE, else crates/ifcnext-core/tests/data/wall_opening.ifc.
declare(strict_types=1);
require __DIR__ . '/Ifcnext.php';

use Ifcnext\IfcException;
use Ifcnext\Model;

$F = $argv[1] ?? (getenv('IFCNEXT_FIXTURE') ?: __DIR__ . '/../../crates/ifcnext-core/tests/data/wall_opening.ifc');

function fail(string $what, mixed $want, mixed $got): never
{
    fwrite(STDERR, "FAIL php convert: $what\n  expected: " . json_encode($want) . "\n  got:      " . json_encode($got) . "\n");
    exit(1);
}

function eq(mixed $want, mixed $got, string $what): void
{
    if ($want !== $got) {
        fail($what, $want, $got);
    }
}

function ok(bool $cond, string $what, mixed $got = null): void
{
    if (!$cond) {
        fail($what, true, $got);
    }
}

function code(callable $f): string
{
    try {
        $f();
    } catch (IfcException $e) {
        return $e->errorCode;
    }
    return '';
}

function names(array $r): array
{
    return array_map(fn ($t) => $t['name'], $r['tables']);
}

function head(string $path, int $n): string
{
    return (string) file_get_contents($path, false, null, 0, $n);
}

$dir = sys_get_temp_dir() . DIRECTORY_SEPARATOR . 'ifcnext-php-convert-' . getmypid();
@mkdir($dir);
$out = fn (string $n) => $dir . DIRECTORY_SEPARATOR . $n;

try {
    $m = Model::open($F);

    // a file, the format from the extension
    $r = $m->convert($out('w.csv'));
    eq('csv', $r['format'], 'format');
    eq(['elements'], names($r), 'tables');
    eq(7, $r['tables'][0]['rows'], 'rows');
    eq(1, count($r['files']), 'files');
    eq('id,type,', head($out('w.csv'), 8), 'CSV header');

    // bytes
    [$data, $r] = $m->convertBytes('csv', ['types' => ['IfcWall'], 'select' => ['id', 'name', 'Pset_WallCommon.FireRating']]);
    eq("id,name,Pset_WallCommon.FireRating\r\n100,Wall 'A',REI60\r\n", $data, 'CSV bytes');
    ok($r['files'] === [] && $r['bytes'] === strlen($data), 'bytes report', $r);
    [$glb, $r] = $m->convertBytes('glb');
    eq('glTF', substr($glb, 0, 4), 'GLB magic');
    eq(2, $r['geometry']['products'], 'GLB products');
    eq('bad_request', code(fn () => $m->convertBytes('obj')), 'obj has no bytes');

    // static, tables, overwrite
    $db = $out('w.sqlite');
    $r = Ifcnext\convert($F, $db);
    eq(['elements', 'properties', 'tree', 'model'], names($r), 'SQLite tables');
    eq("SQLite format 3\0", head($db, 16), 'SQLite header');
    eq('exists', code(fn () => Ifcnext\convert($F, $db)), 'existing file kept');
    $r = Ifcnext\convert($F, $db, ['overwrite' => true, 'tables' => ['elements'], 'wide' => true]);
    ok(count($r['tables']) === 1 && $r['tables'][0]['columns'] > 12, 'wide elements', $r['tables']);

    // geometry and schedule
    $r = $m->convert($out('w.glb'), ['center' => true]);
    ok($r['geometry']['products'] === 2 && $r['geometry']['failed'] === 0, 'GLB report', $r['geometry']);
    eq('bad_request', code(fn () => $m->convert($out('w.xer'))), 'no tasks, no XER');
    ok(!file_exists($out('w.xer')), 'a failed conversion leaves nothing');
    $r = $m->convert($out('w.xer'), ['activities' => 'elements']);
    eq(['CALENDAR', 'PROJECT', 'PROJWBS', 'TASK', 'TASKPRED'], names($r), 'XER tables');

    // formats
    $fs = array_column(Ifcnext\convertFormats(), null, 'name');
    foreach (['csv', 'xlsx', 'sqlite', 'parquet', 'duckdb', 'xer', 'obj', 'glb', 'gltf', 'usd'] as $n) {
        ok(isset($fs[$n]), "format $n");
    }
    eq(false, $fs['obj']['bytes'], 'obj is two files');

    $m->close();
} catch (\Throwable $e) {
    fwrite(STDERR, 'FAIL php convert: unexpected ' . get_class($e) . ': ' . $e->getMessage() . "\n");
    exit(1);
} finally {
    foreach (glob($dir . DIRECTORY_SEPARATOR . '*') ?: [] as $f) {
        @unlink($f);
    }
    @rmdir($dir);
}
echo "PASS php convert\n";
