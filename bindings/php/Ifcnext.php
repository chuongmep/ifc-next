<?php
// ifcnext for PHP 8.1+ via the FFI extension (ffi.enable=1 for CLI, or preload).
//
//   require "Ifcnext.php";
//   $m = Ifcnext\Model::open("model.ifc");
//   echo $m->info()["schema"], $m->count(types: ["IfcWall"]);
//   foreach ($m->elements(types: ["IfcWall"], select: ["id", "name"]) as $rec) print_r($rec);
//   $m->close();
//
//   $w = new Ifcnext\Writer("new.ifc", units: "mm");       // create IFC files
//   $w->storey("Level 1", 0);
//   $w->wall([0, 0], [5000, 0], 200, 3000);
//   $w->close();                                          // finishes the file
//
//   $e = new Ifcnext\Editor("new.ifc");                  // edit IFC files
//   $e->setProperty($id, "Pset_WallCommon", "IsExternal", true);
//   $e->save("edited.ifc");                               // no path: in place
//
// Library: IFCNEXT_LIB, or ifcnext.dll / libifcnext.so / libifcnext.dylib on the loader
// path. Every feature is a JSON op: $h->call($op, $args) / $h->stream($op, $args).
declare(strict_types=1);

namespace Ifcnext;

use FFI;

final class IfcException extends \RuntimeException
{
    public function __construct(public readonly string $errorCode, public readonly string $detail)
    {
        parent::__construct("$errorCode: $detail");
    }
}

final class Native
{
    // The ABI declarations, as in the fixed ifcnext.h: the stream type is `ifcnext_stream_t`
    // (the original `typedef ... ifcnext_stream` clashed with the function of the same
    // name). PHP FFI cannot read the header itself because it does not run the preprocessor.
    private const CDEF = <<<'C'
typedef struct ifcnext_handle ifcnext_handle;
typedef struct ifcnext_stream ifcnext_stream_t;
typedef struct ifcnext_bytes { uint8_t *ptr; size_t len; } ifcnext_bytes;
uint32_t ifcnext_abi_version(void);
int32_t ifcnext_new(const char *request, ifcnext_handle **out, ifcnext_bytes *out_json);
int32_t ifcnext_call(ifcnext_handle *handle, const char *request, const uint8_t *in, size_t in_len, ifcnext_bytes *out_json, ifcnext_bytes *out_bin);
int32_t ifcnext_stream(ifcnext_handle *handle, const char *request, const uint8_t *in, size_t in_len, ifcnext_stream_t **out, ifcnext_bytes *out_json);
int32_t ifcnext_next(ifcnext_stream_t *stream, ifcnext_bytes *out_json, ifcnext_bytes *out_bin);
void ifcnext_stream_close(ifcnext_stream_t *stream);
void ifcnext_close(ifcnext_handle *handle);
void ifcnext_free(ifcnext_bytes bytes);
C;

    private static ?FFI $ffi = null;

    public static function ffi(): FFI
    {
        if (self::$ffi === null) {
            $name = match (PHP_OS_FAMILY) {
                'Windows' => 'ifcnext.dll',
                'Darwin' => 'libifcnext.dylib',
                default => 'libifcnext.so',
            };
            // IFCNEXT_LIB, else the library packed with this file (native/<os>-<arch>/), else the loader path
            $rid = match (PHP_OS_FAMILY) { 'Windows' => 'win', 'Darwin' => 'osx', default => 'linux' }
                . '-' . (preg_match('/arm64|aarch64/i', php_uname('m')) ? 'arm64' : 'x64');
            $bundled = __DIR__ . "/native/$rid/$name";
            $lib = getenv('IFCNEXT_LIB') ?: (is_file($bundled) ? $bundled : $name);
            self::$ffi = FFI::cdef(self::CDEF, $lib);
            $v = self::$ffi->ifcnext_abi_version();
            if ($v !== 1) {
                throw new \RuntimeException("ifcnext ABI $v loaded, binding expects 1");
            }
        }
        return self::$ffi;
    }

