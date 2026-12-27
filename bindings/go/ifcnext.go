// Package ifcnext is the Go binding of the ifcnext C ABI (cgo).
//
//	go get github.com/chuongmep/ifc-next/bindings/go
//	import ifcnext "github.com/chuongmep/ifc-next/bindings/go"
//
//	m, err := ifcnext.Open("model.ifc")
//	defer m.Close()
//	n, _ := m.Count([]string{"IfcWall"}, nil)
//	it, _ := m.Elements(ifcnext.Query{Types: []string{"IfcWall"}})
//	for it.Next() {
//		e, _ := it.Element() // or it.Decode(&myStruct), it.JSON()
//		fmt.Println(e.ID, e.Name)
//	}
//	if it.Err() != nil { ... }
//
// Writing a file:
//
//	w, err := ifcnext.NewWriter("flat.ifc", ifcnext.WriterOptions{Units: "mm"})
//	w.Storey("Level 1", 0, nil)
//	w.Wall([]float64{0, 0}, []float64{6000, 0}, 200, 3000, ifcnext.WallOptions{
//		Openings: []ifcnext.WallOpening{{Offset: 1000, Width: 900, Height: 2100}}})
//	w.Slab(200, ifcnext.SlabOptions{Rect: []float64{0, 0, 6000, 4000}})
//	summary, err := w.Finish() // Close also finishes
//
// or in one call: ifcnext.Create("flat.ifc", []map[string]any{{"op": "storey", "name": "L1"}, ...}, nil).
//
// Clash detection (one model, or several files together):
//
//	r, err := m.Clash([]map[string]any{{"kind": "hard"}}, "")
//	r, err = ifcnext.Clash([]any{"arch.ifc", map[string]any{"path": "mep.ifc", "name": "mep"}},
//		[]map[string]any{{"kind": "clearance", "tolerance": 0.05}})
//	for _, c := range r.Tests[0].Clashes { fmt.Println(c.Key, c.Distance) }
//
// Conversion to tables, a schedule or 3D (the extension gives the format):
//
//	rep, err := m.Convert("model.xlsx", nil)
//	rep, err = m.Convert("walls.parquet", map[string]any{"types": []string{"IfcWall*"}})
//
// Options are typed structs (WallOptions, SlabOptions, ...; their Extra map adds
// any other request field) or plain map[string]any with the JSON field names.
//
// Editing a file (nothing is written until Save; no path = in place, atomically):
//
//	e, err := ifcnext.OpenEditor("flat.ifc")
//	defer e.Close()
//	e.SetProperty(slabID, "Pset_SlabCommon", "IsExternal", true)
//	e.SetAttribute(slabID, "Name", "Floor")
//	e.Delete(wallID)
//	e.Wall([]float64{0, 4}, []float64{5, 4}, 0.2, 3, ifcnext.WallOptions{ElementFields: ifcnext.ElementFields{Storey: "L1"}})
//	saved, err := e.Save("flat-edited.ifc", false)
//
// or in one call: ifcnext.Edit("flat.ifc", []map[string]any{{"op": "set_property", ...}}, "", false).
//
// Replies are typed structs (ElementResult, WriteSummary, ...); each keeps the
// reply JSON in Raw, and Get(key) reads any field of it.
//
// Build: the module carries the C header (ifcnext.h, a copy of
// crates/ifcnext-ffi/include/ifcnext.h) but not the native library. Take the library
// from your platform's C package of a release (ifcnext-c-<version>-<platform>.zip,
// lib/) or build it (cargo build --release -p ifcnext-ffi), then
//
//	CGO_LDFLAGS="-L<dir with the library>" go build
//
// and let the program find it at run time (LD_LIBRARY_PATH on Linux, DYLD_LIBRARY_PATH
// on macOS, PATH or next to the .exe on Windows). On Windows cgo needs MinGW gcc; it
// can link ifcnext.dll directly.
// Every feature is a JSON op: h.Call(op, args) / h.Stream(op, args).
package ifcnext

/*
#cgo CFLAGS: -I${SRCDIR}
#include <stdlib.h>
#include "ifcnext.h"
#cgo LDFLAGS: -lifcnext
*/
import "C"

import (
	"bytes"
	"encoding/json"
	"fmt"
	"io"
	"reflect"
	"runtime"
	"sync"
	"unsafe"
)

// ABIVersion is the C ABI version this binding expects (checked when the package loads).
const ABIVersion = 1

const (
	statusOK    = 0
	statusEnd   = 1
	statusPanic = -2
)

// Error is a failed operation; Code is the ABI error code (bad_request, io, ifc, ...).
type Error struct {
	// Code is the machine-readable error code: bad_request, io, ifc, exists, closed, ...
	Code string `json:"code"`
	// Message is the human-readable description.
	Message string `json:"message"`
}

// Error returns "code: message".
func (e *Error) Error() string { return e.Code + ": " + e.Message }

func init() {
	if v := C.ifcnext_abi_version(); v != ABIVersion {
		panic(fmt.Sprintf("ifcnext ABI %d loaded, binding expects %d", v, ABIVersion))
	}
}

// take copies a returned buffer into Go memory and frees it (always, even when it is too
// large for a Go slice on this platform: that is an error, not a leak).
func take(b C.ifcnext_bytes) ([]byte, error) {
	defer C.ifcnext_free(b)
	if b.ptr == nil || b.len == 0 {
		return nil, nil
	}
	n := uint64(b.len)
	if n > uint64(^uint(0)>>1) {
		return nil, &Error{"too_large", fmt.Sprintf("reply of %d bytes does not fit in a Go slice on this platform", n)}
	}
	out := make([]byte, int(n))
	copy(out, unsafe.Slice((*byte)(unsafe.Pointer(b.ptr)), int(n)))
	return out, nil
}

// take2 takes a JSON and a binary buffer; both are always freed.
func take2(j, b C.ifcnext_bytes) ([]byte, []byte, error) {
	js, err1 := take(j)
	bin, err2 := take(b)
	if err1 != nil {
		return nil, nil, err1
	}
	return js, bin, err2
}

func check(st C.int32_t, js []byte) error {
	if st >= 0 {
		return nil
	}
	var doc struct {
		Error *Error `json:"error"`
	}
	if json.Unmarshal(js, &doc) == nil && doc.Error != nil {
		return doc.Error
	}
	code := "error"
	if st == statusPanic {
		code = "panic"
	}
	return &Error{Code: code, Message: fmt.Sprintf("status %d", int(st))}
}

func request(op string, args map[string]any) (*C.char, error) {
	r := map[string]any{"op": op}
	for k, v := range args {
		r[k] = v
	}
	b, err := json.Marshal(r)
	if err != nil {
		return nil, err
	}
	return C.CString(string(b)), nil
}

func input(data []byte) (*C.uint8_t, C.size_t, func()) {
	if len(data) == 0 {
		return nil, 0, func() {}
	}
	p := C.CBytes(data)
	return (*C.uint8_t)(p), C.size_t(len(data)), func() { C.free(p) }
}

// live guards a native pointer shared by goroutines (the model of .NET's
// SafeHandle): each call holds it between acquire and release; close only
// marks it closed, and the native release runs when the last call in flight
// returns, so Close on one goroutine never frees an object under a call on
// another. After close, acquire reports false (an Error with code "closed").
type live struct {
	mu     sync.Mutex
	busy   int
	closed bool
	free   func()
}

func (l *live) acquire() bool {
	l.mu.Lock()
	defer l.mu.Unlock()
	if l.closed {
		return false
	}
	l.busy++
	return true
}

func (l *live) release() {
	l.mu.Lock()
	l.busy--
	var f func()
	if l.closed && l.busy == 0 {
		f, l.free = l.free, nil
	}
	l.mu.Unlock()
	if f != nil {
		f()
	}
}

func (l *live) close() {
	l.mu.Lock()
	if l.closed {
		l.mu.Unlock()
		return
	}
	l.closed = true
	var f func()
	if l.busy == 0 {
		f, l.free = l.free, nil
	}
	l.mu.Unlock()
	if f != nil {
		f()
	}
}

func (l *live) isClosed() bool {
	l.mu.Lock()
	defer l.mu.Unlock()
	return l.closed
}

// Handle is any ABI object (model, writer, ...). Its methods may be called from
// several goroutines, and Close may run while other calls are in flight.
type Handle struct {
	h    *C.ifcnext_handle
	live live
	// Description is the JSON the object returned when it was opened.
	Description json.RawMessage
}

func errClosed(what string) error { return &Error{"closed", what + " is closed"} }

func newHandle(op string, args map[string]any) (*Handle, error) {
	req, err := request(op, args)
	if err != nil {
		return nil, err
	}
	defer C.free(unsafe.Pointer(req))
	var h *C.ifcnext_handle
	var j C.ifcnext_bytes
	st := C.ifcnext_new(req, &h, &j)
	js, terr := take(j)
	if err := check(st, js); err != nil {
		return nil, err
	}
	if terr != nil {
		if h != nil {
			C.ifcnext_close(h)
		}
		return nil, terr
	}
	hd := &Handle{h: h, Description: js}
	hd.live.free = func() { C.ifcnext_close(h) }
	runtime.SetFinalizer(hd, (*Handle).Close)
	return hd, nil
}

