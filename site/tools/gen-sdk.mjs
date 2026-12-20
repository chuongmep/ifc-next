// Generates one SDK guide page per language: site/docs/sdk-<slug>.html. No dependencies.
//
//   node site/tools/gen-sdk.mjs && node site/tools/check.mjs
//
// The complete example on each page is the file bindings/<lang>/example.* copied verbatim
// (check.mjs fails if a page and its file drift apart), and the expected output is
// bindings/<lang>/example.out or bindings/example_output.txt: the same files that
// `bindings/test_all.ps1 -Examples` compares the real output against.
// Edit this file, not the generated pages.
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join, dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const site = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const repo = resolve(site, "..");
const UPDATED = "2026-12-11";

const esc = (s) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
const read = (p) => readFileSync(join(repo, p), "utf8").replace(/\r\n/g, "\n").replace(/\n+$/, "");
const code = (lang, text) => `<pre data-lang="${lang}"><code>${esc(text)}</code></pre>`;
const shell = (ps, sh) => `<div class="tabs">
<div class="panel" data-tab="Windows (PowerShell)">
${code("ps1", ps)}
</div>
<div class="panel" data-tab="Linux / macOS">
${code("sh", sh)}
</div>
</div>`;
const table = (head, rows) => `<div class="table-wrap"><table>
${head.some(Boolean) ? `<tr>${head.map((h) => `<th>${h}</th>`).join("")}</tr>` : ""}
${rows.map((r) => `<tr>${r.map((c) => `<td>${c}</td>`).join("")}</tr>`).join("\n")}
</table></div>`;
const c = (s) => `<code>${esc(s)}</code>`;

// Shared steps --------------------------------------------------------------------------

const BUILD_LIB = `<p>Every binding loads the same native library, built from this repository with a stable Rust
toolchain (1.88+):</p>
${code("sh", "cargo build --release -p ifcnext-ffi")}
${table(["OS", "Library", "Import library / link name"], [
  ["Windows", c("target\\release\\ifcnext.dll"), c("target\\release\\ifcnext.dll.lib")],
  ["Linux", c("target/release/libifcnext.so"), c("-lifcnext")],
  ["macOS", c("target/release/libifcnext.dylib"), c("-lifcnext")],
])}
<p>Ship this file next to your program. The library has no runtime dependencies besides the C runtime.</p>`;

const ENV_LIB = shell(
  `$env:IFCNEXT_LIB = "C:\\path\\to\\ifc-next\\target\\release\\ifcnext.dll"`,
  `export IFCNEXT_LIB=/path/to/ifc-next/target/release/libifcnext.so   # .dylib on macOS`,
);
const LOOKUP = `<p>The binding looks for the library in this order: the ${c("IFCNEXT_LIB")} environment variable (a full
path), then the copy bundled in the package (${c("native/<os>-<arch>/")}), then the binding's own folder, then the
system loader path (${c("PATH")} on Windows,
${c("LD_LIBRARY_PATH")} on Linux, ${c("DYLD_LIBRARY_PATH")} on macOS).</p>
${ENV_LIB}`;
const LINKED = (extra) => `<p>This binding links the library at build time (${c("-lifcnext")}), so there is no
${c("IFCNEXT_LIB")}. At run time the operating system loader must find it: put it next to the executable, or add its
folder to ${c("PATH")} (Windows), ${c("LD_LIBRARY_PATH")} (Linux) or ${c("DYLD_LIBRARY_PATH")} (macOS).${extra || ""}</p>`;

// Logging and bug reports: the static log and diagnostics helpers of each binding --------
const LOGGING = {
  rust: [null, `Rust programs see the library's records through the ${c("log")} crate: install any logger
(${c("env_logger")}, ${c("tracing-subscriber")}'s log bridge, …) and filter the ${c("ifcnext::")} targets. For a bug
report, attach ${c("ifcnext doctor --json model.ifc")}.`],
  c: [`ifcnext_bytes json = {0}, bin = {0};
/* static operations: no model handle */
ifcnext_call(NULL, "{\\"op\\":\\"" IFCNEXT_OP_LOG "\\",\\"level\\":\\"debug\\"}", NULL, 0, &json, &bin);
ifcnext_free(json);
ifcnext_call(NULL, "{\\"op\\":\\"" IFCNEXT_OP_DIAGNOSTICS "\\",\\"recent\\":200}", NULL, 0, &json, &bin);
fwrite(json.data, 1, json.len, stdout);   /* attach this to bug reports */
ifcnext_free(json);`, `C has no helper layer: send the ${c("log")} and ${c("diagnostics")} operations with a
${c("NULL")} handle.`],
  cpp: [`ifcnext::set_log("debug", "ifcnext.log");          // level, file, to_stderr; nullopt keeps a value
for (const auto& r : ifcnext::log_records(0))          // the records kept in memory
    std::cout << r.level() << " " << r.message() << "\\n";
ifcnext::stop_log_file();
std::cout << ifcnext::diagnostics(200) << "\\n";       // attach this to bug reports`, `The stderr setting is
called ${c("to_stderr")}: ${c("stderr")} is a macro on some compilers.`],
  python: [`import json, ifcnext

ifcnext.set_log("debug", file="ifcnext.log")   # file=None stops writing to a file
for r in ifcnext.log_records(since=0):         # the records kept in memory
    print(r["level"], r["message"])
report = ifcnext.diagnostics(recent=200)       # attach this to bug reports
print(json.dumps(report, indent=2))`, `Leaving ${c("file")} out keeps the current file (${c("ifcnext.KEEP")}).`],
  javascript: [`ifcnext.setLog({ level: "debug", file: "ifcnext.log" }); // file: null stops writing to a file
for (const r of ifcnext.logRecords(0)) console.log(r.level, r.message);
const report = ifcnext.diagnostics(200);                 // attach this to bug reports
console.log(JSON.stringify(report, null, 2));`, null],
  csharp: [`Ifc.SetLog(level: "debug", file: "ifcnext.log");   // null keeps a value
foreach (var r in Ifc.LogRecords(0)) Console.WriteLine($"{r.Level} {r.Message}");
Ifc.StopLogFile();
var report = Ifc.Diagnostics(200);                 // attach this to bug reports
Console.WriteLine(report.Json.GetRawText());`, null],
  java: [`Ifcnext.setLog("debug", "ifcnext.log", null);       // null keeps a value
for (Ifcnext.LogRecord r : Ifcnext.logRecords(0)) System.out.println(r.level() + " " + r.message());
Ifcnext.stopLogFile();
System.out.println(Ifcnext.diagnostics(200).json()); // attach this to bug reports`, null],
  kotlin: [`IfcModel.setLog(level = "debug", file = "ifcnext.log")  // null keeps a value
IfcModel.logRecords(since = 0).forEach { println("\${it.level} \${it.message}") }
IfcModel.stopLogFile()
println(IfcModel.diagnostics(recent = 200).json())    // attach this to bug reports`, null],
  go: [`ifcnext.SetLog(ifcnext.LogOptions{Level: "debug", File: "ifcnext.log"}) // empty fields keep a value
recs, _ := ifcnext.LogRecords(0)
for _, r := range recs {
	fmt.Println(r.Level, r.Message)
}
ifcnext.StopLogFile()
report, _ := ifcnext.Diagnostics(200) // 0: the default
out, _ := json.MarshalIndent(report, "", "  ")
fmt.Println(string(out)) // attach this to bug reports`, null],
  swift: [`_ = try setLog(level: "debug", file: "ifcnext.log") // nil keeps a value
for r in try logRecords(since: 0) { print(r.level ?? "", r.message ?? "") }
_ = try stopLogFile()
print(try diagnostics(recent: 200))                 // attach this to bug reports`, null],
  ruby: [`Ifcnext.set_log(level: "debug", file: "ifcnext.log")  # file: nil stops writing to a file
Ifcnext.log_records(0).each { |r| puts "#{r["level"]} #{r["message"]}" }
report = Ifcnext.diagnostics(recent: 200)             # attach this to bug reports
puts JSON.pretty_generate(report)`, `Leaving ${c("file")} out keeps the current file (${c("Ifcnext::KEEP")}).`],
  php: [`Ifcnext\\setLog(['level' => 'debug', 'file' => 'ifcnext.log']); // 'file' => null stops
foreach (Ifcnext\\logRecords(0) as $r) echo $r['level'], ' ', $r['message'], "\\n";
$report = Ifcnext\\diagnostics(200);                              // attach this to bug reports
echo json_encode($report, JSON_PRETTY_PRINT), "\\n";`, null],
};
const logging = (l) => {
  const [snippet, note] = LOGGING[l.slug] ?? [null, null];
  return `<h3 id="logging">Logging and bug reports</h3>
<p>The library keeps its last 500 log records in memory and can also write them to a file or to stderr, for the
whole process; it never logs model contents or secrets. The ${c("IFCNEXT_LOG")} and ${c("IFCNEXT_LOG_FILE")}
environment variables set the same at start-up. The diagnostics report (version, platform, log settings, recent
records, last error) is what to attach to a bug report. Details on <a href="logging.html">Logging and diagnostics</a>.</p>
${snippet ? code(l.hl, snippet) : ""}
${note ? `<p>${note}</p>` : ""}`;
};

// Packages ------------------------------------------------------------------------------
// What users install. packaging/build.py builds these from the CI natives and
// packaging/test_packages.py installs each one in a clean project and runs the example.

const VER = read("Cargo.toml").match(/\[workspace\.package\][^\[]*?version\s*=\s*"([^"]+)"/)[1];
const REPO = "https://github.com/chuongmep/ifc-next";
const PLATFORMS = "Windows x64 and ARM64, Linux x64 and ARM64 (glibc 2.17+), macOS x64 and ARM64";
const RELEASES = `<a href="${REPO}/releases">GitHub Releases</a>`;
// For a registry the packages are not published to yet: the same files are attached to every
// GitHub release.
const notOnRegistry = (registry, local) => `<div class="callout warn">
<strong>Not on ${registry} yet</strong>
Until it is, download the files from ${RELEASES} (every release attaches them) and install them like this:
${local}
</div>`;