    /** Copy a returned buffer into a PHP string and free it. */
    public static function take($b): string
    {
        $s = ($b->len > 0 && !FFI::isNull($b->ptr)) ? FFI::string($b->ptr, $b->len) : '';
        self::ffi()->ifcnext_free($b);
        return $s;
    }

    public static function check(int $status, string $json): mixed
    {
        $doc = $json === '' ? null : json_decode($json, true, 512, JSON_THROW_ON_ERROR);
        if ($status < 0) {
            $e = is_array($doc) ? ($doc['error'] ?? []) : [];
            throw new IfcException($e['code'] ?? ($status === -2 ? 'panic' : 'error'), $e['message'] ?? "status $status");
        }
        return $doc;
    }

    public static function request(string $op, array $args): string
    {
        $args = array_filter($args, fn ($v) => $v !== null);
        return json_encode(['op' => $op] + $args, JSON_THROW_ON_ERROR | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE);
    }

    /** @return array{0: mixed, 1: string} */
    public static function callRaw($h, string $op, array $args, string $input = ''): array
    {
        $f = self::ffi();
        $j = $f->new('ifcnext_bytes');
        $b = $f->new('ifcnext_bytes');
        [$p, $n] = self::input($input);
        $st = $f->ifcnext_call($h, self::request($op, $args), $p, $n, FFI::addr($j), FFI::addr($b));
        $json = self::take($j);
        $bin = self::take($b);
        return [self::check($st, $json), $bin];
    }

    public static function input(string $data): array
    {
        if ($data === '') {
            return [null, 0];
        }
        $buf = self::ffi()->new('uint8_t[' . strlen($data) . ']');
        FFI::memcpy($buf, $data, strlen($data));
        return [$buf, strlen($data)];
    }
}

/** Any ABI object (model, writer, ...): generic call / stream. */
class Handle
{
    private $h;
    public readonly mixed $description;

    protected function __construct(string $op, array $args)
    {
        $f = Native::ffi();
        $out = $f->new('ifcnext_handle*');
        $j = $f->new('ifcnext_bytes');
        $st = $f->ifcnext_new(Native::request($op, $args), FFI::addr($out), FFI::addr($j));
        $this->description = Native::check($st, Native::take($j));
        $this->h = $out;
    }

    private function live()
    {
        if ($this->h === null) {
            throw new IfcException('closed', 'handle is closed');
        }
        return $this->h;
    }

    public function callRaw(string $op, array $args = [], string $input = ''): array
    {
        return Native::callRaw($this->live(), $op, $args, $input);
    }

    public function call(string $op, array $args = []): mixed
    {
        return $this->callRaw($op, $args)[0];
    }

    /** A streaming operation; request errors are thrown here, eagerly. */
    public function stream(string $op, array $args = [], string $input = ''): Records
    {
        $f = Native::ffi();
        $out = $f->new('ifcnext_stream_t*');
        $j = $f->new('ifcnext_bytes');
        [$p, $n] = Native::input($input);
        $st = $f->ifcnext_stream($this->live(), Native::request($op, $args), $p, $n, FFI::addr($out), FFI::addr($j));
        Native::check($st, Native::take($j));
        return new Records($out);
    }

    public function close(): void
    {
        if ($this->h !== null) {
            Native::ffi()->ifcnext_close($this->h);
            $this->h = null;
        }
    }

    public function __destruct()
    {
        $this->close();
    }
}

/** A lazy stream of JSON records (foreach-able); closes itself at the end or on error. */
final class Records implements \IteratorAggregate
{
    public function __construct(private $s)
    {
    }

    public function getIterator(): \Generator
    {
        $f = Native::ffi();
        while ($this->s !== null) {
            $j = $f->new('ifcnext_bytes');
            $b = $f->new('ifcnext_bytes');
            $st = $f->ifcnext_next($this->s, FFI::addr($j), FFI::addr($b));
            $json = Native::take($j);
            Native::take($b);
            if ($st === 1) {
                $this->close();
                return;
            }
            try {
                $rec = Native::check($st, $json);
            } catch (IfcException $e) {
                $this->close();
                throw $e;
            }
            yield $rec;
        }
    }

