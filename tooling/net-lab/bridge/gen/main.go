// Turns the phone's Go bridge (apps/mobile/tailcat-bridge) into a program of its own plus the Java class gomobile
// would have made, so the app's Kotlin calls the real bridge over a socket instead of through JNI. It reads the
// bridge's exported functions and interfaces, so a changed bridge needs no change here.
//
//	go run main.go <bridge folder> <output folder>
package main

import (
	"bytes"
	"fmt"
	"go/ast"
	"go/build"
	"go/format"
	"go/parser"
	"go/token"
	"io/fs"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"sort"
	"strings"
	"unicode"
)

type param struct{ name, kind string }

type function struct {
	name    string
	params  []param
	result  string
	failing bool
}

type callback struct {
	name    string
	methods []function
}

func must(err error) {
	if err != nil {
		fmt.Fprintln(os.Stderr, "bridge gen:", err)
		os.Exit(1)
	}
}

func kindOf(expr ast.Expr) string {
	switch t := expr.(type) {
	case *ast.Ident:
		return t.Name
	case *ast.ArrayType:
		return "[]" + kindOf(t.Elt)
	case *ast.StarExpr:
		return "*" + kindOf(t.X)
	}
	return fmt.Sprintf("%T", expr)
}

func read(name string, t *ast.FuncType) function {
	f := function{name: name}
	for _, field := range t.Params.List {
		names := field.Names
		if len(names) == 0 {
			names = []*ast.Ident{ast.NewIdent(fmt.Sprintf("p%d", len(f.params)))}
		}
		for _, n := range names {
			f.params = append(f.params, param{n.Name, kindOf(field.Type)})
		}
	}
	if t.Results != nil {
		for _, field := range t.Results.List {
			for range max(1, len(field.Names)) {
				if kind := kindOf(field.Type); kind == "error" {
					f.failing = true
				} else {
					f.result = kind
				}
			}
		}
	}
	return f
}

func lower(name string) string {
	r := []rune(name)
	r[0] = unicode.ToLower(r[0])
	return string(r)
}

var javaTypes = map[string]string{
	"string": "String", "int": "long", "int64": "long", "int32": "int", "bool": "boolean", "float64": "double", "[]byte": "byte[]", "": "void",
}

// What Tailscale's code does differently on a phone. Above all netmon: on Linux it hears of a new address at once, on
// Android it only looks every ten minutes, so a bridge built for Linux would recover far faster than a phone's.
var asOnAndroid = []string{"net/netmon", "net/netns", "net/netknob", "net/dnscache", "wgengine/magicsock"}

var constraint = regexp.MustCompile(`(?m)^//go:build .*$`)

// bridgeLikeAndroid gives the Linux build a copy of the bridge with the files it has only for Android.
func bridgeLikeAndroid(files []string, goOut string) {
	own := filepath.Join(goOut, "bridge")
	must(os.MkdirAll(own, 0o755))
	bridge := filepath.Dir(files[0])
	for _, file := range append([]string{filepath.Join(bridge, "go.mod"), filepath.Join(bridge, "go.sum")}, files...) {
		name := filepath.Base(file)
		if strings.HasSuffix(name, "_test.go") {
			continue
		}
		source, err := os.ReadFile(file)
		must(err)
		if start, ok := strings.CutSuffix(name, "_android.go"); ok {
			name = start + "_netlab.go"
			source = constraint.ReplaceAll(source, nil)
		}
		must(os.WriteFile(filepath.Join(own, name), source, 0o644))
	}
}