const PKG = {
  rust: {
    tested: true,
    install: `${code("sh", "cargo add ifcnext")}
<p>One crate with no native dependencies: nothing else to install. It holds the reader, queries and geometry at its
root, and ${c("ifcnext::write")} (new files), ${c("ifcnext::edit")} (existing files), ${c("ifcnext::clash")}
(clash detection), ${c("ifcnext::convert")} (other formats) and ${c("ifcnext::validate")} (data checks) as modules, each a feature that is on by default. Only the reader:
${c('ifcnext = { version = "0.5", default-features = false }')}. Each part is also published on its own
(${c("ifcnext-core")}, ${c("ifcnext-write")}, ${c("ifcnext-edit")}, ${c("ifcnext-clash")}, ${c("ifcnext-convert")}, ${c("ifcnext-validate")}), and the command
line with ${c("cargo install ifcnext-cli")}.</p>`,
  },
  c: {
    tested: true,
    install: `<p>Download ${c(`ifcnext-c-${VER}-<platform>.zip`)} for your platform (${c("win-x64")}, ${c("win-arm64")},
${c("linux-x64")}, ${c("linux-arm64")}, ${c("osx-x64")}, ${c("osx-arm64")}) from ${RELEASES} and unzip it:</p>
${code("text", `include/ifcnext.h      the C API
include/ifcnext.hpp    the C++ wrapper (header-only)
lib/                   shared library, import library (Windows) and static library`)}
${shell(
  `cl /I include app.c lib\\ifcnext.dll.lib
copy lib\\ifcnext.dll .            # the DLL goes next to app.exe`,
  `cc -I include app.c -L lib -lifcnext -Wl,-rpath,'$ORIGIN/lib' -o app      # macOS: -Wl,-rpath,@loader_path/lib`)}`,
    run: shell(`.\\app.exe C:\\models\\model.ifc`, `./app ./model.ifc`),
  },
  cpp: {
    tested: true,
    install: `<p>Use the same archive as C: ${c(`ifcnext-c-${VER}-<platform>.zip`)} from ${RELEASES} contains
${c("include/ifcnext.hpp")}, a header-only C++17 wrapper.</p>
${shell(
  `cl /EHsc /std:c++17 /I include app.cpp lib\\ifcnext.dll.lib
copy lib\\ifcnext.dll .`,
  `c++ -std=c++17 -I include app.cpp -L lib -lifcnext -Wl,-rpath,'$ORIGIN/lib' -o app`)}`,
    run: shell(`.\\app.exe C:\\models\\model.ifc`, `./app ./model.ifc`),
  },
  python: {
    tested: true,
    install: `${code("sh", "pip install ifcnext")}
<p>One wheel per platform with the native library inside: ${PLATFORMS}. No compiler, no other package; Python 3.9+,
including notebooks, Blender, FreeCAD and Dynamo CPython.</p>`,
    run: shell(`python example.py C:\\models\\model.ifc`, `python3 example.py ./model.ifc`),
  },
  javascript: {
    tested: true,
    install: `${code("sh", "npm install @chuongmep/ifcnext        # or: bun add @chuongmep/ifcnext")}