    public function close(): void
    {
        if ($this->s !== null) {
            Native::ffi()->ifcnext_stream_close($this->s);
            $this->s = null;
        }
    }

    public function __destruct()
    {
        $this->close();
    }
}

/** A read-only IFC model. */
final class Model extends Handle
{
    public static function open(string $path): self
    {
        return new self('open', ['path' => $path]);
    }

    public function info(): array
    {
        return $this->call('info');
    }

    public function count(?array $types = null, ?array $where = null): int
    {
        return $this->call('count', ['types' => $types, 'where' => $where])['count'];
    }

    public function get(int ...$ids): array
    {
        return $this->call('get', ['ids' => $ids]);
    }

    public function elements(?array $types = null, ?array $where = null, ?array $select = null, ?int $limit = null): Records
    {
        return $this->stream('elements', ['types' => $types, 'where' => $where, 'select' => $select, 'limit' => $limit]);
    }

    public function entities(?string $type = null): Records
    {
        return $this->stream('entities', ['type' => $type]);
    }
}

/**
 * The building operations shared by Writer and Editor. Lengths are in the file's units;
 * heights (base, elevation, sill, z of beam/box) are relative to the storey; building
 * operations use the last storey unless 'storey' names another. $fields are extra request
 * fields (name, material, type, color, psets, quantities, key, ...), see docs/ABI.md;
 * 'ifc_class' is sent as "class".
 */
abstract class Building extends Handle
{
    /** Request fields: 'ifc_class' sent as "class"; empty psets/properties/quantities as {} (not []). */
    public static function fields(array $fields): array
    {
        $out = [];
        foreach ($fields as $k => $v) {
            $k = $k === 'ifc_class' ? 'class' : (string) $k;
            if (is_array($v) && in_array($k, ['psets', 'properties', 'quantities'], true)) {
                if ($k === 'psets') {
                    $v = array_map(fn ($p) => is_array($p) && $p === [] ? new \stdClass() : $p, $v);
                }
                $v = $v === [] ? new \stdClass() : $v;
            }
            $out[$k] = $v;
        }
        return $out;
    }

    /** Any writer operation; returns the decoded reply. */
    public function call(string $op, array $args = []): mixed
    {
        return parent::call($op, self::fields($args));
    }

    public function storey(string $name, float $elevation = 0.0, array $fields = []): int
    {
        return $this->call('storey', ['name' => $name, 'elevation' => $elevation] + $fields)['id'];
    }

    public function material(string $name, mixed $color = null, array $fields = []): int
    {
        return $this->call('material', ['name' => $name, 'color' => $color] + $fields)['id'];
    }

    public function type(string $ifcClass, ?string $name = null, array $fields = []): int
    {
        return $this->call('type', ['class' => $ifcClass, 'name' => $name] + $fields)['id'];
    }

    /** A triangle mesh (flat x,y,z positions, 0-based triangle indices); returns the geometry item. */
    public function mesh(array $positions, array $indices, mixed $color = null): int
    {
        return $this->call('mesh', ['positions' => array_values($positions), 'indices' => array_values($indices), 'color' => $color])['item'];
    }

    public function extrusion(array $profile, float $depth, ?array $position = null, ?array $direction = null, mixed $color = null): int
    {
        return $this->call('extrusion', ['profile' => $profile, 'depth' => $depth, 'position' => $position, 'direction' => $direction, 'color' => $color])['item'];
    }

    /** Any element in world coordinates (items, extrusions, meshes, placement, openings, ...): ['id', 'guid']. */
    public function element(string $ifcClass, array $fields = []): array
    {
        return $this->call('element', ['class' => $ifcClass] + $fields);
    }

    /** Cut an opening into $host; 'fill' is an element id or an element request. */
    public function opening(int $host, array $fields = []): array
    {
        return $this->call('opening', ['host' => $host] + $fields);
    }