// CallRaw runs one operation; returns the JSON and the binary side buffer.
func (h *Handle) CallRaw(op string, args map[string]any, data []byte) (json.RawMessage, []byte, error) {
	var hp *C.ifcnext_handle
	if h != nil {
		if !h.live.acquire() {
			return nil, nil, errClosed("handle")
		}
		defer h.live.release()
		hp = h.h
	}
	req, err := request(op, args)
	if err != nil {
		return nil, nil, err
	}
	defer C.free(unsafe.Pointer(req))
	p, n, free := input(data)
	defer free()
	var j, b C.ifcnext_bytes
	st := C.ifcnext_call(hp, req, p, n, &j, &b)
	runtime.KeepAlive(h) // the finalizer must not close h.h while the call runs
	js, bin, terr := take2(j, b)
	if terr != nil {
		return nil, nil, terr
	}
	return js, bin, check(st, js)
}

// Call runs one operation and decodes its JSON into out (may be nil).
func (h *Handle) Call(op string, args map[string]any, out any) error {
	js, _, err := h.CallRaw(op, args, nil)
	if err != nil || out == nil {
		return err
	}
	return json.Unmarshal(js, out)
}

// Stream starts a streaming operation. Errors in the request are returned here.
func (h *Handle) Stream(op string, args map[string]any, data []byte) (*Records, error) {
	if !h.live.acquire() {
		return nil, errClosed("handle")
	}
	defer h.live.release()
	req, err := request(op, args)
	if err != nil {
		return nil, err
	}
	defer C.free(unsafe.Pointer(req))
	p, n, free := input(data)
	defer free()
	var s *C.struct_ifcnext_stream
	var j C.ifcnext_bytes
	st := C.ifcnext_stream(h.h, req, p, n, &s, &j)
	runtime.KeepAlive(h) // the finalizer must not close h.h while the call runs
	js, terr := take(j)
	if err := check(st, js); err != nil {
		return nil, err
	}
	if terr != nil {
		C.ifcnext_stream_close(s)
		return nil, terr
	}
	r := &Records{s: s}
	r.live.free = func() { C.ifcnext_stream_close(s) }
	runtime.SetFinalizer(r, (*Records).Close)
	return r, nil
}

// Close releases the object (open streams keep it alive on their own); safe to
// call twice, and while other goroutines are in a call (the last one frees it).
func (h *Handle) Close() error {
	h.live.close()
	return nil
}

// Records iterates a stream: for it.Next() { it.JSON() }; then check it.Err().
// One goroutine iterates; Close may be called from another (Next then returns false).
type Records struct {
	s        *C.struct_ifcnext_stream
	live     live
	cur, bin []byte
	err      error
}

// Next advances to the next record; false at the end or on an error (see Err).
func (r *Records) Next() bool {
	if !r.live.acquire() {
		return false
	}
	var j, b C.ifcnext_bytes
	st := C.ifcnext_next(r.s, &j, &b)
	r.live.release()
	runtime.KeepAlive(r) // the finalizer must not close r.s while the call runs
	var terr error
	r.cur, r.bin, terr = take2(j, b)
	if terr != nil {
		r.err = terr
		r.Close()
		return false
	}
	if st == statusEnd {
		r.Close()
		return false
	}
	if err := check(st, r.cur); err != nil {
		r.err = err
		r.Close()
		return false
	}
	return true
}

// JSON returns the current record's JSON.
func (r *Records) JSON() json.RawMessage { return r.cur }

// Bin returns the current record's binary side buffer (nil for most streams).
func (r *Records) Bin() []byte { return r.bin }

// Decode decodes the current record's JSON into v.
func (r *Records) Decode(v any) error { return json.Unmarshal(r.cur, v) }

// Err returns the error that ended the stream, or nil.
func (r *Records) Err() error { return r.err }

// Element decodes the current record of an "elements" stream (Model.Elements).
func (r *Records) Element() (ElementRecord, error) {
	e := ElementRecord{Reply: Reply{Raw: r.cur}}
	err := json.Unmarshal(r.cur, &e)
	return e, err
}

// Entity decodes the current record of an "entities" stream (Model.Entities).
func (r *Records) Entity() (Entity, error) {
	var e Entity
	err := json.Unmarshal(r.cur, &e)
	return e, err
}

// Close releases the stream early; safe to call twice, and from another goroutine.
func (r *Records) Close() error {
	r.live.close()
	return nil
}

// ------------------------------------------------------------------ replies

// Reply holds the raw JSON of a typed reply. It is embedded in the reply
// types of Writer and Editor operations; it is set on the top-level reply only
// (not on nested values such as CreateResult.Summary).
type Reply struct {
	// Raw is the reply JSON as received.
	Raw json.RawMessage `json:"-"`
}

// Get returns one field of the raw reply by its JSON name (numbers are
// float64, objects map[string]any), or nil when absent.
func (r Reply) Get(key string) any {
	var m map[string]any
	if json.Unmarshal(r.Raw, &m) != nil {
		return nil
	}
	return m[key]
}

func (r *Reply) setRaw(js json.RawMessage) { r.Raw = js }

type rawSetter interface{ setRaw(json.RawMessage) }

// decodeReply stores js in out's Raw and decodes it into out, unless err is set.
func decodeReply(js json.RawMessage, err error, out rawSetter) error {
	if err != nil {
		return err
	}
	out.setRaw(js)
	if len(js) == 0 {
		return nil
	}
	return json.Unmarshal(js, out)
}

// ModelInfo is the reply of Model.Info: schema and entity statistics.
type ModelInfo struct {
	// Schema is "IFC2X3", "IFC4", "IFC4X3", ...
	Schema string `json:"schema"`
	// Entities is the number of entities (STEP instances).
	Entities int64 `json:"entities"`
	// Bytes is the file size in bytes.
	Bytes int64 `json:"bytes"`
	// Duplicates is the number of duplicate entity ids found in the file (0 for a valid file).
	Duplicates int64 `json:"duplicates"`
	// Types is the entity count per IFC type, upper-case (e.g. "IFCWALL").
	Types map[string]int64 `json:"types"`
}

// Info is the former name of ModelInfo.
type Info = ModelInfo

// Entity is a raw STEP entity: id, type and attribute values (references are strings like "#12").
type Entity struct {
	// ID is the STEP id (#12 is 12).
	ID uint64 `json:"id"`
	// Type is the IFC type, upper-case (e.g. "IFCWALL").
	Type string `json:"type"`
	// Args are the attribute values in schema order; references are strings like "#12".
	Args []json.RawMessage `json:"args"`
}

// EntityRecord is another name of Entity (the name used by the other SDKs).
type EntityRecord = Entity

// ElementRecord is one element from Model.Elements (decode it with
// Records.Element). Fields that were not selected, or have no value, are zero.
type ElementRecord struct {
	// ID is the STEP id.
	ID int64 `json:"id"`
	// GUID is the IFC GlobalId (22 characters).
	GUID string `json:"guid"`
	// Type is the IFC type, upper-case (e.g. "IFCWALL").
	Type string `json:"type"`
	// Name is the element's Name.
	Name string `json:"name"`
	// Storey is the storey the element is on.
	Storey string `json:"storey"`
	// Container is the spatial element that directly contains it (storey, space, ...).
	Container string `json:"container"`
	// Props holds property and quantity sets: set name -> property name -> value
	// (nil when "props" was not selected).
	Props map[string]map[string]any `json:"props"`
	Reply
}

// Property returns one property from Props, e.g. Property("Pset_WallCommon",
// "IsExternal"); nil when absent.
func (e ElementRecord) Property(pset, name string) any { return e.Props[pset][name] }

// Value returns any returned field by its name, e.g. a selected
// "Pset_WallCommon.IsExternal"; nil when absent.
func (e ElementRecord) Value(field string) any { return e.Get(field) }

// TreeNode is one node of Model.Tree: a project, site, building, storey, space or element.
type TreeNode struct {
	// ID is the STEP id (#12 is 12).
	ID int64 `json:"id"`
	// Type is the IFC type, upper-case (e.g. "IFCBUILDINGSTOREY").
	Type string `json:"type"`
	// Name is the Name attribute ("" when unset).
	Name string `json:"name"`
	// GUID is the IFC GlobalId ("" when absent).
	GUID string `json:"guid"`
	// Children holds what the node aggregates, nests or contains, sorted by id.
	Children []TreeNode `json:"children"`
}

// GroupResult is the reply of Model.Group.
type GroupResult struct {
	// By lists the grouping fields.
	By []string `json:"by"`
	// Sum lists the summed properties, in the order of GroupRow.Sums.
	Sum []string `json:"sum"`
	// Rows holds one row per group.
	Rows []GroupRow `json:"rows"`
}

// GroupRow is one group of a GroupResult.
type GroupRow struct {
	// Keys are the group's values of the GroupResult.By fields ("" when an element has none).
	Keys []string `json:"keys"`
	// Count is the number of elements in the group.
	Count int64 `json:"count"`
	// Sums are the sums of the GroupResult.Sum properties.
	Sums []float64 `json:"sums"`
}

// ConvertReport is the reply of Model.Convert, Model.ConvertBytes and Convert.
type ConvertReport struct {
	// Format is the format written (csv, xlsx, sqlite, parquet, glb, ...).
	Format string `json:"format"`
	// Files lists the files written, main file first (empty for Model.ConvertBytes).
	Files []string `json:"files"`
	// Bytes is the size of everything written.
	Bytes int64 `json:"bytes"`
	// Tables lists the tables written (data and schedule formats).
	Tables []ConvertTable `json:"tables"`
	// Geometry is what a 3D format wrote (nil for the others).
	Geometry *ConvertGeometry `json:"geometry,omitempty"`
	// Warnings are things worth knowing that did not stop the conversion.
	Warnings []string `json:"warnings"`
	// Seconds is the wall-clock time.
	Seconds float64 `json:"seconds"`
}