<p>One package for every platform (${PLATFORMS}); its only dependency, koffi, ships prebuilt binaries. Node.js 18+ or
Bun 1.1+, no compiler.</p>
${code("js", `const ifcnext = require("@chuongmep/ifcnext");
// TypeScript / ESM: import * as ifcnext from "@chuongmep/ifcnext";`)}`,
    run: shell(`node example.js C:\\models\\model.ifc      # or: bun example.js ...`, `node example.js ./model.ifc               # or: bun example.js ...`),
  },
  csharp: {
    tested: true,
    install: `${code("sh", "dotnet add package Ifcnext")}
<p>The package holds the ${c("Ifcnext")} assembly and the native library for ${PLATFORMS}
(${c("runtimes/<rid>/native/")}); .NET copies the right one to your output. .NET 8+, no unsafe code in your
project.</p>`,
    run: shell(`dotnet run -- C:\\models\\model.ifc`, `dotnet run -- ./model.ifc`),
  },
  java: {
    install: `${code("xml", `<dependency>
  <groupId>io.github.chuongmep</groupId>
  <artifactId>ifcnext</artifactId>
  <version>${VER}</version>
</dependency>`)}
${code("kotlin", `implementation("io.github.chuongmep:ifcnext:${VER}")   // Gradle`)}
<p>One jar with the native library for ${PLATFORMS}, extracted to a temporary file on first use. Java 22+ (the
Foreign Function &amp; Memory API); run with ${c("--enable-native-access=ALL-UNNAMED")}.</p>
${notOnRegistry("Maven Central", code("sh", `mvn install:install-file -Dfile=ifcnext-${VER}.jar -DpomFile=ifcnext-${VER}.pom
# Gradle without Maven: implementation(files("libs/ifcnext-${VER}.jar"))`))}`,
    run: shell(
      `javac -cp ifcnext-${VER}.jar Example.java
java --enable-native-access=ALL-UNNAMED -cp "ifcnext-${VER}.jar;." Example C:\\models\\model.ifc`,
      `javac -cp ifcnext-${VER}.jar Example.java
java --enable-native-access=ALL-UNNAMED -cp ifcnext-${VER}.jar:. Example ./model.ifc`),
  },
  kotlin: {
    install: `${code("kotlin", `implementation("io.github.chuongmep:ifcnext-kotlin:${VER}")   // pulls io.github.chuongmep:ifcnext`)}
<p>Kotlin extensions over the Java package, which carries the native library for ${PLATFORMS}. Java 22+; run with
${c("--enable-native-access=ALL-UNNAMED")}.</p>
${notOnRegistry("Maven Central", code("kotlin", `implementation(files("libs/ifcnext-${VER}.jar", "libs/ifcnext-kotlin-${VER}.jar"))`))}`,
  },
  ruby: {
    install: `${code("sh", "gem install ifcnext          # or in a Gemfile: gem \"ifcnext\"")}
<p>One gem with the native library for ${PLATFORMS}. Ruby 3.1+; it uses Fiddle from the standard library, so there
is nothing to compile.</p>
${code("rb", `require "ifcnext"`)}`,
    run: shell(`ruby example.rb C:\\models\\model.ifc`, `ruby example.rb ./model.ifc`),
  },
  php: {
    install: `<p>${c(`ifcnext-php-${VER}.zip`)} from ${RELEASES} is a Composer package with the native library for
${PLATFORMS}. Put it in a folder and point Composer at it:</p>
${code("json", `{
  "repositories": [{ "type": "artifact", "url": "packages/" }],
  "require": { "ifcnext/ifcnext": "${VER}" }
}`)}
${code("php", `require "vendor/autoload.php";      // or unzip and: require "Ifcnext.php";`)}
<p>PHP 8.1+ with FFI enabled (${c("ffi.enable=1")} in ${c("php.ini")}, or ${c("php -d ffi.enable=1")} for the command
line).</p>`,
    run: shell(`php -d ffi.enable=1 example.php C:\\models\\model.ifc`, `php -d ffi.enable=1 example.php ./model.ifc`),
  },
};

// Languages -----------------------------------------------------------------------------

const L = [
  {
    slug: "rust", name: "Rust", hl: "rs", tested: true,
    file: "bindings/rust/example.rs", out: "bindings/rust/example.out",
    mechanism: "The <code>ifcnext</code> crate itself: no FFI, no binding",
    needs: "Rust 1.88+",
    binding: "crates/ifcnext (re-exports ifcnext-core, -write, -edit, -clash, -convert and -validate)",
    lead: "Open IFC models from Rust, count and filter elements, read properties and write new files. Install with <code>cargo add ifcnext</code>.",
    install: `<p>Add the crate from a checkout of the repository:</p>
${code("toml", `[dependencies]
ifcnext = { path = "../ifc-next/crates/ifcnext" }`)}`,
    load: `<p>Nothing to load: the engine is compiled into your program.</p>`,
    run: shell(
      `cargo run --release -- C:\\models\\model.ifc`,
      `cargo run --release -- ./model.ifc`),
    runNote: `In this repository the example is built against the workspace crate with
${c("rustc --edition 2021 bindings/rust/example.rs --extern ifcnext=target/debug/libifcnext.rlib -L target/debug/deps")}.`,
    outNote: "The last line differs from the other languages: Rust returns the parser's full message instead of an error code.",
    api: [
      ["Model::open(path)", "Result&lt;Model&gt;", "Memory-maps the file; uses <code>&lt;file&gt;.ifcx</code> when present"],
      ["m.schema(), m.len()", "&amp;str, usize", "Schema name and entity count"],
      ["Query { types, filters, select, limit, .. }", "Query", "Build with <code>..Default::default()</code>"],
      ["q.count(&amp;m)", "Result&lt;u64&gt;", "Answered from the index when possible"],
      ["q.run(&amp;m, |r| -&gt; bool)", "Result&lt;()&gt;", "Streams records to a closure; return <code>false</code> to stop"],
      ["group(&amp;m, &amp;q, &amp;by, &amp;sums)", "Result&lt;Vec&lt;(keys, count, sums)&gt;&gt;", "Group and aggregate"],
      ["ifcnext::clash::run(&amp;[(name, &amp;m), ..], &amp;tests)", "Report", "Clash detection in one model or several (feature <code>clash</code>, on by default); <code>ifcnext::clash::tests_from_json</code> reads the tests, <code>.to_json()</code> gives the report"],
      ["ifcnext::convert::convert_file(&amp;m, path, &amp;opts)", "Result&lt;Report&gt;", "Convert to a file: tables, a P6 schedule or 3D (feature <code>convert</code>, on by default); <code>Options::from_json</code> reads the JSON options of <a href=\"convert.html\">Convert</a>"],
      ["ifcnext::convert::convert_bytes(&amp;m, &amp;opts)", "Result&lt;(Vec&lt;u8&gt;, Report)&gt;", "Convert in memory (every format but OBJ and DuckDB)"],
      ["ifcnext::validate::validate(&amp;m, &amp;rules, &amp;opts)", "Report", "Check the data against a <code>RuleSet</code> (<code>RuleSet::parse</code> reads JSON, rule text or an IDS file; feature <code>validate</code>, on by default); options as in <a href=\"validate.html\">Validate</a>"],
      ["ifcnext::validate::evaluate(&amp;m, &amp;formula, types, filters, limit)", "Vec&lt;Evaluation&gt;", "A <code>Formula</code>'s value on each element"],
      ["Filter::parse(text)", "Result&lt;Filter&gt;", "The same filter syntax as the CLI <code>--where</code>"],
    ],
    stream: "Records are passed to your closure one at a time; nothing is collected unless you collect it. Return <code>false</code> from the closure to stop early. <code>Model</code> unmaps the file when it is dropped.",
    errors: "Every fallible call returns <code>Result</code>. The error types implement <code>std::error::Error</code>, so <code>?</code> works with <code>Box&lt;dyn Error&gt;</code>, <code>anyhow</code> or <code>thiserror</code>.",
  },
  {
    slug: "c", name: "C", hl: "c", tested: true,
    file: "bindings/c/example.c", out: "bindings/c/example.out",
    mechanism: "<code>ifcnext.h</code>: the 8-function C ABI",
    needs: "Any C99 compiler (MSVC, gcc, clang)",
    binding: "crates/ifcnext-ffi/include/ifcnext.h",
    lead: "Use ifcnext from C: download one archive with the header and the library, link it, and send JSON requests.",
    install: `<p>Add ${c("crates/ifcnext-ffi/include")} to your include path and link the library. Results are JSON text:
parse them with the JSON library you already use (cJSON, yyjson, jansson…).</p>`,
    load: LINKED(),
    run: shell(
      `# from a "x64 Native Tools" prompt (MSVC)
cl /W4 /I ifc-next\\crates\\ifcnext-ffi\\include example.c ifc-next\\target\\release\\ifcnext.dll.lib
copy ifc-next\\target\\release\\ifcnext.dll .
.\\example.exe C:\\models\\model.ifc`,
      `cc -Wall -I ifc-next/crates/ifcnext-ffi/include example.c \\
   -L ifc-next/target/release -lifcnext -o example
LD_LIBRARY_PATH=ifc-next/target/release ./example ./model.ifc`),
    runNote: "The example compiles without warnings with MSVC <code>/W4</code>.",
    outNote: "C prints the raw JSON replies; the other languages decode them.",
    api: [
      ["ifcnext_abi_version()", "uint32_t", "Compare with <code>IFCNEXT_ABI_VERSION</code> at start-up"],
      ["ifcnext_new(req, &amp;h, &amp;json)", "status", "<code>{\"op\":\"open\",\"path\":…}</code> returns a model handle"],
      ["ifcnext_call(h, req, in, len, &amp;json, &amp;bin)", "status", "One request, one reply (<code>h</code> may be NULL for stateless ops)"],
      ["ifcnext_stream(h, req, in, len, &amp;s, &amp;json)", "status", "Starts a stream; request errors are reported here"],
      ["ifcnext_next(s, &amp;json, &amp;bin)", "0 / 1 / &lt;0", "0 = record, 1 = end, negative = error in <code>json</code>"],
      ["ifcnext_stream_close(s), ifcnext_close(h)", "void", "Release a stream / a handle"],
      ["ifcnext_free(bytes)", "void", "Every returned <code>ifcnext_bytes</code> must be freed"],
    ],
    stream: "Call <code>ifcnext_next</code> until it returns 1. You may stop early: <code>ifcnext_stream_close</code> releases the stream at any point. Free every <code>ifcnext_bytes</code> you receive, including the empty ones.",
    errors: "A negative status means failure; the <code>json</code> output then holds <code>{\"error\":{\"code\":…,\"message\":…}}</code>. Request strings are JSON, so escape <code>\\</code> and <code>\"</code> in paths, as the example does (Windows paths contain backslashes).",
  },
  {
    slug: "cpp", name: "C++", hl: "cpp", tested: true,
    file: "bindings/cpp/example.cpp", out: "bindings/cpp/example.out",
    mechanism: "Header-only RAII wrapper over the C ABI",
    needs: "C++17 compiler",
    binding: "bindings/cpp/ifcnext.hpp",
    lead: "Use ifcnext from C++ with one header: models close themselves, records come in a range-for loop and errors are exceptions.",
    install: `<p>Copy ${c("bindings/cpp/ifcnext.hpp")} into your project (or add ${c("bindings/cpp")} to the include path), add
${c("crates/ifcnext-ffi/include")} to the include path and link the library.</p>`,
    load: LINKED(),
    run: shell(
      `cl /EHsc /std:c++17 /W4 /I ifc-next\\crates\\ifcnext-ffi\\include /I ifc-next\\bindings\\cpp example.cpp ifc-next\\target\\release\\ifcnext.dll.lib
copy ifc-next\\target\\release\\ifcnext.dll .
.\\example.exe C:\\models\\model.ifc`,
      `c++ -std=c++17 -Wall -I ifc-next/crates/ifcnext-ffi/include -I ifc-next/bindings/cpp \\
    example.cpp -L ifc-next/target/release -lifcnext -o example
LD_LIBRARY_PATH=ifc-next/target/release ./example ./model.ifc`),
    runNote: "The example compiles without warnings with MSVC <code>/W4</code>.",
    outNote: "Replies are printed as JSON text; parse them with nlohmann::json, simdjson or boost::json.",
    api: [
      ["ifcnext::Model m(path)", "Model", "Throws <code>ifcnext::Error</code>; closes itself (RAII)"],
      ["m.info()", "std::string (JSON)", ""],
      ["m.count(types_json, where_json)", "int64_t", "Arguments are JSON array text, <code>\"\"</code> to omit"],
      ["m.get({ids…})", "std::string (JSON)", ""],
      ["m.elements(types_json, where_json, select_json)", "Stream", "Range-for over <code>std::string</code> records"],
      ["m.clash(tests_json, name = \"\")", "ClashReport", "Clash detection: <code>tests</code> as in <a href=\"cli.html#clash\">ifcnext clash</a>"],
      ["ifcnext::clash(models_json, tests_json)", "ClashReport", "Several files checked together; <code>models</code> are paths or <code>{path, name}</code>"],
      ["m.convert(output, options_json = \"{}\")", "ConvertReport", "Convert to a file: tables, a P6 schedule or 3D, the format from the extension; options as in <a href=\"convert.html\">Convert</a>"],
      ["m.convert_bytes(format, options_json)", "ConvertedBytes", "Convert in memory (every format but obj and duckdb)"],
      ["ifcnext::convert(path, output, options_json)", "ConvertReport", "Convert a file without keeping it open; <code>ifcnext::convert_formats()</code> lists the formats"],
      ["m.validate(rules, options_json = \"{}\")", "ValidationReport", "Check the data against rules (rules as JSON or rule text, or an IDS file); options as in <a href=\"validate.html\">Validate</a>"],
      ["m.evaluate(formula, types, where, limit)", "std::vector&lt;EvaluatedValue&gt;", "A formula's value on each element"],
      ["ifcnext::validate(path, rules, options_json)", "ValidationReport", "Validate a file without keeping it open; <code>ifcnext::check_formula(formula)</code> compiles a formula"],
      ["m.call(request_json), m.stream(request_json)", "std::string, Stream", "Any operation"],
      ["ifcnext::call_static(request_json)", "std::string", "Stateless operations such as <code>version</code>"],
      ["ifcnext::Error::code(), message()", "const std::string&amp;", ""],
    ],
    stream: "<code>Stream</code> owns the native stream and closes it in its destructor, also when you <code>break</code> out of the loop or an exception is thrown. <code>Model</code> must outlive its streams.",
    errors: "Every failure throws <code>ifcnext::Error</code>; <code>code()</code> is the machine-readable code from the <a href=\"errors.html\">error table</a>.",
  },
  {
    slug: "python", name: "Python", hl: "py", tested: true,
    file: "bindings/python/example.py", out: "bindings/example_output.txt",
    mechanism: "ctypes (standard library)",
    needs: "Python 3.9+; nothing else",
    binding: "bindings/python/ifcnext.py",
    lead: "Install with <code>pip install ifcnext</code> and import it. Nothing else to install, no compiler. It works in scripts, notebooks, Blender, FreeCAD and Dynamo.",
    install: `<p>Copy ${c("bindings/python/ifcnext.py")} into your project (or add its folder to ${c("sys.path")}). It works in
scripts, notebooks, Blender, FreeCAD, Dynamo CPython and any other embedded Python 3.9+.</p>`,
    load: LOOKUP,
    run: shell(
      `$env:IFCNEXT_LIB = "C:\\ifc-next\\target\\release\\ifcnext.dll"
python bindings\\python\\example.py C:\\models\\model.ifc`,
      `export IFCNEXT_LIB=$PWD/target/release/libifcnext.so
python3 bindings/python/example.py ./model.ifc`),
    api: [
      ["ifcnext.open(path)", "Model", "Context manager: <code>with ifcnext.open(p) as m:</code>"],
      ["m.info()", "dict", "schema, entities, bytes, types…"],
      ["m.count(types=None, where=None)", "int", ""],
      ["m.get(ids)", "list[dict | None]", "Raw entities by step id"],
      ["m.elements(types=None, where=None, select=None, limit=None)", "iterator of dict", "Flat element records"],
      ["m.entities(type=None)", "iterator of dict", "Raw entities"],
      ["m.clash(tests, name=None)", "ClashReport (dict)", "Clash detection: <code>tests</code> as in <a href=\"cli.html#clash\">ifcnext clash</a>"],
      ["ifcnext.clash(models, tests)", "ClashReport (dict)", "Several files checked together; <code>models</code> are paths or <code>{path, name}</code>"],
      ["m.convert(output, **options)", "ConvertReport (dict)", "Convert to a file: tables, a P6 schedule or 3D, the format from the extension; options as in <a href=\"convert.html\">Convert</a>"],
      ["m.convert_bytes(format, **options)", "(bytes, ConvertReport)", "Convert in memory (every format but obj and duckdb)"],
      ["ifcnext.convert(path, output, **options)", "ConvertReport (dict)", "Convert a file without keeping it open; <code>ifcnext.convert_formats()</code> lists the formats"],
      ["m.validate(rules, **options)", "ValidationReport (dict)", "Check the data against rules (formulas, rule objects, a rule set, rule text or an IDS file); options as in <a href=\"validate.html\">Validate</a>"],
      ["m.evaluate(formula, types=None, where=None, limit=None)", "list[dict]", "A formula's value on each element"],
      ["ifcnext.validate(path, rules, **options)", "ValidationReport (dict)", "Validate a file without keeping it open; <code>ifcnext.check_formula(formula)</code> compiles a formula (with none: the function names)"],
      ["m.call(op, **args), m.stream(op, **args)", "Any, iterator", "Any operation, e.g. <code>m.call(\"group\", by=[\"storey\"])</code>"],
      ["ifcnext.version(), ifcnext.call(op, **args)", "dict, Any", "Stateless operations"],
      ["ifcnext.Error", "exception", "<code>.code</code>, <code>.message</code>"],
    ],
    stream: "<code>elements()</code> is lazy: records are produced as you iterate, so memory stays flat on any model size. Leaving the loop early releases the native stream; <code>with</code> closes the model.",
    errors: "Failures raise <code>ifcnext.Error</code> with <code>.code</code>. A bad request raises when the stream is created; the example uses <code>list(...)</code> only to consume it.",
    extra: `<h2>Pandas and notebooks</h2>
<p>Records are flat dicts, so they load straight into a DataFrame:
${c("pd.DataFrame(m.elements(types=[\"IfcDoor\"], select=[\"id\", \"name\", \"storey\"]))")}.</p>`,
  },
  {
    slug: "javascript", name: "JavaScript / TypeScript", short: "Node / Bun", hl: "js", tested: true,
    file: "bindings/node/example.js", out: "bindings/example_output.txt",
    mechanism: "<a href=\"https://koffi.dev\">koffi</a> FFI, with <code>.d.ts</code> types",
    needs: "Node.js 18+ or Bun 1.1+; no compiler",
    binding: "bindings/node/ifcnext.js + ifcnext.d.ts",
    lead: "Install with <code>npm install @chuongmep/ifcnext</code>. One package for Windows, Linux and macOS, with TypeScript types, on Node.js and Bun.",
    install: `<p>Copy ${c("bindings/node/ifcnext.js")} and ${c("ifcnext.d.ts")} into your project, then install the FFI package
(prebuilt binaries for Windows, Linux and macOS):</p>
${code("sh", "npm install koffi")}
<p>TypeScript picks up ${c("ifcnext.d.ts")} automatically: ${c("import * as ifcnext from \"./ifcnext\";")}</p>`,
    load: LOOKUP,
    run: shell(
      `cd bindings\\node; npm install
$env:IFCNEXT_LIB = "C:\\ifc-next\\target\\release\\ifcnext.dll"
node example.js C:\\models\\model.ifc      # or: bun example.js ...`,
      `cd bindings/node && npm install
export IFCNEXT_LIB=$PWD/../../target/release/libifcnext.so
node example.js ./model.ifc               # or: bun example.js ...`),
    runNote: "The same file runs on Node.js and on Bun.",
    api: [
      ["ifcnext.open(path)", "Model", "Call <code>m.close()</code> when done"],
      ["m.info()", "object", ""],
      ["m.count({ types, where })", "number", ""],
      ["m.get(ids)", "object[]", ""],
      ["m.elements({ types, where, select, limit })", "iterator of objects", "Use with <code>for…of</code>"],
      ["m.entities(type)", "iterator", "Raw entities"],
      ["m.clash(tests, name?)", "ClashReport", "Clash detection: <code>tests</code> as in <a href=\"cli.html#clash\">ifcnext clash</a>"],
      ["ifcnext.clash(models, tests)", "ClashReport", "Several files checked together; <code>models</code> are paths or <code>{path, name}</code>"],
      ["m.convert(output, options?)", "ConvertReport", "Convert to a file: tables, a P6 schedule or 3D, the format from the extension; options as in <a href=\"convert.html\">Convert</a>"],
      ["m.convertBytes(format, options?)", "{data: Buffer, report}", "Convert in memory (every format but obj and duckdb)"],
      ["ifcnext.convert(path, output, options?)", "ConvertReport", "Convert a file without keeping it open; <code>ifcnext.convertFormats()</code> lists the formats"],
      ["m.validate(rules, options?)", "ValidationReport", "Check the data against rules (formulas, rule objects, a rule set, rule text or an IDS file); options as in <a href=\"validate.html\">Validate</a>"],
      ["m.evaluate(formula, {types, where, limit}?)", "EvaluatedValue[]", "A formula's value on each element"],
      ["ifcnext.validate(path, rules, options?)", "ValidationReport", "Validate a file without keeping it open; <code>ifcnext.checkFormula(formula?)</code> compiles a formula"],
      ["m.call(op, args), m.stream(op, args)", "any, iterator", "Any operation"],
      ["ifcnext.call(op, args)", "any", "Stateless operations such as <code>version</code>"],
      ["ifcnext.IfcError", "Error subclass", "<code>.code</code>"],
    ],
    stream: "<code>elements()</code> is a lazy iterator. <code>break</code>, <code>return</code> or an exception inside <code>for…of</code> closes the native stream. The model is not garbage-collected for you: close it in <code>finally</code>, as the example does.",
    errors: "Failures throw <code>ifcnext.IfcError</code> with <code>.code</code>; request errors throw when the stream is created.",
    extra: `<h2>Servers</h2>
<p>Calls are synchronous and fast for indexed queries (milliseconds). For long scans in a web server, run them in a
<code>worker_threads</code> worker so the event loop stays free.</p>`,
  },
  {
    slug: "csharp", name: "C# / .NET", hl: "cs", tested: true,
    file: "bindings/dotnet/Example/Program.cs", out: "bindings/example_output.txt",
    mechanism: "P/Invoke + System.Text.Json",
    needs: ".NET 8+",
    binding: "bindings/dotnet/Ifcnext.cs",
    lead: "Install with <code>dotnet add package Ifcnext</code>. One package for Windows, Linux and macOS that works from C#, F# and VB, including Revit, Navisworks and Tekla add-ins on .NET 8.",
    install: `<p>Add ${c("bindings/dotnet/Ifcnext.cs")} to your project and allow unsafe code. The example project is the whole setup:</p>
${code("xml", read("bindings/dotnet/Example/Example.csproj"))}`,
    load: LOOKUP + `<p>For an add-in, copy ${c("ifcnext.dll")} next to your add-in assembly.</p>`,
    run: shell(
      `$env:IFCNEXT_LIB = "C:\\ifc-next\\target\\release\\ifcnext.dll"
dotnet run --project bindings\\dotnet\\Example -- C:\\models\\model.ifc`,
      `export IFCNEXT_LIB=$PWD/target/release/libifcnext.so
dotnet run --project bindings/dotnet/Example -- ./model.ifc`),
    api: [
      ["Model.Open(path)", "Model", "<code>IDisposable</code>: <code>using var m = …</code>"],
      ["m.Info()", "JsonElement", ""],
      ["m.Count(types:, where:)", "long", ""],
      ["m.Get(params long[] ids)", "JsonElement", ""],
      ["m.Elements(types:, where:, select:, limit:)", "IEnumerable&lt;JsonElement&gt;", "Lazy"],
      ["m.Entities(type)", "IEnumerable&lt;JsonElement&gt;", "Raw entities"],
      ["m.Clash(tests, name: null)", "ClashReport", "Clash detection: <code>tests</code> as in <a href=\"cli.html#clash\">ifcnext clash</a>"],
      ["Ifc.Clash(models, tests)", "ClashReport", "Several files checked together; <code>models</code> are paths or <code>{path, name}</code>"],
      ["m.Convert(output, options: null)", "ConvertReport", "Convert to a file: tables, a P6 schedule or 3D, the format from the extension; options as in <a href=\"convert.html\">Convert</a>"],
      ["m.ConvertBytes(format, options: null)", "ConvertedBytes(Data, Report)", "Convert in memory (every format but obj and duckdb)"],
      ["Ifc.Convert(path, output, options: null)", "ConvertReport", "Convert a file without keeping it open; <code>Ifc.ConvertFormats()</code> lists the formats"],
      ["m.Validate(rules, options: null)", "ValidationReport", "Check the data against rules (formulas, rule objects, a rule set, rule text or an IDS file); options as in <a href=\"validate.html\">Validate</a>"],
      ["m.Evaluate(formula, types, where, limit)", "IReadOnlyList&lt;EvaluatedValue&gt;", "A formula's value on each element"],
      ["Ifc.Validate(path, rules, options: null)", "ValidationReport", "Validate a file without keeping it open; <code>Ifc.CheckFormula(formula)</code> compiles a formula"],
      ["m.Call(op, args), m.Stream(op, args)", "JsonElement, IEnumerable", "<code>args</code> is any object, e.g. an anonymous type"],
      ["Ifc.Call(op, args), Ifc.Version()", "JsonElement", "Stateless operations"],
      ["IfcException", "exception", "<code>.Code</code>, <code>.Detail</code>"],
    ],
    stream: "<code>Elements()</code> is lazy; leaving a <code>foreach</code> disposes the enumerator and closes the native stream. <code>using</code> closes the model.",
    errors: "Failures throw <code>IfcException</code> with <code>.Code</code>; request errors throw when the stream is created.",
  },
  {
    slug: "java", name: "Java", hl: "java", tested: false,
    file: "bindings/java/src/Example.java", out: "bindings/java/example.out",
    mechanism: "Foreign Function &amp; Memory API (no JNI)",
    needs: "JDK 22+",
    binding: "bindings/java/src/dev/ifcnext/Ifcnext.java",
    lead: "Use ifcnext from Java 22+: one class, nothing to compile on the native side. Results are JSON text for the JSON library you already use.",
    install: `<p>Add ${c("bindings/java/src/dev/ifcnext/Ifcnext.java")} (package ${c("dev.ifcnext")}) to your sources. Run the JVM with
${c("--enable-native-access=ALL-UNNAMED")} (or your module name) to allow the native calls.</p>`,
    load: LOOKUP,
    run: shell(
      `$env:IFCNEXT_LIB = "C:\\ifc-next\\target\\release\\ifcnext.dll"
cd bindings\\java
javac -d out src\\dev\\ifcnext\\Ifcnext.java src\\Example.java
java --enable-native-access=ALL-UNNAMED -cp out Example C:\\models\\model.ifc`,
      `export IFCNEXT_LIB=$PWD/target/release/libifcnext.so
cd bindings/java
javac -d out src/dev/ifcnext/Ifcnext.java src/Example.java
java --enable-native-access=ALL-UNNAMED -cp out Example ./model.ifc`),
    outNote: "Replies are printed as JSON text (Jackson, Gson or org.json can parse them).",
    api: [
      ["Ifcnext.open(path)", "Ifcnext.Model", "<code>AutoCloseable</code>"],
      ["m.info()", "String (JSON)", ""],
      ["m.count(types, where)", "long", "<code>null</code> to omit a list"],
      ["m.get(long... ids)", "String (JSON)", ""],
      ["m.elements(types, where, select[, limit])", "Records", "<code>Iterable&lt;String&gt;</code> + <code>AutoCloseable</code>"],
      ["m.clash(tests), m.clash(tests, name)", "ClashReport", "Clash detection: <code>tests</code> as in <a href=\"cli.html#clash\">ifcnext clash</a>"],
      ["Ifcnext.clash(models, tests)", "ClashReport", "Several files checked together; <code>models</code> are paths or <code>{path, name}</code>"],
      ["m.convert(output), m.convert(output, options)", "ConvertReport", "Convert to a file: tables, a P6 schedule or 3D, the format from the extension; options as in <a href=\"convert.html\">Convert</a>"],
      ["m.convertBytes(format, options)", "ConvertedBytes", "Convert in memory (every format but obj and duckdb)"],
      ["Ifcnext.convert(path, output, options)", "ConvertReport", "Convert a file without keeping it open; <code>Ifcnext.convertFormats()</code> lists the formats"],
      ["m.validate(rules, options)", "ValidationReport", "Check the data against rules (formulas, rule objects, a rule set, rule text or an IDS file); options as in <a href=\"validate.html\">Validate</a>"],
      ["m.evaluate(formula, types, where, limit)", "List&lt;FormulaValue&gt;", "A formula's value on each element"],
      ["Ifcnext.validate(path, rules, options)", "ValidationReport", "Validate a file without keeping it open; <code>Ifcnext.checkFormula(formula)</code> compiles a formula"],
      ["m.call(requestJson), m.stream(requestJson)", "String, Records", "Any operation"],
      ["Ifcnext.version(), Ifcnext.call(requestJson)", "String", "Stateless operations"],
      ["Ifcnext.IfcException", "RuntimeException", "<code>.code</code> field"],
    ],
    stream: "<code>Records</code> is lazy. It closes itself at the end of the stream; use try-with-resources to close it early. try-with-resources on the model closes it.",
    errors: "Failures throw <code>IfcException</code> (unchecked) with the <code>code</code> field; request errors throw when the stream is created.",
  },
  {
    slug: "kotlin", name: "Kotlin", hl: "kt", tested: false,
    file: "bindings/kotlin/src/Example.kt", out: "bindings/kotlin/example.out",
    mechanism: "Idiomatic layer on the Java binding",
    needs: "Kotlin 1.9+ on JDK 22+",
    binding: "bindings/kotlin/src/Ifcnext.kt (+ the Java file)",
    lead: "Use ifcnext from Kotlin with named arguments, <code>use { }</code> to close models and sequences for records.",
    install: `<p>Add both ${c("bindings/java/src/dev/ifcnext/Ifcnext.java")} and ${c("bindings/kotlin/src/Ifcnext.kt")} (package
${c("dev.ifcnext.kotlin")}) to your project. Gradle compiles mixed Java/Kotlin sources as-is. Run with
${c("--enable-native-access=ALL-UNNAMED")}.</p>`,
    load: LOOKUP,
    run: shell(
      `$env:IFCNEXT_LIB = "C:\\ifc-next\\target\\release\\ifcnext.dll"
javac -d bindings\\java\\out bindings\\java\\src\\dev\\ifcnext\\Ifcnext.java
kotlinc -cp bindings\\java\\out bindings\\kotlin\\src\\Ifcnext.kt bindings\\kotlin\\src\\Example.kt -include-runtime -d example.jar
java --enable-native-access=ALL-UNNAMED -cp "example.jar;bindings\\java\\out" ExampleKt C:\\models\\model.ifc`,
      `export IFCNEXT_LIB=$PWD/target/release/libifcnext.so
javac -d bindings/java/out bindings/java/src/dev/ifcnext/Ifcnext.java
kotlinc -cp bindings/java/out bindings/kotlin/src/Ifcnext.kt bindings/kotlin/src/Example.kt -include-runtime -d example.jar
java --enable-native-access=ALL-UNNAMED -cp example.jar:bindings/java/out ExampleKt ./model.ifc`),
    outNote: "Replies are printed as JSON text (kotlinx.serialization or Moshi can parse them).",
    api: [
      ["IfcModel.open(path)", "IfcModel", "<code>AutoCloseable</code>: <code>.use { m -&gt; }</code>"],
      ["m.info()", "String (JSON)", ""],
      ["m.count(types = , where = )", "Long", ""],
      ["m.get(vararg ids)", "String (JSON)", ""],
      ["m.elements(types = , where = , select = , limit = )", "Sequence&lt;String&gt;", "Lazy"],
      ["m.clash(tests, name = null)", "ClashReport", "Clash detection: <code>tests</code> as in <a href=\"cli.html#clash\">ifcnext clash</a>"],
      ["IfcModel.clash(models, tests)", "ClashReport", "Several files checked together; <code>models</code> are paths or <code>{path, name}</code>"],
      ["m.convert(output, options = emptyMap())", "ConvertReport", "Convert to a file: tables, a P6 schedule or 3D, the format from the extension; options as in <a href=\"convert.html\">Convert</a>"],
      ["m.convertBytes(format, options = emptyMap())", "ConvertedBytes", "Convert in memory (every format but obj and duckdb)"],
      ["IfcModel.convert(path, output, options)", "ConvertReport", "Convert a file without keeping it open; <code>IfcModel.convertFormats()</code> lists the formats"],
      ["m.validate(rules, options = emptyMap())", "ValidationReport", "Check the data against rules (formulas, rule objects, a rule set, rule text or an IDS file); options as in <a href=\"validate.html\">Validate</a>"],
      ["m.evaluate(formula, types, where, limit)", "List&lt;FormulaValue&gt;", "A formula's value on each element"],
      ["IfcModel.validate(path, rules, options)", "ValidationReport", "Validate a file without keeping it open; <code>IfcModel.checkFormula(formula)</code> compiles a formula"],
      ["m.call(request), m.stream(request)", "String, Sequence&lt;String&gt;", "Any operation"],
      ["IfcModel.version()", "String", ""],
      ["IfcException", "typealias of the Java exception", "<code>.code</code>"],
    ],
    stream: "<code>elements()</code> returns a lazy <code>Sequence</code>; the native stream closes when the sequence is exhausted. <code>use { }</code> closes the model.",
    errors: "Failures throw <code>IfcException</code> with <code>.code</code>; request errors throw when <code>elements()</code> is called.",
  },
  {
    slug: "go", name: "Go", hl: "go", tested: false,
    file: "bindings/go/example/main.go", out: "bindings/example_output.txt",
    mechanism: "cgo",
    needs: "Go 1.21+ and a C compiler for cgo (gcc/clang; MinGW on Windows)",
    binding: "bindings/go (module <code>github.com/chuongmep/ifc-next/bindings/go</code>)",
    lead: "Use ifcnext from Go with <code>go get</code>: values and errors returned the usual Go way, and records read one by one like rows from <code>database/sql</code>.",
    install: `<p>Each release tags the module (${c(`bindings/go/v${VER}`)}):</p>
${code("sh", `go get github.com/chuongmep/ifc-next/bindings/go@v${VER}`)}
<p>The module carries the C header (${c("ifcnext.h")}) but not the native library: unzip
${c(`ifcnext-c-${VER}-<platform>.zip`)} from ${RELEASES} and point cgo at its ${c("lib/")} folder
(${c('CGO_LDFLAGS="-L<lib dir>"')}), as in the example below.</p>`,
    load: LINKED(` Tell the Go linker where the library is with ${c("CGO_LDFLAGS")}.`),
    run: shell(
      `# ifcnext-c-${VER}-win-x64.zip unzipped to C:\\ifcnext-c
$env:CGO_ENABLED = "1"
$env:CGO_LDFLAGS = "-LC:\\ifcnext-c\\lib"
$env:PATH = "C:\\ifcnext-c\\lib;$env:PATH"
go run . C:\\models\\model.ifc`,
      `# ifcnext-c-${VER}-<platform>.zip unzipped to ~/ifcnext-c
export CGO_LDFLAGS="-L$HOME/ifcnext-c/lib"
export LD_LIBRARY_PATH=$HOME/ifcnext-c/lib      # DYLD_LIBRARY_PATH on macOS
go run . ./model.ifc`),
    runRepo: shell(
      `$env:CGO_ENABLED = "1"
$env:CGO_LDFLAGS = "-LC:\\ifc-next\\target\\release"
$env:PATH = "C:\\ifc-next\\target\\release;$env:PATH"
cd bindings\\go; go run ./example C:\\models\\model.ifc`,
      `export CGO_LDFLAGS="-L$PWD/target/release"
export LD_LIBRARY_PATH=$PWD/target/release      # DYLD_LIBRARY_PATH on macOS
cd bindings/go && go run ./example ./model.ifc`),
    api: [
      ["ifcnext.Open(path)", "(*Model, error)", "<code>defer m.Close()</code>"],
      ["m.Info()", "(Info, error)", "<code>Schema</code>, <code>Entities</code>, <code>Bytes</code>, <code>Types</code>…"],
      ["m.Count(types, where []string)", "(int64, error)", "<code>nil</code> to omit"],
      ["m.Get(ids ...uint64)", "([]*Entity, error)", ""],
      ["m.Elements(Query{Types, Where, Select, Limit})", "(*Records, error)", "<code>Next</code>, <code>Decode</code>, <code>JSON</code>, <code>Err</code>, <code>Close</code>"],
      ["m.Clash(tests, name)", "(ClashReport, error)", "Clash detection: <code>tests</code> as in <a href=\"cli.html#clash\">ifcnext clash</a>; <code>\"\"</code> for no name"],
      ["ifcnext.Clash(models, tests)", "(ClashReport, error)", "Several files checked together; <code>models</code> are paths or <code>{path, name}</code>"],
      ["m.Convert(output, options)", "(ConvertReport, error)", "Convert to a file: tables, a P6 schedule or 3D, the format from the extension; options as in <a href=\"convert.html\">Convert</a>"],
      ["m.ConvertBytes(format, options)", "([]byte, ConvertReport, error)", "Convert in memory (every format but obj and duckdb)"],
      ["ifcnext.Convert(path, output, options)", "(ConvertReport, error)", "Convert a file without keeping it open; <code>ifcnext.ConvertFormats()</code> lists the formats"],
      ["m.Validate(rules, options)", "(ValidationReport, error)", "Check the data against rules (formulas, rule objects, a rule set, rule text or an IDS file); options as in <a href=\"validate.html\">Validate</a>"],
      ["m.Evaluate(formula, q)", "([]FormulaValue, error)", "A formula's value on each element (<code>q</code>: Types, Where, Limit)"],
      ["ifcnext.Validate(path, rules, options)", "(ValidationReport, error)", "Validate a file without keeping it open; <code>ifcnext.CheckFormula(formula)</code> compiles a formula"],
      ["m.Call(op, args, &amp;out), m.Stream(op, args, nil)", "error, (*Records, error)", "Any operation; <code>out</code> is decoded with encoding/json"],
      ["ifcnext.Call(op, args, &amp;out)", "error", "Stateless operations such as <code>version</code>"],
      ["*ifcnext.Error", "error", "<code>.Code</code>, <code>.Message</code>"],
    ],
    stream: "Loop with <code>for it.Next()</code>, then check <code>it.Err()</code>. <code>defer it.Close()</code> releases the stream if you stop early. A <code>Records</code> value must stay on one goroutine; separate models can be used from separate goroutines.",
    errors: "Errors are <code>*ifcnext.Error</code> values; use <code>errors.As(err, &amp;e)</code> to read <code>e.Code</code>.",
  },
  {
    slug: "swift", name: "Swift", hl: "swift", tested: false,
    file: "bindings/swift/Sources/Example/main.swift", out: "bindings/example_output.txt",
    mechanism: "SwiftPM system library target over <code>ifcnext.h</code>",
    needs: "Swift 5.9+ (macOS, Linux, Windows)",
    binding: "bindings/swift (package with the <code>Ifcnext</code> library product)",
    lead: "Use ifcnext from Swift: errors are thrown and records come as a sequence you can loop over.",
    install: `<p>SwiftPM cannot take a package from a subfolder of a repository, so download the release's source
(${c(`git clone --depth 1 --branch v${VER} https://github.com/chuongmep/ifc-next`)}, or the source archive on
${RELEASES}) and add ${c("bindings/swift")} as a local dependency in ${c("Package.swift")}:</p>
${code("swift", `.package(path: "../ifc-next/bindings/swift"),
// target dependency:
.product(name: "Ifcnext", package: "swift")`)}`,
    load: LINKED(` Pass the folder to the linker with ${c("-Xlinker -L<dir>")}.`),
    run: shell(
      `# ifcnext-c-${VER}-win-x64.zip unzipped to C:\\ifcnext-c
