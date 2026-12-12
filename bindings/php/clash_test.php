<?php
// Clash detection unit tests for the PHP binding (plain script, no PHPUnit).
//
//   IFCNEXT_LIB=<library> php -d ffi.enable=1 clash_test.php [clash.ifc]
//
// The fixture is argv[1], else IFCNEXT_CLASH_FIXTURE, else crates/ifcnext-core/tests/data/clash.ifc:
// one storey, Wall A (#36), Wall A copy (#44), Beam 1 (#52) through both walls, Rail 1 (#60)
// 3 cm from the walls and Column far (#68) touching nothing.
declare(strict_types=1);
require __DIR__ . '/Ifcnext.php';

use Ifcnext\IfcException;
use Ifcnext\Model;

const W = '1imbKJ$rbU8vnC6J$fTCGl'; // Wall A
const C = '0o_W5bz5zHfQHZwkLdRPL2'; // Wall A copy
const B = '01GrTtnQ5V0f7ZzvXeFVBS'; // Beam 1
const R = '3lK0iS1APSpRN6RGjhSvyT'; // Rail 1
const EPS = 1e-6;

$F = $argv[1] ?? (getenv('IFCNEXT_CLASH_FIXTURE') ?: __DIR__ . '/../../crates/ifcnext-core/tests/data/clash.ifc');