// likeAndroid gives the Linux build a copy of the module in which those packages have their Android files.
func likeAndroid(goOut string) {
	// A computer that never built the bridge does not have it yet; `go list` then names no folder.
	fetch := exec.Command("go", "mod", "download", "tailscale.com")
	fetch.Dir, fetch.Stderr = goOut, os.Stderr
	must(fetch.Run())
	list := exec.Command("go", "list", "-mod=mod", "-m", "-f", "{{.Dir}}", "tailscale.com")
	list.Dir, list.Stderr = goOut, os.Stderr
	found, err := list.Output()
	must(err)
	root := strings.TrimSpace(string(found))
	android, linux := build.Default, build.Default
	android.GOOS, linux.GOOS = "android", "linux"
	own := filepath.Join(goOut, "tailscale")
	must(filepath.WalkDir(root, func(path string, entry fs.DirEntry, err error) error {
		if err != nil || strings.HasSuffix(path, "_test.go") {
			return err
		}
		to := filepath.Join(own, strings.TrimPrefix(path, root))
		if entry.IsDir() {
			return os.MkdirAll(to, 0o755)
		}
		source, err := os.ReadFile(path)
		if err != nil {
			return err
		}
		return os.WriteFile(to, source, 0o644)
	}))
	for _, name := range asOnAndroid {
		entries, err := os.ReadDir(filepath.Join(root, name))
		must(err)
		for _, entry := range entries {
			if !strings.HasSuffix(entry.Name(), ".go") || strings.HasSuffix(entry.Name(), "_test.go") {
				continue
			}
			dir := filepath.Join(root, name)
			onAndroid, err := android.MatchFile(dir, entry.Name())
			must(err)
			onLinux, err := linux.MatchFile(dir, entry.Name())
			must(err)
			if onLinux && !onAndroid {
				must(os.Remove(filepath.Join(own, name, entry.Name())))
				continue
			}
			if !onAndroid {
				continue
			}
			source, err := os.ReadFile(filepath.Join(dir, entry.Name()))
			must(err)
			changed := bytes.ReplaceAll(source, []byte("runtime.GOOS"), []byte(`"android"`))
			if !bytes.Equal(changed, source) {
				// Keeps the import used.
				changed = append(changed, "\nvar _ = runtime.GOOS\n"...)
			}
			if onLinux && bytes.Equal(changed, source) {
				continue
			}
			seen := entry.Name()
			if !onLinux {
				seen = strings.TrimSuffix(strings.TrimSuffix(seen, ".go"), "_android") + "_netlab.go"
			}
			must(os.WriteFile(filepath.Join(own, name, seen), constraint.ReplaceAll(changed, nil), 0o644))
		}
	}
	mod, err := os.ReadFile(filepath.Join(goOut, "go.mod"))
	must(err)
	must(os.WriteFile(filepath.Join(goOut, "go.mod"), append(mod, "\nreplace tailscale.com => ./tailscale\n"...), 0o644))
}