$env:PATH = "C:\\ifcnext-c\\lib;$env:PATH"
swift run -Xlinker -LC:\\ifcnext-c\\lib Example C:\\models\\model.ifc`,
      `# ifcnext-c-${VER}-<platform>.zip unzipped to ~/ifcnext-c
export LD_LIBRARY_PATH=$HOME/ifcnext-c/lib      # DYLD_LIBRARY_PATH on macOS
swift run -Xlinker -L$HOME/ifcnext-c/lib Example ./model.ifc`),
    runRepo: shell(
      `cd bindings\\swift
swift run -Xlinker -LC:\\ifc-next\\target\\release Example C:\\models\\model.ifc`,
      `cd bindings/swift
export LD_LIBRARY_PATH=$PWD/../../target/release      # DYLD_LIBRARY_PATH on macOS
swift run -Xlinker -L$PWD/../../target/release Example ./model.ifc`),
    api: [
      ["try Model(path:)", "Model", "Call <code>close()</code> (or <code>defer</code>)"],
      ["try m.info()", "[String: Any]", ""],
      ["try m.count(types:, where:)", "Int", ""],
      ["try m.get([ids])", "[Any]", ""],
      ["try m.elements(types:, where:, select:, limit:)", "Records", "<code>Sequence</code> of <code>Result&lt;Any, Error&gt;</code>"],
      ["try m.clash(tests:name:)", "ClashReport", "Clash detection: <code>tests</code> as in <a href=\"cli.html#clash\">ifcnext clash</a>"],
      ["try clash(models:tests:)", "ClashReport", "Several files checked together; <code>models</code> are paths or <code>{path, name}</code>"],
      ["try m.convert(output, options:)", "ConvertReport", "Convert to a file: tables, a P6 schedule or 3D, the format from the extension; options as in <a href=\"convert.html\">Convert</a>"],
      ["try m.convertBytes(format, options:)", "(data: Data, report: ConvertReport)", "Convert in memory (every format but obj and duckdb)"],
      ["try convert(path:output:options:)", "ConvertReport", "Convert a file without keeping it open; <code>convertFormats()</code> lists the formats"],
      ["try m.validate(_:options:)", "ValidationReport", "Check the data against rules (formulas, rule objects, a rule set, rule text or an IDS file); options as in <a href=\"validate.html\">Validate</a>"],
      ["try m.evaluate(_:types:where:limit:)", "[FormulaValue]", "A formula's value on each element"],
      ["try validate(path:rules:options:)", "ValidationReport", "Validate a file without keeping it open; <code>checkFormula(_:)</code> compiles a formula"],
      ["try m.call(op, args), try m.stream(op, args)", "Any?, Records", "Any operation"],
      ["try call(op, args)", "Any?", "Stateless operations such as <code>version</code>"],
      ["IfcError", "Error", "<code>.code</code>, <code>.message</code>"],
    ],
    stream: "Each item of <code>Records</code> is a <code>Result</code>, so an error in the middle of a stream surfaces on that item (<code>try item.get()</code>). The stream closes at its end or when <code>Records</code> is released.",
    errors: "Functions <code>throw</code> <code>IfcError</code>; catch it with <code>catch let e as IfcError</code> and read <code>e.code</code>.",
  },
  {
    slug: "ruby", name: "Ruby", hl: "rb", tested: false,
    file: "bindings/ruby/example.rb", out: "bindings/example_output.txt",
    mechanism: "Fiddle (standard library)",
    needs: "Ruby 3.1+, no gems",
    binding: "bindings/ruby/ifcnext.rb",
    lead: "Install with <code>gem install ifcnext</code>. Blocks close models for you and records work like any Enumerable.",
    install: `<p>Copy ${c("bindings/ruby/ifcnext.rb")} into your project and ${c("require_relative \"ifcnext\"")}.</p>`,
    load: LOOKUP,
    run: shell(
      `$env:IFCNEXT_LIB = "C:\\ifc-next\\target\\release\\ifcnext.dll"
