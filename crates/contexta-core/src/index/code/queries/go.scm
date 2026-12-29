; Go definitions
(function_declaration name: (identifier) @name) @definition.function
(method_declaration receiver: (_) @scope name: (field_identifier) @name) @definition.method
(type_spec name: (type_identifier) @name type: (struct_type)) @definition.struct
(type_spec name: (type_identifier) @name type: (interface_type)) @definition.interface
(type_spec name: (type_identifier) @name) @definition.type
(const_spec name: (identifier) @name) @definition.const
(var_spec name: (identifier) @name) @definition.var

; Calls
(call_expression function: (identifier) @name) @reference.call
(call_expression function: (selector_expression field: (field_identifier) @name)) @reference.call

; Type references
(type_identifier) @name @reference.type

; Imports
(import_spec path: (interpreted_string_literal) @import.path) @reference.import
