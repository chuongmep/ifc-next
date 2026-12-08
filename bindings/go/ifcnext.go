// Package ifcnext is the Go binding of the ifcnext C ABI (cgo).
//
//	m, err := ifcnext.Open("model.ifc")
//	defer m.Close()
//	n, _ := m.Count([]string{"IfcWall"}, nil)
//	it, _ := m.Elements(ifcnext.Query{Types: []string{"IfcWall"}})
//	for it.Next() { fmt.Println(string(it.JSON())) }
//	if it.Err() != nil { ... }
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
