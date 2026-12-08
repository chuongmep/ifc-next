// Package ifcnext is the Go binding of the ifcnext C ABI (cgo).
//
//	m, err := ifcnext.Open("model.ifc")
//	defer m.Close()
//	n, _ := m.Count([]string{"IfcWall"}, nil)
//	it, _ := m.Elements(ifcnext.Query{Types: []string{"IfcWall"}})
//	for it.Next() { fmt.Println(string(it.JSON())) }
//	if it.Err() != nil { ... }
//
// Writing a file:
//
//	w, err := ifcnext.NewWriter("flat.ifc", map[string]any{"units": "mm"})
//	w.Storey("Level 1", 0, nil)
//	w.Wall([]float64{0, 0}, []float64{6000, 0}, 200, 3000, map[string]any{
//		"openings": []map[string]any{{"offset": 1000, "width": 900, "height": 2100}}})
//	w.Slab(200, map[string]any{"rect": []float64{0, 0, 6000, 4000}})
//	summary, err := w.Finish() // Close also finishes
//
// or in one call: ifcnext.Create("flat.ifc", []map[string]any{{"op": "storey", "name": "L1"}, ...}, nil).
//
// Editing a file (nothing is written until Save; no path = in place, atomically):
//
//	e, err := ifcnext.OpenEditor("flat.ifc")
//	defer e.Close()
//	e.SetProperty(slabID, "Pset_SlabCommon", "IsExternal", true)
//	e.SetAttribute(slabID, "Name", "Floor")
//	e.Delete(wallID)
//	e.Wall([]float64{0, 4}, []float64{5, 4}, 0.2, 3, map[string]any{"storey": "L1"})
//	saved, err := e.Save("flat-edited.ifc", false)
//
// or in one call: ifcnext.Edit("flat.ifc", []map[string]any{{"op": "set_property", ...}}, "", false).
//
// Build: CGO_LDFLAGS="-L<dir with the library> -lifcnext" go build
// (on Windows cgo needs MinGW gcc; it can link ifcnext.dll directly).
// Every feature is a JSON op: h.Call(op, args) / h.Stream(op, args).
package ifcnext

/*
#cgo CFLAGS: -I${SRCDIR}/../../crates/ifcnext-ffi/include
#include <stdlib.h>
#include "ifcnext.h"
#cgo LDFLAGS: -lifcnext
*/
import "C"

import (
	"encoding/json"
	"fmt"
	"runtime"
	"unsafe"
)

const ABIVersion = 1

const (
	statusOK    = 0
	statusEnd   = 1
	statusPanic = -2
)

// Error is a failed operation; Code is the ABI error code (bad_request, io, ifc, ...).
type Error struct {
	Code    string `json:"code"`
	Message string `json:"message"`
}

func (e *Error) Error() string { return e.Code + ": " + e.Message }

func init() {
	if v := C.ifcnext_abi_version(); v != ABIVersion {
		panic(fmt.Sprintf("ifcnext ABI %d loaded, binding expects %d", v, ABIVersion))
	}
}