ruby bindings\\ruby\\example.rb C:\\models\\model.ifc`,
      `export IFCNEXT_LIB=$PWD/target/release/libifcnext.so
ruby bindings/ruby/example.rb ./model.ifc`),
    api: [
      ["Ifcnext.open(path) { |m| }", "Model", "With a block, closes the model afterwards"],
      ["m.info", "Hash", ""],
      ["m.count(types:, where:)", "Integer", ""],
      ["m.elements(types:, where:, select:, limit:)", "Enumerable of Hash", "Lazy"],
      ["m.clash(tests, name: nil)", "Hash", "Clash detection: <code>tests</code> as in <a href=\"cli.html#clash\">ifcnext clash</a>"],
      ["Ifcnext.clash(models, tests)", "Hash", "Several files checked together; <code>models</code> are paths or <code>{path, name}</code>"],
      ["m.convert(output, **options)", "Hash", "Convert to a file: tables, a P6 schedule or 3D, the format from the extension; options as in <a href=\"convert.html\">Convert</a>"],
      ["m.convert_bytes(format, **options)", "[String, Hash]", "Convert in memory (every format but obj and duckdb)"],
      ["Ifcnext.convert(path, output, **options)", "Hash", "Convert a file without keeping it open; <code>Ifcnext.convert_formats</code> lists the formats"],
      ["m.validate(rules, **options)", "Hash", "Check the data against rules (formulas, rule objects, a rule set, rule text or an IDS file); options as in <a href=\"validate.html\">Validate</a>"],
      ["m.evaluate(formula, types:, where:, limit:)", "Array", "A formula's value on each element"],
      ["Ifcnext.validate(path, rules, **options)", "Hash", "Validate a file without keeping it open; <code>Ifcnext.check_formula(formula)</code> compiles a formula"],
      ["m.call(op, **args), m.stream(op, **args)", "Object, Enumerable", "Any operation"],
      ["Ifcnext.call(op, **args)", "Object", "Stateless operations such as <code>version</code>"],
      ["Ifcnext::Error", "StandardError", "<code>#code</code>, <code>#detail</code>"],
    ],
    stream: "<code>elements</code> is a lazy Enumerable: <code>each</code>, <code>lazy.select</code>, <code>first(10)</code> all read only what they need. The block form of <code>open</code> closes the model.",
    errors: "Failures raise <code>Ifcnext::Error</code> with <code>#code</code>; request errors raise when the stream is created.",
  },
  {
    slug: "php", name: "PHP", hl: "php", tested: false,
    file: "bindings/php/example.php", out: "bindings/example_output.txt",
    mechanism: "FFI extension",
    needs: "PHP 8.1+ with <code>ffi</code> enabled",
    binding: "bindings/php/Ifcnext.php",
    lead: "Use ifcnext from PHP 8.1+: named arguments, records from a generator and errors as exceptions.",
    install: `<p>Copy ${c("bindings/php/Ifcnext.php")} into your project and ${c("require")} it. Enable FFI in ${c("php.ini")}
