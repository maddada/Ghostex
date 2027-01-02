; Protocol Buffers syntax highlights for tree-sitter-proto 0.2.0.
; Based on tree-sitter-proto 0.2.0 queries/highlights.scm (MIT).

[
  "syntax"
  "edition"
  "package"
  "option"
  "import"
  "public"
  "weak"
  "service"
  "rpc"
  "returns"
  "stream"
  "message"
  "enum"
  "oneof"
  "optional"
  "required"
  "repeated"
  "map"
  "extend"
  "extensions"
  "reserved"
  "to"
  "max"
] @keyword

[
  (key_type)
  (type)
  (message_name)
  (enum_name)
  (service_name)
] @type

(rpc_name) @function

[
  (field (identifier) @property)
  (oneof_field (identifier) @property)
  (map_field (identifier) @property)
]

(enum_field
  (identifier) @constant)

[
  (string)
  "\"proto2\""
  "\"proto3\""
] @string

(escape_sequence) @string.escape

[
  (int_lit)
  (float_lit)
] @number

[
  (true)
  (false)
] @boolean

(comment) @comment

"=" @operator

[
  "("
  ")"
  "["
  "]"
  "{"
  "}"
  "<"
  ">"
] @punctuation.bracket

[
  ";"
  ","
  "."
] @punctuation.delimiter