function fail(string $what, mixed $want, mixed $got): never
{
    fwrite(STDERR, "FAIL $what\n  expected: " . json_encode($want) . "\n  got:      " . json_encode($got) . "\n");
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

function near(float $want, mixed $got, string $what): void
{
    if (!(is_float($got) || is_int($got)) || abs($got - $want) > EPS) {
        fail($what, $want, $got);
    }
}

function vec(array $want, mixed $got, string $what): void
{
    if (!is_array($got) || !array_is_list($got) || count($got) !== count($want)) {
        fail($what, $want, $got);
    }
    foreach ($want as $i => $w) {
        ok(is_float($got[$i]), "$what [$i] is a float", $got[$i]);
        near((float) $w, $got[$i], "$what [$i]");
    }
}

function box(array $want, mixed $got, string $what): void
{
    if (!is_array($got) || count($got) !== 2) {
        fail($what, $want, $got);
    }
    vec($want[0], $got[0], "$what min");
    vec($want[1], $got[1], "$what max");
}

function key2(string $g1, string $g2): string
{
    $k = [$g1, $g2];
    sort($k, SORT_STRING);
    return implode('|', $k);
}

function names(array $c): array
{
    $n = [$c['a']['name'], $c['b']['name']];
    sort($n, SORT_STRING);
    return $n;
}

function bad(callable $fn, string $text, string $what): void
{
    try {
        $fn();
    } catch (IfcException $e) {
        eq('bad_request', $e->errorCode, "$what: code");
        ok(str_contains($e->detail, $text), "$what: message contains '$text'", $e->detail);
        return;
    }
    fail("$what: no error", "IfcException bad_request", 'none');
}

$cases = 0;
function pass(string $name): void
{
    global $cases;
    $cases++;
    echo "ok $cases $name\n";
}

try {
    $m = Model::open($F);
    $hard = fn () => $m->clash([['kind' => 'hard']]);

    // 1. Report shape
    $r = $hard();
    eq('m', $r['units'], 'units');
    eq(['clash'], $r['models'], 'models');
    eq(5, $r['elements'], 'elements');
    eq(60, $r['triangles'], 'triangles');
    eq([], $r['errors'], 'errors');
    ok((is_float($r['mesh_ms']) || is_int($r['mesh_ms'])) && $r['mesh_ms'] >= 0, 'mesh_ms >= 0', $r['mesh_ms']);
    eq(1, count($r['tests']), 'tests length');
    $t = $r['tests'][0];
    $test = $t['test'];
    eq('hard', $test['kind'], 'test.kind');
    eq('hard', $test['name'], 'test.name');
    near(0.001, $test['tolerance'], 'test.tolerance');
    eq(10000, $test['limit'], 'test.limit');
    eq(null, $test['b'] ?? null, 'test.b');
    eq(true, $test['ignore']['related'], 'test.ignore.related');
    eq(false, $test['ignore']['same_model'], 'test.ignore.same_model');
    foreach (['count', 'listed', 'candidates', 'checked'] as $k) {
        eq(3, $t[$k], $k);
    }
    ok((is_float($t['ms']) || is_int($t['ms'])) && $t['ms'] >= 0, 'ms >= 0', $t['ms']);
    pass('report shape');

    // 2. Hard clash details
    $cs = $hard()['tests'][0]['clashes'];
    eq(3, count($cs), 'clashes length');
    [$c0, $c1, $c2] = $cs;
    eq(['Wall A', 'Wall A copy'], [$c0['a']['name'], $c0['b']['name']], 'clash 0 names');
    near(-0.2, $c0['distance'], 'clash 0 distance');
    vec([2, 0.1, 1.5], $c0['point'], 'clash 0 point');
    box([[0, 0, 0], [4, 0.2, 3]], $c0['box'], 'clash 0 box');
    eq(key2(W, C), $c0['key'], 'clash 0 key');
    eq('0o_W5bz5zHfQHZwkLdRPL2|1imbKJ$rbU8vnC6J$fTCGl', $c0['key'], 'clash 0 key literal');
    $wantA = ['model' => 'clash', 'id' => 36, 'guid' => W, 'type' => 'IFCWALL', 'name' => 'Wall A', 'storey' => 'Level 1'];
    $wantB = ['model' => 'clash', 'id' => 52, 'guid' => B, 'type' => 'IFCBEAM', 'name' => 'Beam 1', 'storey' => 'Level 1'];
    ksort($wantA);
    ksort($wantB);
    $gotA = $c1['a'];
    $gotB = $c1['b'];
    ksort($gotA);
    ksort($gotB);
    eq($wantA, $gotA, 'clash 1 a');
    eq($wantB, $gotB, 'clash 1 b');
    ok(is_float($c1['distance']), 'clash 1 distance is a float', $c1['distance']);
    near(-0.2, $c1['distance'], 'clash 1 distance');
    vec([1.15, 0.1, 2.15], $c1['point'], 'clash 1 point');
    box([[1, 0, 2], [1.3, 0.2, 2.3]], $c1['box'], 'clash 1 box');
    eq('01GrTtnQ5V0f7ZzvXeFVBS|1imbKJ$rbU8vnC6J$fTCGl', $c1['key'], 'clash 1 key');
    eq(['Wall A copy', 'Beam 1'], [$c2['a']['name'], $c2['b']['name']], 'clash 2 names');
    near(-0.2, $c2['distance'], 'clash 2 distance');
    eq('01GrTtnQ5V0f7ZzvXeFVBS|0o_W5bz5zHfQHZwkLdRPL2', $c2['key'], 'clash 2 key');
    foreach ($cs as $i => $c) {
        ok($c['a']['id'] !== 68 && $c['b']['id'] !== 68, "clash $i has no column", $c);
    }
    pass('hard clash details');

    // 3. Clearance
    $t = $m->clash([['kind' => 'clearance', 'tolerance' => 0.05]])['tests'][0];
    eq(5, $t['count'], 'clearance count');
    $rail = array_values(array_filter($t['clashes'], fn ($c) => in_array('Rail 1', names($c), true)));
    eq(2, count($rail), 'rail clashes');
    $keys = array_map(fn ($c) => $c['key'], $rail);
    sort($keys, SORT_STRING);
    $wantKeys = [key2(W, R), key2(C, R)];
    sort($wantKeys, SORT_STRING);
    eq($wantKeys, $keys, 'rail keys');
    foreach ($rail as $i => $c) {
        ok(in_array(names($c), [['Rail 1', 'Wall A'], ['Rail 1', 'Wall A copy']], true), "rail $i names", names($c));
        near(0.03, $c['distance'], "rail $i distance");
        near(0.215, $c['point'][1], "rail $i point y");
        near(0.2, $c['box'][0][1], "rail $i box min y");
        near(0.23, $c['box'][1][1], "rail $i box max y");
    }
    $sel = ['a' => ['types' => ['IfcMember']], 'b' => ['types' => ['IfcWall']]];
    $r = $m->clash([['kind' => 'clearance', 'tolerance' => 0.02] + $sel]);
    eq(0, $r['tests'][0]['count'], 'clearance 0.02 member x wall');
    $r = $m->clash([['kind' => 'clearance', 'tolerance' => 0.05] + $sel]);
    eq(3, $r['elements'], 'clearance member x wall elements');
    eq(2, $r['tests'][0]['count'], 'clearance member x wall count');
    $c = $r['tests'][0]['clashes'][0];
    eq(['Wall A', 'Rail 1'], [$c['a']['name'], $c['b']['name']], 'clearance first names');
    eq('1imbKJ$rbU8vnC6J$fTCGl|3lK0iS1APSpRN6RGjhSvyT', $c['key'], 'clearance first key');
    pass('clearance');

    // 4. Duplicate
    $t = $m->clash([['kind' => 'duplicate']])['tests'][0];
    eq([1, 3, 3], [$t['count'], $t['candidates'], $t['checked']], 'duplicate count/candidates/checked');
    $c = $t['clashes'][0];
    eq(['Wall A', 'Wall A copy'], names($c), 'duplicate names');
    eq(key2(W, C), $c['key'], 'duplicate key');
    near(0.0, $c['distance'], 'duplicate distance');
    pass('duplicate');

    // 5. Selections by type
    $r = $m->clash([['kind' => 'hard', 'name' => 'beam x wall', 'a' => ['types' => ['IfcBeam']], 'b' => ['types' => ['IfcWall']]]]);
    eq(3, $r['elements'], 'beam x wall elements');
    $t = $r['tests'][0];
    eq(2, $t['count'], 'beam x wall count');
    eq('beam x wall', $t['test']['name'], 'beam x wall name');
    $got = array_map('names', $t['clashes']);
    sort($got);
    eq([['Beam 1', 'Wall A'], ['Beam 1', 'Wall A copy']], $got, 'beam x wall names');
    $r = $m->clash([['kind' => 'hard', 'a' => ['types' => ['ifcbe*']], 'b' => ['types' => ['IfcWall']]]]);
    eq(2, $r['tests'][0]['count'], 'wildcard count');
    pass('selections by type');

    // 6. Selections by where
    $r = $m->clash([['kind' => 'hard', 'a' => ['where' => ['name=Beam 1']], 'b' => ['types' => ['IfcWall']]]]);
    eq(2, $r['tests'][0]['count'], 'where x wall count');
    $r = $m->clash([['kind' => 'hard', 'a' => ['where' => ['name=Beam 1']]]]);
    eq(1, $r['elements'], 'where only elements');
    eq(0, $r['tests'][0]['count'], 'where only count');
    pass('selections by where');

    // 7. limit
    $t = $m->clash([['kind' => 'hard', 'limit' => 1]])['tests'][0];
    eq(3, $t['count'], 'limit count');
    eq(1, $t['listed'], 'limit listed');
    eq(1, count($t['clashes']), 'limit clashes length');
    pass('limit');

    // 8. ignore same
    $t = $m->clash([['kind' => 'hard', 'ignore' => ['same' => ['type']]]])['tests'][0];
    eq([2, 3, 2], [$t['count'], $t['candidates'], $t['checked']], 'ignore same count/candidates/checked');
    foreach ($t['clashes'] as $i => $c) {
        ok(names($c) !== ['Wall A', 'Wall A copy'], "ignore same clash $i is not the two walls", names($c));
    }
    pass('ignore same');

    // 9. Several tests at once, in order
    $r = $m->clash([['kind' => 'hard', 'name' => 'first'], ['kind' => 'duplicate', 'name' => 'second']]);
    eq(2, count($r['tests']), 'several tests length');
    eq('first', $r['tests'][0]['test']['name'], 'tests[0] name');
    eq(3, $r['tests'][0]['count'], 'tests[0] count');
    eq('second', $r['tests'][1]['test']['name'], 'tests[1] name');
    eq(1, $r['tests'][1]['count'], 'tests[1] count');
    pass('several tests in order');

    // 10. Model name
    $r = $m->clash([['kind' => 'hard']], 'site');
    eq(['site'], $r['models'], 'named models');
    ok(count($r['tests'][0]['clashes']) > 0, 'named clashes', $r['tests'][0]['clashes']);
    foreach ($r['tests'][0]['clashes'] as $i => $c) {
        eq(['site', 'site'], [$c['a']['model'], $c['b']['model']], "named clash $i models");
    }
    pass('model name');

    // 11. Static, two models
    $r = Ifcnext\clash(
        [['path' => $F, 'name' => 'arch'], ['path' => $F, 'name' => 'mep']],
        [['kind' => 'hard', 'a' => ['models' => ['arch'], 'types' => ['IfcWall']], 'b' => ['models' => ['mep'], 'types' => ['IfcBeam']]]]
    );
    eq(['arch', 'mep'], $r['models'], 'static models');
    eq(3, $r['elements'], 'static elements');
    eq(2, $r['tests'][0]['count'], 'static count');
    $c = $r['tests'][0]['clashes'][0];
    eq(['arch', 36, 'Wall A'], [$c['a']['model'], $c['a']['id'], $c['a']['name']], 'static a');
    eq(['mep', 52, 'Beam 1'], [$c['b']['model'], $c['b']['id'], $c['b']['name']], 'static b');
    near(-0.2, $c['distance'], 'static distance');
    eq('01GrTtnQ5V0f7ZzvXeFVBS|1imbKJ$rbU8vnC6J$fTCGl', $c['key'], 'static key');
    pass('static, two models');

    // 12. Static, plain path
    $r = Ifcnext\clash([$F], [['kind' => 'duplicate']]);
    eq(['clash'], $r['models'], 'plain path models');
    eq(1, $r['tests'][0]['count'], 'plain path count');
    pass('static, plain path');

    // 13. Errors
    bad(fn () => $m->clash([['kind' => 'nope']]), 'unknown kind "nope"', 'unknown kind');
    bad(fn () => $m->clash([]), 'no tests given', 'no tests');
    bad(fn () => $m->clash([['kind' => 'clearance', 'tolerance' => -1]]), 'tolerance', 'negative tolerance');
    bad(fn () => $m->clash([['kind' => 'hard', 'a' => ['where' => ['bad filter']]]]), 'bad filter', 'bad filter');
    bad(fn () => Ifcnext\clash([['path' => $F], ['path' => $F]], [['kind' => 'hard']]), 'two models are named', 'same name twice');
    bad(fn () => Ifcnext\clash([], [['kind' => 'hard']]), 'models', 'no models');
    try {
        Ifcnext\clash([$F . '.missing'], [['kind' => 'hard']]);
        fail('missing file: no error', 'IfcException', 'none');
    } catch (IfcException $e) {
        ok($e->errorCode !== 'bad_request', 'missing file: code is not bad_request', $e->errorCode);
    }
    eq(1, $m->clash([['kind' => 'duplicate']])['tests'][0]['count'], 'model works after errors');
    pass('errors');

    // 14. Value types
    $r = $hard();
    ok(is_string($r['units']), 'units is a string', $r['units']);
    ok(is_array($r['models']) && array_is_list($r['models']), 'models is a list', $r['models']);
    ok(is_int($r['elements']) && is_int($r['triangles']), 'elements/triangles are ints', [$r['elements'], $r['triangles']]);
    ok(is_array($r['errors']), 'errors is an array', $r['errors']);
    ok(is_array($r['tests'][0]['test']), 'test echo is an array', $r['tests'][0]['test']);
    foreach (['count', 'listed', 'candidates', 'checked'] as $k) {
        ok(is_int($r['tests'][0][$k]), "$k is an int", $r['tests'][0][$k]);
    }
    foreach ($r['tests'][0]['clashes'] as $i => $c) {
        $k = array_keys($c);
        sort($k);
        eq(['a', 'b', 'box', 'distance', 'key', 'point'], $k, "clash $i keys");
        ok(is_string($c['key']), "clash $i key is a string", $c['key']);
        ok(is_float($c['distance']), "clash $i distance is a float", $c['distance']);
        ok(count($c['point']) === 3, "clash $i point has 3 values", $c['point']);
        foreach ($c['point'] as $v) {
            ok(is_float($v), "clash $i point value is a float", $v);
        }
        eq([3, 3], array_map('count', $c['box']), "clash $i box is 2x3");
        foreach ($c['box'] as $p) {
            foreach ($p as $v) {
                ok(is_float($v), "clash $i box value is a float", $v);
            }
        }
        foreach (['a', 'b'] as $s) {
            $sk = array_keys($c[$s]);
            sort($sk);
            eq(['guid', 'id', 'model', 'name', 'storey', 'type'], $sk, "clash $i $s keys");
            ok(is_int($c[$s]['id']), "clash $i $s id is an int", $c[$s]['id']);
            ok(is_string($c[$s]['guid']) && strlen($c[$s]['guid']) === 22, "clash $i $s guid", $c[$s]['guid']);
            ok(is_string($c[$s]['type']), "clash $i $s type is a string", $c[$s]['type']);
        }
    }
    pass('value types');

    $m->close();
} catch (\Throwable $e) {
    fwrite(STDERR, 'FAIL unexpected ' . get_class($e) . ': ' . $e->getMessage() . "\n");
    exit(1);
}
echo "PASS php clash: $cases cases\n";