(${c("ffi.enable=1")}, or ${c("preload")} for web servers) or per run with ${c("php -d ffi.enable=1")}.</p>`,
    load: LOOKUP,
    run: shell(
      `$env:IFCNEXT_LIB = "C:\\ifc-next\\target\\release\\ifcnext.dll"
php -d ffi.enable=1 bindings\\php\\example.php C:\\models\\model.ifc`,
      `export IFCNEXT_LIB=$PWD/target/release/libifcnext.so
php -d ffi.enable=1 bindings/php/example.php ./model.ifc`),
    api: [
      ["Model::open($path)", "Model", "Call <code>close()</code> (also done by the destructor)"],
      ["$m-&gt;info()", "array", ""],
      ["$m-&gt;count(types:, where:)", "int", ""],
      ["$m-&gt;elements(types:, where:, select:, limit:)", "Records", "<code>foreach</code>-able, yields arrays"],
      ["$m-&gt;clash($tests, $name = null)", "array (ClashReport)", "Clash detection: <code>tests</code> as in <a href=\"cli.html#clash\">ifcnext clash</a>"],
      ["Ifcnext\\clash($models, $tests)", "array (ClashReport)", "Several files checked together; <code>models</code> are paths or <code>{path, name}</code>"],
      ["$m-&gt;convert($output, $options = [])", "array (ConvertReport)", "Convert to a file: tables, a P6 schedule or 3D, the format from the extension; options as in <a href=\"convert.html\">Convert</a>"],
      ["$m-&gt;convertBytes($format, $options = [])", "[string, array]", "Convert in memory (every format but obj and duckdb)"],
      ["Ifcnext\\convert($path, $output, $options = [])", "array (ConvertReport)", "Convert a file without keeping it open; <code>Ifcnext\\convertFormats()</code> lists the formats"],
      ["$m-&gt;validate($rules, $options = [])", "array (ValidationReport)", "Check the data against rules (formulas, rule objects, a rule set, rule text or an IDS file); options as in <a href=\"validate.html\">Validate</a>"],
      ["$m-&gt;evaluate($formula, $types, $where, $limit)", "array", "A formula's value on each element"],
      ["Ifcnext\\validate($path, $rules, $options = [])", "array (ValidationReport)", "Validate a file without keeping it open; <code>Ifcnext\\checkFormula($formula)</code> compiles a formula"],
      ["$m-&gt;call($op, $args), $m-&gt;stream($op, $args)", "mixed, Records", "Any operation"],
      ["Ifcnext\\call($op, $args)", "mixed", "Stateless operations such as <code>version</code>"],
      ["Ifcnext\\IfcException", "RuntimeException", "<code>-&gt;errorCode</code>, <code>-&gt;detail</code>"],
    ],
    stream: "<code>Records</code> is a generator: records are read as <code>foreach</code> asks for them, and the stream closes at the end or on error.",
    errors: "Failures throw <code>Ifcnext\\IfcException</code>; the code is <code>-&gt;errorCode</code> (PHP reserves <code>getCode()</code> for integers).",
  },
];

// Page ------------------------------------------------------------------------------------

// The spatial tree section of each SDK page: [call, returns, code].
const TREE = {
  python: ["m.tree()", "list[TreeNode] (dicts)", `def show(node, depth=0):
    print("  " * depth + node["type"], node["name"])
    for child in node["children"]:
        show(child, depth + 1)

for root in m.tree():
    show(root)`],
  javascript: ["m.tree()", "TreeNode[]", `function show(node, depth = 0) {
  console.log("  ".repeat(depth) + node.type, node.name);
  for (const child of node.children) show(child, depth + 1);
}

