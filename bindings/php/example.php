<?php
// ifcnext from PHP (8.1+, FFI extension): the example used in the docs (ifcnext.org/docs/sdk-php.html).
// usage: IFCNEXT_LIB=<library> php -d ffi.enable=1 example.php <model.ifc>
declare(strict_types=1);
require __DIR__ . '/Ifcnext.php';

use Ifcnext\IfcException;
use Ifcnext\Model;

$m = Model::open($argv[1]);
try {
    $info = $m->info();
    echo "schema {$info['schema']}, {$info['entities']} entities\n";

    echo 'walls: ', $m->count(types: ['IfcWall']), "\n";      // answered from the index

    // elements: a lazy generator of arrays
    foreach ($m->elements(types: ['IfcWall', 'IfcSlab'], select: ['id', 'name', 'storey']) as $rec) {
        echo "{$rec['id']} {$rec['name']} {$rec['storey']}\n";
    }

    // group by storey and count (any other operation by name: $m->call('op', [...]))
    foreach ($m->group(by: ['storey'], types: ['IfcWall', 'IfcSlab'])['rows'] as $row) {
        echo "{$row['keys'][0]}: {$row['count']} elements\n";
    }

    // errors are IfcException with a machine-readable ->errorCode
    try {
        $m->elements(where: ['bad filter']);
    } catch (IfcException $e) {
        echo "error: {$e->errorCode}\n";
    }
} finally {
    $m->close();
}