// ConvertTable is a table of a ConvertReport (a sheet in Excel, a record type in XER).
type ConvertTable struct {
	// Name is elements, properties, tree or model (Excel continuation sheets: "elements 2").
	Name string `json:"name"`
	// Rows is the number of rows written (header not counted).
	Rows int64 `json:"rows"`
	// Columns is the number of columns.
	Columns int64 `json:"columns"`
}

// ConvertGeometry is what a 3D conversion wrote.
type ConvertGeometry struct {
	// Products is the number of products written.
	Products int64 `json:"products"`
	// Triangles is the number of triangles written.
	Triangles int64 `json:"triangles"`
	// Failed is the number of products whose geometry failed.
	Failed int64 `json:"failed"`
	// Errors lists those products, with the reason.
	Errors []struct {
		ID    int64  `json:"id"`
		Error string `json:"error"`
	} `json:"errors"`
	// Warnings is the number of geometry warnings (parts skipped, fallbacks used).
	Warnings int64 `json:"warnings"`
}

// ConvertFormat is a format of ConvertFormats.
type ConvertFormat struct {
	// Name is the format's name, as the "format" option takes it.
	Name string `json:"name"`
	// Extensions are its file extensions, without the dot.
	Extensions []string `json:"extensions"`
	// Kind is "data", "schedule" or "geometry".
	Kind string `json:"kind"`
	// MultiTable tells whether one file holds several tables.
	MultiTable bool `json:"multi_table"`
	// InMemory tells whether Model.ConvertBytes can make it.
	InMemory bool `json:"bytes"`
	// Description is for people.
	Description string `json:"description"`
}

// ClashReport is the reply of Model.Clash and Clash.
type ClashReport struct {
	// Units is the unit of distances and coordinates ("m").
	Units string `json:"units"`
	// Models lists the model names, in order.
	Models []string `json:"models"`
	// Elements is the number of elements meshed.
	Elements int64 `json:"elements"`
	// Triangles is the number of triangles meshed.
	Triangles int64 `json:"triangles"`
	// MeshMs is the time spent meshing, in milliseconds.
	MeshMs float64 `json:"mesh_ms"`
	// Errors lists the elements whose geometry could not be meshed.
	Errors []ClashError `json:"errors"`
	// Tests holds one result per test, in request order.
	Tests []ClashTestResult `json:"tests"`
}

// ClashTestResult is the result of one clash test of a ClashReport.
type ClashTestResult struct {
	// Test is the test as it was run (normalized echo of the request).
	Test map[string]any `json:"test"`
	// Count is the number of clashes found.
	Count int64 `json:"count"`
	// Listed is the number of clashes in Clashes (capped by the test's limit).
	Listed int64 `json:"listed"`
	// Candidates is the number of element pairs whose boxes overlap.
	Candidates int64 `json:"candidates"`
	// Checked is the number of element pairs checked exactly.
	Checked int64 `json:"checked"`
	// Ms is the time the test took, in milliseconds.
	Ms float64 `json:"ms"`
	// Clashes lists the clashes found (at most Listed).
	Clashes []ClashPair `json:"clashes"`
}

// ClashPair is one clash of a ClashTestResult: two elements that clash.
type ClashPair struct {
	// Key identifies the pair across runs: "guidA|guidB".
	Key string `json:"key"`
	// A is the first element.
	A ClashItem `json:"a"`
	// B is the second element.
	B ClashItem `json:"b"`
	// Distance is in metres: negative = overlap depth, positive = gap (clearance).
	Distance float64 `json:"distance"`
	// Point is a point of the clash [x, y, z].
	Point [3]float64 `json:"point"`
	// Box is the clash region [[minx, miny, minz], [maxx, maxy, maxz]].
	Box [2][3]float64 `json:"box"`
}

// ClashItem is one element of a ClashPair.
type ClashItem struct {
	// Model is the model name.
	Model string `json:"model"`
	// ID is the STEP id.
	ID int64 `json:"id"`
	// GUID is the IFC GlobalId.
	GUID string `json:"guid"`
	// Type is the IFC type, e.g. "IFCWALL".
	Type string `json:"type"`
	// Name is the element name ("" when none).
	Name string `json:"name"`
	// Storey is the storey name ("" when none).
	Storey string `json:"storey"`
}

// ClashError is an element of a ClashReport whose geometry could not be meshed.
type ClashError struct {
	// Model is the model name.
	Model string `json:"model"`
	// ID is the STEP id.
	ID int64 `json:"id"`
	// Error says what went wrong.
	Error string `json:"error"`
}

// ValidationReport is the reply of Model.Validate and Validate. With the option
// "format": "csv" or "text", only OK and Text are set.
type ValidationReport struct {
	// Name is the rule set's name.
	Name string `json:"name"`
	// Schema is the model's schema (IFC2X3, IFC4, ...).
	Schema string `json:"schema"`
	// OK tells that no rule of severity "error" failed (missing values and errors count as failures).
	OK bool `json:"ok"`
	// Elements is the number of elements looked at.
	Elements int64 `json:"elements"`
	// Ms is the wall time in milliseconds.
	Ms float64 `json:"ms"`
	// Summary holds the counts per severity and in all (rules, rules_passed, rules_failed, issues, ...).
	Summary map[string]any `json:"summary"`
	// Rules holds one result per rule, in rule set order.
	Rules []ValidationRule `json:"rules"`
	// Text is the report as text, with the option "format": "csv" or "text".
	Text string `json:"text"`
}

// ValidationRule is the result of one rule of a ValidationReport.
type ValidationRule struct {
	// ID is the rule's id.
	ID string `json:"id"`
	// Name is the rule's name.
	Name string `json:"name"`
	// Severity is "error", "warning" or "info".
	Severity string `json:"severity"`
	// Status is "passed", "failed", "error", "empty" or "not_applicable".
	Status string `json:"status"`
	// Check is the rule's check formula.
	Check string `json:"check"`
	// Scope is the number of elements of the rule's types.
	Scope int64 `json:"scope"`
	// Applicable is the number of elements where its "if" holds.
	Applicable int64 `json:"applicable"`
	// Passed is the number of elements that passed.
	Passed int64 `json:"passed"`
	// Failed is the number of elements that failed.
	Failed int64 `json:"failed"`
	// Missing is the number of elements whose check read a missing value.
	Missing int64 `json:"missing"`
	// Errors is the number of elements whose check could not be evaluated.
	Errors int64 `json:"errors"`
	// FieldsWithoutValue are fields the check read that no element in scope has.
	FieldsWithoutValue []string `json:"fields_without_value"`
	// Failures lists the failures (at most max_failures; all are counted).
	Failures []ValidationFailure `json:"failures"`
	// Truncated tells that more failures were found than listed.
	Truncated bool `json:"truncated"`
}

// ValidationFailure is an element that did not pass a ValidationRule.
type ValidationFailure struct {
	// ID is the STEP id (0 for a model rule).
	ID int64 `json:"id"`
	// GUID is the IFC GlobalId ("" when none).
	GUID string `json:"guid"`
	// Type is the IFC type, upper-case (e.g. "IFCWALL").
	Type string `json:"type"`
	// Name is the element's Name ("" when none).
	Name string `json:"name"`
	// Result is "fail", "missing" or "error".
	Result string `json:"result"`
	// Message is the rule's message for this element.
	Message string `json:"message"`
	// Values are the values the check read, by field (nil when none, or when values are off).
	Values map[string]any `json:"values"`
}

// FormulaValue is one value of Model.Evaluate.
type FormulaValue struct {
	// ID is the STEP id (0 for a model formula).
	ID int64 `json:"id"`
	// Type is the IFC type, upper-case.
	Type string `json:"type"`
	// Name is the element's Name ("" when none).
	Name string `json:"name"`
	// Value is the value as decoded JSON (numbers are float64), nil when Error is set.
	Value any `json:"value"`
	// Error says why the formula could not be evaluated on this element ("" when it could).
	Error string `json:"error"`
}

// FormulaCheck is the reply of CheckFormula.
type FormulaCheck struct {
	// OK tells that the formula compiles.
	OK bool `json:"ok"`
	// Fields are the fields the formula reads.
	Fields []string `json:"fields"`
	// Problem says where the formula does not compile (nil when it does).
	Problem *FormulaProblem `json:"problem"`
	// Functions lists every function name (CheckFormula with no formula).
	Functions []string `json:"functions"`
}

// FormulaProblem is why a formula of CheckFormula does not compile.
type FormulaProblem struct {
	// Message says what is wrong.
	Message string `json:"message"`
	// Line is the line, from 1.
	Line int64 `json:"line"`
	// Column is the column, from 1.
	Column int64 `json:"column"`
	// Snippet is the line with a caret under the mistake.
	Snippet string `json:"snippet"`
}

// ElementRef is an element (e.g. a door or window) that was written: its id and GlobalId.
type ElementRef struct {
	// ID is the STEP id.
	ID int64 `json:"id"`
	// GUID is the IFC GlobalId, when the reply has one.
	GUID string `json:"guid,omitempty"`
}

// OpeningRef is an opening that was written (reply of Building.Opening, and
// each entry of ElementResult.Openings).
type OpeningRef struct {
	// ID is the opening's STEP id.
	ID int64 `json:"id"`
	// Fill is the door or window placed in the opening, if any.
	Fill *ElementRef `json:"fill,omitempty"`
	Reply
}

// ElementResult is the reply of the element operations (Element, Wall, Slab,
// Space, Column, Beam, Box).
type ElementResult struct {
	// ID is the STEP id.
	ID int64 `json:"id"`
	// GUID is the IFC GlobalId.
	GUID string `json:"guid"`
	// Openings are the wall's openings, in request order, each with its door or window in Fill.
	Openings []OpeningRef `json:"openings,omitempty"`
	Reply
}

