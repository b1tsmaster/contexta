; TypeScript definitions
(function_declaration name: (identifier) @name) @definition.function
(method_definition name: (property_identifier) @name) @definition.method
(class_declaration name: (type_identifier) @name) @definition.class
(abstract_class_declaration name: (type_identifier) @name) @definition.class
(interface_declaration name: (type_identifier) @name) @definition.interface
(type_alias_declaration name: (type_identifier) @name) @definition.type
(enum_declaration name: (identifier) @name) @definition.enum
(lexical_declaration
  (variable_declarator
    name: (identifier) @name
    value: [(arrow_function) (function_expression)])) @definition.function
(lexical_declaration
  (variable_declarator
    name: (identifier) @name)) @definition.const

; Inheritance / implementation
(extends_clause value: (_) @reference.extends)
(implements_clause (_) @reference.implements)

; Calls
(call_expression function: (identifier) @name) @reference.call
(call_expression function: (member_expression property: (property_identifier) @name)) @reference.call
(new_expression constructor: (identifier) @name) @reference.call

; Type references
(type_identifier) @name @reference.type

; Imports
(import_statement source: (string) @import.path) @reference.import
(export_statement source: (string) @import.path) @reference.import
