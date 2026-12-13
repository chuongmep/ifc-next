$fields = ['Qto_WallBaseQuantities.Length', 'Pset_WallCommon.FireRating'];
$unit = $m->units($fields)['fields']; // ['Qto_WallBaseQuantities.Length' => 'mm']: text has no unit
foreach ($m->elements(types: ['IfcWall'], select: ['name', ...$fields]) as $w) {
    foreach ($fields as $f) {
        echo "{$w['name']} $f = {$w[$f]}\n";                                 // without unit
        echo rtrim("{$w['name']} $f = {$w[$f]} " . ($unit[$f] ?? '')), "\n"; // with unit
    }
}

echo 'length unit: ', $m->units()['project']['LENGTHUNIT'], "\n";