// WriteSummary counts what a writer wrote, and lists its warnings.
type WriteSummary struct {
	// Entities is the number of entities written.
	Entities int64 `json:"entities"`
	// Elements is the number of building elements (walls, doors, slabs, ...).
	Elements int64 `json:"elements"`
	// Spaces is the number of spaces.
	Spaces int64 `json:"spaces"`
	// Storeys is the number of storeys.
	Storeys int64 `json:"storeys"`
	// Types is the number of element types.
	Types int64 `json:"types"`
	// Materials is the number of materials.
	Materials int64 `json:"materials"`
	// Items is the number of geometry items (meshes, extrusions).
	Items int64 `json:"items"`
	// Triangles is the number of triangles in meshes.
	Triangles int64 `json:"triangles"`
	// Psets is the number of property and quantity sets.
	Psets int64 `json:"psets"`
	// Openings is the number of openings.
	Openings int64 `json:"openings"`
	// Warnings lists things that were written differently from the request (e.g. an unknown class).
	Warnings []string `json:"warnings"`
	Reply
}

// CreateResult is the reply of Create.
type CreateResult struct {
	// Path is the file written.
	Path string `json:"path"`
	// Summary is what was written.
	Summary WriteSummary `json:"summary"`
	// Results holds the reply of each operation, in order.
	Results []json.RawMessage `json:"results"`
	Reply
}

// AttributeResult is the reply of Editor.SetAttribute and Editor.SetAttributes.
type AttributeResult struct {
	// ID is the entity changed.
	ID int64 `json:"id"`
	// Set maps each attribute name to its 0-based index in the entity.
	Set map[string]int64 `json:"set"`
	Reply
}

// PropertySetResult is the reply of Editor.SetProperty(ies) and Editor.SetQuantity(ies).
type PropertySetResult struct {
	// Element is the element.
	Element int64 `json:"element"`
	// SetID is the property set (JSON "pset") or element quantity (JSON "qto")
	// that holds the value; 0 when nothing is left (e.g. the last property was removed).
	SetID int64 `json:"-"`
	// Created is true when the set was created by this call.
	Created bool `json:"created"`
	Reply
}

// UnmarshalJSON decodes the reply, reading SetID from "pset" or "qto".
func (p *PropertySetResult) UnmarshalJSON(b []byte) error {
	var a struct {
		Element int64  `json:"element"`
		Pset    *int64 `json:"pset"`
		Qto     *int64 `json:"qto"`
		Created bool   `json:"created"`
	}
	if err := json.Unmarshal(b, &a); err != nil {
		return err
	}
	p.Element, p.Created, p.SetID = a.Element, a.Created, 0
	if a.Pset != nil {
		p.SetID = *a.Pset
	} else if a.Qto != nil {
		p.SetID = *a.Qto
	}
	return nil
}

// DeleteResult is the reply of Editor.Delete.
type DeleteResult struct {
	// Deleted lists the elements deleted, including openings, fillings and parts.
	Deleted []int64 `json:"deleted"`
	// Relationships is the number of relationships removed because they became empty.
	Relationships int64 `json:"relationships"`
	// PropertySets is the number of property sets removed with the elements.
	PropertySets int64 `json:"property_sets"`
	// Updated is the number of relationships updated to drop the deleted elements.
	Updated int64 `json:"updated"`
	Reply
}

// EditorStatus is the reply of Editor.Status.
type EditorStatus struct {
	// Path is the opened file.
	Path string `json:"path"`
	// Schema is "IFC2X3", "IFC4", ...
	Schema string `json:"schema"`
	// Entities is the number of entities in the edited model.
	Entities int64 `json:"entities"`
	// Added is the number of entities added.
	Added int64 `json:"added"`
	// Changed is the number of entities changed.
	Changed int64 `json:"changed"`
	// Deleted is the number of entities deleted.
	Deleted int64 `json:"deleted"`
	// NextID is the id the next new entity gets.
	NextID int64 `json:"next_id"`
	// Warnings lists the warnings so far.
	Warnings []string `json:"warnings"`
	Reply
}

// SaveResult is the reply of Editor.Save (and EditResult.Saved).
type SaveResult struct {
	// Path is the file written (empty in EditResult.Saved; see EditResult.Path).
	Path string `json:"path"`
	// Bytes is the size of the file written.
	Bytes int64 `json:"bytes"`
	// Entities is the number of entities in the file.
	Entities int64 `json:"entities"`
	// Added is the number of entities added.
	Added int64 `json:"added"`
	// Changed is the number of entities changed.
	Changed int64 `json:"changed"`
	// Deleted is the number of entities deleted.
	Deleted int64 `json:"deleted"`
	// Warnings lists the warnings (only in EditResult.Saved; nil from Editor.Save).
	Warnings []string `json:"warnings"`
	Reply
}

// EditResult is the reply of Edit.
type EditResult struct {
	// Path is the file written.
	Path string `json:"path"`
	// Results holds the reply of each operation, in order.
	Results []json.RawMessage `json:"results"`
	// Saved is what was saved.
	Saved SaveResult `json:"saved"`
	Reply
}

// VersionInfo is the reply of Version.
type VersionInfo struct {
	// Abi is the C ABI version (1).
	Abi int `json:"abi"`
	// Version is the library version, e.g. "0.1.0".
	Version string `json:"version"`
	// Objects lists the objects that can be opened: open, open.stream, writer.new, editor.open.
	Objects []string `json:"objects"`
	// ModelOps lists the operations on a Model.
	ModelOps []string `json:"model_ops"`
	// WriterOps lists the operations on a Writer.
	WriterOps []string `json:"writer_ops"`
	// EditorOps lists the operations on an Editor.
	EditorOps []string `json:"editor_ops"`
	// StaticOps lists the stateless operations: version, create, edit, merge, clash, convert, validate, validate_check, log, diagnostics.
	StaticOps []string `json:"static_ops"`
	Reply
}

// LogOptions are the options of SetLog. Empty fields keep their value.
type LogOptions struct {
	// Level is off, error, warn, info, debug or trace.
	Level string
	// File is a file to append the records to (StopLogFile stops writing to a file).
	File string
	// Stderr prints the records on stderr (e.g. ifcnext.Ptr(true)).
	Stderr *bool
}

// LogRecord is one record of the library's log (LogRecords, Diagnostics).
type LogRecord struct {
	// Seq is the sequence number: 1 for the first record of the process, then +1.
	Seq uint64 `json:"seq"`
	// Time is the UTC time, e.g. "2026-12-11T09:30:00.123Z" ("": no clock).
	Time string `json:"time"`
	// Level is error, warn, info, debug or trace.
	Level string `json:"level"`
	// Target is the module that logged it ("ifcnext::op", "ifcnext::model", ...).
	Target string `json:"target"`
	// Op is the operation running when it was logged, e.g. "open" ("": none).
	Op string `json:"op"`
	// Message is the message (never file contents, credentials or URL query strings).
	Message string `json:"message"`
}

// LogConfig is the reply of SetLog and StopLogFile: where log records go.
type LogConfig struct {
	// Level is off, error, warn, info, debug or trace.
	Level string `json:"level"`
	// File is the file records are appended to ("": none).
	File string `json:"file"`
	// Stderr tells whether records are printed on stderr.
	Stderr bool `json:"stderr"`
	// Capacity is the number of records kept in memory (the last 500).
	Capacity int `json:"capacity"`
	// Seq is the sequence number of the last record (0: none yet); pass it to LogRecords to follow the log.
	Seq uint64 `json:"seq"`
	Reply
}

// LogSettings is the log configuration in a DiagnosticsReport.
type LogSettings struct {
	// Level is off, error, warn, info, debug or trace.
	Level string `json:"level"`
	// File is the file records are appended to ("": none).
	File string `json:"file"`
	// Stderr tells whether records are printed on stderr.
	Stderr bool `json:"stderr"`
	// Installed tells whether the library's own logger is installed (false: the host application's logger was first).
	Installed bool `json:"installed"`
}

// TargetInfo is the platform the library was built for.
type TargetInfo struct {
	// OS is "windows", "linux", "macos", ...
	OS string `json:"os"`
	// Arch is "x86_64", "aarch64", ...
	Arch string `json:"arch"`
	// Family is "windows" or "unix".
	Family string `json:"family"`
	// PointerWidth is 64 or 32.
	PointerWidth int `json:"pointer_width"`
}

// DiagnosticsReport is the reply of Diagnostics: the report to attach to a bug
// report (it contains no model contents or secrets).
type DiagnosticsReport struct {
	// Version is the library version, e.g. "0.1.0".
	Version string `json:"version"`
	// Abi is the C ABI version (1).
	Abi int `json:"abi"`
	// Host is the front end the library runs in ("c-abi" for this binding).
	Host string `json:"host"`
	// Target is the platform the library was built for.
	Target TargetInfo `json:"target"`
	// Build is "debug" or "release".
	Build string `json:"build"`
	// Threads is the number of worker threads.
	Threads int `json:"threads"`
	// Log is the log configuration.
	Log LogSettings `json:"log"`
	// Env lists the names (never the values) of the set IFCNEXT_*, AWS_* and AZURE_* environment variables.
	Env []string `json:"env"`
	// Recent holds the last log records, oldest first.
	Recent []LogRecord `json:"recent"`
	// LastError is the last error logged, or nil.
	LastError *LogRecord `json:"last_error"`
	Reply
}

// ------------------------------------------------------------------ typed options

// extraFielder is implemented by the option structs: their Extra fields.
type extraFielder interface{ extraFields() map[string]any }

