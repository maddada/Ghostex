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
  (named_type (name))
  (object_type_definition (name))
  (object_type_extension (name))
  (interface_type_definition (name))
  (interface_type_extension (name))
  (union_type_definition (name))
  (union_type_extension (name))
  (enum_type_definition (name))
  (enum_type_extension (name))
  (input_object_type_definition (name))
  (input_object_type_extension (name))
  (scalar_type_definition (name))
  (scalar_type_extension (name))
] @type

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
  (field (name))
  (field_definition (name))
  (input_value_definition (name))
  (object_field (name))
  (argument (name))
] @property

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
