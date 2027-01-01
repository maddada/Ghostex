# Ghostex code-grammars-common part

Syntax colouring for the languages Ghostex used to build in, downloaded the first time it
needs one of them. The library holds these tree-sitter grammars and their queries, unchanged:

| Language | Crate | License |
|---|---|---|
| Astro | tree-sitter-astro-next 0.1.1 | MIT or Apache-2.0 |
| Bash | tree-sitter-bash 0.23.3 | MIT |
| C | tree-sitter-c 0.24.2 | MIT |
| CMake | tree-sitter-cmake 0.7.6 | MIT |
| CSS | tree-sitter-css 0.23.2 | MIT |
| Diff | tree-sitter-diff 0.1.0 | MIT |
| Dockerfile | tree-sitter-containerfile 0.9.2 | MIT |
| EJS and ERB | tree-sitter-embedded-template 0.23.2 | MIT |
| Go | tree-sitter-go 0.23.4 | MIT |
| GraphQL | tree-sitter-graphql 0.1.0 | MIT |
| HTML | tree-sitter-html 0.23.2 | MIT |
| Java | tree-sitter-java 0.23.5 | MIT |
| JavaScript | tree-sitter-javascript 0.23.1 | MIT |
| JSDoc | tree-sitter-jsdoc 0.23.2 | MIT |
| Lua | tree-sitter-lua 0.4.1 | MIT |
| Make | tree-sitter-make 1.1.1 | MIT |
| Markdown | tree-sitter-md 0.5.4 | MIT |
| Protocol Buffers | tree-sitter-proto 0.2.0 | MIT |
| Python | tree-sitter-python 0.23.6 | MIT |
| Rust | tree-sitter-rust 0.24.2 | MIT |
| Svelte | tree-sitter-svelte-next 0.1.1 | MIT or Apache-2.0 |
| Terraform / HCL | tree-sitter-hcl 1.1.0 | Apache-2.0 |
| TOML | tree-sitter-toml-ng 0.7.0 | MIT |
| TypeScript and TSX | tree-sitter-typescript 0.23.2 | MIT |
| YAML | tree-sitter-yaml 0.7.2 | MIT |
| Zig | tree-sitter-zig 1.1.2 | MIT |

The queries that differ from the crates' own are GPUI Kit's (gpui-component, Apache-2.0), except
CMake and Protocol Buffers, which are adapted from the crates' own (MIT), and GraphQL and ERB,
which are Ghostex's.