for (const root of m.tree()) show(root);`],
  csharp: ["m.Tree()", "IReadOnlyList&lt;TreeNode&gt;", `void Show(TreeNode node, int depth = 0)
{
    Console.WriteLine($"{new string(' ', depth * 2)}{node.Type} {node.Name}");
    foreach (var child in node.Children) Show(child, depth + 1);
}

foreach (var root in m.Tree()) Show(root);`],
  java: ["m.tree()", "List&lt;Ifcnext.TreeNode&gt;", `static void show(Ifcnext.TreeNode node, int depth) {
    System.out.println("  ".repeat(depth) + node.type() + " " + node.name());
    for (Ifcnext.TreeNode child : node.children()) show(child, depth + 1);
}

for (Ifcnext.TreeNode root : m.tree()) show(root, 0);`],
  kotlin: ["m.tree()", "List&lt;TreeNode&gt;", `fun show(node: TreeNode, depth: Int = 0) {
    println("  ".repeat(depth) + "\${node.type} \${node.name}")
    node.children.forEach { show(it, depth + 1) }
}

m.tree().forEach { show(it) }`],
  go: ["m.Tree()", "([]TreeNode, error)", `var show func(n ifcnext.TreeNode, depth int)
show = func(n ifcnext.TreeNode, depth int) {
	fmt.Println(strings.Repeat("  ", depth)+n.Type, n.Name)
	for _, c := range n.Children {
		show(c, depth+1)
	}
}

roots, err := m.Tree()
if err != nil {
	return err
}
for _, r := range roots {
	show(r, 0)
}`],
  swift: ["try m.tree()", "[TreeNode]", `func show(_ node: TreeNode, _ depth: Int = 0) {
    print(String(repeating: "  ", count: depth) + "\\(node.type) \\(node.name)")
    node.children.forEach { show($0, depth + 1) }
}

try m.tree().forEach { show($0) }`],
  ruby: ["m.tree", "Array&lt;Hash&gt;", `def show(node, depth = 0)
  puts "#{"  " * depth}#{node["type"]} #{node["name"]}"
  node["children"].each { |child| show(child, depth + 1) }
end

m.tree.each { |root| show(root) }`],
  php: ["$m->tree()", "list&lt;array&gt;", `function show(array $node, int $depth = 0): void
{
    echo str_repeat('  ', $depth), $node['type'], ' ', $node['name'], "\\n";
    foreach ($node['children'] as $child) show($child, $depth + 1);
}

foreach ($m->tree() as $root) show($root);`],
  cpp: ["m.tree()", "std::vector&lt;TreeNode&gt;", `void show(const ifcnext::TreeNode& node, int depth = 0) {
    std::cout << std::string(depth * 2, ' ') << node.type() << ' ' << node.name() << '\\n';
    for (const auto& child : node.children()) show(child, depth + 1);
}

for (const auto& root : m.tree()) show(root);`],
  rust: ["m.tree()", "Vec&lt;meta::Node&gt;", `fn show(node: &ifcnext::meta::Node, depth: usize) {
    println!("{}{} {}", "  ".repeat(depth), node.ty, node.name);
    for child in &node.children {
        show(child, depth + 1);
    }
}

for root in m.tree() {
    show(&root, 0);
}`],
  c: ["ifcnext_call(m, \"{\\\"op\\\":\\\"tree\\\"}\", …)", "JSON text", `ifcnext_bytes json, bin;
if (ifcnext_call(m, "{\\"op\\":\\"tree\\"}", NULL, 0, &json, &bin) == IFCNEXT_OK)
    printf("%.*s\\n", (int)json.len, (const char *)json.ptr);
/* [{"id":1,"type":"IFCPROJECT","name":"…","guid":"…","children":[…]}] */
ifcnext_free(json);
ifcnext_free(bin);`],
};
// Property values with and without their units, per SDK: [snippet file, call, returns]. The code is in
// site/tools/snippets/units/<file>; output.txt is what it prints for wall_opening.ifc (<slug>.out if different).
const UNITS = {
  python: ["python.py", "m.units(fields)", "UnitsResult (dict)"],
  javascript: ["javascript.js", "m.units(fields)", "UnitsResult"],
  csharp: ["csharp.cs", "m.Units(fields)", "UnitsResult"],
  java: ["java.java", "m.units(fields)", "Ifcnext.UnitsResult"],
  kotlin: ["kotlin.kt", "m.units(fields)", "UnitsResult"],
  go: ["go.go", "m.Units(fields)", "(UnitsResult, error)"],
  swift: ["swift.swift", "try m.units(fields)", "UnitsResult"],
  ruby: ["ruby.rb", "m.units(fields)", "Hash"],
  php: ["php.php", "$m->units($fields)", "array"],
  cpp: ["cpp.cpp", "m.units(fields)", "UnitsResult"],
  rust: ["rust.rs", "ifcnext::meta::field_units(&m, &units, &fields)", "Vec&lt;(String, String)&gt;"],
  c: ["c.c", "{\"op\":\"units\",\"fields\":[…]}", "JSON text"],
};
const unitsSection = (l) => {
  const [file, call] = UNITS[l.slug];
  const dir = "site/tools/snippets/units/";
  const out = existsSync(join(repo, dir + l.slug + ".out")) ? dir + l.slug + ".out" : dir + "output.txt";
  const project = l.slug === "rust"
    ? `${c("ifcnext::units::Units::of(&m)")} gives the project's units.`
    : "Without fields it gives only the project's units.";
  return `
<h3 id="units">Property values, with and without units</h3>
<p>Property and quantity values come back as plain values: numbers in the file's own units, text and booleans. Select
${c("props")} for every property set of an element, or one field as ${c("Pset.Property")}. To show a number with its
unit, ask ${c(call)}: it gives the unit of each field that has one (the unit named on the property, else the project's
unit for that kind of value). Text, booleans and counts have no unit. ${project}</p>
${code(l.hl, read(dir + file))}
<p>For the sample model it prints:</p>
<pre><code>${esc(read(out))}</code></pre>
<p>Values are not converted: a length in a model in millimetres is in millimetres. See
<a href="querying.html#units">Values and units</a> for how filters compare values.</p>`;
};

// Clash detection section of each SDK page. The code is in site/tools/snippets/clash/<slug>.<ext>
// (plain files, so nothing is escaped); output.txt is what every SDK but C prints for clash.ifc.
// [call on one model, call on several files].
const CLASH = {
  python: ["python.py", "m.clash(tests)", "ifcnext.clash(models, tests)"],
  javascript: ["javascript.js", "m.clash(tests)", "ifcnext.clash(models, tests)"],
  csharp: ["csharp.cs", "m.Clash(tests)", "Ifc.Clash(models, tests)"],
  java: ["java.java", "m.clash(tests)", "Ifcnext.clash(models, tests)"],
  kotlin: ["kotlin.kt", "m.clash(tests)", "IfcModel.clash(models, tests)"],
  go: ["go.go", "m.Clash(tests, \"\")", "ifcnext.Clash(models, tests)"],
  swift: ["swift.swift", "try m.clash(tests:)", "try clash(models:tests:)"],
  ruby: ["ruby.rb", "m.clash(tests)", "Ifcnext.clash(models, tests)"],
  php: ["php.php", "$m->clash($tests)", "Ifcnext\\clash($models, $tests)"],
  cpp: ["cpp.cpp", "m.clash(tests_json)", "ifcnext::clash(models_json, tests_json)"],
  rust: ["rust.rs", "ifcnext::clash::run(&[(name, &m)], &tests)", "the same call with several (name, &model) pairs"],
  c: ["c.c", "{\"op\":\"clash\",\"tests\":[…]}", "{\"op\":\"clash\",\"models\":[…],\"tests\":[…]}"],
};
const clashSection = (l) => {
  const [file, one, many] = CLASH[l.slug];
  const snip = (f) => read(`site/tools/snippets/clash/${f}`);
  const how = l.slug === "c"
    ? `Send ${c(one)} to ${c("ifcnext_call")} on an open model to check its elements against each other`
    : `${c(one)} checks the elements of a model against each other`;
  return `<h2 id="clash">5. Clash detection</h2>
<p>${how}. Each test has a ${c("kind")}: ${c("hard")} (elements overlap), ${c("clearance")} (closer than
${c("tolerance")} metres) or ${c("duplicate")} (the same element twice). Its ${c("a")} and ${c("b")} pick the two sides
with ${c("types")} and ${c("where")}, as in queries; without ${c("b")}, every pair within ${c("a")} is checked.
${l.slug === "c" ? `The same call with a ${c("NULL")} handle and ${c(many)}` : l.slug === "rust" ? `${c("run")} with several ${c("(name, &model)")} pairs` : c(many)}
checks several files together, for example architecture against MEP.</p>
${code(l.hl, snip(file))}
${l.slug === "c" ? `<p>The comment is the reply for the sample model ${c("crates/ifcnext-core/tests/data/clash.ifc")}, shortened.</p>
` : `<p>For the sample model ${c("crates/ifcnext-core/tests/data/clash.ifc")} it prints:</p>
<pre><code>${esc(snip("output.txt"))}</code></pre>
`}<p>Distances are in metres whatever the file's units: negative is how deep the elements overlap, positive the gap
left. Each clash also has both elements' ${c("id")}, ${c("guid")}, ${c("type")} and ${c("storey")}, and a ${c("point")} and
${c("box")} to zoom to. Every test option is in the <a href="cli.html#clash">clash reference</a>.</p>`;
};

const treeSection = (l) => {
  const [call, , src] = TREE[l.slug];
  return `<h2 id="tree">4. Spatial tree</h2>
<p>${c(call.replace(/&lt;/g, "<").replace(/&gt;/g, ">"))} returns the model's structure as a tree: the project, then site,
building, storeys and spaces, then the elements in each. Every node has an ${c("id")}, its ${c("type")}, ${c("name")}
and ${c("guid")}, and its ${c("children")}. Use it to fill a tree view in an app or to walk a model storey by storey.</p>
${code(l.hl, src)}
<p>For the sample model it prints:</p>
<pre><code>IFCPROJECT Demo École
  IFCSITE Site
    IFCBUILDING Building
      IFCBUILDINGSTOREY Level 1
        IFCWALL Wall 'A'
        IFCSLAB Slab</code></pre>`;
};