// optionMap turns options (nil, map[string]any, or a struct such as
// WallOptions, encoded with encoding/json and merged with its Extra) into
// request fields.
func optionMap(opts any) (map[string]any, error) {
	switch o := opts.(type) {
	case nil:
		return nil, nil
	case map[string]any:
		return o, nil
	}
	v := reflect.ValueOf(opts)
	if (v.Kind() == reflect.Pointer || v.Kind() == reflect.Map) && v.IsNil() {
		return nil, nil
	}
	b, err := json.Marshal(opts)
	if err != nil {
		return nil, err
	}
	var m map[string]any
	d := json.NewDecoder(bytes.NewReader(b))
	d.UseNumber() // keep large integers exact
	if err := d.Decode(&m); err != nil {
		return nil, &Error{"bad_request", fmt.Sprintf("options must encode to a JSON object, got %T", opts)}
	}
	if x, ok := opts.(extraFielder); ok {
		for k, val := range x.extraFields() {
			if m == nil {
				m = map[string]any{}
			}
			m[k] = val
		}
	}
	return m, nil
}

// Ptr returns a pointer to v, for the optional pointer fields of the options
// (e.g. WallOptions{External: ifcnext.Ptr(true)}).
func Ptr[T any](v T) *T { return &v }

// WriterOptions are the options of NewWriter and Create. Empty fields are left
// out; Extra adds any other request field by its JSON name.
type WriterOptions struct {
	// Schema is "IFC4" (default), "IFC2X3" or "IFC4X3".
	Schema string `json:"schema,omitempty"`
	// Units is the length unit: "m" (default), "mm", "cm", "ft", "in".
	Units string `json:"units,omitempty"`
	// Project is the IfcProject name.
	Project string `json:"project,omitempty"`
	// Site is the IfcSite name.
	Site string `json:"site,omitempty"`
	// Building is the IfcBuilding name.
	Building string `json:"building,omitempty"`
	// Author is the author in the file header and owner history.
	Author string `json:"author,omitempty"`
	// Organization is the organization in the file header and owner history.
	Organization string `json:"organization,omitempty"`
	// Application is the application name in the owner history.
	Application string `json:"application,omitempty"`
	// ApplicationVersion is the application version.
	ApplicationVersion string `json:"application_version,omitempty"`
	// Timestamp is the file timestamp (Unix seconds); now when 0.
	Timestamp int64 `json:"timestamp,omitempty"`
	// Seed is the seed for reproducible GlobalIds (0 = not set).
	Seed int64 `json:"seed,omitempty"`
	// ProjectKey is a stable key that gives the project the same GlobalId on every export.
	ProjectKey string `json:"project_key,omitempty"`
	// Extra holds more request fields by JSON name; they override the fields above.
	Extra map[string]any `json:"-"`
}

func (o WriterOptions) extraFields() map[string]any { return o.Extra }

// ElementFields are the fields every element accepts (Building.Element and,
// embedded in WallOptions, SlabOptions, ..., the building operations). Empty
// fields are left out; Extra adds any other request field by its JSON name.
type ElementFields struct {
	// Name is the element's Name (for a space: its number).
	Name string `json:"name,omitempty"`
	// Description is the element's Description.
	Description string `json:"description,omitempty"`
	// ObjectType is the element's ObjectType.
	ObjectType string `json:"object_type,omitempty"`
	// Tag is the element's Tag (e.g. a host id or mark).
	Tag string `json:"tag,omitempty"`
	// PredefinedType is the PredefinedType, e.g. "FLOOR", "SOLIDWALL".
	PredefinedType string `json:"predefined_type,omitempty"`
	// LongName is the LongName (spaces).
	LongName string `json:"long_name,omitempty"`
	// GUID is the GlobalId to use (22-char IFC form or a UUID).
	GUID string `json:"guid,omitempty"`
	// Key is a stable host id (e.g. a Revit UniqueId) that gives the same GlobalId on every export.
	Key string `json:"key,omitempty"`
	// Storey is the storey name (string) or id (int64); the last storey added when nil.
	Storey any `json:"storey,omitempty"`
	// Material is the material name (string) or id (int64).
	Material any `json:"material,omitempty"`
	// Type is the element type name (string) or id (int64, from Building.Type).
	Type any `json:"type,omitempty"`
	// Color is the colour: "#RRGGBB" or "#RRGGBBAA".
	Color string `json:"color,omitempty"`
	// Placement is {"origin": [x, y, z], "x_axis": ..., "z_axis": ...} or a 16-number matrix.
	Placement any `json:"placement,omitempty"`
	// Items are geometry items from Building.Mesh / Building.Extrusion.
	Items []int64 `json:"items,omitempty"`
	// Extrusions are inline extrusions: {profile, depth, position?, direction?, color?}.
	Extrusions []any `json:"extrusions,omitempty"`
	// OverallHeight is the OverallHeight (doors, windows).
	OverallHeight float64 `json:"overall_height,omitempty"`
	// OverallWidth is the OverallWidth (doors, windows).
	OverallWidth float64 `json:"overall_width,omitempty"`
	// Attributes are the attributes only this class has, by name, e.g. {"NominalDiameter": 0.016}.
	Attributes map[string]any `json:"attributes,omitempty"`
	// Psets are property sets: set name -> property name -> value,
	// e.g. {"Pset_WallCommon": {"FireRating": "REI60"}}.
	Psets map[string]map[string]any `json:"psets,omitempty"`
	// Quantities are quantity sets: set name -> quantity name -> value (type from
	// the name, or {"type": "volume", "value": 2.4}).
	Quantities map[string]map[string]any `json:"quantities,omitempty"`
	// Extra holds more request fields by JSON name; they override the fields above.
	Extra map[string]any `json:"-"`
}

func (f ElementFields) extraFields() map[string]any { return f.Extra }

// WallOpening is a door, window or bare opening in a wall (WallOptions.Openings).
type WallOpening struct {
	// Offset is the distance along the wall from its start to the near edge of the opening.
	Offset float64 `json:"offset"`
	// Width is the opening width.
	Width float64 `json:"width"`
	// Height is the opening height.
	Height float64 `json:"height"`
	// Sill is the sill height above the wall base: 0 (default) makes a door, more makes a window.
	Sill float64 `json:"sill,omitempty"`
	// Kind is "door", "window" or "opening" (a bare hole); overrides the choice from Sill.
	Kind string `json:"kind,omitempty"`
	// Name is the name of the opening's door or window.
	Name string `json:"name,omitempty"`
	// Fill is false for a bare hole, or element fields for the door / window
	// (a map with name, type, psets, ..., or an ElementFields, whose Extra is not sent here).
	Fill any `json:"fill,omitempty"`
	// Extra holds more request fields by JSON name; they override the fields above.
	Extra map[string]any `json:"-"`
}

// MarshalJSON encodes the opening with its Extra fields merged in.
func (o WallOpening) MarshalJSON() ([]byte, error) {
	type plain WallOpening
	b, err := json.Marshal(plain(o))
	if err != nil || len(o.Extra) == 0 {
		return b, err
	}
	var m map[string]any
	if err := json.Unmarshal(b, &m); err != nil {
		return nil, err
	}
	for k, v := range o.Extra {
		m[k] = v
	}
	return json.Marshal(m)
}

// WallOptions are the options of Building.Wall.
type WallOptions struct {
	ElementFields
	// Base is the base height above the storey.
	Base float64 `json:"base,omitempty"`
	// External sets Pset_WallCommon.IsExternal (nil = not set; see Ptr).
	External *bool `json:"external,omitempty"`
	// LoadBearing sets Pset_WallCommon.LoadBearing (nil = not set; see Ptr).
	LoadBearing *bool `json:"load_bearing,omitempty"`
	// ExtendStart extends the wall beyond its start point (e.g. half a thickness to close a corner).
	ExtendStart float64 `json:"extend_start,omitempty"`
	// ExtendEnd extends the wall beyond its end point.
	ExtendEnd float64 `json:"extend_end,omitempty"`
	// Openings are doors and windows: []WallOpening{{Offset: 1000, Width: 900, Height: 2100}}.
	Openings []WallOpening `json:"openings,omitempty"`
}

// SlabOptions are the options of Building.Slab: Rect or Outline.
type SlabOptions struct {
	ElementFields
	// Rect is the rectangle [x0, y0, x1, y1].
	Rect []float64 `json:"rect,omitempty"`
	// Outline is [[x, y], ...] (instead of Rect).
	Outline [][]float64 `json:"outline,omitempty"`
	// Elevation is the height of the top face above the storey (default 0).
	Elevation float64 `json:"elevation,omitempty"`
	// Holes are holes, each an outline [[x, y], ...].
	Holes [][][]float64 `json:"holes,omitempty"`
	// Class is the IFC class: "IfcSlab" (default), "IfcRoof", "IfcCovering", ...
	Class string `json:"class,omitempty"`
}

// SpaceOptions are the options of Building.Space: Rect or Outline. Name is the
// room number, LongName the room name.
type SpaceOptions struct {
	ElementFields
	// Rect is the rectangle [x0, y0, x1, y1].
	Rect []float64 `json:"rect,omitempty"`
	// Outline is [[x, y], ...] (instead of Rect).
	Outline [][]float64 `json:"outline,omitempty"`
	// Base is the base height above the storey.
	Base float64 `json:"base,omitempty"`
}

// ColumnOptions are the options of Building.Column: Width and Depth, or Diameter.
type ColumnOptions struct {
	ElementFields
	// Width is the section width (rectangular column).
	Width float64 `json:"width,omitempty"`
	// Depth is the section depth (rectangular column).
	Depth float64 `json:"depth,omitempty"`
	// Diameter is the diameter (round column).
	Diameter float64 `json:"diameter,omitempty"`
	// Rotation is the rotation in degrees.
	Rotation float64 `json:"rotation,omitempty"`
	// Base is the base height above the storey.
	Base float64 `json:"base,omitempty"`
}

