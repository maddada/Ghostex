// The phone's Go bridge as a process: JSON lines over a Unix socket in place of gomobile's JNI. functions.go is made by ../gen.
package main

import (
	"bufio"
	"encoding/json"
	"errors"
	"fmt"
	"log"
	"net"
	"os"
	"reflect"
	"strings"
	"sync"
)

type message struct {
	ID     int               `json:"id"`
	Call   string            `json:"call,omitempty"`
	Args   []json.RawMessage `json:"args,omitempty"`
	Object int               `json:"object,omitempty"`
	Ok     json.RawMessage   `json:"ok,omitempty"`
	Error  string            `json:"error,omitempty"`
}

var (
	link    net.Conn
	writing sync.Mutex
	mu      sync.Mutex
	nextID  = 1
	waiting = map[int]chan message{}
	// What the bridge handed to Java, such as a Dial, by the number Java knows it by.
	held = map[int]reflect.Value{}
)

func send(m message) {
	line, err := json.Marshal(m)
	if err != nil {
		log.Fatalf("lab bridge: %v", err)
	}
	writing.Lock()
	defer writing.Unlock()
	if _, err := link.Write(append(line, '\n')); err != nil {
		os.Exit(0)
	}
}

func callJava(object int, method string, into any, args []any) error {
	encoded := make([]json.RawMessage, len(args))
	for i, arg := range args {
		encoded[i], _ = json.Marshal(arg)
	}
	answer := make(chan message, 1)
	mu.Lock()
	id := nextID
	nextID++
	waiting[id] = answer
	mu.Unlock()
	send(message{ID: id, Call: method, Object: object, Args: encoded})
	m := <-answer
	if m.Error != "" {
		return errors.New(m.Error)
	}
	if into == nil {
		return nil
	}
	return json.Unmarshal(m.Ok, into)
}

func run(m message) (reply message) {
	reply.ID = m.ID
	defer func() {
		if p := recover(); p != nil {
			reply.Error = fmt.Sprint("panic: ", p)
		}
	}()
	f := reflect.ValueOf(functions[m.Call])
	if m.Object != 0 {
		mu.Lock()
		object := held[m.Object]
		mu.Unlock()
		if object.IsValid() {
			f = object.MethodByName(strings.ToUpper(m.Call[:1]) + m.Call[1:])
		}
	}
	if !f.IsValid() {
		reply.Error = "the bridge has no " + m.Call
		return
	}
	args := make([]reflect.Value, len(m.Args))
	for i, raw := range m.Args {
		kind := f.Type().In(i)
		if make, ok := callbacks[kind.Name()]; ok && kind.Kind() == reflect.Interface {
			var object int
			if json.Unmarshal(raw, &object) != nil || object == 0 {
				args[i] = reflect.Zero(kind)
			} else {
				args[i] = reflect.ValueOf(make(object))
			}
			continue
		}
		value := reflect.New(kind)
		if err := json.Unmarshal(raw, value.Interface()); err != nil {
			reply.Error = err.Error()
			return
		}
		args[i] = value.Elem()
	}
	reply.Ok = json.RawMessage("null")
	for _, result := range f.Call(args) {
		if err, ok := result.Interface().(error); ok {
			reply.Error = err.Error()
		} else if result.Kind() == reflect.Pointer && !result.IsNil() {
			mu.Lock()
			id := nextID
			nextID++
			held[id] = result
			mu.Unlock()
			reply.Ok, _ = json.Marshal(id)
		} else if result.Type() != reflect.TypeFor[error]() {
			reply.Ok, _ = json.Marshal(result.Interface())
		}
	}
	return
}

func main() {
	listener, err := net.Listen("unix", os.Args[1])
	if err != nil {
		log.Fatal(err)
	}
	fmt.Println("ready")
	link, err = listener.Accept()
	if err != nil {
		log.Fatal(err)
	}
	lines := bufio.NewReader(link)
	for {
		line, err := lines.ReadBytes('\n')
		if err != nil {
			os.Exit(0)
		}
		var m message
		if err := json.Unmarshal(line, &m); err != nil {
			log.Fatalf("lab bridge: %v", err)
		}
		if m.Call != "" {
			go func() { send(run(m)) }()
			continue
		}
		mu.Lock()
		answer := waiting[m.ID]
		delete(waiting, m.ID)
		mu.Unlock()
		if answer != nil {
			answer <- m
		}
	}
}
