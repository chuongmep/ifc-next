<?php
// Validation unit tests for the PHP binding (plain script, no PHPUnit).
//
//   IFCNEXT_LIB=<library> php -d ffi.enable=1 validate_test.php [wall_opening.ifc]
//
// The fixture is argv[1], else IFCNEXT_FIXTURE, else crates/ifcnext-core/tests/data/wall_opening.ifc:
// Wall 'A' (#100, Pset_WallCommon.FireRating REI60, no Tag) with an opening, and a slab.
declare(strict_types=1);
require __DIR__ . '/Ifcnext.php';

use Ifcnext\IfcException;
use Ifcnext\Model;

$F = $argv[1] ?? (getenv('IFCNEXT_FIXTURE') ?: __DIR__ . '/../../crates/ifcnext-core/tests/data/wall_opening.ifc');

const RULES = [
    'IfcWall: [Pset_WallCommon.FireRating] =~ \'^REI\d+$\'',
    ['id' => 'T', 'types' => 'IfcWall', 'check' => '[Tag] is not null', 'message' => '{[Name]} has no tag'],
];

function fail(string $what, mixed $want, mixed $got): never
{
    fwrite(STDERR, "FAIL php validate: $what\n  expected: " . json_encode($want) . "\n  got:      " . json_encode($got) . "\n");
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

try {
    $m = Model::open($F);

    // rules that pass and fail
    $r = $m->validate(RULES);
    eq(false, $r['ok'], 'not ok');
    eq('passed', $r['rules'][0]['status'], 'rule 0 status');
    $t = $r['rules'][1];
    eq(['T', 'failed', 1], [$t['id'], $t['status'], $t['failed']], 'rule 1');
    $f = $t['failures'][0];
    eq([100, 'IFCWALL', 'fail'], [$f['id'], $f['type'], $f['result']], 'failure');
    eq("Wall 'A' has no tag", $f['message'], 'failure message');

    // text rule sets and options
    $r = $m->validate("# two rules\nIfcWall: true\nIfcSlab: count(elements('IfcWall')) == 1");
    eq(true, $r['ok'], 'text rules ok');
    eq(2, count($r['rules']), 'text rules');
    $r = $m->validate(['name' => 'set', 'rules' => RULES], ['max_failures' => 0, 'only' => ['T']]);
    eq('set', $r['name'], 'rule set name');
    eq(1, count($r['rules']), 'only T');
    eq([1, []], [$r['rules'][0]['failed'], $r['rules'][0]['failures']], 'failed counted, none listed');
    $r = $m->validate(RULES, ['format' => 'csv']);
    ok(str_starts_with($r['text'], "rule,severity,id,guid,type,name,result,message\n"), 'CSV header', $r['text']);
    eq(true, $m->validate([['types' => 'IfcWall', 'check' => 'false', 'severity' => 'warning']])['ok'], 'a warning is ok');

    // evaluate
    $v = $m->evaluate('upper([Name])', ['IfcWall']);
    eq("WALL 'A'", $v[0]['value'], 'upper name');
    eq(100, $v[0]['id'], 'evaluate id');
    $v = $m->evaluate("count(elements('IfcWall'))");
    eq([0, 1], [$v[0]['id'], $v[0]['value']], 'model formula');
    $err = $m->evaluate('[Name] + 1', 'IfcWall')[0]['error'];
    ok(str_contains($err, 'not a number'), 'evaluate error', $err);

    // errors and formula checks
    eq('bad_request', code(fn () => $m->validate(['IfcWall: [Name] =='])), 'rule that does not compile');
    $c = Ifcnext\checkFormula('[A] > 1');
    eq(true, $c['ok'], 'formula ok');
    eq(['A'], $c['fields'], 'formula fields');
    $c = Ifcnext\checkFormula('lenn(1)');
    eq(false, $c['ok'], 'formula not ok');
    ok(str_contains($c['problem']['message'], 'did you mean "len"'), 'did you mean', $c);
    ok(in_array('regex_replace', Ifcnext\checkFormula()['functions'], true), 'functions');

    $m->close();

    // without keeping the model open
    eq(1, Ifcnext\validate($F, RULES)['rules'][1]['failed'], 'static validate');
} catch (\Throwable $e) {
    fwrite(STDERR, 'FAIL php validate: unexpected ' . get_class($e) . ': ' . $e->getMessage() . "\n");
    exit(1);
}
echo "PASS php validate\n";