// BeamOptions are the options of Building.Beam.
type BeamOptions struct {
	ElementFields
	// Justify is where the axis runs in the section: "center" (default), "top" or "bottom".
	Justify string `json:"justify,omitempty"`
}

// ------------------------------------------------------------------ model

// Model is a read-only IFC model.
type Model struct{ *Handle }

// Open opens an IFC file read-only ({"op":"open"}): .ifc, or .ifc.gz.
func Open(path string) (*Model, error) {
	h, err := newHandle("open", map[string]any{"path": path})
	if err != nil {
		return nil, err
	}
	return &Model{h}, nil
}

// OpenBytes opens an IFC model held in memory (plain or gzip), with no file on disk.
// name is what Description's "path" shows (e.g. the object's URL); "" for none.
func OpenBytes(data []byte, name string) (*Model, error) {
	return openPieces(int64(len(data)), name, func(append func([]byte) error) error { return append(data) })
}

// OpenReader opens an IFC model from r, read 1 MB at a time (plain or gzip): an HTTP response
// body, an S3 GetObject Body, an Azure blob DownloadStream body, a file, a pipe, ... Only one
// piece is held in Go memory at a time. size is the number of bytes expected (e.g.
// Content-Length), so memory is reserved once; 0 or less if unknown.
func OpenReader(r io.Reader, size int64, name string) (*Model, error) {
	return openPieces(size, name, func(append func([]byte) error) error {
		buf := make([]byte, 1<<20)
		for {
			n, err := r.Read(buf)
			if n > 0 {
				if aerr := append(buf[:n]); aerr != nil {
					return aerr
				}
			}
			if err == io.EOF {
				return nil
			}
			if err != nil {
				return &Error{"io", "reading the stream failed: " + err.Error()}
			}
		}
	})
}

// openPieces runs {"op":"open.stream"}, then "append" for each piece and "finish".
func openPieces(size int64, name string, send func(append func([]byte) error) error) (*Model, error) {
	args := map[string]any{}
	if size > 0 {
		args["size"] = size
	}
	if name != "" {
		args["name"] = name
	}
	h, err := newHandle("open.stream", args)
	if err != nil {
		return nil, err
	}
	err = send(func(piece []byte) error {
		if len(piece) == 0 {
			return nil
		}
		_, _, err := h.CallRaw("append", nil, piece)
		return err
	})
	if err == nil {
		var js json.RawMessage
		if js, _, err = h.CallRaw("finish", nil, nil); err == nil {
			h.Description = js
			return &Model{h}, nil
		}
	}
	h.Close()
	return nil, err
}

// Query selects elements; empty fields are omitted from the request.
type Query struct {
	// Types are IFC classes (subtypes included), e.g. "IfcWall".
	Types []string
	// Where are filters, e.g. "name=W1", "Pset_WallCommon.IsExternal=true" (all must match).
	Where []string
	// Select are the fields to return: id, guid, type, name, storey, container, props, "Pset.Prop", ...
	Select []string
	// Limit is the maximum number of elements (0 = no limit).
	Limit int
}

func (q Query) args() map[string]any {
	a := map[string]any{}
	if q.Types != nil {
		a["types"] = q.Types
	}
	if q.Where != nil {
		a["where"] = q.Where
	}
	if q.Select != nil {
		a["select"] = q.Select
	}
	if q.Limit > 0 {
		a["limit"] = q.Limit
	}
	return a
}

// Info returns the schema and entity statistics.
func (m *Model) Info() (ModelInfo, error) {
	var i ModelInfo
	err := m.Call("info", nil, &i)
	return i, err
}

// Count counts the elements of types (nil = all) matching every where filter; answered from the index when possible.
func (m *Model) Count(types, where []string) (int64, error) {
	var r struct {
		Count int64 `json:"count"`
	}
	err := m.Call("count", Query{Types: types, Where: where}.args(), &r)
	return r.Count, err
}

// Get returns the raw entities with these ids; unknown ids are nil.
func (m *Model) Get(ids ...uint64) ([]*Entity, error) {
	var r []*Entity
	err := m.Call("get", map[string]any{"ids": ids}, &r)
	return r, err
}

// GetEntity returns one raw entity, or nil when there is no entity with this id.
func (m *Model) GetEntity(id uint64) (*Entity, error) {
	r, err := m.Get(id)
	if err != nil || len(r) == 0 {
		return nil, err
	}
	return r[0], nil
}

// Elements streams the elements selected by q; read each with Records.Element or Records.Decode.
func (m *Model) Elements(q Query) (*Records, error) { return m.Stream("elements", q.args(), nil) }

// Entities streams every entity of type typ (subtypes not included; "" = all
// entities); read each with Records.Entity.
func (m *Model) Entities(typ string) (*Records, error) {
	args := map[string]any{}
	if typ != "" {
		args["type"] = typ
	}
	return m.Stream("entities", args, nil)
}

// Group groups the elements of types (nil = all) matching every where filter
// by the fields in by (e.g. "storey", "type", "Pset_WallCommon.IsExternal"),
// counting them and summing the properties in sum (may be nil).
func (m *Model) Group(by, types, where, sum []string) (GroupResult, error) {
	args := Query{Types: types, Where: where}.args()
	args["by"] = by
	if sum != nil {
		args["sum"] = sum
	}
	var g GroupResult
	err := m.Call("group", args, &g)
	return g, err
}

// Tree returns the spatial structure: project, site, building, storeys, spaces
// and the elements in them, one root per IfcProject; each object appears once.
func (m *Model) Tree() ([]TreeNode, error) {
	var roots []TreeNode
	err := m.Call("tree", nil, &roots)
	return roots, err
}

// UnitsResult is the reply of Model.Units.
type UnitsResult struct {
	// Project maps each unit type the project declares to its symbol, e.g. "LENGTHUNIT": "mm".
	Project map[string]string `json:"project"`
	// Fields maps each asked "Pset.Property" field that has a unit to its symbol.
	Fields map[string]string `json:"fields"`
}

// Units returns the project's units, and the unit of each property field that has
// one (fields are "Pset.Property" names as for Query.Select; nil for none). The
// unit is the project's for the value's kind: Elements converts values with a unit of their own to it.
func (m *Model) Units(fields []string) (UnitsResult, error) {
	if fields == nil {
		fields = []string{}
	}
	var u UnitsResult
	err := m.Call("units", map[string]any{"fields": fields}, &u)
	return u, err
}

// Clash runs clash tests on this model alone. Each test is a map like
// {"kind": "hard"|"clearance"|"duplicate", "tolerance": 0.01, "a": {"types": [...]}, ...};
// name is the model's name in the report ("" = the file name without .ifc).
// See the package-level Clash to check several models together.
func (m *Model) Clash(tests []map[string]any, name string) (ClashReport, error) {
	args := map[string]any{"tests": tests}
	if name != "" {
		args["name"] = name
	}
	var r ClashReport
	err := m.Call("clash", args, &r)
	return r, err
}

// convertArgs copies options (nil: none) and sets the fixed fields.
func convertArgs(options map[string]any, fixed map[string]any) map[string]any {
	args := make(map[string]any, len(options)+len(fixed))
	for k, v := range options {
		args[k] = v
	}
	for k, v := range fixed {
		args[k] = v
	}
	return args
}

// Convert converts this model to another format, written to output (its extension gives
// the format unless options has "format"): tables (.csv .tsv .json .ndjson .xlsx .sqlite
// .parquet .duckdb), a Primavera P6 schedule (.xer) or 3D (.obj .stl .glb .gltf .usda).
// options are the JSON fields of docs/ABI.md, "convert" (types, where, tables, wide,
// select, overwrite, activities, y_up, center, ...); nil for the defaults. The file
// appears only when complete; an existing file is an "exists" error unless "overwrite".
func (m *Model) Convert(output string, options map[string]any) (ConvertReport, error) {
	var r ConvertReport
	err := m.Call("convert", convertArgs(options, map[string]any{"output": output}), &r)
	return r, err
}

// ConvertBytes converts this model to bytes in memory (every format but obj and duckdb;
// a GLB is never split and a glTF embeds its buffer).
func (m *Model) ConvertBytes(format string, options map[string]any) ([]byte, ConvertReport, error) {
	args := convertArgs(options, map[string]any{"format": format})
	delete(args, "output")
	var r ConvertReport
	js, bin, err := m.CallRaw("convert", args, nil)
	if err != nil {
		return nil, r, err
	}
	return bin, r, json.Unmarshal(js, &r)
}

// Validate checks this model's data against rules. A rule is a formula over an
// element's attributes, properties and relations, with regular expressions; a
// missing value is null, and a check that reads null counts as "missing", not as
// passed. rules is a list ([]string or []any of strings "TYPES: FORMULA" and maps
// with types, where, if, check, message, severity, id, name), a rule set
// map[string]any{"name": ..., "rules": [...]}, or text (JSON, or one formula per
// line). options are the JSON fields of docs/ABI.md, "validate" (max_failures,
// values, ids, only, severity, format "json", "csv" or "text"); nil for the
// defaults. A rule that does not compile is a bad_request *Error.
//
//	r, err := m.Validate([]string{"IfcDoor: exists([Tag])"}, nil)
func (m *Model) Validate(rules any, options map[string]any) (ValidationReport, error) {
	var r ValidationReport
	err := m.Call("validate", convertArgs(options, map[string]any{"rules": rules}), &r)
	return r, err
}

