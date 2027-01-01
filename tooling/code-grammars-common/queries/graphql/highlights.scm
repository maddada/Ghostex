; GraphQL syntax highlights for tree-sitter-graphql 0.1.0.

(comment) @comment

(description
  (string_value) @comment.doc)

(string_value) @string

[
  (int_value)
  (float_value)
] @number

(boolean_value) @boolean
(null_value) @constant

[
  "query"
  "mutation"
  "subscription"
  "fragment"
  "on"
  "type"
  "interface"
  "union"
  "enum"
  "input"
  "scalar"
  "schema"
  "directive"
  "extend"
  "implements"
  "repeatable"
] @keyword

[
  (named_type (name) @type)
  (object_type_definition (name) @type)
  (object_type_extension (name) @type)
  (interface_type_definition (name) @type)
  (interface_type_extension (name) @type)
  (union_type_definition (name) @type)
  (union_type_extension (name) @type)
  (enum_type_definition (name) @type)
  (enum_type_extension (name) @type)
  (input_object_type_definition (name) @type)
  (input_object_type_extension (name) @type)
  (scalar_type_definition (name) @type)
  (scalar_type_extension (name) @type)
]

(operation_definition
  (name) @function)

(fragment_name
  (name) @function)

(directive
  "@" @attribute
  (name) @attribute)

(directive_definition
  "@" @attribute
  (name) @attribute)

(enum_value
  (name) @constant)

[
  (executable_directive_location)
  (type_system_directive_location)
] @constant

[
  (field (name) @property)
  (field_definition (name) @property)
  (input_value_definition (name) @property)
  (object_field (name) @property)
  (argument (name) @property)
]

(alias
  (name) @label)

(variable) @variable.special

[
  "="
  "|"
  "&"
  "!"
  "..."
] @operator

[
  "("
  ")"
  "["
  "]"
  "{"
  "}"
] @punctuation.bracket

[
  ":"
  (comma)
] @punctuation.delimiter
