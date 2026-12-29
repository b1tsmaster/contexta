; Java definitions
(class_declaration name: (identifier) @name) @definition.class
(interface_declaration name: (identifier) @name) @definition.interface
(enum_declaration name: (identifier) @name) @definition.enum
(record_declaration name: (identifier) @name) @definition.class
(method_declaration name: (identifier) @name) @definition.method
(constructor_declaration name: (identifier) @name) @definition.method
(field_declaration declarator: (variable_declarator name: (identifier) @name)) @definition.field

; Inheritance / implementation
(superclass (type_identifier) @reference.extends)
(super_interfaces (type_list (type_identifier) @reference.implements))
(extends_interfaces (type_list (type_identifier) @reference.extends))

; Calls
(method_invocation name: (identifier) @name) @reference.call
(object_creation_expression type: (type_identifier) @name) @reference.call

; Type references
(type_identifier) @name @reference.type

; Imports
(import_declaration (_) @import.path) @reference.import