// Evaluate returns the value of a formula on each element that q selects (its
// Types, Where and Limit; Select is not used), or once for a model formula; try a
// formula before writing a rule. A formula that does not compile is a bad_request *Error.
//
//	v, err := m.Evaluate("[Host].[Name]", ifcnext.Query{Types: []string{"IfcDoor"}, Limit: 5})
func (m *Model) Evaluate(formula string, q Query) ([]FormulaValue, error) {
	args := q.args()
	delete(args, "select")
	args["formula"] = formula
	var r struct {
		Values []FormulaValue `json:"values"`
	}
	err := m.Call("evaluate", args, &r)
	return r.Values, err
}

// Call runs a stateless operation (no handle), e.g. Call("version", nil, &v).
func Call(op string, args map[string]any, out any) error {
	var h *Handle
	return h.Call(op, args, out)
}

// Version returns the library version and the list of operations.
func Version() (VersionInfo, error) {
	var h *Handle
	js, _, err := h.CallRaw("version", nil, nil)
	var v VersionInfo
	err = decodeReply(js, err, &v)
	return v, err
}

// SetLog changes where the library's log records go, for the whole process;
// with zero options it only reports. Empty fields keep their value; StopLogFile
// stops writing to a file. The environment variables IFCNEXT_LOG and
// IFCNEXT_LOG_FILE set the same at start-up. A bad level is a bad_request
// *Error; a file that cannot be opened is an io *Error (nothing changes).
func SetLog(opts LogOptions) (LogConfig, error) {
	args := map[string]any{}
	if opts.Level != "" {
		args["level"] = opts.Level
	}
	if opts.File != "" {
		args["file"] = opts.File
	}
	if opts.Stderr != nil {
		args["stderr"] = *opts.Stderr
	}
	return logOp(args)
}

// StopLogFile stops writing log records to a file (the level and stderr output
// are unchanged).
func StopLogFile() (LogConfig, error) {
	return logOp(map[string]any{"file": nil})
}

func logOp(args map[string]any) (LogConfig, error) {
	var h *Handle
	js, _, err := h.CallRaw("log", args, nil)
	var c LogConfig
	err = decodeReply(js, err, &c)
	return c, err
}

// LogRecords returns the log records after sequence number since, oldest
// first (0: every record kept, the last 500). To follow the log, pass the Seq
// of the last record seen (or LogConfig.Seq).
func LogRecords(since uint64) ([]LogRecord, error) {
	var r struct {
		Records []LogRecord `json:"records"`
	}
	if err := Call("log", map[string]any{"since": since}, &r); err != nil {
		return nil, err
	}
	return r.Records, nil
}

// Diagnostics returns the diagnostics report: version, platform, build, log
// configuration, names of the environment variables set, the last recent log
// records (0: 200; at most 500) and the last error. Attach it to bug reports:
// it contains no model contents or secrets.
func Diagnostics(recent int) (DiagnosticsReport, error) {
	var args map[string]any
	if recent > 0 {
		args = map[string]any{"recent": recent}
	}
	var h *Handle
	js, _, err := h.CallRaw("diagnostics", args, nil)
	var d DiagnosticsReport
	err = decodeReply(js, err, &d)
	return d, err
}

// ------------------------------------------------------------------ building

// Building holds the building operations shared by Writer and Editor. Lengths
// are in the file's units; heights (base, elevation, sill, z of beam/box) are
// relative to the storey. The opts argument of each method holds extra request
// fields: nil, a map[string]any with JSON names (name, material, type, color,
// psets, quantities, storey, key, ...; see docs/ABI.md) or a typed options
// struct (ElementFields, WallOptions, SlabOptions, ...). They are merged on top
// of the fixed arguments.
type Building struct {
	*Handle
}

// Writer creates an IFC file ({"op":"writer.new"}). Every method writes at once;
// Finish (or Close) completes the file.
type Writer struct {
	Building
	summary *WriteSummary
}

// NewWriter opens a writer on path; opts are writer options: nil, a
// WriterOptions or a map[string]any (schema defaults to "IFC4", units to "m";
// project, site, building, author, ...).
func NewWriter(path string, opts any) (*Writer, error) {
	o, err := optionMap(opts)
	if err != nil {
		return nil, err
	}
	args := map[string]any{"schema": "IFC4", "units": "m"}
	for k, v := range o {
		args[k] = v
	}
	args["path"] = path
	h, err := newHandle("writer.new", args)
	if err != nil {
		return nil, err
	}
	return &Writer{Building: Building{h}}, nil
}

// fields merges fixed arguments (nil values dropped) with extra fields.
func fields(fixed, extra map[string]any) map[string]any {
	a := make(map[string]any, len(fixed)+len(extra))
	for k, v := range fixed {
		if v != nil {
			a[k] = v
		}
	}
	for k, v := range extra {
		a[k] = v
	}
	return a
}

func replyObject(js json.RawMessage) (map[string]any, error) {
	var r map[string]any
	if len(js) == 0 {
		return map[string]any{}, nil
	}
	if err := json.Unmarshal(js, &r); err != nil {
		return nil, err
	}
	if r == nil {
		r = map[string]any{}
	}
	return r, nil
}

// send runs op with the fixed arguments merged with the options; returns the reply JSON.
func (w *Building) send(op string, fixed map[string]any, opts any) (json.RawMessage, error) {
	extra, err := optionMap(opts)
	if err != nil {
		return nil, err
	}
	js, _, err := w.Handle.CallRaw(op, fields(fixed, extra), nil)
	return js, err
}

// sendID runs op and returns the number under key in its reply.
func (w *Building) sendID(op string, fixed map[string]any, opts any, key string) (int64, error) {
	js, err := w.send(op, fixed, opts)
	if err != nil {
		return 0, err
	}
	r, err := replyObject(js)
	if err != nil {
		return 0, err
	}
	switch v := r[key].(type) {
	case float64:
		return int64(v), nil
	case nil:
		return 0, nil
	default:
		return 0, &Error{"bad_reply", fmt.Sprintf("%q is not a number: %v", key, v)}
	}
}

// element runs an element operation and decodes its ElementResult.
func (w *Building) element(op string, fixed map[string]any, opts any) (ElementResult, error) {
	js, err := w.send(op, fixed, opts)
	var r ElementResult
	err = decodeReply(js, err, &r)
	return r, err
}

// Call runs any writer operation with the given request fields and returns
// the decoded JSON reply (numbers are float64). It shadows Handle.Call.
func (w *Building) Call(op string, req map[string]any) (map[string]any, error) {
	js, _, err := w.Handle.CallRaw(op, req, nil)
	if err != nil {
		return nil, err
	}
	return replyObject(js)
}

// Storey adds a building storey; returns its id.
func (w *Building) Storey(name string, elevation float64, opts any) (int64, error) {
	return w.sendID("storey", map[string]any{"name": name, "elevation": elevation}, opts, "id")
}

// Material adds a material (color may be nil, a name/hex string or [r,g,b]); returns its id.
func (w *Building) Material(name string, color any, opts any) (int64, error) {
	return w.sendID("material", map[string]any{"name": name, "color": color}, opts, "id")
}

// Type adds an element type (name may be empty); returns its id.
func (w *Building) Type(ifcClass, name string, opts any) (int64, error) {
	fixed := map[string]any{"class": ifcClass}
	if name != "" {
		fixed["name"] = name
	}
	return w.sendID("type", fixed, opts, "id")
}

// Mesh adds a triangle mesh (flat x,y,z positions, 0-based triangle indices;
// color may be nil); returns the geometry item.
func (w *Building) Mesh(positions []float64, indices []uint32, color any) (int64, error) {
	return w.sendID("mesh", map[string]any{"positions": positions, "indices": indices, "color": color}, nil, "item")
}

// Extrusion adds an extruded profile (opts: position, direction, color); returns the geometry item.
func (w *Building) Extrusion(profile map[string]any, depth float64, opts any) (int64, error) {
	return w.sendID("extrusion", map[string]any{"profile": profile, "depth": depth}, opts, "item")
}

// Element adds any element in world coordinates (opts: ElementFields or a map
// with items, extrusions, meshes, placement, openings, ...).
func (w *Building) Element(ifcClass string, opts any) (ElementResult, error) {
	return w.element("element", map[string]any{"class": ifcClass}, opts)
}

// Opening cuts an opening into host; opts["fill"] is an element id or request.
func (w *Building) Opening(host int64, opts any) (OpeningRef, error) {
	js, err := w.send("opening", map[string]any{"host": host}, opts)
	var r OpeningRef
	err = decodeReply(js, err, &r)
	return r, err
}

// Pset attaches a property set (or quantities) to element (an id or a list of
// ids); returns its id, 0 when nothing was written.
func (w *Building) Pset(element any, name string, properties, quantities map[string]any) (int64, error) {
	fixed := map[string]any{"element": element, "name": name}
	if properties != nil {
		fixed["properties"] = properties
	}
	if quantities != nil {
		fixed["quantities"] = quantities
	}
	return w.sendID("pset", fixed, nil, "id")
}

// Wall adds a straight wall from start to end ([x, y]); opts is a WallOptions
// or a map (e.g. "openings": []map[string]any{{offset, width, height, sill?, kind?, name?, fill?}}).
func (w *Building) Wall(start, end []float64, thickness, height float64, opts any) (ElementResult, error) {
	return w.element("wall", map[string]any{"start": start, "end": end, "thickness": thickness, "height": height}, opts)
}

// Slab adds a slab from SlabOptions.Rect = [x0,y0,x1,y1] or SlabOptions.Outline = [[x,y],...];
// SlabOptions.Class = "IfcRoof", ... changes the class.
func (w *Building) Slab(thickness float64, opts any) (ElementResult, error) {
	return w.element("slab", map[string]any{"thickness": thickness}, opts)
}

