// ifcnext from Go: the example used in the docs (ifcnext.org/docs/sdk-go.html).
//
//	CGO_LDFLAGS="-L<dir with the library> -lifcnext" go run ./example <model.ifc>
package main

import (
	"errors"
	"fmt"
	"log"
	"os"

	ifcnext "github.com/chuongmep/ifc-next/bindings/go"
)

func main() {
	m, err := ifcnext.Open(os.Args[1])
	if err != nil {
		log.Fatal(err)
	}
	defer m.Close()

	info, err := m.Info()
	if err != nil {
		log.Fatal(err)
	}
	fmt.Printf("schema %s, %d entities\n", info.Schema, info.Entities)

	n, err := m.Count([]string{"IfcWall"}, nil) // answered from the index
	if err != nil {
		log.Fatal(err)
	}
	fmt.Println("walls:", n)

	// elements: a lazy stream, decoded into any struct
	it, err := m.Elements(ifcnext.Query{Types: []string{"IfcWall", "IfcSlab"}, Select: []string{"id", "name", "storey"}})
	if err != nil {
		log.Fatal(err)
	}
	defer it.Close()
	for it.Next() {
		var r struct {
			ID     int    `json:"id"`
			Name   string `json:"name"`
			Storey string `json:"storey"`
		}
		if err := it.Decode(&r); err != nil {
			log.Fatal(err)
		}
		fmt.Println(r.ID, r.Name, r.Storey)
	}
	if err := it.Err(); err != nil {
		log.Fatal(err)
	}

	// any operation by name: group by storey and count
	var g struct {
		Rows []struct {
			Keys  []string `json:"keys"`
			Count int      `json:"count"`
		} `json:"rows"`
	}
	if err := m.Call("group", map[string]any{"types": []string{"IfcWall", "IfcSlab"}, "by": []string{"storey"}}, &g); err != nil {
		log.Fatal(err)
	}
	for _, row := range g.Rows {
		fmt.Printf("%s: %d elements\n", row.Keys[0], row.Count)
	}

	// errors are *ifcnext.Error with a machine-readable code
	var e *ifcnext.Error
	if _, err := m.Elements(ifcnext.Query{Where: []string{"bad filter"}}); errors.As(err, &e) {
		fmt.Println("error:", e.Code)
	}
}
