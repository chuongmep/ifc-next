<?php
// ifcnext for PHP 8.1+ via the FFI extension (ffi.enable=1 for CLI, or preload).
//
//   require "Ifcnext.php";
//   $m = Ifcnext\Model::open("model.ifc");
//   echo $m->info()["schema"], $m->count(types: ["IfcWall"]);
//   foreach ($m->elements(types: ["IfcWall"], select: ["id", "name"]) as $rec) print_r($rec);
//   $m->close();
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

/** A stateless operation, e.g. call('version'). */
function call(string $op, array $args = []): mixed
{
    return Native::callRaw(null, $op, $args)[0];
}