// Space adds a space from SpaceOptions.Rect or SpaceOptions.Outline.
func (w *Building) Space(height float64, opts any) (ElementResult, error) {
	return w.element("space", map[string]any{"height": height}, opts)
}

// Column adds a column at [x, y]; opts (ColumnOptions): width/depth (rectangle) or diameter, rotation (degrees).
func (w *Building) Column(at []float64, height float64, opts any) (ElementResult, error) {
	return w.element("column", map[string]any{"at": at, "height": height}, opts)
}

// Beam adds a beam from start to end ([x, y, z]); opts (BeamOptions): justify, ...
func (w *Building) Beam(start, end []float64, width, height float64, opts any) (ElementResult, error) {
	return w.element("beam", map[string]any{"start": start, "end": end, "width": width, "height": height}, opts)
}

// Box adds a box-shaped element (furniture, equipment, ...) from its min and max corners ([x, y, z]).
func (w *Building) Box(ifcClass string, min, max []float64, opts any) (ElementResult, error) {
	return w.element("box", map[string]any{"class": ifcClass, "min": min, "max": max}, opts)
}

// Finish completes the file and returns what was written. Later calls return
// the same summary.
func (w *Writer) Finish() (WriteSummary, error) {
	if w.summary != nil {
		return *w.summary, nil
	}
	js, err := w.send("finish", nil, nil)
	var s WriteSummary
	if err = decodeReply(js, err, &s); err != nil {
		return WriteSummary{}, err
	}
	w.summary = &s
	return s, nil
}

// Close finishes the file if needed and releases the writer; safe to call twice.
func (w *Writer) Close() error {
	var err error
	if w.Handle != nil && !w.Handle.live.isClosed() && w.summary == nil {
		_, err = w.Finish()
	}
	if w.Handle != nil {
		w.Handle.Close()
	}
	return err
}

// ------------------------------------------------------------------ editor

// Editor edits an existing IFC file ({"op":"editor.open"}): change attributes,
// properties and quantities, delete elements, add new ones with the Building
// methods (storey-local coordinates, in the file's units). Nothing is written
// until Save. Elements are entity ids (int64) or GlobalIds (string). A nil
// value clears an attribute or removes a property.
type Editor struct {
	Building
}

// OpenEditor opens path for editing.
func OpenEditor(path string) (*Editor, error) {
	h, err := newHandle("editor.open", map[string]any{"path": path})
	if err != nil {
		return nil, err
	}
	return &Editor{Building{h}}, nil
}

func (e *Editor) attribute(req map[string]any) (AttributeResult, error) {
	js, err := e.send("set_attribute", req, nil)
	var r AttributeResult
	err = decodeReply(js, err, &r)
	return r, err
}

func (e *Editor) propertySet(op string, req map[string]any) (PropertySetResult, error) {
	js, err := e.send(op, req, nil)
	var r PropertySetResult
	err = decodeReply(js, err, &r)
	return r, err
}

// SetAttribute sets one attribute (Name, Description, ObjectType, Tag,
// PredefinedType, ... or a 0-based index) of the entity id.
func (e *Editor) SetAttribute(id int64, attribute string, value any) (AttributeResult, error) {
	// the map form: a nil value must reach the library as null (clears it), not be dropped
	return e.attribute(map[string]any{"id": id, "attributes": map[string]any{attribute: value}})
}

// SetAttributes sets several attributes of the entity id.
func (e *Editor) SetAttributes(id int64, attributes map[string]any) (AttributeResult, error) {
	return e.attribute(map[string]any{"id": id, "attributes": attributes})
}

// SetProperty sets one property of element in pset (created when missing).
func (e *Editor) SetProperty(element any, pset, name string, value any) (PropertySetResult, error) {
	// the map form: a nil value must reach the library as null (removes it), not be dropped
	return e.propertySet("set_property", map[string]any{"element": element, "pset": pset, "properties": map[string]any{name: value}})
}

// SetProperties sets several properties of element in pset.
func (e *Editor) SetProperties(element any, pset string, properties map[string]any) (PropertySetResult, error) {
	return e.propertySet("set_property", map[string]any{"element": element, "pset": pset, "properties": properties})
}

// SetQuantity sets one quantity of element in qto; kind ("length", "area",
// "volume", "count", "weight", "time") may be empty to infer it from the name.
// To remove a quantity, use SetQuantities with a nil value.
func (e *Editor) SetQuantity(element any, qto, name string, value float64, kind string) (PropertySetResult, error) {
	req := map[string]any{"element": element, "qto": qto, "name": name, "value": value}
	if kind != "" {
		req["kind"] = kind
	}
	return e.propertySet("set_quantity", req)
}

// SetQuantities sets several quantities: {name: number or {"type","value"}}.
func (e *Editor) SetQuantities(element any, qto string, quantities map[string]any) (PropertySetResult, error) {
	return e.propertySet("set_quantity", map[string]any{"element": element, "qto": qto, "quantities": quantities})
}

// Delete deletes elements (ids or GlobalIds) with what only they use
// (openings, fillings, placements, geometry, relationships).
func (e *Editor) Delete(ids ...any) (DeleteResult, error) {
	js, err := e.send("delete_element", map[string]any{"ids": ids}, nil)
	var r DeleteResult
	err = decodeReply(js, err, &r)
	return r, err
}

// Get returns the current (edited) records; deleted ids are nil.
func (e *Editor) Get(ids ...int64) ([]*Entity, error) {
	var out []*Entity
	err := e.Handle.Call("get", map[string]any{"ids": ids}, &out)
	return out, err
}

// GetEntity returns the current (edited) record of id, or nil when it does not exist or was deleted.
func (e *Editor) GetEntity(id int64) (*Entity, error) {
	r, err := e.Get(id)
	if err != nil || len(r) == 0 {
		return nil, err
	}
	return r[0], nil
}

// Status reports the opened file and the edit counts.
func (e *Editor) Status() (EditorStatus, error) {
	js, err := e.send("status", nil, nil)
	var r EditorStatus
	err = decodeReply(js, err, &r)
	return r, err
}

// Save writes the edits to path ("" = the opened file, replaced atomically);
// an existing path is an "exists" error unless overwrite.
func (e *Editor) Save(path string, overwrite bool) (SaveResult, error) {
	req := map[string]any{}
	if path != "" {
		req["path"] = path
	}
	if overwrite {
		req["overwrite"] = true
	}
	js, err := e.send("save", req, nil)
	var r SaveResult
	err = decodeReply(js, err, &r)
	return r, err
}

// ------------------------------------------------------------------ one-call operations

// Create writes a whole IFC file in one call: writer options (nil, a
// WriterOptions or a map) plus a list of operations ({"op": "wall", ...}).
// The file appears only when every operation succeeded.
func Create(path string, ops []map[string]any, options any) (CreateResult, error) {
	o, err := optionMap(options)
	if err != nil {
		return CreateResult{}, err
	}
	args := map[string]any{}
	for k, v := range o {
		args[k] = v
	}
	args["path"] = path
	args["ops"] = ops
	var h *Handle
	js, _, err := h.CallRaw("create", args, nil)
	var r CreateResult
	err = decodeReply(js, err, &r)
	return r, err
}

// Edit edits an IFC file in one call: ops ({"op": "set_property", ...}, or any
// building operation) run in order and are saved to output ("" = in place)
// only when every operation succeeded.
func Edit(path string, ops []map[string]any, output string, overwrite bool) (EditResult, error) {
	args := map[string]any{"path": path, "ops": ops}
	if output != "" {
		args["output"] = output
	}
	if overwrite {
		args["overwrite"] = true
	}
	var h *Handle
	js, _, err := h.CallRaw("edit", args, nil)
	var r EditResult
	err = decodeReply(js, err, &r)
	return r, err
}

// Clash opens IFC files and runs clash tests on them together. Each model is
// a path string or a map {"path": ..., "name": ...} (two models with the same
// name are a bad_request, so give names when a file is passed twice); each test
// is a map like {"kind": "hard"|"clearance"|"duplicate", "tolerance": 0.01, ...}.
func Clash(models []any, tests []map[string]any) (ClashReport, error) {
	var r ClashReport
	err := Call("clash", map[string]any{"models": models, "tests": tests}, &r)
	return r, err
}

// Convert converts the IFC file path to output without keeping it open (see Model.Convert).
func Convert(path, output string, options map[string]any) (ConvertReport, error) {
	var r ConvertReport
	err := Call("convert", convertArgs(options, map[string]any{"path": path, "output": output}), &r)
	return r, err
}

// ConvertFormats lists the formats Convert writes.
func ConvertFormats() ([]ConvertFormat, error) {
	var r struct {
		Formats []ConvertFormat `json:"formats"`
	}
	err := Call("convert", map[string]any{"formats": true}, &r)
	return r.Formats, err
}

// Validate checks the IFC file path against rules without keeping it open (see Model.Validate).
func Validate(path string, rules any, options map[string]any) (ValidationReport, error) {
	var r ValidationReport
	err := Call("validate", convertArgs(options, map[string]any{"path": path, "rules": rules}), &r)
	return r, err
}

// CheckFormula compiles a validation formula without a model: OK with the Fields it
// reads, or not OK with the Problem. With formula "", Functions lists every function name.
func CheckFormula(formula string) (FormulaCheck, error) {
	args := map[string]any{}
	if formula != "" {
		args["formula"] = formula
	}
	var r FormulaCheck
	err := Call("validate_check", args, &r)
	return r, err
}