func main() {
	bridge, out := os.Args[1], os.Args[2]
	var err error
	bridge, err = filepath.Abs(bridge)
	must(err)
	out, err = filepath.Abs(out)
	must(err)
	files, err := filepath.Glob(filepath.Join(bridge, "*.go"))
	must(err)
	var functions []function
	callbacks := map[string]callback{}
	// Types Java gets one of, such as a Dial, and what it can ask of them.
	objects, methods := map[string]bool{}, map[string][]function{}
	for _, file := range files {
		if strings.HasSuffix(file, "_test.go") {
			continue
		}
		parsed, err := parser.ParseFile(token.NewFileSet(), file, nil, 0)
		must(err)
		for _, decl := range parsed.Decls {
			switch d := decl.(type) {
			case *ast.FuncDecl:
				if !d.Name.IsExported() {
					continue
				}
				if d.Recv == nil {
					functions = append(functions, read(d.Name.Name, d.Type))
				} else {
					of := strings.TrimPrefix(kindOf(d.Recv.List[0].Type), "*")
					methods[of] = append(methods[of], read(d.Name.Name, d.Type))
				}
			case *ast.GenDecl:
				for _, spec := range d.Specs {
					t, ok := spec.(*ast.TypeSpec)
					if !ok || !t.Name.IsExported() {
						continue
					}
					if _, ok := t.Type.(*ast.StructType); ok {
						objects[t.Name.Name] = true
						continue
					}
					i, ok := t.Type.(*ast.InterfaceType)
					if !ok {
						must(fmt.Errorf("%s: the lab can't hand the type %s to Java yet", file, t.Name.Name))
					}
					c := callback{name: t.Name.Name}
					for _, m := range i.Methods.List {
						c.methods = append(c.methods, read(m.Names[0].Name, m.Type.(*ast.FuncType)))
					}
					callbacks[c.name] = c
				}
			}
		}
	}
	sort.Slice(functions, func(a, b int) bool { return functions[a].name < functions[b].name })
	java := func(kind string) string {
		if name, ok := javaTypes[kind]; ok {
			return name
		}
		if _, ok := callbacks[kind]; ok {
			return kind
		}
		if name, ok := strings.CutPrefix(kind, "*"); ok && objects[name] {
			return name
		}
		must(fmt.Errorf("the lab can't hand a %s to Java yet", kind))
		return ""
	}

	var g bytes.Buffer
	g.WriteString("package main\n\nimport bridge \"ghostex.local/tailcatbridge\"\n\nvar functions = map[string]any{\n")
	for _, f := range functions {
		fmt.Fprintf(&g, "%q: bridge.%s,\n", lower(f.name), f.name)
	}
	g.WriteString("}\n\nvar callbacks = map[string]func(object int) any{\n")
	var names []string
	for name := range callbacks {
		names = append(names, name)
	}
	sort.Strings(names)
	for _, name := range names {
		fmt.Fprintf(&g, "%q: func(object int) any { return &%s{object} },\n", name, lower(name))
	}
	g.WriteString("}\n")
	for _, name := range names {
		fmt.Fprintf(&g, "\ntype %s struct{ object int }\n", lower(name))
		for _, m := range callbacks[name].methods {
			var params, args []string
			for _, p := range m.params {
				params = append(params, p.name+" "+p.kind)
				args = append(args, p.name)
			}
			var results []string
			if m.result != "" {
				results = append(results, "result "+m.result)
			}
			if m.failing {
				results = append(results, "err error")
			}
			fmt.Fprintf(&g, "\nfunc (c *%s) %s(%s) (%s) {\n", lower(name), m.name, strings.Join(params, ", "), strings.Join(results, ", "))
			into, assign := "nil", "_ ="
			if m.result != "" {
				into = "&result"
			}
			if m.failing {
				assign = "err ="
			}
			fmt.Fprintf(&g, "%s callJava(c.object, %q, %s, []any{%s})\nreturn\n}\n", assign, lower(m.name), into, strings.Join(args, ", "))
		}
	}
	formatted, err := format.Source(g.Bytes())
	must(err)
	goOut, javaOut := filepath.Join(out, "go"), filepath.Join(out, "java", "dev", "ghostex", "tailcatbridge")
	must(os.MkdirAll(goOut, 0o755))
	must(os.MkdirAll(javaOut, 0o755))
	must(os.WriteFile(filepath.Join(goOut, "functions.go"), formatted, 0o644))

	mod, err := os.ReadFile(filepath.Join(bridge, "go.mod"))
	must(err)
	text := regexp.MustCompile(`(?m)^module .*$`).ReplaceAllString(string(mod), "module ghostex.local/netlabbridge")
	text += "\nrequire ghostex.local/tailcatbridge v0.0.0\n\nreplace ghostex.local/tailcatbridge => ./bridge\n"
	must(os.WriteFile(filepath.Join(goOut, "go.mod"), []byte(text), 0o644))
	sum, err := os.ReadFile(filepath.Join(bridge, "go.sum"))
	must(err)
	must(os.WriteFile(filepath.Join(goOut, "go.sum"), sum, 0o644))
	bridgeLikeAndroid(files, goOut)
	likeAndroid(goOut)

	signature := func(f function) string {
		var params []string
		for _, p := range f.params {
			params = append(params, java(p.kind)+" "+p.name)
		}
		throws := ""
		if f.failing {
			throws = " throws Exception"
		}
		return fmt.Sprintf("%s %s(%s)%s", java(f.result), lower(f.name), strings.Join(params, ", "), throws)
	}
	for _, name := range names {
		var b strings.Builder
		fmt.Fprintf(&b, "package dev.ghostex.tailcatbridge;\n\npublic interface %s {\n", name)
		for _, m := range callbacks[name].methods {
			fmt.Fprintf(&b, "  %s;\n", signature(m))
		}
		b.WriteString("}\n")
		must(os.WriteFile(filepath.Join(javaOut, name+".java"), []byte(b.String()), 0o644))
	}
	through := func(link string, f function) string {
		var args []string
		for _, p := range f.params {
			args = append(args, p.name)
		}
		body := fmt.Sprintf("netlab.BridgeLink.%s%q, new Object[] {%s})", link, lower(f.name), strings.Join(args, ", "))
		switch kind := java(f.result); {
		case kind == "void":
		case kind == "String":
			body = "return (String) " + body
		case kind == "boolean":
			body = "return (Boolean) " + body
		case kind == "byte[]":
			body = "return java.util.Base64.getDecoder().decode((String) " + body + ")"
		case objects[kind]:
			body = fmt.Sprintf("return new %s(((Number) %s).intValue())", kind, body)
		default:
			body = fmt.Sprintf("return ((Number) %s).%sValue()", body, kind)
		}
		if !f.failing {
			return "try { " + body + "; } catch (Exception error) { throw new RuntimeException(error); }"
		}
		return body + ";"
	}
	for name := range objects {
		var b strings.Builder
		fmt.Fprintf(&b, "package dev.ghostex.tailcatbridge;\n\n/** Lives in the bridge, which knows it by this number. */\npublic final class %s {\n", name)
		fmt.Fprintf(&b, "  private final int object;\n  %s(int object) { this.object = object; }\n", name)
		for _, f := range methods[name] {
			fmt.Fprintf(&b, "  public %s { %s }\n", signature(f), through("callOn(this.object, ", f))
		}
		b.WriteString("}\n")
		must(os.WriteFile(filepath.Join(javaOut, name+".java"), []byte(b.String()), 0o644))
	}
	var b strings.Builder
	b.WriteString("package dev.ghostex.tailcatbridge;\n\npublic final class Tailcatbridge {\n")
	b.WriteString("  public static void connectTo(String socket) throws java.io.IOException { netlab.BridgeLink.connect(socket); }\n")
	for _, f := range functions {
		fmt.Fprintf(&b, "  public static %s { %s }\n", signature(f), through("call(", f))
	}
	b.WriteString("}\n")
	must(os.WriteFile(filepath.Join(javaOut, "Tailcatbridge.java"), []byte(b.String()), 0o644))
}