    public function pset(mixed $element, string $name, ?array $properties = null, ?array $quantities = null): int
    {
        return $this->call('pset', ['element' => $element, 'name' => $name, 'properties' => $properties, 'quantities' => $quantities])['id'];
    }

    /** A straight wall; $fields['openings'] = [['offset', 'width', 'height', 'sill'?, 'kind'?, 'name'?, 'fill'?], ...]. */
    public function wall(array $start, array $end, float $thickness, float $height, array $fields = []): array
    {
        return $this->call('wall', ['start' => $start, 'end' => $end, 'thickness' => $thickness, 'height' => $height] + $fields);
    }

    /** A slab (or 'ifc_class' => 'IfcRoof', ...) from $rect = [x0, y0, x1, y1] or $outline = [[x, y], ...]. */
    public function slab(float $thickness, ?array $rect = null, ?array $outline = null, array $fields = []): array
    {
        return $this->call('slab', ['thickness' => $thickness, 'rect' => $rect, 'outline' => $outline] + $fields);
    }

    public function space(float $height, ?array $rect = null, ?array $outline = null, array $fields = []): array
    {
        return $this->call('space', ['height' => $height, 'rect' => $rect, 'outline' => $outline] + $fields);
    }

    /** $fields: 'width'/'depth' (rectangle) or 'diameter'; 'rotation' in degrees. */
    public function column(array $at, float $height, array $fields = []): array
    {
        return $this->call('column', ['at' => $at, 'height' => $height] + $fields);
    }

    public function beam(array $start, array $end, float $width, float $height, array $fields = []): array
    {
        return $this->call('beam', ['start' => $start, 'end' => $end, 'width' => $width, 'height' => $height] + $fields);
    }

    /** A box-shaped element (furniture, equipment, ...) from its min and max corners. */
    public function box(string $ifcClass, array $min, array $max, array $fields = []): array
    {
        return $this->call('box', ['class' => $ifcClass, 'min' => $min, 'max' => $max] + $fields);
    }
}

/**
 * Create an IFC file ({"op":"writer.new"}). Every method writes at once; finish()
 * (or close(), or the destructor) completes the file.
 *
 *   $w = new Ifcnext\Writer('flat.ifc', units: 'mm', options: ['project' => 'Flat']);
 *   $w->storey('Level 1', 0);
 *   $w->wall([0, 0], [6000, 0], 200, 3000, ['external' => true, 'openings' => [
 *       ['offset' => 1000, 'width' => 900, 'height' => 2100],
 *       ['offset' => 3000, 'width' => 1500, 'height' => 1200, 'sill' => 900]]]);
 *   $w->slab(200, rect: [0, 0, 6000, 4000]);
 *   $summary = $w->finish();
 *   $w->close();
 *
 * Lengths are in $units.
 */
final class Writer extends Building
{
    public ?array $summary = null;

    public function __construct(string $path, string $schema = 'IFC4', string $units = 'm', array $options = [])
    {
        parent::__construct('writer.new', ['path' => $path, 'schema' => $schema, 'units' => $units] + $options);
    }

    /** Complete the file; returns the summary (counts and warnings). Cached. */
    public function finish(): array
    {
        if ($this->summary === null) {
            $this->summary = $this->call('finish');
        }
        return $this->summary;
    }

    /** Finishes the file if needed, then releases the handle. Idempotent. */
    public function close(): void
    {
        if ($this->summary === null) {
            try {
                $this->finish();
            } catch (IfcException) {
                // already closed, or finishing failed: closing still completes the file
            }
        }
        parent::close();
    }
}

/**
 * Edit an existing IFC file ({"op":"editor.open"}): change attributes, properties and
 * quantities, delete elements, add new ones with the building operations (storey-local
 * coordinates, in the file's units). Nothing is written until save().
 *
 *   $e = new Ifcnext\Editor('flat.ifc');
 *   $e->setProperty($slabId, 'Pset_SlabCommon', 'IsExternal', true);
 *   $e->setAttribute($slabId, 'Name', 'Floor');
 *   $e->delete($wallId);
 *   $e->save('flat-edited.ifc');          // no path: in place, atomically
 *   $e->close();
 *
 * Elements are entity ids (int) or GlobalIds (string); null clears an attribute or
 * removes a property.
 */