func take(b C.ifcnext_bytes) []byte {
	var out []byte
	if b.ptr != nil && b.len > 0 {
		out = C.GoBytes(unsafe.Pointer(b.ptr), C.int(b.len))
	}
	C.ifcnext_free(b)
	return out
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

// Handle is any ABI object (model, writer, ...).
type Handle struct {
	h           *C.ifcnext_handle
	Description json.RawMessage
}

func newHandle(op string, args map[string]any) (*Handle, error) {
	req, err := request(op, args)
	if err != nil {
		return nil, err
	}
	defer C.free(unsafe.Pointer(req))
	var h *C.ifcnext_handle
	var j C.ifcnext_bytes
	st := C.ifcnext_new(req, &h, &j)
	js := take(j)
	if err := check(st, js); err != nil {
		return nil, err
	}
	hd := &Handle{h: h, Description: js}
	runtime.SetFinalizer(hd, (*Handle).Close)
	return hd, nil
}

// CallRaw runs one operation; returns the JSON and the binary side buffer.
func (h *Handle) CallRaw(op string, args map[string]any, data []byte) (json.RawMessage, []byte, error) {
	var hp *C.ifcnext_handle
	if h != nil {
		if h.h == nil {
			return nil, nil, &Error{"closed", "handle is closed"}
		}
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
	js, bin := take(j), take(b)
	runtime.KeepAlive(h)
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
	if h.h == nil {
		return nil, &Error{"closed", "handle is closed"}
	}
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
	if err := check(st, take(j)); err != nil {
		return nil, err
	}
	r := &Records{s: s}
	runtime.SetFinalizer(r, (*Records).Close)
	return r, nil
}

// Close releases the object (open streams keep it alive on their own).
func (h *Handle) Close() error {
	if h.h != nil {
		C.ifcnext_close(h.h)
		h.h = nil
	}
	return nil
}

// Records iterates a stream: for it.Next() { it.JSON() }; then check it.Err().
type Records struct {
	s        *C.struct_ifcnext_stream
	cur, bin []byte
	err      error
}

func (r *Records) Next() bool {
	if r.s == nil {
		return false
	}
	var j, b C.ifcnext_bytes
	st := C.ifcnext_next(r.s, &j, &b)
	r.cur, r.bin = take(j), take(b)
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

func (r *Records) JSON() json.RawMessage { return r.cur }
func (r *Records) Bin() []byte           { return r.bin }
func (r *Records) Decode(v any) error    { return json.Unmarshal(r.cur, v) }
func (r *Records) Err() error            { return r.err }

func (r *Records) Close() error {
	if r.s != nil {
		C.ifcnext_stream_close(r.s)
		r.s = nil
	}
	return nil
}

// Model is a read-only IFC model.
type Model struct{ *Handle }

func Open(path string) (*Model, error) {
	h, err := newHandle("open", map[string]any{"path": path})
	if err != nil {
		return nil, err
	}
	return &Model{h}, nil
}

type Info struct {
	Schema     string         `json:"schema"`
	Entities   int64          `json:"entities"`
	Bytes      int64          `json:"bytes"`
	Duplicates int64          `json:"duplicates"`
	Types      map[string]int `json:"types"`
}

type Entity struct {
	ID   uint64            `json:"id"`
	Type string            `json:"type"`
	Args []json.RawMessage `json:"args"`
}

// Query selects elements; empty fields are omitted from the request.
type Query struct {
	Types, Where, Select []string
	Limit                int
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

func (m *Model) Info() (Info, error) {
	var i Info
	return i, m.Call("info", nil, &i)
}

func (m *Model) Count(types, where []string) (int64, error) {
	var r struct {
		Count int64 `json:"count"`
	}
	err := m.Call("count", Query{Types: types, Where: where}.args(), &r)
	return r.Count, err
}

func (m *Model) Get(ids ...uint64) ([]*Entity, error) {
	var r []*Entity
	return r, m.Call("get", map[string]any{"ids": ids}, &r)
}

func (m *Model) Elements(q Query) (*Records, error) { return m.Stream("elements", q.args(), nil) }

// Call runs a stateless operation (no handle), e.g. Call("version", nil, &v).
func Call(op string, args map[string]any, out any) error {
	var h *Handle
	return h.Call(op, args, out)
}

// Building holds the building operations shared by Writer and Editor. Lengths
// are in the file's units; heights (base, elevation, sill, z of beam/box) are
// relative to the storey. The extra argument of each method holds extra request
// fields (name, material, type, color, psets, quantities, storey, key, ...; see
// docs/ABI.md) and is merged on top of the fixed arguments; it may be nil.
type Building struct {
	*Handle
}

// Writer creates an IFC file ({"op":"writer.new"}). Every method writes at once;
// Finish (or Close) completes the file.
type Writer struct {
	Building
	summary map[string]any
}

// NewWriter opens a writer on path; opts are writer options (schema defaults
// to "IFC4", units to "m"; project, site, building, author, ...).
func NewWriter(path string, opts map[string]any) (*Writer, error) {
	args := map[string]any{"schema": "IFC4", "units": "m"}
	for k, v := range opts {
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

func replyID(r map[string]any, err error, key string) (int64, error) {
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
func (w *Building) Storey(name string, elevation float64, extra map[string]any) (int64, error) {
	r, err := w.Call("storey", fields(map[string]any{"name": name, "elevation": elevation}, extra))
	return replyID(r, err, "id")
}

// Material adds a material (color may be nil, a name/hex string or [r,g,b]); returns its id.
func (w *Building) Material(name string, color any, extra map[string]any) (int64, error) {
	r, err := w.Call("material", fields(map[string]any{"name": name, "color": color}, extra))
	return replyID(r, err, "id")
}

// Type adds an element type (name may be empty); returns its id.
func (w *Building) Type(ifcClass, name string, extra map[string]any) (int64, error) {
	fixed := map[string]any{"class": ifcClass}
	if name != "" {
		fixed["name"] = name
	}
	r, err := w.Call("type", fields(fixed, extra))
	return replyID(r, err, "id")
}

// Mesh adds a triangle mesh (flat x,y,z positions, 0-based triangle indices;
// color may be nil); returns the geometry item.
func (w *Building) Mesh(positions []float64, indices []uint32, color any) (int64, error) {
	r, err := w.Call("mesh", fields(map[string]any{"positions": positions, "indices": indices, "color": color}, nil))
	return replyID(r, err, "item")
}

// Extrusion adds an extruded profile (extra: position, direction, color); returns the geometry item.
func (w *Building) Extrusion(profile map[string]any, depth float64, extra map[string]any) (int64, error) {
	r, err := w.Call("extrusion", fields(map[string]any{"profile": profile, "depth": depth}, extra))
	return replyID(r, err, "item")
}

// Element adds any element in world coordinates (items, extrusions, meshes,
// placement, openings, ...): {id, guid, openings?}.
func (w *Building) Element(ifcClass string, extra map[string]any) (map[string]any, error) {
	return w.Call("element", fields(map[string]any{"class": ifcClass}, extra))
}

// Opening cuts an opening into host; extra["fill"] is an element id or request: {id, fill?}.
func (w *Building) Opening(host int64, extra map[string]any) (map[string]any, error) {
	return w.Call("opening", fields(map[string]any{"host": host}, extra))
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
	r, err := w.Call("pset", fixed)
	return replyID(r, err, "id")
}

// Wall adds a straight wall from start to end ([x, y]);
// extra["openings"] = []map[string]any{{offset, width, height, sill?, kind?, name?, fill?}}.
func (w *Building) Wall(start, end []float64, thickness, height float64, extra map[string]any) (map[string]any, error) {
	return w.Call("wall", fields(map[string]any{"start": start, "end": end, "thickness": thickness, "height": height}, extra))
}

// Slab adds a slab from extra["rect"] = [x0,y0,x1,y1] or extra["outline"] = [[x,y],...];
// extra["class"] = "IfcRoof", ... changes the class.
func (w *Building) Slab(thickness float64, extra map[string]any) (map[string]any, error) {
	return w.Call("slab", fields(map[string]any{"thickness": thickness}, extra))
}

// Space adds a space from extra["rect"] or extra["outline"].
func (w *Building) Space(height float64, extra map[string]any) (map[string]any, error) {
	return w.Call("space", fields(map[string]any{"height": height}, extra))
}

// Column adds a column at [x, y]; extra: width/depth (rectangle) or diameter, rotation (degrees).
func (w *Building) Column(at []float64, height float64, extra map[string]any) (map[string]any, error) {
	return w.Call("column", fields(map[string]any{"at": at, "height": height}, extra))
}

// Beam adds a beam from start to end ([x, y, z]); extra: justify, ...
func (w *Building) Beam(start, end []float64, width, height float64, extra map[string]any) (map[string]any, error) {
	return w.Call("beam", fields(map[string]any{"start": start, "end": end, "width": width, "height": height}, extra))
}

// Box adds a box-shaped element (furniture, equipment, ...) from its min and max corners ([x, y, z]).
func (w *Building) Box(ifcClass string, min, max []float64, extra map[string]any) (map[string]any, error) {
	return w.Call("box", fields(map[string]any{"class": ifcClass, "min": min, "max": max}, extra))
}

// Finish completes the file and returns the summary (entities, elements,
// spaces, storeys, types, materials, items, triangles, psets, openings,
// warnings). Later calls return the same summary.
func (w *Writer) Finish() (map[string]any, error) {
	if w.summary != nil {
		return w.summary, nil
	}
	s, err := w.Call("finish", nil)
	if err != nil {
		return nil, err
	}
	w.summary = s
	return s, nil
}

// Close finishes the file if needed and releases the writer; safe to call twice.
func (w *Writer) Close() error {
	var err error
	if w.Handle != nil && w.Handle.h != nil && w.summary == nil {
		_, err = w.Finish()
	}
	if w.Handle != nil {
		w.Handle.Close()
	}
	return err
}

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

// SetAttribute sets one attribute (Name, Description, ObjectType, Tag,
// PredefinedType, ... or a 0-based index) of the entity id.
func (e *Editor) SetAttribute(id int64, attribute string, value any) (map[string]any, error) {
	return e.Call("set_attribute", map[string]any{"id": id, "attribute": attribute, "value": value})
}

// SetAttributes sets several attributes of the entity id.
func (e *Editor) SetAttributes(id int64, attributes map[string]any) (map[string]any, error) {
	return e.Call("set_attribute", map[string]any{"id": id, "attributes": attributes})
}

// SetProperty sets one property of element in pset (created when missing).
func (e *Editor) SetProperty(element any, pset, name string, value any) (map[string]any, error) {
	return e.Call("set_property", map[string]any{"element": element, "pset": pset, "name": name, "value": value})
}

// SetProperties sets several properties of element in pset.
func (e *Editor) SetProperties(element any, pset string, properties map[string]any) (map[string]any, error) {
	return e.Call("set_property", map[string]any{"element": element, "pset": pset, "properties": properties})
}

// SetQuantity sets one quantity of element in qto; kind ("length", "area",
// "volume", "count", "weight", "time") may be empty to infer it from the name.
func (e *Editor) SetQuantity(element any, qto, name string, value float64, kind string) (map[string]any, error) {
	req := map[string]any{"element": element, "qto": qto, "name": name, "value": value}
	if kind != "" {
		req["kind"] = kind
	}
	return e.Call("set_quantity", req)
}

// SetQuantities sets several quantities: {name: number or {"type","value"}}.
func (e *Editor) SetQuantities(element any, qto string, quantities map[string]any) (map[string]any, error) {
	return e.Call("set_quantity", map[string]any{"element": element, "qto": qto, "quantities": quantities})
}

// Delete deletes elements (ids or GlobalIds) with what only they use
// (openings, fillings, placements, geometry, relationships):
// {deleted: [ids], relationships, property_sets, updated}.
func (e *Editor) Delete(ids ...any) (map[string]any, error) {
	return e.Call("delete_element", map[string]any{"ids": ids})
}

// Get returns the current (edited) records; deleted ids are nil.
func (e *Editor) Get(ids ...int64) ([]*Entity, error) {
	var out []*Entity
	err := e.Handle.Call("get", map[string]any{"ids": ids}, &out)
	return out, err
}

// Status reports {path, schema, entities, changed, added, deleted, next_id}.
func (e *Editor) Status() (map[string]any, error) { return e.Call("status", nil) }

// Save writes the edits to path ("" = the opened file, replaced atomically);
// an existing path is an "exists" error unless overwrite.
// Returns {path, bytes, entities, changed, added, deleted}.
func (e *Editor) Save(path string, overwrite bool) (map[string]any, error) {
	req := map[string]any{}
	if path != "" {
		req["path"] = path
	}
	if overwrite {
		req["overwrite"] = true
	}
	return e.Call("save", req)
}

// Create writes a whole IFC file in one call: writer options plus a list of
// operations ({"op": "wall", ...}). Returns {summary, results, path}; the file
// appears only when every operation succeeded.
func Create(path string, ops []map[string]any, options map[string]any) (map[string]any, error) {
	args := map[string]any{}
	for k, v := range options {
		args[k] = v
	}
	args["path"] = path
	args["ops"] = ops
	var h *Handle
	js, _, err := h.CallRaw("create", args, nil)
	if err != nil {
		return nil, err
	}
	return replyObject(js)
}

// Edit edits an IFC file in one call: ops ({"op": "set_property", ...}, or any
// building operation) run in order and are saved to output ("" = in place)
// only when every operation succeeded. Returns {path, saved, results}.
func Edit(path string, ops []map[string]any, output string, overwrite bool) (map[string]any, error) {
	args := map[string]any{"path": path, "ops": ops}
	if output != "" {
		args["output"] = output
	}
	if overwrite {
		args["overwrite"] = true
	}
	var h *Handle
	js, _, err := h.CallRaw("edit", args, nil)
	if err != nil {
		return nil, err
	}
	return replyObject(js)
}