function page(l) {
  const pkg = PKG[l.slug];
  const src = read(l.file);
  const out = read(l.out);
  const badge = l.tested ? "" : `<span class="badge wip">draft</span>`;
  const status = l.tested ? "" : `<div class="callout warn">
<strong>New SDK</strong>
The ${l.name} SDK is new and has had less use than the others. If something does not work,
<a href="https://github.com/chuongmep/ifc-next/issues/new/choose">open an issue</a>.
</div>`;
  return `<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>${l.name} SDK guide · ifcnext docs</title>
<meta name="description" content="Use ifcnext from ${l.name}: install, load the library, query elements, stream, handle errors. Complete example with expected output.">
<link rel="stylesheet" href="../assets/style.css">
<link rel="icon" href="../assets/logo.svg" type="image/svg+xml">
<meta property="og:title" content="${l.name} SDK guide · ifcnext docs">
<meta property="og:description" content="Use ifcnext from ${l.name}: install, load the library, query elements, stream, handle errors. Complete example with expected output.">
<meta property="og:type" content="website">
<meta property="og:image" content="https://ifcnext.org/assets/overview-social.png">
<meta property="og:image:width" content="2400">
<meta property="og:image:height" content="1260">
<meta name="twitter:card" content="summary_large_image">
</head>
<body class="docs" data-root="../" data-page="sdk-${l.slug}" data-updated="${UPDATED}">
<main>
<!-- Generated by site/tools/gen-sdk.mjs from ${l.file}: edit those, not this page. -->
<h1>${l.name} SDK guide ${badge}</h1>
<p class="lead">${l.lead}</p>
${status}

<h2>1. Install</h2>
${pkg ? pkg.install : `${l.install}
<h3>Where the library goes</h3>
${l.load}`}
<p>Requirements: ${l.needs}.</p>

<h2>2. Complete example</h2>
<p>The example opens a model, prints its schema, counts walls, streams wall and slab records, groups them by storey
and shows how an error arrives. The sections after it explain each part.</p>
<pre data-lang="${l.hl}" data-source="${l.file}"><code>${esc(src)}</code></pre>

<h3>Run it</h3>
${pkg && pkg.run ? pkg.run : l.run}
${l.runNote ? `<p>${l.runNote}</p>` : ""}

<h3>Expected output</h3>
<p>For the sample model ${c("crates/ifcnext-core/tests/data/wall_opening.ifc")}${l.outNote ? `. ${l.outNote}` : ""}</p>
<pre data-source="${l.out}"><code>${esc(out)}</code></pre>

<h2>3. Queries</h2>
<p>All languages share the query model of the <a href="querying.html">querying guide</a>:</p>
${table(["Argument", "Meaning", "Example value"], [
  [c("types"), "Exact IFC classes; list subtypes yourself (<a href=\"querying.html\">why</a>)", c("[\"IfcWall\", \"IfcSlab\"]")],
  [c("where"), "Filters, all must match (<a href=\"querying.html\">syntax</a>)", c("[\"storey=Level 1\", \"Pset_WallCommon.IsExternal=true\"]")],
  [c("select"), "Fields of each record (<code>id</code>, <code>type</code>, <code>name</code>, <code>storey</code>, <code>Pset.Prop</code>…)", c("[\"id\", \"name\", \"storey\"]")],
  [c("limit"), "Stop after N records", c("100")],
])}
<p>Operations without a typed helper go through the generic call with the operation name and its arguments as in the
<a href="c-abi.html">operation reference</a>. The example does this for ${c("group")}. New operations added to the
library work right away, without updating the binding.</p>${unitsSection(l)}

${treeSection(l)}

${clashSection(l)}

<h2>6. Streaming and cleanup</h2>
<p>${l.stream}</p>
<p>Open a model once and reuse it: with a saved index (${c("ifcnext index model.ifc")}) opening takes milliseconds even
for very large files (see <a href="large-models.html">large models</a>).</p>

<h2>7. Errors</h2>
<p>${l.errors}</p>
<p>Codes are the same in every language: ${c("bad_request")}, ${c("io")}, ${c("ifc")}, ${c("unknown_op")}, … See the
<a href="errors.html">error reference</a>.</p>
${logging(l)}

<h2>8. API reference</h2>
${table(["Call", "Returns", "Notes"], [...l.api, [esc(UNITS[l.slug][1]), UNITS[l.slug][2], "<a href=\"#units\">Property values and units</a>"], [TREE[l.slug][0], TREE[l.slug][1], "<a href=\"#tree\">Spatial tree</a>"]].map(([a, b, n]) => [`<code>${a}</code>`, b, n]))}
${l.extra || ""}

<h2 id="writing">9. Create IFC files</h2>
<p>The binding also writes IFC: a ${c("Writer")} with one method per building operation (storey, wall with doors and
windows, slab, space, column, beam, box, element, opening, pset) and a one-call ${c("create(path, ops)")}. The smoke
test of the binding writes a wall with a
door and a window plus a slab and reads it back. The ${l.name} code and the operation language are on
<a href="create-ifc.html">Create IFC files</a>.</p>

<h2 id="from-source">Working on ifcnext itself?</h2>
<p>Everything above uses the published packages. To change the engine or the binding, or to target a platform without
a prebuilt library, see <a href="build-from-source.html#${l.slug}">Build from source: ${l.name}</a>.</p>

<h2>Next steps</h2>
<div class="cards">
  <a class="card" href="querying.html"><h4>Querying elements</h4><p>Filters, fields and grouping in detail.</p></a>
  <a class="card" href="create-ifc.html"><h4>Create IFC files</h4><p>Walls, doors, windows, slabs and rooms.</p></a>
  <a class="card" href="c-abi.html"><h4>Operations</h4><p>Every operation and its arguments.</p></a>
  <a class="card" href="bindings.html"><h4>All SDKs</h4><p>Status of the 12 language bindings.</p></a>
</div>
</main>
<script src="../assets/search-index.js"></script>
<script src="../assets/app.js"></script>
</body>
</html>
`;
}

for (const l of L) {
  writeFileSync(join(site, `docs/sdk-${l.slug}.html`), page(l));
}

// Build from source: for contributors. Users install the packages (installation.html).
function buildPage() {
  const title = "Build from source";
  const desc = "For contributors: build the ifcnext command line and native library from the repository, and use each language binding from a checkout.";
  const lang = (l) => {
    if (l.slug === "rust") {
      return `<h2 id="rust">Rust</h2>
<p>Use the crate of the checkout instead of the one on crates.io:</p>
${code("toml", `[dependencies]
ifcnext = { path = "../ifc-next/crates/ifcnext" }`)}`;
    }
    return `<h2 id="${l.slug}">${l.name}</h2>
<p>Binding source: ${l.binding.includes("<") ? l.binding : c(l.binding)}. Build the native library first (above).</p>
<h3>Use the binding from the repository</h3>
${l.install}
<h3>How the library is found</h3>
${l.load}
<h3>Run the example from the repository</h3>
${l.runRepo || l.run}`;
  };
  return `<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>${title} · ifcnext docs</title>
<meta name="description" content="${desc}">
<link rel="stylesheet" href="../assets/style.css">
<link rel="icon" href="../assets/logo.svg" type="image/svg+xml">
<meta property="og:title" content="${title} · ifcnext docs">
<meta property="og:description" content="${desc}">
<meta property="og:type" content="website">
<meta property="og:image" content="https://ifcnext.org/assets/overview-social.png">
<meta property="og:image:width" content="2400">
<meta property="og:image:height" content="1260">
<meta name="twitter:card" content="summary_large_image">
</head>
<body class="docs" data-root="../" data-page="build-from-source" data-updated="${UPDATED}">
<main>
<!-- Generated by site/tools/gen-sdk.mjs: edit that, not this page. -->
<h1>${title}</h1>
<p class="lead">For contributors and for platforms without a prebuilt package: build the command line and the native
library from the repository, and use each language binding straight from a checkout.</p>

<div class="callout">
<strong>Just using ifcnext?</strong>
You do not need any of this. Install the command line or the package for your language as shown on
<a href="installation.html">Installation</a>: every package already contains the native library.
</div>

<h2 id="requirements">Requirements</h2>
${table(["Component", "Version", "Notes"], [
  ["Rust toolchain", "1.88 or newer", `Install with <a href="https://rustup.rs">rustup</a>. Stable channel.`],
  ["C compiler / linker", "Platform default", "MSVC Build Tools on Windows, <code>cc</code> on Linux, Xcode CLT on macOS. Rust needs one anyway."],
  ["Disk", "~1.5 GB", "For the <code>target/</code> build directory"],
  ["Everything else", "—", "No OpenCASCADE, CGAL, Boost or Python. No code generation step."],
])}

<h2 id="build">Build the command line and the native library</h2>
<div class="tabs">
<div class="panel" data-tab="Windows (PowerShell)">
${code("ps", `$ git clone https://github.com/chuongmep/ifc-next
$ cd ifc-next
$ cargo build --release
# CLI:     target\\release\\ifcnext.exe
# library: target\\release\\ifcnext.dll (+ ifcnext.dll.lib import library, ifcnext.lib static)`)}
</div>
<div class="panel" data-tab="Linux">
${code("sh", `$ git clone https://github.com/chuongmep/ifc-next
$ cd ifc-next
$ cargo build --release
# CLI:     target/release/ifcnext
# library: target/release/libifcnext.so (+ libifcnext.a static)`)}
</div>
<div class="panel" data-tab="macOS">
${code("sh", `$ git clone https://github.com/chuongmep/ifc-next
$ cd ifc-next
$ cargo build --release
# CLI:     target/release/ifcnext
# library: target/release/libifcnext.dylib (+ libifcnext.a static)`)}
</div>
</div>
<p>Only the command line: ${c("cargo build --release -p ifcnext-cli")}. Only the native library:
${c("cargo build --release -p ifcnext-ffi")}. For the last few percent on a machine you control, build for its CPU
(do not ship such a binary to other machines): ${c('RUSTFLAGS="-C target-cpu=native" cargo build --release')}.</p>

<h2 id="native-library">The native library</h2>
${BUILD_LIB}

<h2 id="tests">Run the tests</h2>
${code("sh", `$ cargo test --workspace                      # unit, integration, CLI and C ABI tests
$ cargo clippy --workspace --all-targets -- -D warnings
$ powershell -File bindings/test_all.ps1      # every binding whose toolchain is installed`)}
<p>${c("python packaging/build.py --natives-from-target")} builds every package for this machine, and
${c("python packaging/test_packages.py")} installs each one in a clean project. More on <a href="contributing.html">Contributing</a>.</p>

<h2 id="redistributing">Redistributing a build</h2>
<p>A binary or library you build includes ifcnext and the Rust crates it depends on. Ship it with
${c("COPYING")}, ${c("COPYING.LESSER")} and ${c("THIRD-PARTY-LICENSES.txt")} from the root of the repository, as every
official package does (see <a href="introduction.html#licence">Licence</a>).</p>

${L.map(lang).join("\n\n")}
</main>
<script src="../assets/search-index.js"></script>
<script src="../assets/app.js"></script>
</body>
</html>
`;
}
writeFileSync(join(site, "docs/build-from-source.html"), buildPage());
// the list used by app.js (sidebar) and bindings.html; printed for convenience
console.log(L.map((l) => `["sdk-${l.slug}", "${l.short || l.name}"${l.tested ? "" : ', "draft"'}],`).join("\n"));
console.log(`${L.length} pages written`);