final class Editor extends Building
{
    public function __construct(string $path)
    {
        parent::__construct('editor.open', ['path' => $path]);
    }

    /** One attribute (Name, Description, ObjectType, Tag, PredefinedType, ... or an index). */
    public function setAttribute(int $id, string|int $attribute, mixed $value): array
    {
        // null must survive the request (top-level nulls are dropped), so it goes in a map
        return $value === null
            ? $this->call('set_attribute', ['id' => $id, 'attributes' => [(string) $attribute => null]])
            : $this->call('set_attribute', ['id' => $id, 'attribute' => $attribute, 'value' => $value]);
    }

    public function setAttributes(int $id, array $attributes): array
    {
        return $this->call('set_attribute', ['id' => $id, 'attributes' => $attributes]);
    }

    /** One property of $element in $pset (the set is created when missing). */
    public function setProperty(int|string $element, string $pset, string $name, mixed $value): array
    {
        return $this->call('set_property', ['element' => $element, 'pset' => $pset, 'properties' => [$name => $value]]);
    }

    public function setProperties(int|string $element, string $pset, array $properties): array
    {
        return $this->call('set_property', ['element' => $element, 'pset' => $pset, 'properties' => $properties]);
    }

    /** One quantity; $kind (length, area, volume, count, weight, time) null infers it from the name. */
    public function setQuantity(int|string $element, string $qto, string $name, float $value, ?string $kind = null): array
    {
        return $this->call('set_quantity', ['element' => $element, 'qto' => $qto, 'name' => $name, 'value' => $value, 'kind' => $kind]);
    }

    /** $quantities: [name => number or ['type' => .., 'value' => ..]]. */
    public function setQuantities(int|string $element, string $qto, array $quantities): array
    {
        return $this->call('set_quantity', ['element' => $element, 'qto' => $qto, 'quantities' => $quantities]);
    }

    /** Delete elements with what only they use; returns ['deleted' => [ids], 'relationships', 'property_sets', 'updated']. */
    public function delete(int|string ...$ids): array
    {
        return $this->call('delete_element', ['ids' => array_values($ids)]);
    }

    /** The current (edited) records; deleted ids are null. */
    public function get(int ...$ids): array
    {
        return $this->call('get', ['ids' => array_values($ids)]);
    }

    /** ['path', 'schema', 'entities', 'changed', 'added', 'deleted', 'next_id']. */
    public function status(): array
    {
        return $this->call('status');
    }

    /** Write the edits to $path (null: the opened file, atomically); an existing path needs $overwrite. */
    public function save(?string $path = null, bool $overwrite = false): array
    {
        return $this->call('save', ['path' => $path, 'overwrite' => $overwrite ?: null]);
    }
}

/**
 * Write a whole IFC file in one call: writer options plus a list of operations
 * (['op' => 'wall', ...]). Returns ['summary', 'results', 'path']; the file appears
 * only when every operation succeeded.
 */
function create(string $path, array $ops, array $options = []): array
{
    return call('create', ['path' => $path, 'ops' => array_values(array_map(fn ($o) => Building::fields($o), $ops))] + $options);
}

/**
 * Edit an IFC file in one call: the operations (['op' => 'set_property', ...] or any building
 * operation) run in order and are saved to $output (null: in place) only when every one
 * succeeded. Returns ['path', 'saved', 'results'].
 */
function edit(string $path, array $ops, ?string $output = null, bool $overwrite = false): array
{
    return call('edit', ['path' => $path, 'output' => $output, 'overwrite' => $overwrite ?: null, 'ops' => array_values(array_map(fn ($o) => Building::fields($o), $ops))]);
}

/** A stateless operation, e.g. call('version'). */
function call(string $op, array $args = []): mixed
{
    return Native::callRaw(null, $op, $args)[0];
}
